//! YCbCr and RGB, both ways, for one value and for a whole frame.
use super::*;

/// (Kr, Kb) of the two matrices.
#[inline]
pub(crate) fn weights(bt709: bool) -> (f32, f32) {
    if bt709 { (0.2126, 0.0722) } else { (0.299, 0.114) }
}

/// Y'CbCr code values to R'G'B' in 0..1.
/// Multiplications by constants only: a division per channel is what a full-size blend spent its time on.
#[inline]
pub(crate) fn to_rgb([y, cb, cr]: [f32; 3], colour: Colour) -> [f32; 3] {
    let Colour {
        bt709,
        full_range: full,
    } = colour;
    let (y, cb, cr) = if full {
        (
            y * (1.0 / 255.0),
            (cb - 128.0) * (1.0 / 255.0),
            (cr - 128.0) * (1.0 / 255.0),
        )
    } else {
        (
            (y - 16.0) * (1.0 / 219.0),
            (cb - 128.0) * (1.0 / 224.0),
            (cr - 128.0) * (1.0 / 224.0),
        )
    };
    let (kr, kb) = weights(bt709);
    let green = if bt709 {
        1.0 / (1.0 - 0.2126 - 0.0722)
    } else {
        1.0 / (1.0 - 0.299 - 0.114)
    };
    let r = y + 2.0 * (1.0 - kr) * cr;
    let b = y + 2.0 * (1.0 - kb) * cb;
    [r, (y - kr * r - kb * b) * green, b]
}

#[inline]
pub(crate) fn from_rgb([r, g, b]: [f32; 3], colour: Colour) -> [f32; 3] {
    let Colour {
        bt709,
        full_range: full,
    } = colour;
    let (kr, kb) = weights(bt709);
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let (cb, cr) = (
        (b - y) * (1.0 / (2.0 * (1.0 - kb))),
        (r - y) * (1.0 / (2.0 * (1.0 - kr))),
    );
    if full {
        [y * 255.0, cb * 255.0 + 128.0, cr * 255.0 + 128.0]
    } else {
        [y * 219.0 + 16.0, cb * 224.0 + 128.0, cr * 224.0 + 128.0]
    }
}

#[inline]
pub(crate) fn byte(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

/// The same picture expressed in another matrix and range.
pub(super) fn recolour(pool: &mut Option<Pool>, f: &frame::Video, from: Colour, to: Colour) -> Result<frame::Video> {
    // The conversion is affine: find it once from four points.
    let convert = |p| from_rgb(to_rgb(p, from), to);
    let zero = convert([0.0; 3]);
    let columns = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| {
        let p = convert(axis);
        [p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]
    });
    let apply = |row: usize, y: f32, cb: f32, cr: f32| {
        byte(zero[row] + columns[0][row] * y + columns[1][row] * cb + columns[2][row] * cr)
    };
    let (w, h) = (f.width() as usize, f.height() as usize);
    let mut out = Pool::picture(pool, Pixel::NV12, (f.width(), f.height()))?;
    let (ys, uvs) = (f.stride(0), f.stride(1));
    let (out_ys, out_uvs) = (out.stride(0), out.stride(1));
    let (luma, chroma) = (f.data(0), f.data(1));
    parallel_rows(out.data_mut(0), out_ys, |first, rows| {
        for (i, line) in rows.chunks_mut(out_ys).enumerate() {
            let row = first + i;
            for (x, at) in line.iter_mut().take(w).enumerate() {
                let c = row / 2 * uvs + x / 2 * 2;
                *at = apply(0, luma[row * ys + x] as f32, chroma[c] as f32, chroma[c + 1] as f32);
            }
        }
    });
    parallel_rows(out.data_mut(1), out_uvs, |first, rows| {
        for (i, line) in rows.chunks_mut(out_uvs).enumerate() {
            let row = first + i;
            for x in 0..w.div_ceil(2) {
                let (cb, cr) = (chroma[row * uvs + x * 2] as f32, chroma[row * uvs + x * 2 + 1] as f32);
                let y = luma[(row * 2).min(h - 1) * ys + (x * 2).min(w - 1)] as f32;
                line[x * 2] = apply(1, y, cb, cr);
                line[x * 2 + 1] = apply(2, y, cb, cr);
            }
        }
    });
    Ok(out)
}

/// Interleaved RGB of an NV12 picture.
pub fn rgb(f: &frame::Video, colour: Colour) -> Vec<u8> {
    let (w, h) = (f.width() as usize, f.height() as usize);
    let mut out = Vec::with_capacity(w * h * 3);
    for row in 0..h {
        for x in 0..w {
            let at = row / 2 * f.stride(1) + x / 2 * 2;
            let yuv = [
                f.data(0)[row * f.stride(0) + x] as f32,
                f.data(1)[at] as f32,
                f.data(1)[at + 1] as f32,
            ];
            out.extend(to_rgb(yuv, colour).map(|c| byte(c * 255.0)));
        }
    }
    out
}
