//! Colour and filters, applied to a decoded picture before it is placed. Preview and export both go
//! through here, so there is no second version of any effect in a shader.
use crate::Colour;
use crate::Frame;
use crate::compose::{byte, cores, each_pixel, from_rgb, parallel_rows, to_rgb, turned, weights};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{frame, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Key, Look, Mask};
use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// A 3D table from a `.cube` file, red changing fastest.
pub struct Lut {
    size: usize,
    table: Vec<[f32; 3]>,
    /// Input range of each channel.
    min: [f32; 3],
    max: [f32; 3],
}

/// 65 points a side, the largest in common use, is about 7 MB of text.
const LUT_BYTES: u64 = 16 << 20;
const LUT_SIZE: usize = 65;

impl Lut {
    pub fn parse(text: &str) -> Result<Self> {
        let (mut size, mut min, mut max) = (0, [0.0f32; 3], [1.0f32; 3]);
        let mut table = Vec::new();
        let numbers = |words: &mut std::str::SplitWhitespace| -> Result<Vec<f32>> {
            words
                .map(|w| {
                    let v: f32 = w.parse().context("not a number")?;
                    ensure!(v.is_finite() && v.abs() <= 1e4, "number out of range");
                    Ok(v)
                })
                .collect()
        };
        let triple = |v: Vec<f32>| <[f32; 3]>::try_from(v).ok().context("three numbers expected");
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            match words.clone().next().unwrap_or_default() {
                "TITLE" => {}
                "LUT_3D_SIZE" => {
                    size = words.nth(1).context("no size")?.parse().context("bad size")?;
                    ensure!((2..=LUT_SIZE).contains(&size), "unsupported table size {size}");
                }
                "DOMAIN_MIN" => {
                    words.next();
                    min = triple(numbers(&mut words)?)?;
                }
                "DOMAIN_MAX" => {
                    words.next();
                    max = triple(numbers(&mut words)?)?;
                }
                "LUT_3D_INPUT_RANGE" => {
                    words.next();
                    let range = numbers(&mut words)?;
                    ensure!(range.len() == 2, "two numbers expected");
                    (min, max) = ([range[0]; 3], [range[1]; 3]);
                }
                _ => {
                    ensure!(size > 0 && table.len() < size * size * size, "not a 3D .cube file");
                    table.push(triple(numbers(&mut words)?)?);
                }
            }
        }
        ensure!(size > 0 && table.len() == size * size * size, "the table is incomplete");
        ensure!((0..3).all(|i| max[i] > min[i]), "bad input range");
        Ok(Self { size, table, min, max })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)?;
        ensure!(file.metadata()?.is_file(), "not a file");
        let mut text = String::new();
        file.take(LUT_BYTES + 1).read_to_string(&mut text)?;
        if text.len() as u64 > LUT_BYTES {
            bail!("larger than {} MB", LUT_BYTES >> 20);
        }
        Self::parse(&text)
    }

    /// Trilinear interpolation.
    #[inline]
    fn map(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let mut low = [0; 3];
        let mut f = [0.0; 3];
        for i in 0..3 {
            let x = ((rgb[i] - self.min[i]) / (self.max[i] - self.min[i])).clamp(0.0, 1.0) * (n - 1) as f32;
            low[i] = (x as usize).min(n - 2);
            f[i] = x - low[i] as f32;
        }
        let at = low[0] + low[1] * n + low[2] * n * n;
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        let line = |at: usize| mix(self.table[at], self.table[at + 1], f[0]);
        let face = |at: usize| mix(line(at), line(at + n), f[1]);
        mix(face(at), face(at + n * n), f[2])
    }
}

fn copy(f: &frame::Video) -> frame::Video {
    let mut out = frame::Video::new(Pixel::NV12, f.width(), f.height());
    let (w, h) = (f.width() as usize, f.height() as usize);
    for (plane, bytes, rows) in [(0, w, h), (1, w.div_ceil(2) * 2, h.div_ceil(2))] {
        let (from, to) = (f.stride(plane), out.stride(plane));
        for row in 0..rows {
            out.data_mut(plane)[row * to..row * to + bytes].copy_from_slice(&f.data(plane)[row * from..][..bytes]);
        }
    }
    out
}

/// Points a side of the baked grade, one every four code values.
const GRID: usize = 65;
const CELL: f32 = 4.0;

/// The whole colour grade as a table from Y'CbCr code values to code values, so that its cost per pixel does
/// not depend on what it does. Luma changes fastest, then Cb. The fourth number only helps vectorisation.
struct Baked(Vec<[f32; 4]>);

/// Exposure, white balance, contrast, saturation and LUT, on the R'G'B' values.
fn bake(colour: Colour, look: &Look, lut: Option<&Lut>) -> Baked {
    // A stop doubles the light, which in gamma-coded values is a smaller factor.
    let exposure = (look.exposure / 2.2).exp2();
    let gain = [
        exposure * (1.0 + 0.2 * look.temperature),
        exposure * (1.0 - 0.2 * look.tint),
        exposure * (1.0 - 0.2 * look.temperature),
    ];
    let (kr, kb) = weights(colour.bt709);
    let grade = |rgb: [f32; 3]| {
        let mut c: [f32; 3] = std::array::from_fn(|i| (rgb[i] * gain[i] - 0.5) * (1.0 + look.contrast) + 0.5);
        let grey = kr * c[0] + (1.0 - kr - kb) * c[1] + kb * c[2];
        c = c.map(|v| (grey + (v - grey) * (1.0 + look.saturation)).clamp(0.0, 1.0));
        // Strong where little colour is.
        let spread = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let grey = kr * c[0] + (1.0 - kr - kb) * c[1] + kb * c[2];
        c = c.map(|v| (grey + (v - grey) * (1.0 + look.vibrance * (1.0 - spread))).clamp(0.0, 1.0));
        // Both bumps are nothing at black and white and peak a third in from their end.
        let light = (kr * c[0] + (1.0 - kr - kb) * c[1] + kb * c[2]).clamp(0.0, 1.0);
        let bumps =
            look.shadows * light * (1.0 - light) * (1.0 - light) + look.highlights * light * light * (1.0 - light);
        c = c.map(|v| (v + 0.2 * 6.75 * bumps).clamp(0.0, 1.0));
        c = std::array::from_fn(|i| wheel(look, i, c[i]));
        c = std::array::from_fn(|i| {
            let all = (c[i] + Look::bend(&look.curves[0], c[i])).clamp(0.0, 1.0);
            (all + Look::bend(&look.curves[i + 1], all)).clamp(0.0, 1.0)
        });
        lut.map_or(c, |lut| lut.map(c))
    };
    let (sin, cos) = (look.hue * std::f32::consts::PI).sin_cos();
    let code = |i: usize| i as f32 * CELL;
    let point = |i: usize| {
        let yuv = [code(i % GRID), code(i / GRID % GRID), code(i / GRID / GRID)];
        let [y, cb, cr] = from_rgb(grade(to_rgb(yuv, colour)), colour);
        let (b, r) = (cb - 128.0, cr - 128.0);
        [y, 128.0 + b * cos - r * sin, 128.0 + b * sin + r * cos, 0.0]
    };
    Baked((0..GRID * GRID * GRID).map(point).collect())
}

/// Lift moves the shadows most, gain the highlights, gamma the middle.
fn wheel(look: &Look, i: usize, v: f32) -> f32 {
    let v = v * (1.0 + 0.5 * look.gain[i]) + 0.25 * look.lift[i] * (1.0 - v);
    v.clamp(0.0, 1.0).powf(1.0 / (1.0 + 0.5 * look.gamma[i]))
}

/// Opacity of every luma pixel after keying and masking.
fn cut_out(source: &Frame, key: Option<Key>, mask: Option<Mask>) -> Vec<u8> {
    let (w, h) = (source.nv12.width() as usize, source.nv12.height() as usize);
    let mut alpha = source.alpha.clone().unwrap_or_else(|| vec![255; w * h]);
    let key = key.map(|k| {
        let rgb = k.color.map(|v| v as f32 / 255.0);
        let [_, cb, cr] = from_rgb(rgb, source.colour);
        (cb, cr, k.tolerance, k.softness.max(0.001))
    });
    let (chroma, stride) = (source.nv12.data(1), source.nv12.stride(1));
    // The mask is given on the upright picture.
    let (uw, uh) = if source.turn % 2 == 1 { (h, w) } else { (w, h) };
    let side = uw.min(uh) as f32;
    each_pixel(&mut alpha, w, |x, y, a| {
        let mut keep = 1.0;
        if let Some((kcb, kcr, tolerance, softness)) = key {
            let at = y / 2 * stride + x / 2 * 2;
            let (cb, cr) = (chroma[at] as f32 - kcb, chroma[at + 1] as f32 - kcr);
            keep = ((cb.hypot(cr) / 112.0 - tolerance) / softness).clamp(0.0, 1.0);
        }
        if let Some(m) = mask {
            let decoded = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            let [u, v] = turned(decoded, (4 - source.turn % 4) % 4);
            let [l, t, r, b] = m.area;
            // Distance inside the shape in pixels, negative outside.
            let inside = if m.ellipse {
                let (rx, ry) = ((1.0 - l - r) / 2.0, (1.0 - t - b) / 2.0);
                let (dx, dy) = ((u - l - rx) / rx, (v - t - ry) / ry);
                (1.0 - dx.hypot(dy)) * (rx * uw as f32).min(ry * uh as f32)
            } else {
                let across = (u - l).min(1.0 - r - u) * uw as f32;
                across.min((v - t).min(1.0 - b - v) * uh as f32)
            };
            let shown = if m.feather > 0.0 {
                (inside / (m.feather * side) + 0.5).clamp(0.0, 1.0)
            } else {
                (inside >= 0.0) as u8 as f32
            };
            keep *= if m.invert { 1.0 - shown } else { shown };
        }
        *a = byte(*a as f32 * keep);
    });
    alpha
}

/// Fades towards black from half way to the corners.
fn vignette(picture: &mut frame::Video, full: bool, strength: f32) {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let black = if full { 0.0 } else { 16.0 };
    let planes = [(0, 1, w, h, black), (1, 2, w.div_ceil(2), h.div_ceil(2), 128.0)];
    for (plane, step, width, height, zero) in planes {
        let stride = picture.stride(plane);
        // The square of the distance from the middle along a row, for every sample of it: the same for every row.
        let across: Vec<f32> = (0..width * step)
            .map(|x| {
                let dx = (x / step) as f32 * 2.0 / (width.max(2) - 1) as f32 - 1.0;
                dx * dx
            })
            .collect();
        // Short of the root: how far a sample is from the middle, where 1 is the corners.
        let reach = |dx2: f32, dy2: f32| (((dx2 + dy2) / 2.0).sqrt() - 0.4) / 0.6;
        // The nearest to the middle; the samples that need no change lie around it, in one run.
        let middle = across
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(x, _)| x);
        parallel_rows(
            &mut picture.data_mut(plane)[..stride * height],
            stride,
            |first, rows| {
                for (j, line) in rows.chunks_mut(stride).enumerate() {
                    let dy = (first + j) as f32 * 2.0 / (height.max(2) - 1) as f32 - 1.0;
                    let dy2 = dy * dy;
                    let line = &mut line[..width * step];
                    // Up to 0.4 of the way to the corners nothing is darkened: skip those, whole.
                    let (left, right) = if reach(across[middle], dy2) <= 0.0 {
                        (
                            across[..middle].partition_point(|&dx2| reach(dx2, dy2) > 0.0),
                            middle + across[middle..].partition_point(|&dx2| reach(dx2, dy2) <= 0.0),
                        )
                    } else {
                        (line.len(), line.len())
                    };
                    let (head, rest) = line.split_at_mut(left);
                    let tail = &mut rest[right - left..];
                    for (from, part) in [(0, head), (right, tail)] {
                        for (sample, &dx2) in part.iter_mut().zip(&across[from..]) {
                            let u = reach(dx2, dy2).clamp(0.0, 1.0);
                            let keep = 1.0 - strength * u * u * (3.0 - 2.0 * u);
                            *sample = byte(zero + (*sample as f32 - zero) * keep);
                        }
                    }
                }
            },
        );
    }
}

/// Takes the cast of the keyed colour off what stays: the rim around a person picks it up from the screen.
/// Hues within some 25 degrees of the key lose it all, further ones less, those past 60 nothing.
fn despill(picture: &mut frame::Video, colour: Colour, key: Key) {
    let [_, cb, cr] = from_rgb(key.color.map(|v| v as f32 / 255.0), colour);
    let length = (cb - 128.0).hypot(cr - 128.0);
    // A grey key has no cast.
    if length < 8.0 {
        return;
    }
    let (kb, kr) = ((cb - 128.0) / length, (cr - 128.0) / length);
    let (width, height) = (
        picture.width().div_ceil(2) as usize,
        picture.height().div_ceil(2) as usize,
    );
    let stride = picture.stride(1);
    parallel_rows(&mut picture.data_mut(1)[..stride * height], stride, |_, rows| {
        for line in rows.chunks_mut(stride) {
            for pair in line[..width * 2].as_chunks_mut::<2>().0 {
                let (b, r) = (pair[0] as f32 - 128.0, pair[1] as f32 - 128.0);
                let along = b * kb + r * kr;
                if along <= 0.0 {
                    continue;
                }
                let taken = along * ((along / b.hypot(r) - 0.5) / 0.4).clamp(0.0, 1.0);
                *pair = [byte(b - taken * kb + 128.0), byte(r - taken * kr + 128.0)];
            }
        }
    });
}

/// The cell of a code value and how far into it.
#[inline]
fn cell(code: u8) -> (usize, f32) {
    (code as usize / CELL as usize, (code % CELL as u8) as f32 / CELL)
}

/// `from` with the grade applied, written to `to` of the same size: a plane is read where it is and written
/// where it goes, with no copy of the picture first.
fn colour(from: &frame::Video, to: &mut frame::Video, table: &Baked) {
    let (w, h) = (from.width() as usize, from.height() as usize);
    let ((ys, uvs), (yt, uvt)) = ((from.stride(0), from.stride(1)), (to.stride(0), to.stride(1)));
    let band = h.div_ceil(2).div_ceil(cores()).max(1);
    // One plane at a time can be borrowed from the frame.
    let mut chroma_to = vec![0u8; uvt * h.div_ceil(2)];
    let luma_to = &mut to.data_mut(0)[..yt * h];
    let (luma, chroma) = (&from.data(0)[..ys * h], &from.data(1)[..uvs * h.div_ceil(2)]);
    rayon::scope(|scope| {
        let bands = luma_to
            .chunks_mut(yt * 2 * band)
            .zip(chroma_to.chunks_mut(uvt * band))
            .zip(luma.chunks(ys * 2 * band).zip(chroma.chunks(uvs * band)));
        for ((rows_to, uv_to), (rows, uv_from)) in bands {
            scope.spawn(move |_| {
                // The two luma points last looked up, as a value and a slope: neighbours mostly share them.
                let (mut key, mut low, mut slope) = (usize::MAX, [0.0f32; 4], [0.0f32; 4]);
                // One chroma row and the (up to) two luma rows it colours.
                let lines = rows_to.chunks_mut(yt * 2).zip(rows.chunks(ys * 2));
                for ((rows_to, rows), (uv_to, uv)) in lines.zip(uv_to.chunks_mut(uvt).zip(uv_from.chunks(uvs))) {
                    let pairs = uv_to[..w.div_ceil(2) * 2].as_chunks_mut::<2>().0.iter_mut();
                    for (x, (out_pair, pair)) in pairs.zip(uv[..w.div_ceil(2) * 2].as_chunks::<2>().0).enumerate() {
                        let ((cb, fb), (cr, fr)) = (cell(pair[0]), cell(pair[1]));
                        let corner = |cb: usize, cr: usize| (cr * GRID + cb) * GRID;
                        let corners = [
                            (corner(cb, cr), (1.0 - fb) * (1.0 - fr)),
                            (corner(cb + 1, cr), fb * (1.0 - fr)),
                            (corner(cb, cr + 1), (1.0 - fb) * fr),
                            (corner(cb + 1, cr + 1), fb * fr),
                        ];
                        let chroma = pair[0] as usize | (pair[1] as usize) << 8;
                        let (mut sum, mut count) = ([0.0f32; 2], 0.0);
                        for (row_to, row) in rows_to.chunks_mut(yt).zip(rows.chunks(ys)) {
                            let first = x * 2;
                            for at in first..(first + 2).min(w) {
                                let (y, fy) = cell(row[at]);
                                if key != chroma | y << 16 {
                                    key = chroma | y << 16;
                                    (low, slope) = ([0.0; 4], [0.0; 4]);
                                    for (at, weight) in corners {
                                        // Two neighbours on the luma axis, with one check of the bounds.
                                        let [a, b] = table.0[at + y..][..2] else { unreachable!() };
                                        for i in 0..4 {
                                            low[i] += a[i] * weight;
                                            slope[i] += (b[i] - a[i]) * weight;
                                        }
                                    }
                                }
                                let value: [f32; 4] = std::array::from_fn(|i| low[i] + slope[i] * fy);
                                row_to[at] = byte(value[0]);
                                sum = [sum[0] + value[1], sum[1] + value[2]];
                                count += 1.0;
                            }
                        }
                        *out_pair = [byte(sum[0] / count), byte(sum[1] / count)];
                    }
                }
            });
        }
    });
    to.data_mut(1)[..chroma_to.len()].copy_from_slice(&chroma_to);
}
/// One plane: `step` interleaved channels, `width` x `height` samples of them.
#[derive(Clone, Copy)]
struct Shape {
    stride: usize,
    width: usize,
    height: usize,
    step: usize,
}

/// A rectangle of samples: left, top, right, bottom.
type Area = [usize; 4];

/// Mean of `2 * radius + 1` samples along one direction, repeating the plane's edges.
fn box_pass(from: &[u8], to: &mut [u8], s: Shape, [l, t, r, b]: Area, radius: usize, vertical: bool) {
    let length = 2 * radius + 1;
    let half = length as u32 / 2;
    parallel_rows(&mut to[t * s.stride..b * s.stride], s.stride, |first, rows| {
        let top = t + first;
        if !vertical {
            for (j, line) in rows.chunks_mut(s.stride).enumerate() {
                let row = &from[(top + j) * s.stride..][..s.width * s.step];
                match s.step {
                    1 => across::<1>(row, line, [l, r], radius),
                    _ => across::<2>(row, line, [l, r], radius),
                }
            }
            return;
        }
        let bytes = l * s.step..r * s.step;
        let row = |y: isize| &from[y.clamp(0, s.height as isize - 1) as usize * s.stride..][bytes.clone()];
        let mut sums = vec![0u32; bytes.len()];
        for i in 0..length {
            let line = row(top as isize + i as isize - radius as isize);
            sums.iter_mut().zip(line).for_each(|(sum, &v)| *sum += v as u32);
        }
        // A float multiplication, unlike an integer division, is done many samples at a time. Half a step
        // above the exact quotient keeps the truncation right.
        let inverse = 1.0 / length as f32;
        for (j, line) in rows.chunks_mut(s.stride).enumerate() {
            let y = (top + j) as isize;
            for (out, &sum) in line[bytes.clone()].iter_mut().zip(&sums) {
                *out = (((sum + half) as f32 + 0.5) * inverse) as i32 as u8;
            }
            let (add, drop) = (row(y + radius as isize + 1), row(y - radius as isize));
            for (sum, (&a, &d)) in sums.iter_mut().zip(add.iter().zip(drop)) {
                *sum = *sum + a as u32 - d as u32;
            }
        }
    });
}

/// One row of the horizontal pass, `N` interleaved channels, for the samples `l..r`.
fn across<const N: usize>(from: &[u8], to: &mut [u8], [l, r]: [usize; 2], radius: usize) {
    let (from, to) = (from.as_chunks::<N>().0, to.as_chunks_mut::<N>().0);
    let length = 2 * radius as u32 + 1;
    // Multiplying by the inverse is several times quicker than dividing every sample.
    let inverse = (1u64 << 32) / length as u64 + 1;
    let mean = |sum: u32| (((sum + length / 2) as u64 * inverse) >> 32) as u8;
    let clamped = |x: isize| from[x.clamp(0, from.len() as isize - 1) as usize];
    let mut sum = [0u32; N];
    for i in 0..=2 * radius {
        let v = clamped(l as isize + i as isize - radius as isize);
        (0..N).for_each(|c| sum[c] += v[c] as u32);
    }
    let step = |out: &mut [u8; N], sum: &mut [u32; N], add: [u8; N], drop: [u8; N]| {
        for c in 0..N {
            out[c] = mean(sum[c]);
            sum[c] = sum[c] + add[c] as u32 - drop[c] as u32;
        }
    };
    // Away from the edges no position needs clamping.
    let first = l.max(radius).min(r);
    let last = r.min(from.len().saturating_sub(radius + 1)).max(first);
    let edge = |x: usize, out: &mut [u8; N], sum: &mut [u32; N]| {
        let (add, drop) = (
            clamped((x + radius + 1) as isize),
            clamped(x as isize - radius as isize),
        );
        step(out, sum, add, drop);
    };
    for (x, out) in to.iter_mut().enumerate().take(first).skip(l) {
        edge(x, out, &mut sum);
    }
    if first < last {
        let adds = &from[first + radius + 1..last + radius + 1];
        let drops = &from[first - radius..last - radius];
        for ((out, &add), &drop) in to[first..last].iter_mut().zip(adds).zip(drops) {
            step(out, &mut sum, add, drop);
        }
    }
    for (x, out) in to.iter_mut().enumerate().take(r).skip(last) {
        edge(x, out, &mut sum);
    }
}

/// Two box blurs one after the other, which looks smooth.
fn blur(data: &mut [u8], s: Shape, area: Area, radius: usize) {
    let [l, t, r, b] = area;
    // The vertical pass reads rows around the area.
    let wide = [l, t.saturating_sub(radius), r, (b + radius).min(s.height)];
    let mut across = data.to_vec();
    for _ in 0..2 {
        box_pass(data, &mut across, s, wide, radius, false);
        box_pass(&across, data, s, area, radius, true);
    }
}

fn mosaic(data: &mut [u8], s: Shape, [l, t, r, b]: Area, block: usize) {
    let rows = &mut data[t * s.stride..b * s.stride];
    // Whole rows of blocks to each thread.
    parallel_rows(rows, s.stride * block, |_, blocks| {
        for lines in blocks.chunks_mut(s.stride * block) {
            for left in (l..r).step_by(block) {
                let bytes = left * s.step..(left + block).min(r) * s.step;
                for channel in 0..s.step {
                    let (mut sum, mut count) = (0u32, 0u32);
                    for line in lines.chunks(s.stride) {
                        for &v in line[bytes.clone()].iter().skip(channel).step_by(s.step) {
                            sum += v as u32;
                            count += 1;
                        }
                    }
                    let mean = ((sum + count / 2) / count) as u8;
                    for line in lines.chunks_mut(s.stride) {
                        line[bytes.clone()]
                            .iter_mut()
                            .skip(channel)
                            .step_by(s.step)
                            .for_each(|v| *v = mean);
                    }
                }
            }
        }
    });
}

/// Unsharp mask of the luma with a 3x3 neighbourhood.
fn sharpen(data: &mut [u8], s: Shape, amount: f32) {
    let from = data.to_vec();
    parallel_rows(&mut data[..s.stride * s.height], s.stride, |first, rows| {
        // Three rows summed down each column, with one repeated column at both ends.
        let mut columns = vec![0u16; s.width + 2];
        for (j, line) in rows.chunks_mut(s.stride).enumerate() {
            let y = first + j;
            let row = |y: usize| &from[y * s.stride..][..s.width];
            let (above, at, below) = (row(y.saturating_sub(1)), row(y), row((y + 1).min(s.height - 1)));
            for (x, sum) in columns[1..=s.width].iter_mut().enumerate() {
                *sum = above[x] as u16 + at[x] as u16 + below[x] as u16;
            }
            (columns[0], columns[s.width + 1]) = (columns[1], columns[s.width]);
            for ((out, &v), three) in line.iter_mut().zip(at).zip(columns.windows(3)) {
                let around = (three[0] + three[1] + three[2]) as f32 / 9.0;
                *out = byte(v as f32 + amount * (v as f32 - around));
            }
        }
    });
}

fn filters(picture: &mut frame::Video, turn: u8, look: &Look) {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    // Sizes follow the picture's, so a proxy looks like its original.
    let side = w.min(h) as f32;
    // The area is given on the upright picture.
    let [l, t, r, b] = look.area;
    let (a, c) = (turned([l, t], turn), turned([1.0 - r, 1.0 - b], turn));
    let planes = [(0, 1, w, h), (1, 2, w.div_ceil(2), h.div_ceil(2))];
    for (plane, step, width, height) in planes {
        let s = Shape {
            stride: picture.stride(plane),
            width,
            height,
            step,
        };
        let edge = |u: f32, size: usize| (u * size as f32).round().clamp(0.0, size as f32) as usize;
        let area = [
            edge(a[0].min(c[0]), width),
            edge(a[1].min(c[1]), height),
            edge(a[0].max(c[0]), width),
            edge(a[1].max(c[1]), height),
        ];
        if area[0] >= area[2] || area[1] >= area[3] {
            continue;
        }
        let data = picture.data_mut(plane);
        if look.blur > 0.0 {
            blur(data, s, area, ((look.blur * 0.04 * side) as usize / step).max(1));
        }
        if look.mosaic > 0.0 {
            mosaic(
                data,
                s,
                area,
                ((look.mosaic * 0.05 * side) as usize * 2 / step).max(2 / step),
            );
        }
    }
    if look.sharpen > 0.0 {
        let s = Shape {
            stride: picture.stride(0),
            width: w,
            height: h,
            step: 1,
        };
        sharpen(picture.data_mut(0), s, look.sharpen * 2.0);
    }
}

fn grade(source: &Frame, look: &Look, table: Option<&Baked>) -> Frame {
    let (w, h) = (source.nv12.width(), source.nv12.height());
    let despilled = look.key.map(|key| {
        let mut picture = copy(&source.nv12);
        despill(&mut picture, source.colour, key);
        picture
    });
    let mut nv12 = match table {
        // The grade writes the whole picture: no copy of the source first.
        Some(table) => {
            let mut out = frame::Video::new(Pixel::NV12, w, h);
            colour(despilled.as_ref().unwrap_or(&source.nv12), &mut out, table);
            out
        }
        None => despilled.unwrap_or_else(|| copy(&source.nv12)),
    };
    filters(&mut nv12, source.turn, look);
    if look.vignette > 0.0 {
        vignette(&mut nv12, source.colour.full_range, look.vignette);
    }
    let alpha = if look.key.is_some() || look.mask.is_some() {
        Some(cut_out(source, look.key, look.mask))
    } else {
        source.alpha.clone()
    };
    Frame {
        alpha,
        pts: source.pts,
        nv12,
        colour: source.colour,
        turn: source.turn,
    }
}

fn coloured(look: &Look) -> bool {
    let values = [
        look.exposure,
        look.contrast,
        look.saturation,
        look.shadows,
        look.highlights,
        look.vibrance,
        look.hue,
        look.temperature,
        look.tint,
    ];
    let wheels = look.lift.iter().chain(&look.gamma).chain(&look.gain);
    look.lut.is_some()
        || values
            .iter()
            .chain(wheels)
            .chain(look.curves.iter().flatten())
            .any(|&v| v != 0.0)
}

type Loaded = Result<Arc<Lut>, String>;

struct Done {
    source: Arc<Frame>,
    look: Look,
    lut: Option<Arc<Lut>>,
    result: Arc<Frame>,
}

/// A baked grade and what it was baked from.
struct Table {
    look: Look,
    colours: Colour,
    lut: Option<Arc<Lut>>,
    baked: Baked,
}

/// How many LUT files a grader keeps read, the last used. A layer's own grade keeps the one it uses besides.
pub(crate) const LUT_FILES: usize = 8;

/// A layer's second picture graded (an adjustment with a filter) is kept under its slot plus this, so that the
/// two do not push each other out.
pub(crate) const SECOND_SLOT: usize = usize::MAX / 2;

/// Applies looks, remembering the last result per layer so a still picture is computed once.
#[derive(Default)]
pub struct Grader {
    /// By path, with the file time they were read at; the one used last at the end, at most `LUT_FILES`.
    luts: Vec<(PathBuf, Option<SystemTime>, Loaded)>,
    done: HashMap<usize, Done>,
    tables: HashMap<usize, Table>,
}

impl Grader {
    fn lut(&mut self, path: &Path) -> Result<Arc<Lut>> {
        let time = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let found = self.luts.iter().position(|(p, ..)| p == path);
        let entry = match found.map(|i| self.luts.remove(i)) {
            Some(entry) if entry.1 == time => entry,
            _ => {
                let loaded = Lut::load(path).map(Arc::new).map_err(|e| format!("{e:#}"));
                if self.luts.len() >= LUT_FILES {
                    // A failed read let go is only read again, and fails again, when it is used.
                    drop(self.luts.remove(0));
                }
                (path.to_owned(), time, loaded)
            }
        };
        let lut = entry.2.clone();
        self.luts.push(entry);
        lut.map_err(|e| anyhow::anyhow!("LUT {}: {e}", path.display()))
    }

    /// Lets go of what was kept for the layers from `count` on: the picture has fewer than before.
    pub(crate) fn keep_slots(&mut self, count: usize) {
        self.done.retain(|slot, _| slot % SECOND_SLOT < count);
        self.tables.retain(|slot, _| slot % SECOND_SLOT < count);
    }

    /// `slot` names the layer, so that two layers do not push each other out of the memory.
    pub fn apply(&mut self, slot: usize, frame: &Arc<Frame>, look: &Look) -> Result<Arc<Frame>> {
        // The matte is applied before, by the renderer.
        if *look
            == (Look {
                matte: look.matte,
                ..Look::default()
            })
        {
            return Ok(frame.clone());
        }
        let lut = look.lut.as_deref().map(|p| self.lut(p)).transpose()?;
        let same = |d: &&Done| {
            Arc::ptr_eq(&d.source, frame)
                && d.look == *look
                && d.lut.as_ref().map(Arc::as_ptr) == lut.as_ref().map(Arc::as_ptr)
        };
        if let Some(done) = self.done.get(&slot).filter(same) {
            return Ok(done.result.clone());
        }
        let colours = frame.colour;
        let table = coloured(look).then(|| {
            // The filters do not go into the table: dragging one of them keeps it.
            let key = Look {
                blur: 0.0,
                mosaic: 0.0,
                sharpen: 0.0,
                vignette: 0.0,
                area: [0.0; 4],
                key: None,
                mask: None,
                ..look.clone()
            };
            let fresh = self.tables.get(&slot).is_some_and(|t| {
                t.look == key
                    && t.colours == colours
                    && t.lut.as_ref().map(Arc::as_ptr) == lut.as_ref().map(Arc::as_ptr)
            });
            if !fresh {
                let table = Table {
                    baked: bake(colours, look, lut.as_deref()),
                    look: key,
                    colours,
                    lut: lut.clone(),
                };
                self.tables.insert(slot, table);
            }
            &self.tables[&slot].baked
        });
        let result = Arc::new(grade(frame, look, table));
        let done = Done {
            source: frame.clone(),
            look: look.clone(),
            lut,
            result: result.clone(),
        };
        self.done.insert(slot, done);
        Ok(result)
    }
}

#[cfg(test)]
#[path = "tests/look.rs"]
mod tests;
