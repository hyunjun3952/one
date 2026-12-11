//! Writes the timeline as an MP4 for YouTube with NVENC.
use crate::{Cursor, Frame, Mixer, fit};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{
    Dictionary, Packet, Rational, codec, color, encoder, format, frame, software, util::channel_layout::ChannelLayout,
    util::format::Pixel,
};
use ffmpeg_next as ff;
use one_core::{Project, SECOND};
use std::collections::HashMap;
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
}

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
        }
    }
}

/// `progress(done, total)` returns false to cancel. The target file only appears when everything worked.
pub fn export(project: &Project, settings: &Export, mut progress: impl FnMut(i64, i64) -> bool) -> Result<()> {
    ensure!(project.duration() > 0, "the timeline is empty");
    // Writing over a source would destroy the original recording.
    if let Ok(target) = settings.path.canonicalize() {
        for m in &project.media {
            ensure!(
                m.path.canonicalize().ok() != Some(target.clone()),
                "{} is a source file",
                target.display()
            );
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

/// The picture at output frame `n`, or None for black.
fn picture(project: &Project, cursors: &mut HashMap<u32, Cursor>, n: i64) -> Result<Option<std::sync::Arc<Frame>>> {
    let t = project.rate.frame_time(n);
    let Some(clip) = project.visible(t) else {
        return Ok(None);
    };
    let media = project.media(clip.media).context("clip without media")?;
    let cursor = match cursors.entry(clip.media) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => e.insert(Cursor::open(&media.path)?),
    };
    // Half a frame in, so rounding in file time stamps cannot select the previous picture.
    Ok(Some(cursor.frame_at(
        t - clip.start + clip.source_in + project.rate.frame_time(1) / 2,
    )?))
}

fn blank(width: u32, height: u32, full_range: bool) -> frame::Video {
    let mut f = frame::Video::new(Pixel::NV12, width, height);
    f.data_mut(0).fill(if full_range { 0 } else { 16 });
    f.data_mut(1).fill(128);
    f
}

/// Letterboxes a source picture into the output size.
struct Canvas {
    size: (u32, u32),
    scaler: Option<((u32, u32), software::scaling::Context)>,
}

impl Canvas {
    fn draw(&mut self, source: &Frame) -> Result<frame::Video> {
        let from = (source.nv12.width(), source.nv12.height());
        let (x, y, w, h) = fit(from, self.size);
        if self.scaler.as_ref().is_none_or(|(size, _)| *size != from) {
            let scaler = software::scaling::Context::get(
                Pixel::NV12,
                from.0,
                from.1,
                Pixel::NV12,
                w,
                h,
                software::scaling::Flags::BICUBIC,
            )?;
            self.scaler = Some((from, scaler));
        }
        let mut scaled = frame::Video::empty();
        self.scaler.as_mut().unwrap().1.run(&source.nv12, &mut scaled)?;
        let mut out = blank(self.size.0, self.size.1, source.full_range);
        for (plane, rows, top) in [(0, h, y), (1, h / 2, y / 2)] {
            let (from_stride, to_stride) = (scaled.stride(plane), out.stride(plane));
            for row in 0..rows as usize {
                let src = row * from_stride;
                let dst = (top as usize + row) * to_stride + x as usize;
                let line = scaled.data(plane)[src..src + w as usize].to_vec();
                out.data_mut(plane)[dst..dst + w as usize].copy_from_slice(&line);
            }
        }
        Ok(out)
    }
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
    let mut cursors = HashMap::new();
    let (mut bt709, mut full_range) = (size.1 >= 720, false);
    for n in 0..total {
        if project.visible(rate.frame_time(n)).is_some() {
            // The output is tagged like the first picture.
            // shortcut: sources with a different matrix or range are not converted, convert with the M4 colour pipeline.
            let f = picture(project, &mut cursors, n)?.context("no picture")?;
            (bt709, full_range) = (f.bt709, f.full_range);
            break;
        }
    }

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

    let mut canvas = Canvas { size, scaler: None };
    let mut mixer = Mixer::new(AUDIO_RATE);
    let total_samples = (project.duration() as i128 * AUDIO_RATE as i128 / SECOND as i128) as i64;
    let block = aenc.frame_size().max(1024) as usize;
    let mut sample = 0i64;

    for n in 0..total {
        if !progress(n, total) {
            bail!("cancelled");
        }
        let mut out = match picture(project, &mut cursors, n)? {
            Some(f) if (f.nv12.width(), f.nv12.height()) == size => {
                // Same size: hand the decoded planes over as they are.
                let mut copy = frame::Video::new(Pixel::NV12, size.0, size.1);
                for (plane, rows) in [(0, size.1), (1, size.1 / 2)] {
                    let (from, to) = (f.nv12.stride(plane), copy.stride(plane));
                    for row in 0..rows as usize {
                        copy.data_mut(plane)[row * to..row * to + size.0 as usize]
                            .copy_from_slice(&f.nv12.data(plane)[row * from..row * from + size.0 as usize]);
                    }
                }
                copy
            }
            Some(f) => canvas.draw(&f)?,
            None => blank(size.0, size.1, full_range),
        };
        out.set_pts(Some(n));
        venc.send_frame(&out)?;
        drain(&mut venc, &mut octx, video_stream, video_time)?;

        // Keep audio level with the picture so the muxer does not have to buffer.
        let reached = ((n + 1) as f64 / fps * AUDIO_RATE as f64) as i64;
        while sample < reached.min(total_samples) {
            let count = block.min((total_samples - sample) as usize);
            let mixed = mixer.mix(project, sample, count)?;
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
    progress(total, total);
    Ok(())
}
