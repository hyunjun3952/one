//! Effects that read the pixels around: vignette, blur, mosaic and sharpening.
use crate::compose::{byte, parallel_rows, turned};
use ff::frame;
use ffmpeg_next as ff;
use one_core::Look;

/// Fades towards black from half way to the corners.
pub(super) fn vignette(picture: &mut frame::Video, full: bool, strength: f32) {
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
                            // Never out of range, so without the clamp of `byte`, which would keep this from
                            // being done many samples at a time.
                            *sample = (zero + (*sample as f32 - zero) * keep + 0.5) as i32 as u8;
                        }
                    }
                }
            },
        );
    }
}

/// One plane: `step` interleaved channels, `width` x `height` samples of them.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    pub(super) stride: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) step: usize,
}

/// A rectangle of samples: left, top, right, bottom.
pub(super) type Area = [usize; 4];

/// Mean of `2 * radius + 1` samples along one direction, repeating the plane's edges.
pub(super) fn box_pass(from: &[u8], to: &mut [u8], s: Shape, [l, t, r, b]: Area, radius: usize, vertical: bool) {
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
fn blur(data: &mut [u8], s: Shape, area: Area, radius: usize, across: &mut Vec<u8>) {
    let [l, t, r, b] = area;
    // The vertical pass reads rows around the area.
    let wide = [l, t.saturating_sub(radius), r, (b + radius).min(s.height)];
    // As long as the plane; what it holds outside of what the first pass writes is not read.
    across.resize(across.len().max(data.len()), 0);
    for _ in 0..2 {
        box_pass(data, across, s, wide, radius, false);
        box_pass(across, data, s, area, radius, true);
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
fn sharpen(data: &mut [u8], s: Shape, amount: f32, from: &mut Vec<u8>) {
    from.clear();
    from.extend_from_slice(data);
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

/// `bytes` is room to work in.
pub(super) fn filters(picture: &mut frame::Video, turn: u8, look: &Look, bytes: &mut Vec<u8>) {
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
            blur(data, s, area, ((look.blur * 0.04 * side) as usize / step).max(1), bytes);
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
        sharpen(picture.data_mut(0), s, look.sharpen * 2.0, bytes);
    }
}
