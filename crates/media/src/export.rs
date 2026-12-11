//! Writes the timeline as an MP4 for YouTube with NVENC.
use crate::{Canvas, Cursor, Frame, Loudness, Mixer, Subtitles};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{
    Dictionary, Packet, Rational, codec, color, encoder, format, frame, util::channel_layout::ChannelLayout,
    util::format::Pixel,
};
use ffmpeg_next as ff;
use one_core::{Project, SECOND, Transform};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
        }
    }
}

/// `progress(done, total)` returns false to cancel. The target file only appears when everything worked.
pub fn export(project: &Project, settings: &Export, mut progress: impl FnMut(i64, i64) -> bool) -> Result<()> {
    ensure!(project.duration() > 0, "the timeline is empty");
    refuse_source(project, &settings.path)?;
    // Leaving a missing recording out would produce a video that looks finished and is not.
    for m in &project.media {
        if project.clips().any(|c| c.media == m.id) {
            ensure!(m.path.exists(), "{} is missing", m.path.display());
        }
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
        for m in &project.media {
            ensure!(
                m.path.canonicalize().ok() != Some(target.clone()),
                "{} is a source file",
                target.display()
            );
        }
    }
    Ok(())
}

/// The decoders of the timeline's pictures, by clip track so that two layers of one file do not fight.
#[derive(Default)]
pub(crate) struct Picture {
    cursors: HashMap<(usize, u32), Cursor>,
    subtitles: Subtitles,
}

impl Picture {
    /// The layers showing at output frame `n`, bottom first.
    fn layers(&mut self, project: &Project, n: i64) -> Result<Vec<(Arc<Frame>, Transform)>> {
        let t = project.rate.frame_time(n);
        let mut layers = Vec::new();
        for (depth, clip) in project.layers(t).into_iter().enumerate() {
            let media = project.media(clip.media).context("clip without media")?;
            let cursor = match self.cursors.entry((depth, clip.media)) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(Cursor::open(&media.path)?),
            };
            // Half a frame in, so rounding in file time stamps cannot select the previous picture.
            let source = t - clip.start + clip.source_in + project.rate.frame_time(1) / 2;
            layers.push((cursor.frame_at(source)?, clip.transform));
        }
        Ok(layers)
    }

    /// Matrix and range of the output: those of the bottom picture at frame `n`.
    pub(crate) fn colour(&mut self, project: &Project, n: i64) -> Result<(bool, bool)> {
        let layers = self.layers(project, n)?;
        Ok(layers
            .first()
            .map_or((project.size.1 >= 720, false), |(f, _)| (f.bt709, f.full_range)))
    }

    pub(crate) fn at(&mut self, project: &Project, n: i64, canvas: &mut Canvas) -> Result<frame::Video> {
        let layers = self.layers(project, n)?;
        let layers: Vec<(&Frame, Transform)> = layers.iter().map(|(f, t)| (f.as_ref(), *t)).collect();
        let mut out = canvas.compose(&layers)?;
        if let Some(cue) = project.subtitle_at(project.rate.frame_time(n)) {
            let size = (out.width(), out.height());
            if let Some(bitmap) = self.subtitles.bitmap(&cue.text, &project.style, size)? {
                canvas.overlay(&mut out, &bitmap);
            }
        }
        Ok(out)
    }
}

/// The gain that brings the mix to `target`, and the mixer that applies it.
fn levelled(project: &Project, target: Option<f32>, total: i64, mut go_on: impl FnMut(i64) -> bool) -> Result<Mixer> {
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
        meter.add(&mixer.mix(project, sample, count)?);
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
    let total = rate.frame_at(project.duration() - 1) + 1;
    let mut picture = Picture::default();
    // The output is tagged like the first picture; the others are converted to match.
    let first = (0..total).find(|&n| !project.layers(rate.frame_time(n)).is_empty());
    let (bt709, full_range) = picture.colour(project, first.unwrap_or(0))?;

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
    let total_samples = (project.duration() as i128 * AUDIO_RATE as i128 / SECOND as i128) as i64;
    // Measuring the level is much quicker than encoding: it gets the first sixth of the bar.
    let lead = settings.loudness.map_or(0, |_| (total / 5).max(1));
    let mut mixer = levelled(project, settings.loudness, total_samples, |done| {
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
        let mut out = picture.at(project, n, &mut canvas)?;
        out.set_pts(Some(n));
        venc.send_frame(&out)?;
        drain(&mut venc, &mut octx, video_stream, video_time)?;

        // Keep audio level with the picture so the muxer does not have to buffer.
        let reached = ((n + 1) as f64 / fps * AUDIO_RATE as f64) as i64;
        while sample < reached.min(total_samples) {
            let count = block.min((total_samples - sample) as usize);
            let mixed = mixer.mix(project, sample, count)?;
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
