//! A picture file read as one frame.
use super::{Colour, Frame, opacity, see_through};
use crate::pool::{Pool, make_room};
use crate::{converted, orientation};
use anyhow::Result;
use ff::{frame, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::Time;
use std::sync::Arc;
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
    // Before the colours, so that what it is read through is gone when they need room.
    let mut alpha = match see_through(raw.format()) {
        // An opaque picture can go straight to the screen.
        true => Some(opacity(&mut None, raw, size)?).filter(|alpha| alpha.iter().any(|&a| a < 255)),
        false => None,
    };
    let mut nv12 = converted(raw, Pixel::NV12, size)?;
    if let Some(matrix) = orientation(raw) {
        let to = if matrix[0] == 0 { (size.1, size.0) } else { size };
        let mut out = Pool::picture(&mut None, Pixel::NV12, to)?;
        let (w, h) = (to.0 as usize, to.1 as usize);
        let (luma, chroma) = (out.stride(0), out.stride(1));
        reorient::<1>((nv12.data(0), nv12.stride(0)), (out.data_mut(0), luma), (w, h), matrix);
        reorient::<2>(
            (nv12.data(1), nv12.stride(1)),
            (out.data_mut(1), chroma),
            (w / 2, h / 2),
            matrix,
        );
        nv12 = out;
        if let Some(stored) = &mut alpha {
            let mut turned = Vec::new();
            make_room(&mut turned, w * h)?;
            turned.resize(w * h, 0);
            reorient::<1>((stored, size.0 as usize), (&mut turned, w), (w, h), matrix);
            *stored = turned;
        }
    }
    Ok(Frame {
        pts,
        nv12,
        colour: Colour {
            bt709: false,
            full_range: false,
        },
        turn,
        alpha: alpha.map(Arc::new),
    })
}

/// A plane of `N` bytes a sample turned and mirrored as the display matrix entries from `orientation` say, into one
/// of `w` x `h` samples. Both come with the bytes from one row to the next.
fn reorient<const N: usize>(
    (from, stride): (&[u8], usize),
    (to, out_stride): (&mut [u8], usize),
    (w, h): (usize, usize),
    [a, b, c, d]: [i32; 4],
) {
    let (ow, oh) = (w as i32, h as i32);
    let (w, h) = if a == 0 { (oh, ow) } else { (ow, oh) };
    for y in 0..oh {
        for x in 0..ow {
            // Twice the distance from the centre, so that pixel centres are whole numbers.
            let (p, q) = (2 * x + 1 - ow, 2 * y + 1 - oh);
            let (sx, sy) = ((a * p + b * q + w - 1) / 2, (c * p + d * q + h - 1) / 2);
            let at = sy as usize * stride + sx as usize * N;
            to[y as usize * out_stride + x as usize * N..][..N].copy_from_slice(&from[at..at + N]);
        }
    }
}
