//! Smaller copies with a keyframe twice a second, for footage that is slow to seek or decode.
use crate::{Canvas, Cursor};
use anyhow::{Context as _, Result, bail};
use ff::{Dictionary, Packet, Rational, codec, color, encoder, format, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{SECOND, Time, Transform};
use std::path::{Path, PathBuf};

const HEIGHT: u32 = 720;
const CLOCK: i64 = 90_000;

/// Picture only, upright, with the source's frame times. `progress(time)` returns false to cancel.
pub fn make_proxy(source: &Path, target: &Path, mut progress: impl FnMut(Time) -> bool) -> Result<()> {
    let mut part = target.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = write(source, &part, &mut progress)
        .and_then(|()| std::fs::rename(&part, target).context("move the finished file into place"));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn write(source: &Path, part: &Path, progress: &mut impl FnMut(Time) -> bool) -> Result<()> {
    let mut cursor = Cursor::open(source)?;
    let mut frame = Some(cursor.frame_at(0)?);
    let first = frame.as_ref().unwrap();
    let (mut w, mut h) = (first.nv12.width(), first.nv12.height());
    if first.turn % 2 == 1 {
        (w, h) = (h, w);
    }
    let scale = (HEIGHT as f64 / w.min(h) as f64).min(1.0);
    let size = (
        ((w as f64 * scale) as u32 & !1).max(2),
        ((h as f64 * scale) as u32 & !1).max(2),
    );
    let (bt709, full_range) = (first.bt709, first.full_range);

    let mut octx = format::output_as(part, "mp4")?;
    let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let time = Rational(1, CLOCK as i32);
    let vcodec = encoder::find_by_name("h264_nvenc").context("h264_nvenc is not in this FFmpeg build")?;
    let mut v = codec::context::Context::new_with_codec(vcodec).encoder().video()?;
    v.set_width(size.0);
    v.set_height(size.1);
    v.set_format(Pixel::NV12);
    v.set_time_base(time);
    v.set_bit_rate(8_000_000);
    v.set_gop(15);
    v.set_max_b_frames(0);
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
    if global_header {
        v.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut options = Dictionary::new();
    options.set("preset", "p4");
    let mut venc = v
        .open_with(options)
        .context("NVENC did not start. Is the NVIDIA driver current?")?;
    let mut ost = octx.add_stream(vcodec)?;
    ost.set_parameters(&venc);
    octx.write_header()?;

    let mut canvas = Canvas::new(size, bt709, full_range);
    let mut packet = Packet::empty();
    let mut last = -1;
    loop {
        match &frame {
            Some(f) => {
                if !progress(f.pts) {
                    bail!("cancelled");
                }
                let mut out = canvas.compose(&[(f, Transform::default(), 1.0)])?;
                last = ((f.pts.max(0) as i128 * CLOCK as i128 / SECOND as i128) as i64).max(last + 1);
                out.set_pts(Some(last));
                venc.send_frame(&out)?;
            }
            None => venc.send_eof()?,
        }
        while venc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(0);
            packet.rescale_ts(time, octx.stream(0).unwrap().time_base());
            packet.write_interleaved(&mut octx)?;
        }
        if frame.is_none() {
            break;
        }
        frame = cursor.advance()?;
    }
    octx.write_trailer()?;
    Ok(())
}
