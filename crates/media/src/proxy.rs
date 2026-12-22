//! Smaller copies with a keyframe twice a second, for footage that is slow to seek or decode.
use crate::compose::Scaler;
use crate::encoders::{self, EncoderUse};
use crate::{Canvas, Cursor};
use anyhow::{Context as _, Result, bail};
use ff::{Packet, Rational, codec, encoder, format, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Time, Transform};
use one_core::{ticks_in, unique_part_path, write_aside_via};
use std::path::Path;

const HEIGHT: u32 = 720;
const CLOCK: i64 = 90_000;

/// Picture only, upright, with the source's frame times. `progress(time)` returns false to cancel.
pub fn make_proxy(source: &Path, target: &Path, mut progress: impl FnMut(Time) -> bool) -> Result<()> {
    // Its own file: the work of an earlier project may still be running on the same target.
    write_aside_via(target, &unique_part_path(target), |part| {
        write(source, part, &mut progress, encoders::encoders(crate::Codec::H264))
    })
}

fn write(source: &Path, part: &Path, progress: &mut impl FnMut(Time) -> bool, names: &[&'static str]) -> Result<()> {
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
    let colour = first.colour;

    let mut octx = format::output_as(part, "mp4")?;
    let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let time = Rational(1, CLOCK as i32);
    let rate = crate::probe(source)?
        .video
        .map_or(Rational(30, 1), |v| Rational(v.rate.num as i32, v.rate.den as i32));
    let opened = encoders::first_that_opens(names, |name| {
        encoders::encodes(name, size, rate)?;
        let found = encoder::find_by_name(encoders::codec_name(name))
            .with_context(|| format!("{name} is not in this FFmpeg build"))?;
        let mut v = codec::context::Context::new_with_codec(found).encoder().video()?;
        v.set_width(size.0);
        v.set_height(size.1);
        v.set_format(encoders::pixel(name));
        v.set_time_base(time);
        v.set_frame_rate(Some(rate));
        v.set_bit_rate(8_000_000);
        v.set_gop(15);
        v.set_max_b_frames(0);
        crate::export::tag_colour(&mut v, colour);
        if global_header {
            v.set_flags(codec::Flags::GLOBAL_HEADER);
        }
        let options = encoders::tune(name, &mut v, EncoderUse::Proxy);
        let opened = v.open_with(options).with_context(|| format!("{name} did not start"))?;
        Ok((opened, found))
    })?;
    let (mut venc, found) = opened.encoder;
    let mut ost = octx.add_stream(found)?;
    ost.set_parameters(&venc);
    octx.write_header()?;
    let pixel = encoders::pixel(opened.name);
    let mut convert = (pixel != Pixel::NV12)
        .then(|| Scaler::to_format(size, size, pixel, software::scaling::Flags::BILINEAR))
        .transpose()?;

    let frame_ticks = (CLOCK * rate.denominator() as i64 / rate.numerator().max(1) as i64).max(1);
    let mut canvas = Canvas::new(size, colour);
    let mut packet = Packet::empty();
    let mut last = -1;
    loop {
        match &frame {
            Some(f) => {
                if !progress(f.pts) {
                    bail!("cancelled");
                }
                let mut out = canvas.compose(&[(f, Transform::default(), 1.0)])?;
                if let Some(scaler) = &mut convert {
                    out = scaler.run(&out)?;
                }
                last = ticks_in(f.pts.max(0), CLOCK).max(last + 1);
                out.set_pts(Some(last));
                venc.send_frame(&out)?;
            }
            None => venc.send_eof()?,
        }
        while venc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(0);
            // Some encoders leave the length out. Without it the MP4 edit list ends a frame early, and the last
            // picture is dropped.
            if packet.duration() == 0 {
                packet.set_duration(frame_ticks);
            }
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

#[cfg(test)]
#[path = "tests/proxy.rs"]
mod tests;
