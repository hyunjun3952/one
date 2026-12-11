//! Writes the timeline as an MP4 for YouTube with NVENC.
use crate::{Canvas, Cursor, Item, Loudness, Mixer, Renderer, Subtitles};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{
    Dictionary, Packet, Rational, codec, color, encoder, format, frame, util::channel_layout::ChannelLayout,
    util::format::Pixel,
};
use ffmpeg_next as ff;
use one_core::{Generated, Project, SECOND, Time};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};

const AUDIO_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Codec {
    H264,
    Hevc,
}

pub struct Export {
    pub path: PathBuf,
    pub codec: Codec,
    /// Bits per second.
    pub bit_rate: usize,
    /// Integrated loudness to reach, in LUFS. None leaves the level as mixed.
    pub loudness: Option<f32>,
    /// The stretch of the timeline to write. None writes all of it.
    pub range: Option<(Time, Time)>,
}

impl Export {
    fn span(&self, project: &Project) -> (Time, Time) {
        let end = project.duration();
        self.range.map_or((0, end), |(from, to)| (from.max(0), to.min(end)))
    }
}

/// What YouTube plays videos at.
pub const YOUTUBE_LOUDNESS: f32 = -14.0;

impl Export {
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
            bit_rate: (mbps[fast as usize] * 1e6) as usize,
            loudness: Some(YOUTUBE_LOUDNESS),
            range: None,
        }
    }
}

/// `progress(done, total)` returns false to cancel. The target file only appears when everything worked.
pub fn export(project: &Project, settings: &Export, mut progress: impl FnMut(i64, i64) -> bool) -> Result<()> {
    let (from, to) = settings.span(project);
    ensure!(to > from, "the timeline is empty");
    refuse_source(project, &settings.path)?;
    // Leaving a missing recording out would produce a video that looks finished and is not.
    for path in needed(project, from, to) {
        ensure!(path.exists(), "{} is missing", path.display());
    }
    let mut part = settings.path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = write(project, settings, &part, &mut progress)
        .and_then(|()| std::fs::rename(&part, &settings.path).context("move the finished file into place"));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Writing over a source would destroy the original recording.
pub(crate) fn refuse_source(project: &Project, target: &Path) -> Result<()> {
    if let Ok(target) = target.canonicalize() {
        for path in project.files() {
            ensure!(
                path.canonicalize().ok() != Some(target.clone()),
                "{} is a source file",
                target.display()
            );
        }
    }
    Ok(())
}

/// The decoders of the timeline's pictures, by layer so that two layers of one file do not fight.
#[derive(Default)]
pub(crate) struct Picture {
    cursors: HashMap<(usize, PathBuf), Cursor>,
    subtitles: Subtitles,
    renderer: Renderer,
}

impl Picture {
    /// What shows at output frame `n`, bottom first.
    fn items(&mut self, project: &Project, n: i64) -> Result<Vec<Item>> {
        let mut used = Vec::new();
        let cursors = &mut self.cursors;
        let items = self
            .renderer
            .items(project, project.rate.frame_time(n), &mut |slot, media, source| {
                let key = (slot, media.path.clone());
                used.push(key.clone());
                let cursor = match cursors.entry(key) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => e.insert(Cursor::open(&media.path)?),
                };
                Ok(Some(cursor.frame_at(source)?))
            })?;
        // A decoder holds video memory: keep only those of the clips showing.
        self.cursors.retain(|key, _| used.contains(key));
        // An export that silently lacks an effect would look finished and is not.
        if let Some(problem) = self.renderer.problems.pop() {
            bail!("{problem}");
        }
        Ok(items)
    }

    /// Matrix and range of the output: those of the bottom picture at frame `n`.
    pub(crate) fn colour(&mut self, project: &Project, n: i64) -> Result<(bool, bool)> {
        let bottom = self.items(project, n)?.into_iter().find_map(|i| match i {
            Item::Picture { frame, .. } => Some((frame.bt709, frame.full_range)),
            Item::Adjust { .. } => None,
        });
        Ok(bottom.unwrap_or((project.size.1 >= 720, false)))
    }

    pub(crate) fn at(&mut self, project: &Project, n: i64, canvas: &mut Canvas) -> Result<frame::Video> {
        let items = self.items(project, n)?;
        let mut out = self.renderer.compose(canvas, &items)?;
        if let Some(cue) = project.subtitle_at(project.rate.frame_time(n)) {
            let size = (out.width(), out.height());
            if let Some(bitmap) = self.subtitles.bitmap(&cue.text, &project.style, size)? {
                canvas.overlay(&mut out, &bitmap);
            }
        }
        Ok(out)
    }
}

/// The files that `from .. to` of the timeline reads.
fn needed(project: &Project, from: Time, to: Time) -> Vec<&Path> {
    let mut files = Vec::new();
    for c in project.clips().filter(|c| c.start < to && c.end() > from) {
        match project.media(c.media).map(|m| (&m.generated, &m.path)) {
            Some((None, path)) => files.push(path.as_path()),
            Some((Some(Generated::Sequence(inner)), _)) => files.extend(inner.files()),
            _ => {}
        }
    }
    files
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
    let mut mixer = Mixer::new(AUDIO_RATE);
    let mut meter = Loudness::new(AUDIO_RATE);
    let mut sample = 0;
    while sample < total {
        if !go_on(sample) {
            bail!("cancelled");
        }
        let count = (total - sample).min(AUDIO_RATE as i64) as usize;
        meter.add(&mixer.mix(project, first + sample, count)?);
        if let Some(failure) = mixer.take_failure() {
            bail!("{failure}");
        }
        sample += count as i64;
    }
    // Never more than 30 dB up: near silence is meant to stay quiet.
    let gain = meter
        .integrated()
        .map_or(1.0, |l| 10f32.powf((target - l).min(30.0) / 20.0));
    // -1 dB true-peak headroom, as the upload guidelines ask.
    Ok(Mixer::with_master(AUDIO_RATE, gain, 0.89))
}

fn drain(
    encoder: &mut encoder::Encoder,
    octx: &mut format::context::Output,
    stream: usize,
    from: Rational,
) -> Result<()> {
    let to = octx.stream(stream).unwrap().time_base();
    let mut packet = Packet::empty();
    while encoder.receive_packet(&mut packet).is_ok() {
        packet.set_stream(stream);
        packet.rescale_ts(from, to);
        packet.write_interleaved(octx)?;
    }
    Ok(())
}

fn write(project: &Project, settings: &Export, part: &Path, progress: &mut impl FnMut(i64, i64) -> bool) -> Result<()> {
    let size = (project.size.0 & !1, project.size.1 & !1);
    let rate = project.rate;
    let (from, to) = settings.span(project);
    let first_frame = rate.frame_at(from);
    let total = rate.frame_at(to - 1) + 1 - first_frame;
    let mut picture = Picture::default();
    // The output is tagged like the first picture; the others are converted to match.
    let first = (first_frame..first_frame + total).find(|&n| !project.layers(rate.frame_time(n)).is_empty());
    let (bt709, full_range) = picture.colour(project, first.unwrap_or(first_frame))?;

    let mut octx = format::output_as(part, "mp4")?;
    let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let video_time = Rational(rate.den as i32, rate.num as i32);
    let fps = rate.num as f64 / rate.den as f64;

    let name = match settings.codec {
        Codec::H264 => "h264_nvenc",
        Codec::Hevc => "hevc_nvenc",
    };
    let vcodec = encoder::find_by_name(name).with_context(|| format!("{name} is not in this FFmpeg build"))?;
    let mut v = codec::context::Context::new_with_codec(vcodec).encoder().video()?;
    v.set_width(size.0);
    v.set_height(size.1);
    v.set_format(Pixel::NV12);
    v.set_time_base(video_time);
    v.set_frame_rate(Some(Rational(rate.num as i32, rate.den as i32)));
    v.set_bit_rate(settings.bit_rate);
    v.set_max_bit_rate(settings.bit_rate * 3 / 2);
    v.set_gop((fps * 2.0).round() as u32);
    v.set_max_b_frames(2);
    v.set_colorspace(if bt709 {
        color::Space::BT709
    } else {
        color::Space::SMPTE170M
    });
    v.set_color_range(if full_range {
        color::Range::JPEG
    } else {
        color::Range::MPEG
    });
    v.set_color_primaries(if bt709 {
        color::Primaries::BT709
    } else {
        color::Primaries::SMPTE170M
    });
    v.set_color_transfer_characteristic(if bt709 {
        color::TransferCharacteristic::BT709
    } else {
        color::TransferCharacteristic::SMPTE170M
    });
    if global_header {
        v.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut options = Dictionary::new();
    options.set("preset", "p5");
    options.set("rc", "vbr");
    let mut venc = v
        .open_with(options)
        .context("NVENC did not start. Is the NVIDIA driver current?")?;
    let mut ost = octx.add_stream(vcodec)?;
    ost.set_parameters(&venc);
    let video_stream = ost.index();

    let acodec = encoder::find(codec::Id::AAC).context("no AAC encoder")?;
    let mut a = codec::context::Context::new_with_codec(acodec).encoder().audio()?;
    let samples = ff::format::Sample::F32(ff::format::sample::Type::Planar);
    let audio_time = Rational(1, AUDIO_RATE as i32);
    a.set_rate(AUDIO_RATE as i32);
    a.set_format(samples);
    a.set_channel_layout(ChannelLayout::STEREO);
    a.set_bit_rate(320_000);
    a.set_time_base(audio_time);
    if global_header {
        a.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut aenc = a.open_as(acodec)?;
    let mut ost = octx.add_stream(acodec)?;
    ost.set_parameters(&aenc);
    let audio_stream = ost.index();

    let mut options = Dictionary::new();
    options.set("movflags", "faststart");
    octx.write_header_with(options)?;

    let mut canvas = Canvas::new(size, bt709, full_range);
    let sample_at = |t: Time| (t as i128 * AUDIO_RATE as i128 / SECOND as i128) as i64;
    let first_sample = sample_at(from);
    let total_samples = sample_at(to - from);
    // Measuring the level is much quicker than encoding: it gets the first sixth of the bar.
    let lead = settings.loudness.map_or(0, |_| (total / 5).max(1));
    let mut mixer = levelled(project, settings.loudness, (first_sample, total_samples), |done| {
        progress(
            (done as i128 * lead as i128 / total_samples.max(1) as i128) as i64,
            lead + total,
        )
    })?;
    let block = aenc.frame_size().max(1024) as usize;
    let mut sample = 0i64;

    for n in 0..total {
        if !progress(lead + n, lead + total) {
            bail!("cancelled");
        }
        let mut out = picture.at(project, first_frame + n, &mut canvas)?;
        out.set_pts(Some(n));
        venc.send_frame(&out)?;
        drain(&mut venc, &mut octx, video_stream, video_time)?;

        // Keep audio level with the picture so the muxer does not have to buffer.
        let reached = ((n + 1) as f64 / fps * AUDIO_RATE as f64) as i64;
        while sample < reached.min(total_samples) {
            let count = block.min((total_samples - sample) as usize);
            let mixed = mixer.mix(project, first_sample + sample, count)?;
            if let Some(failure) = mixer.take_failure() {
                bail!("{failure}");
            }
            let mut f = frame::Audio::new(samples, count, ChannelLayout::STEREO);
            f.set_rate(AUDIO_RATE);
            for channel in 0..2 {
                for (i, s) in f.plane_mut::<f32>(channel).iter_mut().enumerate().take(count) {
                    *s = mixed[i * 2 + channel];
                }
            }
            f.set_pts(Some(sample));
            aenc.send_frame(&f)?;
            drain(&mut aenc, &mut octx, audio_stream, audio_time)?;
            sample += count as i64;
        }
    }
    venc.send_eof()?;
    drain(&mut venc, &mut octx, video_stream, video_time)?;
    aenc.send_eof()?;
    drain(&mut aenc, &mut octx, audio_stream, audio_time)?;
    octx.write_trailer()?;
    progress(lead + total, lead + total);
    Ok(())
}
