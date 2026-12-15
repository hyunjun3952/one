//! Puts pictures on the output canvas. The export draws here on the CPU; the preview draws the same
//! [`Placement`] on the GPU.
use crate::{Bitmap, Frame, Grader};
use anyhow::{Result, ensure};
use ff::{ffi, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Blend, Look, Transform};
use rayon::prelude::*;
use std::sync::Arc;

/// Where a picture goes: a rectangle of `size` canvas pixels around `centre`, turned by `angle` radians.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub centre: [f32; 2],
    /// The whole picture, before cropping.
    pub size: [f32; 2],
    pub angle: f32,
    pub crop: [f32; 4],
    /// Quarter turns clockwise the decoded picture needs to stand upright.
    pub turn: u8,
}

/// `source` is the size of the decoded picture, before `turn`.
pub fn place(source: (u32, u32), turn: u8, canvas: (u32, u32), t: &Transform) -> Placement {
    let (w, h) = if turn % 2 == 1 { (source.1, source.0) } else { source };
    let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
    let scale = (cw / w as f32).min(ch / h as f32) * t.scale;
    Placement {
        centre: [cw * (0.5 + t.x), ch * (0.5 + t.y)],
        size: [w as f32 * scale, h as f32 * scale],
        angle: t.rotate.to_radians(),
        crop: t.crop,
        turn,
    }
}

impl Placement {
    /// Position in the upright picture (0..1) to position in the decoded one.
    fn decoded(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        turned([u, v], self.turn)
    }

    /// The visible part as (canvas position, texture position): top left, top right, bottom left, bottom right.
    pub fn corners(&self) -> [([f32; 2], [f32; 2]); 4] {
        let [l, t, r, b] = self.crop;
        let (sin, cos) = self.angle.sin_cos();
        [[l, t], [1.0 - r, t], [l, 1.0 - b], [1.0 - r, 1.0 - b]].map(|[u, v]| {
            let (x, y) = ((u - 0.5) * self.size[0], (v - 0.5) * self.size[1]);
            let at = [self.centre[0] + x * cos - y * sin, self.centre[1] + x * sin + y * cos];
            (at, self.decoded([u, v]))
        })
    }

    /// Lies on a canvas of `size` pixel for pixel: a picture of that size needs no sampling.
    fn exact(&self, (w, h): (usize, usize)) -> bool {
        self.angle == 0.0
            && self.turn == 0
            && self.crop == [0.0; 4]
            && self.size == [w as f32, h as f32]
            && self.centre == [w as f32 / 2.0, h as f32 / 2.0]
    }

    /// The texture position showing at a canvas position, if the picture covers it.
    fn sample(&self, x: f32, y: f32, (sin, cos): (f32, f32)) -> Option<[f32; 2]> {
        let (dx, dy) = (x - self.centre[0], y - self.centre[1]);
        let u = (dx * cos + dy * sin) / self.size[0] + 0.5;
        let v = (dy * cos - dx * sin) / self.size[1] + 0.5;
        let [l, t, r, b] = self.crop;
        (u >= l && u < 1.0 - r && v >= t && v < 1.0 - b).then(|| self.decoded([u, v]))
    }
}

/// A position in the upright picture (0..1) as a position in one that needs `turn` quarter turns.
pub(crate) fn turned([u, v]: [f32; 2], turn: u8) -> [f32; 2] {
    match turn % 4 {
        0 => [u, v],
        1 => [v, 1.0 - u],
        2 => [1.0 - u, 1.0 - v],
        _ => [1.0 - v, u],
    }
}

pub(crate) fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Splits the rows of a plane over all cores. `draw` gets the index of its first row.
pub(crate) fn parallel_rows(out: &mut [u8], stride: usize, draw: impl Fn(usize, &mut [u8]) + Sync) {
    let band = (out.len() / stride).div_ceil(cores()).max(1);
    // A pool of waiting threads: starting one for every pass cost milliseconds a frame on Windows.
    out.par_chunks_mut(stride * band)
        .enumerate()
        .for_each(|(i, rows)| draw(i * band, rows));
}

pub fn blank(width: u32, height: u32, full_range: bool) -> frame::Video {
    let mut f = frame::Video::new(Pixel::NV12, width, height);
    f.data_mut(0).fill(if full_range { 0 } else { 16 });
    f.data_mut(1).fill(128);
    f
}

/// (Kr, Kb) of the two matrices.
#[inline]
pub(crate) fn weights(bt709: bool) -> (f32, f32) {
    if bt709 { (0.2126, 0.0722) } else { (0.299, 0.114) }
}

/// Y'CbCr code values to R'G'B' in 0..1.
/// Multiplications by constants only: a division per channel is what a full-size blend spent its time on.
#[inline]
pub(crate) fn to_rgb([y, cb, cr]: [f32; 3], bt709: bool, full: bool) -> [f32; 3] {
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
pub(crate) fn from_rgb([r, g, b]: [f32; 3], bt709: bool, full: bool) -> [f32; 3] {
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
fn recolour(f: &frame::Video, from: (bool, bool), to: (bool, bool)) -> frame::Video {
    // The conversion is affine: find it once from four points.
    let convert = |p| from_rgb(to_rgb(p, from.0, from.1), to.0, to.1);
    let zero = convert([0.0; 3]);
    let columns = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| {
        let p = convert(axis);
        [p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]
    });
    let apply = |row: usize, y: f32, cb: f32, cr: f32| {
        byte(zero[row] + columns[0][row] * y + columns[1][row] * cb + columns[2][row] * cr)
    };
    let (w, h) = (f.width() as usize, f.height() as usize);
    let mut out = frame::Video::new(Pixel::NV12, f.width(), f.height());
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
    out
}

/// Interleaved RGB of an NV12 picture.
pub fn rgb(f: &frame::Video, bt709: bool, full_range: bool) -> Vec<u8> {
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
            out.extend(to_rgb(yuv, bt709, full_range).map(|c| byte(c * 255.0)));
        }
    }
    out
}

/// One plane of a source, sampled bilinearly. `step` is the number of bytes per pixel.
struct Plane<'a> {
    data: &'a [u8],
    stride: usize,
    width: usize,
    height: usize,
    step: usize,
}

impl Plane<'_> {
    /// The four pixels around a place, as columns and rows, and how far it is from the first towards the other.
    #[inline]
    fn around(&self, [u, v]: [f32; 2]) -> ([usize; 2], [usize; 2], f32, f32) {
        let x = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let y = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        ([x0, x1], [y0, y1], x - x0 as f32, y - y0 as f32)
    }

    fn sample(&self, at_uv: [f32; 2], channel: usize) -> u8 {
        let ([x0, x1], [y0, y1], fx, fy) = self.around(at_uv);
        let at = |x: usize, y: usize| self.data[y * self.stride + x * self.step + channel] as f32;
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
        let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
        byte(top + (bottom - top) * fy)
    }

    /// Both channels of an interleaved pair (chroma), sharing the work of finding the four neighbours.
    /// Not rounded to bytes, so it is a little more exact than `sample`.
    fn sample_pair(&self, at_uv: [f32; 2]) -> [f32; 2] {
        let ([x0, x1], [y0, y1], fx, fy) = self.around(at_uv);
        let row = |y: usize, x: usize| &self.data[y * self.stride + x * self.step..][..2];
        let (a, b, c, d) = (row(y0, x0), row(y0, x1), row(y1, x0), row(y1, x1));
        std::array::from_fn(|k| {
            let top = a[k] as f32 + (b[k] as f32 - a[k] as f32) * fx;
            let bottom = c[k] as f32 + (d[k] as f32 - c[k] as f32) * fx;
            top + (bottom - top) * fy
        })
    }
}

/// One thing to put on the canvas, bottom first.
pub enum Item {
    Picture {
        frame: Arc<Frame>,
        transform: Transform,
        opacity: f32,
        blend: Blend,
    },
    /// Changes everything below it. `slot` names it to the grader.
    Adjust {
        look: Box<Look>,
        opacity: f32,
        /// Radians the blur and mosaic area is turned by.
        angle: f32,
        slot: usize,
    },
}

/// Matrix (BT.709) and range (full) of what `items` make on a canvas `height` tall: those of the bottom picture.
pub fn colours(items: &[Item], height: u32) -> (bool, bool) {
    let bottom = items.iter().find_map(|i| match i {
        Item::Picture { frame, .. } => Some((frame.bt709, frame.full_range)),
        Item::Adjust { .. } => None,
    });
    bottom.unwrap_or((height >= 720, false))
}

/// `frame` upright and no larger than `max`, as RGB: its width, height and pixels. `draft` trades some
/// exactness for time.
pub fn shrunk(frame: &Frame, max: (u32, u32), draft: bool) -> Result<(u32, u32, Vec<u8>)> {
    let (mut w, mut h) = (frame.nv12.width(), frame.nv12.height());
    if frame.turn % 2 == 1 {
        (w, h) = (h, w);
    }
    let (_, _, width, height) = crate::fit((w, h), max);
    let mut canvas = Canvas::new((width, height), frame.bt709, frame.full_range);
    canvas.draft = draft;
    let small = canvas.compose(&[(frame, Default::default(), 1.0)])?;
    Ok((width, height, crate::rgb(&small, frame.bt709, frame.full_range)))
}

/// Pixels of a row mixed in one go: arrays this long are what the compiler turns into vector instructions.
const LANES: usize = 16;

type Lanes = [f32; LANES];

/// What a blended layer is read from.
struct Layer<'a> {
    luma: &'a Plane<'a>,
    chroma: &'a Plane<'a>,
    alpha: Option<&'a Plane<'a>>,
    p: &'a Placement,
    turn: (f32, f32),
    exact: bool,
    opacity: f32,
    bt709: bool,
    full: bool,
    width: usize,
}

/// (rows, stride) of the luma and of the chroma of one band of the picture below.
type Bands<'a> = ((&'a mut [u8], usize), (&'a mut [u8], usize));

impl Layer<'_> {
    fn band(&self, first: usize, planes: Bands, mix: impl Fn(f32, f32) -> f32) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has just said that it can.
            return unsafe { self.band_avx2(first, planes, mix) };
        }
        self.rows(first, planes, mix)
    }

    /// The same code, eight values to an instruction instead of four.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn band_avx2(&self, first: usize, planes: Bands, mix: impl Fn(f32, f32) -> f32) {
        self.rows(first, planes, mix)
    }

    #[inline(always)]
    fn rows(&self, first: usize, ((y_rows, ys), (uv_rows, uvs)): Bands, mix: impl Fn(f32, f32) -> f32) {
        let (bt709, full) = (self.bt709, self.full);
        for (j, (rows, uv_row)) in y_rows.chunks_mut(ys * 2).zip(uv_rows.chunks_mut(uvs)).enumerate() {
            let top = (first + j) * 2;
            for from in (0..self.width / 2).step_by(LANES / 2) {
                let blocks = (self.width / 2 - from).min(LANES / 2);
                // Per pixel of the two rows: where the layer is, its luma and how much of it shows.
                let mut covered = [[false; LANES]; 2];
                let (mut y, mut up, mut a) = ([[0.0; LANES]; 2], [[0.0; LANES]; 2], [[0.0; LANES]; 2]);
                // Per pixel, the same for both rows: the chroma of the picture below and of the layer.
                let (mut under, mut over) = ([[128.0; LANES]; 2], [[128.0; LANES]; 2]);
                for block in 0..blocks {
                    let x = from + block;
                    let mut first_uv = None;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let lane = block * 2 + dx;
                            y[dy][lane] = rows[dy * ys + x * 2 + dx] as f32;
                            let uv = if self.exact {
                                // The position is not needed then, only that the picture is here.
                                Some([0.0; 2])
                            } else {
                                let at = ((x * 2 + dx) as f32 + 0.5, (top + dy) as f32 + 0.5);
                                self.p.sample(at.0, at.1, self.turn)
                            };
                            let Some(uv) = uv else { continue };
                            first_uv = first_uv.or(Some(uv));
                            covered[dy][lane] = true;
                            let read = |plane: &Plane| {
                                if self.exact {
                                    plane.data[(top + dy) * plane.stride + x * 2 + dx]
                                } else {
                                    plane.sample(uv, 0)
                                }
                            };
                            up[dy][lane] = read(self.luma) as f32;
                            a[dy][lane] = self
                                .alpha
                                .map_or(self.opacity, |alpha| self.opacity * read(alpha) as f32 / 255.0);
                        }
                    }
                    // Nothing of the layer here: the picture below stays as it is.
                    let Some(first_uv) = first_uv else { continue };
                    // The chroma sample sits in the middle of the block, as the picture's own do.
                    let pair = if self.exact {
                        let pair = &self.chroma.data[(top / 2) * self.chroma.stride + x * 2..][..2];
                        [pair[0] as f32, pair[1] as f32]
                    } else {
                        let centre = self
                            .p
                            .sample((x * 2 + 1) as f32, (top + 1) as f32, self.turn)
                            .unwrap_or(first_uv);
                        self.chroma.sample_pair(centre)
                    };
                    for k in 0..2 {
                        under[k][block * 2..][..2].fill(uv_row[x * 2 + k] as f32);
                        over[k][block * 2..][..2].fill(pair[k]);
                    }
                }

                // The conversion is affine, so a block's shared chroma fixes it up to the luma.
                let affine = |chroma: &[Lanes; 2]| {
                    let (mut zero, mut step) = ([[0.0; LANES]; 3], [[0.0; LANES]; 3]);
                    for i in 0..LANES {
                        let at_zero = to_rgb([0.0, chroma[0][i], chroma[1][i]], bt709, full);
                        let at_one = to_rgb([1.0, chroma[0][i], chroma[1][i]], bt709, full);
                        for k in 0..3 {
                            (zero[k][i], step[k][i]) = (at_zero[k], at_one[k] - at_zero[k]);
                        }
                    }
                    (zero, step)
                };
                let (below0, below_d) = affine(&under);
                let (above0, above_d) = affine(&over);

                let mut result = [[[0.0; LANES]; 3]; 2];
                let mut new_y = [[0u8; LANES]; 2];
                for dy in 0..2 {
                    for i in 0..LANES {
                        let below: [f32; 3] =
                            std::array::from_fn(|k| (below0[k][i] + below_d[k][i] * y[dy][i]).clamp(0.0, 1.0));
                        let above: [f32; 3] =
                            std::array::from_fn(|k| (above0[k][i] + above_d[k][i] * up[dy][i]).clamp(0.0, 1.0));
                        let mixed: [f32; 3] =
                            std::array::from_fn(|k| below[k] + (mix(below[k], above[k]) - below[k]) * a[dy][i]);
                        for k in 0..3 {
                            result[dy][k][i] = if covered[dy][i] { mixed[k] } else { below[k] };
                        }
                        new_y[dy][i] = byte(from_rgb(mixed, bt709, full)[0]);
                    }
                }

                for block in 0..blocks {
                    let (x, lane) = (from + block, block * 2);
                    if !covered.iter().any(|row| row[lane] || row[lane + 1]) {
                        continue;
                    }
                    for dy in 0..2 {
                        for dx in 0..2 {
                            if covered[dy][lane + dx] {
                                rows[dy * ys + x * 2 + dx] = new_y[dy][lane + dx];
                            }
                        }
                    }
                    // Chroma is linear in the colour, so the average of four is that of their average.
                    let mean = std::array::from_fn(|k| {
                        (result[0][k][lane] + result[0][k][lane + 1] + result[1][k][lane] + result[1][k][lane + 1])
                            / 4.0
                    });
                    let [_, cb, cr] = from_rgb(mean, bt709, full);
                    (uv_row[x * 2], uv_row[x * 2 + 1]) = (byte(cb), byte(cr));
                }
            }
        }
    }
}

/// Draws one plane of one layer, on all cores. `step` is both the bytes per pixel and the subsampling.
#[allow(clippy::too_many_arguments)]
fn draw_plane(
    out: &mut [u8],
    stride: usize,
    size: (usize, usize),
    step: usize,
    from: &Plane,
    p: &Placement,
    opacity: f32,
    alpha: Option<&Plane>,
) {
    // A see-through picture lying exactly on the canvas, as titles and nested sequences do, needs no
    // sampling.
    if let Some(alpha) = alpha
        && p.exact((size.0 * step, size.1 * step))
        && (from.width, from.height) == size
        && (alpha.width, alpha.height) == (size.0 * step, size.1 * step)
    {
        return lay_plane(out, stride, size, from, alpha, opacity);
    }
    let turn = p.angle.sin_cos();
    parallel_rows(&mut out[..stride * size.1], stride, |first, rows| {
        for (j, line) in rows.chunks_mut(stride).enumerate() {
            // The centre of this output sample, in luma pixels.
            let y = ((first + j) as f32 + 0.5) * step as f32;
            for x in 0..size.0 {
                if let Some(uv) = p.sample((x as f32 + 0.5) * step as f32, y, turn) {
                    let opacity = alpha.map_or(opacity, |a| opacity * a.sample(uv, 0) as f32 / 255.0);
                    if opacity <= 0.0 {
                        continue;
                    }
                    for channel in 0..step {
                        let out = &mut line[x * step + channel];
                        let new = from.sample(uv, channel);
                        *out = if opacity < 1.0 {
                            byte(*out as f32 + (new as f32 - *out as f32) * opacity)
                        } else {
                            new
                        };
                    }
                }
            }
        }
    });
}

/// `draw_plane` for a source of the same size at the same place. `alpha` is at luma size.
fn lay_plane(out: &mut [u8], stride: usize, size: (usize, usize), from: &Plane, alpha: &Plane, opacity: f32) {
    let step = from.step;
    parallel_rows(&mut out[..stride * size.1], stride, |first, rows| {
        for (j, line) in rows.chunks_mut(stride).enumerate() {
            let y = first + j;
            let new = &from.data[y * from.stride..][..size.0 * step];
            let top = &alpha.data[y * step * alpha.stride..][..alpha.width];
            let bottom = &alpha.data[(y * step + step - 1) * alpha.stride..][..alpha.width];
            for x in 0..size.0 {
                // The mean of the luma pixels this sample covers.
                let a = if step == 1 {
                    top[x] as u32
                } else {
                    (top[x * 2] as u32 + top[x * 2 + 1] as u32 + bottom[x * 2] as u32 + bottom[x * 2 + 1] as u32 + 2)
                        / 4
                };
                if a == 0 {
                    continue;
                }
                let weight = a as f32 / 255.0 * opacity;
                for (out, &new) in line[x * step..][..step].iter_mut().zip(&new[x * step..]) {
                    *out = if weight >= 1.0 {
                        new
                    } else {
                        byte(*out as f32 + (new as f32 - *out as f32) * weight)
                    };
                }
            }
        }
    });
}

/// A scaler of NV12 on all cores, which `software::scaling::Context` cannot be told to do.
pub(crate) struct Scaler {
    format: Pixel,
    from: (u32, u32),
    to: (u32, u32),
    context: *mut ffi::SwsContext,
}

// SAFETY: the context belongs to this value alone and is only used through `&mut self`.
unsafe impl Send for Scaler {}

impl Scaler {
    fn new(from: (u32, u32), to: (u32, u32), filter: software::scaling::Flags) -> Result<Self> {
        Self::to_format(from, to, Pixel::NV12, filter)
    }

    /// Like `new`, writing `format`.
    pub(crate) fn to_format(
        from: (u32, u32),
        to: (u32, u32),
        format: Pixel,
        filter: software::scaling::Flags,
    ) -> Result<Self> {
        // SAFETY: a fresh context, set up and initialised before use; dropping frees it on any path.
        unsafe {
            let context = ffi::sws_alloc_context();
            ensure!(!context.is_null(), "no memory for a scaler");
            let scaler = Self {
                format,
                from,
                to,
                context,
            };
            let source = ffi::AVPixelFormat::from(Pixel::NV12) as i64;
            let target = ffi::AVPixelFormat::from(format) as i64;
            for (name, value) in [
                (c"srcw", from.0 as i64),
                (c"srch", from.1 as i64),
                (c"src_format", source),
                (c"dstw", to.0 as i64),
                (c"dsth", to.1 as i64),
                (c"dst_format", target),
                (c"sws_flags", filter.bits() as i64),
                (c"threads", 0),
            ] {
                ensure!(
                    ffi::av_opt_set_int(context.cast(), name.as_ptr(), value, 0) >= 0,
                    "scaler option {name:?}"
                );
            }
            ensure!(
                ffi::sws_init_context(context, std::ptr::null_mut(), std::ptr::null_mut()) >= 0,
                "the scaler did not start"
            );
            Ok(scaler)
        }
    }

    pub(crate) fn run(&mut self, from: &frame::Video) -> Result<frame::Video> {
        let mut out = frame::Video::new(self.format, self.to.0, self.to.1);
        // SAFETY: both frames are allocated in the formats and sizes the context was made for.
        unsafe {
            // The same colour tags on both sides, so that only the size changes.
            ensure!(
                ffi::av_frame_copy_props(out.as_mut_ptr(), from.as_ptr()) >= 0,
                "copy the picture's properties"
            );
            ensure!(
                ffi::sws_scale_frame(self.context, out.as_mut_ptr(), from.as_ptr()) >= 0,
                "scale the picture"
            );
        }
        Ok(out)
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` and freed once.
        unsafe { ffi::sws_freeContext(self.context) }
    }
}

/// An output picture of one size and colour description.
pub struct Canvas {
    size: (u32, u32),
    bt709: bool,
    full_range: bool,
    scaler: Option<Scaler>,
    /// Playback: a faster filter when scaling down, which bicubic spends 4 ms of a 1080p60 frame on.
    pub draft: bool,
}

impl Canvas {
    pub fn new(size: (u32, u32), bt709: bool, full_range: bool) -> Self {
        Self {
            size,
            bt709,
            full_range,
            scaler: None,
            draft: false,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The layers drawn bottom first over black.
    pub fn compose(&mut self, layers: &[(&Frame, Transform, f32)]) -> Result<frame::Video> {
        let mut out = blank(self.size.0, self.size.1, self.full_range);
        for &(source, transform, opacity) in layers {
            self.draw(&mut out, None, source, transform, opacity, Blend::Normal)?;
        }
        Ok(out)
    }

    /// Like `compose`, with blend modes and adjustments. A `transparent` result also says how much each
    /// pixel is covered, and its colour is not darkened by the black behind.
    pub fn compose_items(
        &mut self,
        items: &[Item],
        grader: &mut Grader,
        transparent: bool,
    ) -> Result<(frame::Video, Option<Vec<u8>>)> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let mut out = blank(self.size.0, self.size.1, self.full_range);
        let mut cover = transparent.then(|| vec![0u8; w * h]);
        for item in items {
            match item {
                Item::Picture {
                    frame,
                    transform,
                    opacity,
                    blend,
                } => self.draw(&mut out, cover.as_mut(), frame, *transform, *opacity, *blend)?,
                Item::Adjust {
                    look,
                    opacity,
                    angle,
                    slot,
                } => {
                    out = self.adjust(out, grader, *slot, look, *angle, *opacity)?;
                }
            }
        }
        if let Some(cover) = &cover {
            self.uncover(&mut out, cover);
        }
        Ok((out, cover))
    }

    fn draw(
        &mut self,
        out: &mut frame::Video,
        cover: Option<&mut Vec<u8>>,
        source: &Frame,
        transform: Transform,
        opacity: f32,
        blend: Blend,
    ) -> Result<()> {
        let converted;
        let picture = if (source.bt709, source.full_range) == (self.bt709, self.full_range) {
            &source.nv12
        } else {
            converted = recolour(
                &source.nv12,
                (source.bt709, source.full_range),
                (self.bt709, self.full_range),
            );
            &converted
        };
        let from = (picture.width(), picture.height());
        let plain = source.alpha.is_none() && blend == Blend::Normal && cover.is_none();
        if plain && transform == Transform::default() && source.turn == 0 && opacity >= 1.0 {
            return self.letterbox(out, picture, from);
        }
        let p = place(from, source.turn, self.size, &transform);
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let planes = [(0, 1), (1, 2)].map(|(index, step)| Plane {
            data: picture.data(index),
            stride: picture.stride(index),
            width: from.0.div_ceil(step as u32) as usize,
            height: from.1.div_ceil(step as u32) as usize,
            step,
        });
        let alpha = source.alpha.as_deref().map(|data| Plane {
            data,
            stride: from.0 as usize,
            width: from.0 as usize,
            height: from.1 as usize,
            step: 1,
        });
        if let Some(cover) = cover {
            // Coverage grows as white painted with the layer's opacity would.
            let white = Plane {
                data: &[255],
                stride: 1,
                width: 1,
                height: 1,
                step: 1,
            };
            draw_plane(cover, w, (w, h), 1, &white, &p, opacity, alpha.as_ref());
        }
        if blend == Blend::Normal {
            for (index, plane) in planes.iter().enumerate() {
                let step = plane.step;
                let stride = out.stride(index);
                let size = (w / step, h / step);
                draw_plane(
                    out.data_mut(index),
                    stride,
                    size,
                    step,
                    plane,
                    &p,
                    opacity,
                    alpha.as_ref(),
                );
            }
        } else {
            self.blend(out, &planes, alpha.as_ref(), &p, opacity, blend);
        }
        Ok(())
    }

    /// Mixes in RGB, one block of four pixels and their shared chroma at a time.
    /// Playback composes smaller all the same: a full 1080p layer is a large part of a 60 fps frame.
    fn blend(
        &self,
        out: &mut frame::Video,
        [luma, chroma]: &[Plane; 2],
        alpha: Option<&Plane>,
        p: &Placement,
        opacity: f32,
        blend: Blend,
    ) {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let (ys, uvs) = (out.stride(0), out.stride(1));
        // The usual blended layer fills the canvas with a picture of its size: read it directly.
        let exact = p.exact((w, h))
            && (luma.width, luma.height) == (w, h)
            && alpha.is_none_or(|a| a.width == w && a.height == h);
        let layer = Layer {
            luma,
            chroma,
            alpha,
            p,
            turn: p.angle.sin_cos(),
            exact,
            opacity,
            bt709: self.bt709,
            full: self.full_range,
            width: w,
        };
        // One plane at a time can be borrowed from the frame.
        let mut uv_out = out.data(1)[..uvs * (h / 2)].to_vec();
        let y_out = &mut out.data_mut(0)[..ys * h];
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let band = (h / 2).div_ceil(threads).max(1);
        rayon::scope(|scope| {
            for (i, (y_rows, uv_rows)) in y_out
                .chunks_mut(ys * 2 * band)
                .zip(uv_out.chunks_mut(uvs * band))
                .enumerate()
            {
                let layer = &layer;
                let planes = ((y_rows, ys), (uv_rows, uvs));
                scope.spawn(move |_| match blend {
                    Blend::Normal => layer.band(i * band, planes, |_, s| s),
                    Blend::Multiply => layer.band(i * band, planes, |d, s| d * s),
                    Blend::Screen => layer.band(i * band, planes, |d, s| 1.0 - (1.0 - d) * (1.0 - s)),
                    Blend::Overlay => layer.band(i * band, planes, |d, s| {
                        if d < 0.5 {
                            2.0 * d * s
                        } else {
                            1.0 - 2.0 * (1.0 - d) * (1.0 - s)
                        }
                    }),
                    Blend::Add => layer.band(i * band, planes, |d, s| (d + s).min(1.0)),
                });
            }
        });
        out.data_mut(1)[..uv_out.len()].copy_from_slice(&uv_out);
    }

    /// The picture so far with the look applied, as far as its mask and the opacity say.
    fn adjust(
        &mut self,
        out: frame::Video,
        grader: &mut Grader,
        slot: usize,
        look: &Look,
        angle: f32,
        opacity: f32,
    ) -> Result<frame::Video> {
        let below = Arc::new(Frame {
            pts: 0,
            nv12: out,
            bt709: self.bt709,
            full_range: self.full_range,
            turn: 0,
            alpha: None,
        });
        let graded = if angle != 0.0 && (look.blur > 0.0 || look.mosaic > 0.0) {
            self.turned_area(&below, grader, slot, look, angle)?
        } else {
            grader.apply(slot, &below, look)?
        };
        let mut result = blank(self.size.0, self.size.1, self.full_range);
        self.letterbox(&mut result, &below.nv12, self.size)?;
        if !Arc::ptr_eq(&graded, &below) {
            self.draw(&mut result, None, &graded, Transform::default(), opacity, Blend::Normal)?;
        }
        Ok(result)
    }

    /// `look` with its blur and mosaic area turned by `angle` radians around its middle: the colour is
    /// everywhere, the two filters are worked out in the box around the turned area and shown inside it.
    fn turned_area(
        &mut self,
        below: &Arc<Frame>,
        grader: &mut Grader,
        slot: usize,
        look: &Look,
        angle: f32,
    ) -> Result<Arc<Frame>> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let [l, t, r, b] = look.area;
        let middle = [(l + 1.0 - r) / 2.0 * w, (t + 1.0 - b) / 2.0 * h];
        let half = [(1.0 - l - r) / 2.0 * w, (1.0 - t - b) / 2.0 * h];
        let (sin, cos) = angle.sin_cos();
        let around = [
            cos.abs() * half[0] + sin.abs() * half[1],
            sin.abs() * half[0] + cos.abs() * half[1],
        ];
        let boxed = Look {
            area: [
                ((middle[0] - around[0]) / w).max(0.0),
                ((middle[1] - around[1]) / h).max(0.0),
                (1.0 - (middle[0] + around[0]) / w).max(0.0),
                (1.0 - (middle[1] + around[1]) / h).max(0.0),
            ],
            ..look.clone()
        };
        let unfiltered = Look {
            blur: 0.0,
            mosaic: 0.0,
            ..look.clone()
        };
        let colour = grader.apply(slot, below, &unfiltered)?;
        // A slot of its own: the two must not push each other out of the grader's memory.
        let filtered = grader.apply(slot + usize::MAX / 2, below, &boxed)?;
        let inside = (0..self.size.0 as usize * self.size.1 as usize)
            .map(|i| {
                let x = (i % self.size.0 as usize) as f32 + 0.5 - middle[0];
                let y = (i / self.size.0 as usize) as f32 + 0.5 - middle[1];
                let (u, v) = (x * cos + y * sin, y * cos - x * sin);
                if u.abs() <= half[0] && v.abs() <= half[1] {
                    255
                } else {
                    0
                }
            })
            .collect();
        let over = Frame {
            pts: filtered.pts,
            nv12: filtered.nv12.clone(),
            bt709: self.bt709,
            full_range: self.full_range,
            turn: 0,
            alpha: Some(inside),
        };
        let mut result = blank(self.size.0, self.size.1, self.full_range);
        self.letterbox(&mut result, &colour.nv12, self.size)?;
        self.draw(&mut result, None, &over, Transform::default(), 1.0, Blend::Normal)?;
        Ok(Arc::new(Frame {
            pts: 0,
            nv12: result,
            bt709: self.bt709,
            full_range: self.full_range,
            turn: 0,
            alpha: None,
        }))
    }

    /// Takes the black behind out of the colours, which the coverage now stands for.
    fn uncover(&self, out: &mut frame::Video, cover: &[u8]) {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let black = if self.full_range { 0.0 } else { 16.0 };
        let stride = out.stride(0);
        for (row, line) in out.data_mut(0).chunks_mut(stride).take(h).enumerate() {
            for (p, &a) in line.iter_mut().zip(&cover[row * w..][..w]) {
                if a > 0 && a < 255 {
                    *p = byte(black + (*p as f32 - black) * 255.0 / a as f32);
                }
            }
        }
        let stride = out.stride(1);
        for (row, line) in out.data_mut(1).chunks_mut(stride).take(h / 2).enumerate() {
            for (x, pair) in line.chunks_mut(2).take(w / 2).enumerate() {
                let at = row * 2 * w + x * 2;
                let a: u32 = [at, at + 1, at + w, at + w + 1].iter().map(|&i| cover[i] as u32).sum();
                if a > 0 && a < 255 * 4 {
                    for p in pair {
                        *p = byte(128.0 + (*p as f32 - 128.0) * 1020.0 / a as f32);
                    }
                }
            }
        }
    }

    /// Draws a bitmap over a composed picture, clipped to it.
    pub fn overlay(&self, out: &mut frame::Video, b: &Bitmap) {
        let (w, h) = (out.width() as i32, out.height() as i32);
        let (bt709, full) = (self.bt709, self.full_range);
        // Colour and opacity of the bitmap at a canvas position.
        let at = |x: i32, y: i32| {
            let (bx, by) = (x - b.x, y - b.y);
            if bx < 0 || by < 0 || bx >= b.width as i32 || by >= b.height as i32 {
                return ([0.0; 3], 0.0);
            }
            let p = &b.rgba[(by as usize * b.width + bx as usize) * 4..][..4];
            let rgb = [p[0], p[1], p[2]].map(|v| v as f32 / 255.0);
            (from_rgb(rgb, bt709, full), p[3] as f32 / 255.0)
        };
        let (left, right) = (b.x.max(0), (b.x + b.width as i32).min(w));
        let (top, bottom) = (b.y.max(0), (b.y + b.height as i32).min(h));
        let stride = out.stride(0);
        let luma = out.data_mut(0);
        for y in top..bottom {
            for x in left..right {
                let (yuv, a) = at(x, y);
                let p = &mut luma[y as usize * stride + x as usize];
                *p = byte(*p as f32 * (1.0 - a) + yuv[0] * a);
            }
        }
        let stride = out.stride(1);
        let chroma = out.data_mut(1);
        for y in top / 2..(bottom + 1) / 2 {
            for x in left / 2..(right + 1) / 2 {
                // One chroma sample covers four pixels.
                let (mut sum, mut alpha) = ([0.0f32; 2], 0.0);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (yuv, a) = at(x * 2 + dx, y * 2 + dy);
                    sum = [sum[0] + yuv[1] * a, sum[1] + yuv[2] * a];
                    alpha += a;
                }
                let p = &mut chroma[y as usize * stride + x as usize * 2..][..2];
                for k in 0..2 {
                    p[k] = byte(p[k] as f32 * (1.0 - alpha / 4.0) + sum[k] / 4.0);
                }
            }
        }
    }

    /// Fills the rectangle of a bitmap with its colours, whatever their opacity.
    pub(crate) fn stamp(&self, out: &mut frame::Video, b: &Bitmap) {
        let mut solid = Bitmap {
            rgba: b.rgba.clone(),
            ..*b
        };
        solid.rgba.chunks_mut(4).for_each(|p| p[3] = 255);
        self.overlay(out, &solid);
    }

    /// The common case, a picture that only needs fitting: swscale, or a plain copy at the same size.
    fn letterbox(&mut self, out: &mut frame::Video, picture: &frame::Video, from: (u32, u32)) -> Result<()> {
        let (x, y, w, h) = crate::fit(from, self.size);
        let scaled;
        let source = if from == (w, h) {
            picture
        } else {
            if self.scaler.as_ref().is_none_or(|s| (s.from, s.to) != (from, (w, h))) {
                let filter = if self.draft {
                    software::scaling::Flags::BILINEAR
                } else {
                    software::scaling::Flags::BICUBIC
                };
                self.scaler = Some(Scaler::new(from, (w, h), filter)?);
            }
            scaled = self.scaler.as_mut().unwrap().run(picture)?;
            &scaled
        };
        for (plane, rows, top) in [(0, h, y), (1, h / 2, y / 2)] {
            let (from_stride, to_stride) = (source.stride(plane), out.stride(plane));
            for row in 0..rows as usize {
                let src = row * from_stride;
                let dst = (top as usize + row) * to_stride + x as usize;
                out.data_mut(plane)[dst..dst + w as usize].copy_from_slice(&source.data(plane)[src..src + w as usize]);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "compose_tests.rs"]
mod tests;
