//! Smaller copies with a keyframe twice a second, for footage that is slow to seek or decode.
use crate::compose::{Scaler, upright_size};
use crate::encoders::{self, EncoderFailed, EncoderUse};
use crate::export::hardware_failure;
use crate::{Canvas, Cursor};
use anyhow::{Context as _, Result, ensure};
use ff::{Rational, codec, format, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Time, Transform, ticks_in, write_aside};
use std::path::Path;

const HEIGHT: u32 = 720;
const CLOCK: i64 = 90_000;

/// Picture only, upright, with the source's frame times. `progress(time)` returns false to cancel.
/// What comes back is why the GPU's encoder was given up midway for the processor's, if it was.
/// None is made of footage with clear parts, which a proxy cannot keep: that is shown from its own file.
pub fn make_proxy(source: &Path, target: &Path, mut progress: impl FnMut(Time) -> bool) -> Result<Option<String>> {
    if Cursor::open(source)?.see_through() {
        return Ok(None);
    }
    // Its own file: the work of an earlier project may still be running on the same target.
    let mut note = None;
    write_aside(target, |part| {
        note = encoders::retry_next(encoders::encoders(crate::Codec::H264), |names, used| {
            write(source, part, &mut progress, names, used)
        })?;
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(note)
}

fn write(
    source: &Path,
    part: &Path,
    progress: &mut impl FnMut(Time) -> bool,
    names: &[&'static str],
    used: &mut Option<&'static str>,
) -> Result<()> {
    let mut cursor = Cursor::open(source)?;
    let mut frame = Some(cursor.frame_at(0)?);
    let first = frame.as_ref().unwrap();
    let (w, h) = upright_size((first.nv12.width(), first.nv12.height()), first.turn);
    let scale = (HEIGHT as f64 / w.min(h) as f64).min(1.0);
    let size = (
        ((w as f64 * scale) as u32 & !1).max(2),
        ((h as f64 * scale) as u32 & !1).max(2),
    );
    let colour = first.colour;

    crate::demux::check_name(part)?;
    let mut octx = format::output_as(part, "mp4")?;
    let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let time = Rational(1, CLOCK as i32);
    let rate = crate::probe(source)?
        .video
        .map_or(Rational(30, 1), |v| Rational(v.rate.num as i32, v.rate.den as i32));
    let opened = encoders::first_that_opens(names, |name| {
        encoders::encodes(name, size, rate)?;
        let (mut v, found) = encoders::unopened(name, size, time, rate)?;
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
    *used = Some(opened.name);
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
    let mut last = -1;
    let mut encode = || -> Result<()> {
        loop {
            match &frame {
                Some(f) => {
                    ensure!(progress(f.pts), crate::export::CANCELLED);
                    let mut out = canvas.compose(&[(f, Transform::default(), 1.0)])?;
                    if let Some(scaler) = &mut convert {
                        out = scaler.run(&out)?;
                    }
                    last = ticks_in(f.pts.max(0), CLOCK).max(last + 1);
                    out.set_pts(Some(last));
                    venc.send_frame(&out).context(EncoderFailed)?;
                }
                None => venc.send_eof().context(EncoderFailed)?,
            }
            crate::export::write_packets(&mut venc, &mut octx, 0, time, frame_ticks)?;
            if frame.is_none() {
                break;
            }
            frame = cursor.advance()?;
        }
        Ok(())
    };
    encode().map_err(|e| hardware_failure(!encoders::on_processor(opened.name), e))?;
    octx.write_trailer()?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/proxy.rs"]
mod tests;
