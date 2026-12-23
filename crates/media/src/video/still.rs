//! A picture file read as one frame.
use super::{Colour, Frame};
use crate::orientation;
use anyhow::Result;
use ff::{frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::Time;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// The longest side a picture file is read at, the largest texture the preview can take. A zoom on a 4K
/// timeline shows more than 4096 pixels of a camera photo, so less would blur it.
/// A bigger one is scaled down for the preview, so a zoom past 16384 pixels across is soft there; the export
/// composes on the processor and has no such limit.
static PICTURE_MAX: AtomicU32 = AtomicU32::new(8192);

/// The app says what its GPU takes; every GPU takes the 8192 that holds until then.
pub fn set_picture_max(side: u32) {
    PICTURE_MAX.store(side.clamp(8192, 16384), Relaxed);
}

/// A picture file as a frame: converted to NV12 (BT.601, limited range, as swscale writes it) at an even
/// size, turned and mirrored as its EXIF says, with its transparency if it has any.
pub(super) fn still_frame(raw: &frame::Video, pts: Time, turn: u8) -> Result<Frame> {
    let (w, h) = (raw.width(), raw.height());
    let shrink = (w.max(h) as f64 / PICTURE_MAX.load(Relaxed) as f64).max(1.0);
    let side = |v: u32| ((v as f64 / shrink) as u32 & !1).max(2);
    let size = (side(w), side(h));
    let convert = |from: &frame::Video, format, (width, height): (u32, u32)| -> Result<frame::Video> {
        let flags = software::scaling::Flags::BILINEAR;
        let (fw, fh) = (from.width(), from.height());
        let mut scaler = software::scaling::Context::get(from.format(), fw, fh, format, width, height, flags)?;
        let mut out = frame::Video::empty();
        scaler.run(from, &mut out)?;
        Ok(out)
    };
    // Two components are grey and alpha, four are colours and alpha; a palette may have clear entries.
    let see_through =
        raw.format() == Pixel::PAL8 || raw.format().descriptor().is_none_or(|d| d.nb_components() % 2 == 0);
    let turned = orientation(raw);
    // Of a camera photo this copy would be 200 MB, made only to find it opaque.
    let rgba = match turned {
        Some(matrix) => Some(reorient(&convert(raw, Pixel::RGBA, size)?, matrix)),
        None if see_through => Some(convert(raw, Pixel::RGBA, size)?),
        None => None,
    };
    let nv12 = match &rgba {
        Some(rgba) if turned.is_some() => convert(rgba, Pixel::NV12, (rgba.width(), rgba.height()))?,
        _ => convert(raw, Pixel::NV12, size)?,
    };
    let alpha: Option<Vec<u8>> = rgba.filter(|_| see_through).map(|rgba| {
        let width = rgba.width() as usize;
        rgba.data(0)
            .chunks(rgba.stride(0))
            .take(rgba.height() as usize)
            .flat_map(|row| row[..width * 4].iter().skip(3).step_by(4).copied())
            .collect()
    });
    Ok(Frame {
        pts,
        nv12,
        colour: Colour {
            bt709: false,
            full_range: false,
        },
        turn,
        // An opaque picture can go straight to the screen.
        alpha: alpha.filter(|alpha| alpha.iter().any(|&a| a < 255)),
    })
}

/// `rgba` turned and mirrored as the display matrix entries from `orientation` say.
pub(super) fn reorient(rgba: &frame::Video, [a, b, c, d]: [i32; 4]) -> frame::Video {
    let (w, h) = (rgba.width() as i32, rgba.height() as i32);
    let (ow, oh) = if a == 0 { (h, w) } else { (w, h) };
    let mut out = frame::Video::new(Pixel::RGBA, ow as u32, oh as u32);
    let (stride, out_stride) = (rgba.stride(0), out.stride(0));
    let (from, to) = (rgba.data(0), out.data_mut(0));
    for y in 0..oh {
        for x in 0..ow {
            // Twice the distance from the centre, so that pixel centres are whole numbers.
            let (p, q) = (2 * x + 1 - ow, 2 * y + 1 - oh);
            let (sx, sy) = ((a * p + b * q + w - 1) / 2, (c * p + d * q + h - 1) / 2);
            let at = sy as usize * stride + sx as usize * 4;
            to[y as usize * out_stride + x as usize * 4..][..4].copy_from_slice(&from[at..at + 4]);
        }
    }
    out
}
