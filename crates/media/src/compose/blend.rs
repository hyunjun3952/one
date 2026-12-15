//! Drawing one layer onto the picture below, by itself or mixed with it.
use super::*;

/// One plane of a source, sampled bilinearly. `step` is the number of bytes per pixel.
pub(super) struct Plane<'a> {
    pub(super) data: &'a [u8],
    pub(super) stride: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) step: usize,
}

impl Plane<'_> {
    /// The four pixels around a place, as columns and rows, and how far it is from the first towards the other.
    #[inline]
    pub(super) fn around(&self, [u, v]: [f32; 2]) -> ([usize; 2], [usize; 2], f32, f32) {
        let x = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let y = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        ([x0, x1], [y0, y1], x - x0 as f32, y - y0 as f32)
    }

    pub(super) fn sample(&self, at_uv: [f32; 2], channel: usize) -> u8 {
        let ([x0, x1], [y0, y1], fx, fy) = self.around(at_uv);
        let at = |x: usize, y: usize| self.data[y * self.stride + x * self.step + channel] as f32;
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
        let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
        byte(top + (bottom - top) * fy)
    }

    /// Both channels of an interleaved pair (chroma), sharing the work of finding the four neighbours.
    /// Not rounded to bytes, so it is a little more exact than `sample`.
    pub(super) fn sample_pair(&self, at_uv: [f32; 2]) -> [f32; 2] {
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

/// Pixels of a row mixed in one go: arrays this long are what the compiler turns into vector instructions.
const LANES: usize = 16;

type Lanes = [f32; LANES];

/// What a blended layer is read from.
pub(super) struct Layer<'a> {
    pub(super) luma: &'a Plane<'a>,
    pub(super) chroma: &'a Plane<'a>,
    pub(super) alpha: Option<&'a Plane<'a>>,
    pub(super) p: &'a Placement,
    pub(super) turn: (f32, f32),
    pub(super) exact: bool,
    pub(super) opacity: f32,
    pub(super) colour: Colour,
    pub(super) width: usize,
}

/// (rows, stride) of the luma and of the chroma of one band of the picture below.
pub(super) type Bands<'a> = ((&'a mut [u8], usize), (&'a mut [u8], usize));

/// `LANES` pixels of two rows as read: per pixel, whether the layer covers it, the luma of the picture below
/// and of the layer, and how much of the layer shows; per pixel and for both rows, the two chromas.
struct Strip {
    covered: [[bool; LANES]; 2],
    y: [Lanes; 2],
    up: [Lanes; 2],
    a: [Lanes; 2],
    under: [Lanes; 2],
    over: [Lanes; 2],
}

/// The same pixels mixed: the colour, and the luma to store.
struct Mixed {
    rgb: [[Lanes; 3]; 2],
    y: [[u8; LANES]; 2],
}
impl Layer<'_> {
    pub(super) fn band(&self, first: usize, planes: Bands, mix: impl Fn(f32, f32) -> f32) {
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
        for (j, (rows, uv_row)) in y_rows.chunks_mut(ys * 2).zip(uv_rows.chunks_mut(uvs)).enumerate() {
            let top = (first + j) * 2;
            for from in (0..self.width / 2).step_by(LANES / 2) {
                let blocks = (self.width / 2 - from).min(LANES / 2);
                let strip = self.gather((rows, ys), uv_row, top, from, blocks);
                let mixed = self.mix(&strip, &mix);
                store((rows, ys), uv_row, from, blocks, &strip, &mixed, self.colour);
            }
        }
    }

    /// Reads `blocks` blocks of two by two pixels, of the picture below and of the layer.
    #[inline(always)]
    fn gather(&self, (rows, ys): (&[u8], usize), uv_row: &[u8], top: usize, from: usize, blocks: usize) -> Strip {
        let mut strip = Strip {
            covered: [[false; LANES]; 2],
            y: [[0.0; LANES]; 2],
            up: [[0.0; LANES]; 2],
            a: [[0.0; LANES]; 2],
            under: [[128.0; LANES]; 2],
            over: [[128.0; LANES]; 2],
        };
        for block in 0..blocks {
            let x = from + block;
            let mut first_uv = None;
            for dy in 0..2 {
                for dx in 0..2 {
                    let lane = block * 2 + dx;
                    strip.y[dy][lane] = rows[dy * ys + x * 2 + dx] as f32;
                    let uv = if self.exact {
                        // The position is not needed then, only that the picture is here.
                        Some([0.0; 2])
                    } else {
                        let at = ((x * 2 + dx) as f32 + 0.5, (top + dy) as f32 + 0.5);
                        self.p.sample(at.0, at.1, self.turn)
                    };
                    let Some(uv) = uv else { continue };
                    first_uv = first_uv.or(Some(uv));
                    strip.covered[dy][lane] = true;
                    let read = |plane: &Plane| {
                        if self.exact {
                            plane.data[(top + dy) * plane.stride + x * 2 + dx]
                        } else {
                            plane.sample(uv, 0)
                        }
                    };
                    strip.up[dy][lane] = read(self.luma) as f32;
                    strip.a[dy][lane] = self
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
                strip.under[k][block * 2..][..2].fill(uv_row[x * 2 + k] as f32);
                strip.over[k][block * 2..][..2].fill(pair[k]);
            }
        }
        strip
    }

    /// Mixes the two in RGB, where the blend modes are defined.
    #[inline(always)]
    fn mix(&self, strip: &Strip, mix: &impl Fn(f32, f32) -> f32) -> Mixed {
        let colour = self.colour;
        // The conversion is affine, so a block's shared chroma fixes it up to the luma.
        let affine = |chroma: &[Lanes; 2]| {
            let (mut zero, mut step) = ([[0.0; LANES]; 3], [[0.0; LANES]; 3]);
            for i in 0..LANES {
                let at_zero = to_rgb([0.0, chroma[0][i], chroma[1][i]], colour);
                let at_one = to_rgb([1.0, chroma[0][i], chroma[1][i]], colour);
                for k in 0..3 {
                    (zero[k][i], step[k][i]) = (at_zero[k], at_one[k] - at_zero[k]);
                }
            }
            (zero, step)
        };
        let (below0, below_d) = affine(&strip.under);
        let (above0, above_d) = affine(&strip.over);

        let mut out = Mixed {
            rgb: [[[0.0; LANES]; 3]; 2],
            y: [[0u8; LANES]; 2],
        };
        for dy in 0..2 {
            for i in 0..LANES {
                let below: [f32; 3] =
                    std::array::from_fn(|k| (below0[k][i] + below_d[k][i] * strip.y[dy][i]).clamp(0.0, 1.0));
                let above: [f32; 3] =
                    std::array::from_fn(|k| (above0[k][i] + above_d[k][i] * strip.up[dy][i]).clamp(0.0, 1.0));
                let mixed: [f32; 3] =
                    std::array::from_fn(|k| below[k] + (mix(below[k], above[k]) - below[k]) * strip.a[dy][i]);
                for k in 0..3 {
                    out.rgb[dy][k][i] = if strip.covered[dy][i] { mixed[k] } else { below[k] };
                }
                out.y[dy][i] = byte(from_rgb(mixed, colour)[0]);
            }
        }
        out
    }
}

/// Writes the mixed pixels back where the layer covers the picture below.
#[inline(always)]
fn store(
    (rows, ys): (&mut [u8], usize),
    uv_row: &mut [u8],
    from: usize,
    blocks: usize,
    strip: &Strip,
    mixed: &Mixed,
    colour: Colour,
) {
    for block in 0..blocks {
        let (x, lane) = (from + block, block * 2);
        if !strip.covered.iter().any(|row| row[lane] || row[lane + 1]) {
            continue;
        }
        for dy in 0..2 {
            for dx in 0..2 {
                if strip.covered[dy][lane + dx] {
                    rows[dy * ys + x * 2 + dx] = mixed.y[dy][lane + dx];
                }
            }
        }
        // Chroma is linear in the colour, so the average of four is that of their average.
        let mean = std::array::from_fn(|k| {
            let rgb = &mixed.rgb;
            (rgb[0][k][lane] + rgb[0][k][lane + 1] + rgb[1][k][lane] + rgb[1][k][lane + 1]) / 4.0
        });
        let [_, cb, cr] = from_rgb(mean, colour);
        (uv_row[x * 2], uv_row[x * 2 + 1]) = (byte(cb), byte(cr));
    }
}
/// Draws one plane of one layer, on all cores. `step` is both the bytes per pixel and the subsampling.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_plane(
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
