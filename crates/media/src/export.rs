//! Writes the timeline to a file: MP4 for YouTube by default, and the other formats of [`Codec`].
mod audio;
mod picture;
mod video;

use crate::{Canvas, Loudness, Mixer, encoders};
use anyhow::{Context as _, Result, ensure};
use audio::audio_stream;
use ff::{Dictionary, Rational, encoder, format, frame};
use ffmpeg_next as ff;
use one_core::{Project, Time, TrackKind, ticks_in, write_aside};
pub(crate) use picture::Picture;
use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;
pub use video::prores_encoder;
use video::video_stream;
pub(crate) use video::{GpuLost, GpuShort, PRORES_ON_CPU, PRORES_ON_GPU, hardware_failure, tag_colour};
#[cfg(test)]
use video::{gpu_copy_failure, gpu_start_failure, open_video};

pub(crate) const CANCELLED: &str = "취소됨";
/// Composed pictures waiting for the encoder.
const AHEAD: usize = 3;
const AUDIO_RATE: u32 = 48_000;
/// One tick a sample.
const AUDIO_TIME: Rational = Rational(1, AUDIO_RATE as i32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Codec {
    #[default]
    H264,
    Hevc,
    /// ProRes (HQ unless `Export::prores` says otherwise) and PCM, for handing on to another editor.
    ProRes,
    /// VP9 and Opus.
    Vp9,
    /// No sound, at most 640 wide and 15 pictures a second.
    Gif,
    /// Sound only, as is `Wav`.
    Mp3,
    Wav,
}

impl Codec {
    pub const ALL: [Self; 7] = [
        Self::H264,
        Self::Hevc,
        Self::ProRes,
        Self::Vp9,
        Self::Gif,
        Self::Mp3,
        Self::Wav,
    ];

    /// The file extensions it can go in, the usual one first.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::H264 | Self::Hevc => &["mp4", "mkv", "mov"],
            Self::ProRes => &["mov"],
            Self::Vp9 => &["webm"],
            Self::Gif => &["gif"],
            Self::Mp3 => &["mp3"],
            Self::Wav => &["wav"],
        }
    }

    /// Whether `Export::bit_rate` means anything.
    pub fn has_bit_rate(self) -> bool {
        matches!(self, Self::H264 | Self::Hevc | Self::Vp9)
    }

    pub fn has_picture(self) -> bool {
        !matches!(self, Self::Mp3 | Self::Wav)
    }

    pub fn has_sound(self) -> bool {
        self != Self::Gif
    }

    fn muxer(self, path: &Path) -> &'static str {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match self {
            Self::H264 | Self::Hevc => match ext.as_str() {
                "mkv" => "matroska",
                "mov" => "mov",
                _ => "mp4",
            },
            Self::ProRes => "mov",
            Self::Vp9 => "webm",
            Self::Gif => "gif",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }
}

/// How much of the picture a ProRes file keeps. The lighter ones are for a machine without the GPU's encoder:
/// on the processor, on grainy 1080p60, LT takes 3/4 of the time HQ does and Proxy 2/5.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProresProfile {
    Proxy,
    Lt,
    #[default]
    Hq,
}

impl ProresProfile {
    pub const ALL: [Self; 3] = [Self::Hq, Self::Lt, Self::Proxy];

    /// The encoder's `profile` option.
    fn option(self) -> &'static str {
        match self {
            Self::Proxy => "0",
            Self::Lt => "1",
            Self::Hq => "3",
        }
    }
}

pub struct Export {
    pub path: PathBuf,
    pub codec: Codec,
    /// Only for `Codec::ProRes`.
    pub prores: ProresProfile,
    /// Bits per second.
    pub bit_rate: usize,
    /// Integrated loudness to reach, in LUFS. None leaves the level as mixed.
    pub loudness: Option<f32>,
    /// The stretch of the timeline to write. None writes all of it.
    pub range: Option<(Time, Time)>,
    /// What no clip covers stays clear instead of black. Only for ProRes, then 4444 whatever `prores` says, and GIF.
    pub transparent: bool,
}

/// What YouTube plays videos at.
pub const YOUTUBE_LOUDNESS: f32 = -14.0;

impl Export {
    fn span(&self, project: &Project) -> (Time, Time) {
        let end = project.duration();
        self.range.map_or((0, end), |(from, to)| (from.max(0), to.min(end)))
    }

    /// YouTube's recommended H.264 upload rates for this output.
    pub fn youtube(project: &Project, path: PathBuf) -> Self {
        let fast = project.rate.num / project.rate.den > 40;
        let mbps = match project.size.1.min(project.size.0) {
            0..=720 => [5.0, 7.5],
            721..=1080 => [8.0, 12.0],
            1081..=1440 => [16.0, 24.0],
            _ => [45.0, 68.0],
        };
        Self {
            path,
            codec: Codec::H264,
            prores: ProresProfile::default(),
            bit_rate: (mbps[fast as usize] * 1e6) as usize,
            loudness: Some(YOUTUBE_LOUDNESS),
            range: None,
            transparent: false,
        }
    }

    fn clear(&self) -> bool {
        self.transparent && matches!(self.codec, Codec::ProRes | Codec::Gif)
    }

    fn encoders(&self) -> &'static [&'static str] {
        match self.codec {
            // The GPU's is not tried with an opacity.
            Codec::ProRes if self.clear() => &[PRORES_ON_CPU],
            codec => encoders::encoders(codec),
        }
    }
}

/// `progress(done, total)` returns false to cancel. The target file only appears when everything worked.
/// What comes back is why the GPU's encoder was passed over for the processor's, if it was.
pub fn export(
    project: &Project,
    settings: &Export,
    mut progress: impl FnMut(i64, i64) -> bool,
) -> Result<Option<String>> {
    let (from, to) = settings.span(project);
    ensure!(to > from, "타임라인이 비어 있습니다");
    refuse_source(project, &settings.path)?;
    for (kind, enabled) in [
        (TrackKind::Video, settings.codec.has_picture()),
        (TrackKind::Audio, settings.codec.has_sound()),
    ] {
        if enabled {
            check_sources(project, from, to, kind)?;
        }
    }
    let mut note = None;
    write_aside(&settings.path, |part| {
        // An encoder that failed after it had started is dropped and the next one writes the file instead.
        let mut passed_over = None;
        let retried = encoders::retry_next(settings.encoders(), |names, used| {
            passed_over = write(project, settings, part, names, used, &mut progress)?;
            Ok(())
        })?;
        let said: Vec<String> = [retried, passed_over].into_iter().flatten().collect();
        note = (!said.is_empty()).then(|| said.join("; "));
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(note)
}

/// Writing over a source would destroy the original recording.
pub fn refuse_source(project: &Project, target: &Path) -> Result<()> {
    if let Ok(target) = target.canonicalize() {
        for path in project.files_read() {
            ensure!(
                path.canonicalize().ok() != Some(target.clone()),
                "원본 파일에는 저장할 수 없습니다: {}",
                target.display()
            );
        }
    }
    Ok(())
}

/// Checks direct sources over `from .. to`. The renderer and mixer report missing files when
/// they read the used part of a nested sequence.
fn check_sources(project: &Project, from: Time, to: Time, kind: TrackKind) -> Result<()> {
    let tracks: Vec<_> = match kind {
        TrackKind::Video => project.shown_tracks().collect(),
        TrackKind::Audio => project.heard_tracks().map(|(_, t)| t).collect(),
    };
    for c in tracks.into_iter().flat_map(|t| t.between(from, to)) {
        if let Some(media) = project.media(c.media).filter(|m| m.generated.is_none()) {
            ensure!(media.path.exists(), "파일이 없습니다: {}", media.path.display());
        }
    }
    Ok(())
}

/// The gain that brings the mix to `target`, and the mixer that applies it.
fn levelled(
    project: &Project,
    target: Option<f32>,
    (first, total): (i64, i64),
    mut go_on: impl FnMut(i64) -> bool,
) -> Result<Mixer> {
    let Some(target) = target else {
        return Ok(Mixer::new(AUDIO_RATE));
    };
    // Without a ceiling, as the gain goes on before it: what a limiter took off here would come out too loud.
    let mut mixer = Mixer::with_master(AUDIO_RATE, 1.0, f32::MAX);
    let mut meter = Loudness::new(AUDIO_RATE);
    let mut sample = 0;
    while sample < total {
        ensure!(go_on(sample), CANCELLED);
        let count = (total - sample).min(AUDIO_RATE as i64) as usize;
        meter.add(&mixer.whole(project, first + sample, count)?);
        sample += count as i64;
    }
    // Never more than 30 dB up: near silence is meant to stay quiet.
    let gain = meter
        .integrated()
        .map_or(1.0, |l| 10f32.powf((target - l).min(30.0) / 20.0));
    // -1 dB true-peak headroom, as the upload guidelines ask.
    Ok(Mixer::with_master(AUDIO_RATE, gain, 0.89))
}

/// Writes the packets `encoder` has ready to `stream`. Some encoders (NVENC) leave a packet's length out: it is
/// then `length`, in ticks of `from`. Without one the MP4 edit list ends a frame early and players drop the last
/// picture.
pub(crate) fn write_packets(
    encoder: &mut encoder::Encoder,
    octx: &mut format::context::Output,
    stream: usize,
    from: Rational,
    length: i64,
) -> Result<()> {
    let to = octx.stream(stream).context("no such stream")?.time_base();
    encoders::drain(encoder, |packet| {
        packet.set_stream(stream);
        if packet.duration() == 0 {
            packet.set_duration(length);
        }
        packet.rescale_ts(from, to);
        Ok(packet.write_interleaved(octx)?)
    })
}

/// The first of `frames` that shows anything. Nothing does before the first picture clip, so the search starts at
/// its frame rather than walking a long stretch of sound only.
fn first_shown(project: &Project, (from, to): (Time, Time), frames: std::ops::Range<i64>) -> Option<i64> {
    let start = (project.shown_tracks())
        .filter_map(|t| t.between(from, to).first())
        .map(|c| c.start)
        .min()?;
    let mut frames = project.rate.frame_at(start).max(frames.start)..frames.end;
    frames.find(|&n| !project.layers(project.rate.frame_time(n)).is_empty())
}

/// The note of the picture side, for what the finished file has to be explained by.
fn write(
    project: &Project,
    settings: &Export,
    part: &Path,
    list: &[&'static str],
    used: &mut Option<&'static str>,
    progress: &mut impl FnMut(i64, i64) -> bool,
) -> Result<Option<String>> {
    let size = (project.size.0 & !1, project.size.1 & !1);
    let rate = project.rate;
    let codec = settings.codec;
    let (from, to) = settings.span(project);
    let first_frame = rate.frame_at(from);
    let total = rate.frame_at(to - 1) + 1 - first_frame;
    let fps = rate.num as f64 / rate.den as f64;
    let mut picture = Picture::default();
    picture.transparent = settings.clear();

    crate::demux::check_name(part)?;
    let mut octx = format::output_as(part, codec.muxer(&settings.path))?;
    let mut video = None;
    let mut canvas = None;
    if codec.has_picture() {
        // The output is tagged like the first picture; the others are converted to match.
        let first = first_shown(project, (from, to), first_frame..first_frame + total);
        let colour = picture.colour(project, first.unwrap_or(first_frame))?;
        let opened = video_stream(project, settings, &mut octx, size, colour, list)?;
        *used = Some(opened.name);
        video = Some(opened);
        canvas = Some(Canvas::new(size, colour));
    }
    let mut audio = codec.has_sound().then(|| audio_stream(codec, &mut octx)).transpose()?;

    let mut options = Dictionary::new();
    options.set("movflags", "faststart");
    // Past 4 GB, some 6 hours, a plain WAV cannot say how long it is.
    options.set("rf64", "auto");
    octx.write_header_with(options)?;

    let sample_at = |t: Time| ticks_in(t, AUDIO_RATE);
    let first_sample = sample_at(from);
    let total_samples = sample_at(to - from);
    // Measuring the level is much quicker than encoding: it gets the first sixth of the bar.
    let target = settings.loudness.filter(|_| codec.has_sound());
    let lead = target.map_or(0, |_| (total / 5).max(1));
    let mut mixer = levelled(project, target, (first_sample, total_samples), |done| {
        progress(
            (done as i128 * lead as i128 / total_samples.max(1) as i128) as i64,
            lead + total,
        )
    })?;
    let mut sample = 0i64;
    let step = video.as_ref().map(|v| v.step);

    // Putting the pictures together, making them ready for the encoder and encoding them overlap: each of the first
    // two runs a few ahead on a thread of its own.
    let prep = video.as_mut().and_then(|v| v.prep.take());
    let note = video.as_mut().and_then(|v| v.note.take());
    let encoded = std::thread::scope(|scope| -> Result<()> {
        let (composed_to, composed) = sync_channel::<Result<frame::Video>>(AHEAD);
        let (prepared_to, prepared) = sync_channel::<Result<frame::Video>>(AHEAD);
        if let (Some(step), Some(mut canvas)) = (step, canvas.take()) {
            scope.spawn(move || {
                for n in (0..total).step_by(step as usize) {
                    let picture = picture.at(project, first_frame + n, &mut canvas);
                    let failed = picture.is_err();
                    // Nobody listens any more once the export was cancelled or failed.
                    if composed_to.send(picture).is_err() || failed {
                        break;
                    }
                }
            });
        }
        if let Some(mut prep) = prep {
            scope.spawn(move || {
                for (k, picture) in composed.into_iter().enumerate() {
                    let ready = picture.and_then(|picture| prep.apply(picture, k as i64));
                    let failed = ready.is_err();
                    if prepared_to.send(ready).is_err() || failed {
                        break;
                    }
                }
            });
        }
        // Owned here, so that leaving early lets the threads go.
        let prepared = prepared;
        for n in 0..total {
            ensure!(progress(lead + n, lead + total), CANCELLED);
            if let Some(video) = &mut video
                && n % video.step == 0
            {
                let picture = prepared.recv().context("the pictures stopped coming")??;
                video.send(&picture, &mut octx)?;
            }

            // Keep audio level with the picture so the muxer does not have to buffer.
            let reached = ((n + 1) as f64 / fps * AUDIO_RATE as f64) as i64;
            let reached = if n + 1 == total { total_samples } else { reached };
            if let Some(audio) = &mut audio {
                let span = (first_sample, total_samples);
                audio.write_up_to(reached, &mut sample, span, (project, &mut mixer), &mut octx)?;
            }
        }
        Ok(())
    });
    encoded?;
    ensure!(progress(lead + total, lead + total), CANCELLED);
    if let Some(video) = &mut video {
        video.finish(&mut octx)?;
    }
    if let Some(audio) = &mut audio {
        audio.finish(&mut octx)?;
    }
    ensure!(progress(lead + total, lead + total), CANCELLED);
    end_file(&mut octx, || progress(lead + total, lead + total))?;
    Ok(note)
}

/// Writes the end of the file. `go_on` is asked all along: `faststart` moves the whole file, minutes for a big one.
fn end_file(octx: &mut format::context::Output, mut go_on: impl FnMut() -> bool) -> Result<()> {
    type Stop<'a> = &'a mut dyn FnMut() -> bool;
    extern "C" fn interrupt(stop: *mut c_void) -> c_int {
        // SAFETY: the `stop` below, alive and used by nothing else while the end is written.
        let stop = unsafe { &mut *stop.cast::<Stop>() };
        stop() as c_int
    }
    let mut stopped = false;
    let mut stop: Stop = &mut || {
        stopped = stopped || !go_on();
        stopped
    };
    // SAFETY: `octx` is live, and the pointer to `stop` is taken out again before `stop` ends.
    let written = unsafe {
        let callback = &raw mut (*octx.as_mut_ptr()).interrupt_callback;
        (*callback).opaque = (&raw mut stop).cast();
        (*callback).callback = Some(interrupt);
        let written = octx.write_trailer();
        (*callback).callback = None;
        (*callback).opaque = std::ptr::null_mut();
        written
    };
    // FFmpeg takes an interrupted read for the end of the file and calls the rewrite done.
    ensure!(!stopped, CANCELLED);
    written.context("finish the file")
}

#[cfg(test)]
#[path = "tests/export.rs"]
mod tests;
