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

    /// `sample` at a strip of places, for each of `STEP` channels: whole bytes still, as numbers.
    #[inline(always)]
    fn sample_strip<const STEP: usize>(&self, [u, v]: &[Lanes; 2]) -> [Lanes; STEP] {
        // The first of two neighbours, and how far the place is from it. At the far edge that is the last but one.
        let along = |at: &Lanes, size: usize| {
            let (mut first, mut part) = ([0.0; LANES], [0.0; LANES]);
            for i in 0..LANES {
                let x = (at[i] * size as f32 - 0.5).clamp(0.0, (size - 1) as f32);
                first[i] = x.trunc().min(size.saturating_sub(2) as f32);
                part[i] = x - first[i];
            }
            (first, part)
        };
        let ((x0, fx), (y0, fy)) = (along(u, self.width), along(v, self.height));
        // A plane one pixel wide or tall is its own neighbour.
        let right = if self.width > 1 { STEP } else { 0 };
        let down = if self.height > 1 { self.stride } else { 0 };
        // By way of 32 bits, which vector instructions convert to.
        let (x0, y0) = (x0.map(|x| x as i32), y0.map(|y| y as i32));
        let mut near = [[[0.0; LANES]; 4]; STEP];
        for i in 0..LANES {
            let at = y0[i] as usize * self.stride + x0[i] as usize * STEP;
            let (top, bottom) = (
                &self.data[at..][..right + STEP],
                &self.data[at + down..][..right + STEP],
            );
            for channel in 0..STEP {
                near[channel][0][i] = top[channel] as f32;
                near[channel][1][i] = top[right + channel] as f32;
                near[channel][2][i] = bottom[channel] as f32;
                near[channel][3][i] = bottom[right + channel] as f32;
            }
        }
        near.map(|[a, b, c, d]| {
            std::array::from_fn(|i| {
                let top = a[i] + (b[i] - a[i]) * fx[i];
                let bottom = c[i] + (d[i] - c[i]) * fx[i];
                (top + (bottom - top) * fy[i] + 0.5).clamp(0.0, 255.0).trunc()
            })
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
    pub(super) fn band(&self, first: usize, ((y_rows, ys), (uv_rows, uvs)): Bands, mix: impl Fn(f32, f32) -> f32) {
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
        if self.exact {
            self.gather_exact((rows, ys), uv_row, top, from, blocks, &mut strip);
            return strip;
        }
        for block in 0..blocks {
            let x = from + block;
            let mut first_uv = None;
            for dy in 0..2 {
                for dx in 0..2 {
                    let lane = block * 2 + dx;
                    strip.y[dy][lane] = rows[dy * ys + x * 2 + dx] as f32;
                    let at = ((x * 2 + dx) as f32 + 0.5, (top + dy) as f32 + 0.5);
                    let Some(uv) = self.p.sample(at.0, at.1, self.turn) else {
                        continue;
                    };
                    first_uv = first_uv.or(Some(uv));
                    strip.covered[dy][lane] = true;
                    strip.up[dy][lane] = self.luma.sample(uv, 0) as f32;
                    strip.a[dy][lane] = self
                        .alpha
                        .map_or(self.opacity, |alpha| self.opacity * alpha.sample(uv, 0) as f32 / 255.0);
                }
            }
            // Nothing of the layer here: the picture below stays as it is.
            let Some(first_uv) = first_uv else { continue };
            // The chroma sample sits in the middle of the block, as the picture's own do.
            let centre = self
                .p
                .sample((x * 2 + 1) as f32, (top + 1) as f32, self.turn)
                .unwrap_or(first_uv);
            let pair = self.chroma.sample_pair(centre);
            for k in 0..2 {
                strip.under[k][block * 2..][..2].fill(uv_row[x * 2 + k] as f32);
                strip.over[k][block * 2..][..2].fill(pair[k]);
            }
        }
        strip
    }

    /// `gather` for a layer that lies on the canvas pixel for pixel: whole runs are read, and nothing is sampled.
    #[inline(always)]
    fn gather_exact(
        &self,
        (rows, ys): (&[u8], usize),
        uv_row: &[u8],
        top: usize,
        from: usize,
        blocks: usize,
        strip: &mut Strip,
    ) {
        let run = from * 2..(from + blocks) * 2;
        let read = |to: &mut Lanes, from: &[u8]| to.iter_mut().zip(from).for_each(|(to, &v)| *to = v as f32);
        for dy in 0..2 {
            strip.covered[dy][..blocks * 2].fill(true);
            read(&mut strip.y[dy], &rows[dy * ys..][run.clone()]);
            let at = |plane: &Plane| (top + dy) * plane.stride;
            read(&mut strip.up[dy], &self.luma.data[at(self.luma)..][run.clone()]);
            match self.alpha {
                Some(alpha) => {
                    read(&mut strip.a[dy], &alpha.data[at(alpha)..][run.clone()]);
                    strip.a[dy].iter_mut().for_each(|a| *a = self.opacity * *a / 255.0);
                }
                None => strip.a[dy] = [self.opacity; LANES],
            }
        }
        let over = &self.chroma.data[top / 2 * self.chroma.stride..][run.clone()];
        for (to, from) in [(&mut strip.under, &uv_row[run]), (&mut strip.over, over)] {
            for (i, pair) in from.as_chunks::<2>().0.iter().enumerate() {
                for k in 0..2 {
                    to[k][i * 2..][..2].fill(pair[k] as f32);
                }
            }
        }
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
#[expect(
    clippy::too_many_arguments,
    reason = "one call for each plane, all of it the plane's own"
)]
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
    if alpha.is_none() && p.angle == 0.0 && p.turn == 0 {
        return move_plane(out, stride, size, from, p, opacity);
    }
    match step {
        1 => turn_plane::<1>(out, stride, size, from, p, opacity, alpha),
        _ => turn_plane::<2>(out, stride, size, from, p, opacity, alpha),
    }
}

/// `draw_plane` for a layer that lies any way: every pixel is sampled by itself, a strip at a time.
fn turn_plane<const STEP: usize>(
    out: &mut [u8],
    stride: usize,
    size: (usize, usize),
    from: &Plane,
    p: &Placement,
    opacity: f32,
    alpha: Option<&Plane>,
) {
    let turn = p.angle.sin_cos();
    parallel_rows(&mut out[..stride * size.1], stride, |first, rows| {
        for (j, line) in rows.chunks_mut(stride).enumerate() {
            // The centre of this output sample, in luma pixels.
            let y = ((first + j) as f32 + 0.5) * STEP as f32;
            for (strip, pixels) in line[..size.0 * STEP].chunks_mut(LANES * STEP).enumerate() {
                let mut at = [[0.0; LANES]; 2];
                // How much of the layer shows, 0 where it does not reach.
                let mut weight = [0.0; LANES];
                for i in 0..LANES {
                    let x = ((strip * LANES + i) as f32 + 0.5) * STEP as f32;
                    let (uv, covered) = p.locate(x, y, turn);
                    ([at[0][i], at[1][i]], weight[i]) = (uv, if covered { opacity.min(1.0) } else { 0.0 });
                }
                // Apart from the loop above, which is made of vector instructions without it.
                if p.turn != 0 {
                    for i in 0..LANES {
                        [at[0][i], at[1][i]] = p.decoded([at[0][i], at[1][i]]);
                    }
                }
                if weight == [0.0; LANES] {
                    continue;
                }
                if let Some(alpha) = alpha {
                    let [alpha] = alpha.sample_strip::<1>(&at);
                    for i in 0..LANES {
                        weight[i] = weight[i] * alpha[i] / 255.0;
                    }
                }
                let new = from.sample_strip::<STEP>(&at);
                for (i, pixel) in pixels.as_chunks_mut::<STEP>().0.iter_mut().enumerate() {
                    for channel in 0..STEP {
                        let old = pixel[channel] as f32;
                        pixel[channel] = byte(old + (new[channel][i] - old) * weight[i]);
                    }
                }
            }
        }
    });
}

/// `draw_plane` for an opaque picture that is not turned: every row reads the same columns.
fn move_plane(out: &mut [u8], stride: usize, size: (usize, usize), from: &Plane, p: &Placement, opacity: f32) {
    let step = from.step;
    let [l, t, r, b] = p.crop;
    let place = |at: usize| (at as f32 + 0.5) * step as f32;
    // A row through the middle and a column through the middle, each cut only at its own two ends.
    let (across, down) = (
        Placement {
            crop: [l, 0.0, r, 0.0],
            ..*p
        },
        Placement {
            crop: [0.0, t, 0.0, b],
            ..*p
        },
    );
    let turn = (0.0, 1.0);
    let columns: Vec<_> = (0..size.0)
        .map(|x| {
            let uv = across.sample(place(x), p.centre[1], turn)?;
            let ([x0, x1], _, fx, _) = from.around(uv);
            Some((x0 * step, x1 * step, fx))
        })
        .collect();
    let left = columns.iter().position(Option::is_some).unwrap_or(0) * step;
    let columns: Vec<_> = columns.into_iter().flatten().collect();
    parallel_rows(&mut out[..stride * size.1], stride, |first, rows| {
        for (j, line) in rows.chunks_mut(stride).enumerate() {
            let Some(uv) = down.sample(p.centre[0], place(first + j), turn) else {
                continue;
            };
            let (_, [y0, y1], _, fy) = from.around(uv);
            let [above, below] = [y0, y1].map(|y| &from.data[y * from.stride..][..from.width * step]);
            for (pixel, &(x0, x1, fx)) in line[left..].chunks_mut(step).zip(&columns) {
                for (channel, out) in pixel.iter_mut().enumerate() {
                    let at = |row: &[u8], x: usize| row[x + channel] as f32;
                    let top = at(above, x0) + (at(above, x1) - at(above, x0)) * fx;
                    let bottom = at(below, x0) + (at(below, x1) - at(below, x0)) * fx;
                    let new = byte(top + (bottom - top) * fy);
                    *out = if opacity < 1.0 {
                        byte(*out as f32 + (new as f32 - *out as f32) * opacity)
                    } else {
                        new
                    };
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
