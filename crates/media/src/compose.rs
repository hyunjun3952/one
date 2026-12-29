//! Puts pictures on the output canvas. The export draws here on the CPU; the preview draws the same
//! [`Placement`] on the GPU.
mod blend;
mod colour;
mod scale;

use crate::pool::{Pool, filled, is_own, share};
use crate::{Bitmap, Colour, Frame, Grader};
use anyhow::{Result, ensure};
use blend::*;
use colour::recolour;
pub use colour::rgb;
pub(crate) use colour::{byte, from_rgb, to_rgb, weights};
use ff::{ffi, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Blend, Look, Transform};
use rayon::prelude::*;
pub(crate) use scale::Scaler;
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
    let (w, h) = upright_size(source, turn);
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
    fn sample(&self, x: f32, y: f32, turn: (f32, f32)) -> Option<[f32; 2]> {
        let (uv, covered) = self.locate(x, y, turn);
        covered.then(|| self.decoded(uv))
    }

    /// The position in the upright picture (0..1), and whether the picture covers it. Without a branch, for strips.
    #[inline(always)]
    fn locate(&self, x: f32, y: f32, (sin, cos): (f32, f32)) -> ([f32; 2], bool) {
        let (dx, dy) = (x - self.centre[0], y - self.centre[1]);
        let u = (dx * cos + dy * sin) / self.size[0] + 0.5;
        let v = (dy * cos - dx * sin) / self.size[1] + 0.5;
        let [l, t, r, b] = self.crop;
        let covered = (u >= l) & (u < 1.0 - r) & (v >= t) & (v < 1.0 - b);
        ([u, v], covered)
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

/// The width and height of a picture of `size` after `turn` quarter turns.
pub(crate) fn upright_size<T>((w, h): (T, T), turn: u8) -> (T, T) {
    if turn % 2 == 1 { (h, w) } else { (w, h) }
}

#[expect(clippy::disallowed_methods, reason = "the one place that asks")]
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

/// Changes every pixel of a plane `width` wide, on all cores.
pub(crate) fn each_pixel(plane: &mut [u8], width: usize, change: impl Fn(usize, usize, &mut u8) + Sync) {
    parallel_rows(plane, width, |first, rows| {
        for (j, line) in rows.chunks_mut(width).enumerate() {
            for (x, value) in line.iter_mut().enumerate() {
                change(x, first + j, value);
            }
        }
    });
}

pub fn blank(width: u32, height: u32, full_range: bool) -> Result<frame::Video> {
    let mut f = Pool::picture(&mut None, Pixel::NV12, (width, height))?;
    blacken(&mut f, full_range);
    Ok(f)
}

fn blacken(f: &mut frame::Video, full_range: bool) {
    f.data_mut(0).fill(if full_range { 0 } else { 16 });
    f.data_mut(1).fill(128);
}

/// An NV12 picture with the opacity of every pixel, as YUVA420P.
pub(crate) fn with_alpha(nv12: &frame::Video, alpha: &[u8]) -> Result<frame::Video> {
    let (w, h) = (nv12.width() as usize, nv12.height() as usize);
    let mut out = Pool::picture(&mut None, Pixel::YUVA420P, (nv12.width(), nv12.height()))?;
    // Blue and red take turns in the second plane of NV12.
    for (plane, from, stride, step, (w, h)) in [
        (0, nv12.data(0), nv12.stride(0), 1, (w, h)),
        (1, nv12.data(1), nv12.stride(1), 2, (w / 2, h / 2)),
        (2, &nv12.data(1)[1..], nv12.stride(1), 2, (w / 2, h / 2)),
        (3, alpha, w, 1, (w, h)),
    ] {
        let to = out.stride(plane);
        for (line, from) in out.data_mut(plane).chunks_mut(to).zip(from.chunks(stride)).take(h) {
            for (value, &new) in line[..w].iter_mut().zip(from.iter().step_by(step)) {
                *value = new;
            }
        }
    }
    Ok(out)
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

/// The colour of what `items` make on a canvas `height` tall: that of the bottom picture.
pub fn colours(items: &[Item], height: u32) -> Colour {
    let bottom = items.iter().find_map(|i| match i {
        Item::Picture { frame, .. } => Some(frame.colour),
        Item::Adjust { .. } => None,
    });
    bottom.unwrap_or_else(|| Colour::usual(height))
}

/// `frame` upright and no larger than `max`, as RGB: its width, height and pixels. `draft` trades some
/// exactness for time.
pub fn shrunk(frame: &Frame, max: (u32, u32), draft: bool) -> Result<(u32, u32, Vec<u8>)> {
    let size = upright_size((frame.nv12.width(), frame.nv12.height()), frame.turn);
    let (_, _, width, height) = crate::fit(size, max);
    let mut canvas = Canvas::new((width, height), frame.colour);
    canvas.draft = draft;
    let small = canvas.compose(&[(frame, Default::default(), 1.0)])?;
    Ok((width, height, crate::rgb(&small, frame.colour)))
}

/// An output picture of one size and colour description.
pub struct Canvas {
    size: (u32, u32),
    colour: Colour,
    /// With whether it was made for a draft, which scales more roughly.
    scaler: Option<(bool, Scaler)>,
    /// Playback: a faster filter when scaling down, which bicubic spends 4 ms of a 1080p60 frame on.
    pub draft: bool,
    /// The memory of the pictures drawn on, and of layers whose colours are converted.
    pools: [Option<Pool>; 2],
    /// Room for the chroma of a blended picture.
    chroma: Vec<u8>,
}

impl Canvas {
    pub fn new(size: (u32, u32), colour: Colour) -> Self {
        Self {
            size,
            colour,
            scaler: None,
            draft: false,
            pools: [None, None],
            chroma: Vec::new(),
        }
    }

    fn black(&mut self) -> Result<frame::Video> {
        let mut out = Pool::picture(&mut self.pools[0], Pixel::NV12, self.size)?;
        blacken(&mut out, self.colour.full_range);
        Ok(out)
    }

    /// Before `out` is drawn on: it may be a layer's own picture, which others hold.
    fn own(&mut self, out: &mut frame::Video) -> Result<()> {
        if !is_own(out) {
            *out = Pool::copy(&mut self.pools[0], out)?;
        }
        Ok(())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The layers drawn bottom first over black. The result may share its memory with a layer: it is to be read only.
    pub fn compose(&mut self, layers: &[(&Frame, Transform, f32)]) -> Result<frame::Video> {
        let mut out = self.black()?;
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
        let mut out = self.black()?;
        let mut cover = transparent.then(|| filled(w * h)).transpose()?;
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
            self.own(&mut out)?;
            self.remove_black_behind(&mut out, cover);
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
        let picture = if source.colour == self.colour {
            &source.nv12
        } else {
            converted = recolour(&mut self.pools[1], &source.nv12, source.colour, self.colour)?;
            &converted
        };
        let from = (picture.width(), picture.height());
        let plain = source.alpha.is_none() && blend == Blend::Normal && source.turn == 0;
        if plain && transform == Transform::default() && opacity >= 1.0 {
            if let Some(cover) = cover {
                let (x, y, w, h) = crate::fit(from, self.size);
                let rows = cover.chunks_mut(self.size.0 as usize).skip(y as usize);
                rows.take(h as usize)
                    .for_each(|row| row[x as usize..][..w as usize].fill(255));
            }
            return self.letterbox(out, picture, from);
        }
        self.own(out)?;
        let p = place(from, source.turn, self.size, &transform);
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let planes = [(0, 1), (1, 2)].map(|(index, step)| Plane {
            data: picture.data(index),
            stride: picture.stride(index),
            width: from.0.div_ceil(step as u32) as usize,
            height: from.1.div_ceil(step as u32) as usize,
            step,
        });
        let alpha = source.alpha.as_ref().map(|data| Plane {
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
        &mut self,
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
            colour: self.colour,
            width: w,
        };
        // One plane at a time can be borrowed from the frame.
        let mut uv_out = std::mem::take(&mut self.chroma);
        uv_out.clear();
        uv_out.extend_from_slice(&out.data(1)[..uvs * (h / 2)]);
        let y_out = &mut out.data_mut(0)[..ys * h];
        let band = (h / 2).div_ceil(cores()).max(1);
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
        self.chroma = uv_out;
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
            colour: self.colour,
            turn: 0,
            alpha: None,
        });
        let graded = if angle != 0.0 && (look.blur > 0.0 || look.mosaic > 0.0) {
            self.turned_area(&below, grader, slot, look, angle)?
        } else {
            grader.apply(slot, &below, look)?
        };
        let mut result = share(&below.nv12)?;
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
        let filtered = grader.apply(slot + crate::look::SECOND_SLOT, below, &boxed)?;
        let mut inside = vec![0; self.size.0 as usize * self.size.1 as usize];
        each_pixel(&mut inside, self.size.0 as usize, |x, y, inside| {
            let (x, y) = (x as f32 + 0.5 - middle[0], y as f32 + 0.5 - middle[1]);
            let (u, v) = (x * cos + y * sin, y * cos - x * sin);
            if u.abs() <= half[0] && v.abs() <= half[1] {
                *inside = 255;
            }
        });
        let over = Frame {
            pts: filtered.pts,
            nv12: share(&filtered.nv12)?,
            colour: self.colour,
            turn: 0,
            alpha: Some(Arc::new(inside)),
        };
        let mut result = share(&colour.nv12)?;
        self.draw(&mut result, None, &over, Transform::default(), 1.0, Blend::Normal)?;
        Ok(Arc::new(Frame {
            pts: 0,
            nv12: result,
            colour: self.colour,
            turn: 0,
            // Where the look applies at all is still the adjustment's mask and key, as without a turn.
            alpha: colour.alpha.clone(),
        }))
    }

    /// Takes the black behind out of the colours, which the coverage now stands for.
    fn remove_black_behind(&self, out: &mut frame::Video, cover: &[u8]) {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let black = if self.colour.full_range { 0.0 } else { 16.0 };
        let stride = out.stride(0);
        parallel_rows(&mut out.data_mut(0)[..stride * h], stride, |first, rows| {
            for (line, cover) in rows.chunks_mut(stride).zip(cover[first * w..].chunks(w)) {
                for (p, &a) in line.iter_mut().zip(cover) {
                    if a > 0 && a < 255 {
                        *p = byte(black + (*p as f32 - black) * 255.0 / a as f32);
                    }
                }
            }
        });
        let stride = out.stride(1);
        parallel_rows(&mut out.data_mut(1)[..stride * (h / 2)], stride, |first, rows| {
            for (line, cover) in rows.chunks_mut(stride).zip(cover[first * 2 * w..].chunks(w * 2)) {
                for (x, pair) in line.chunks_mut(2).take(w / 2).enumerate() {
                    let at = x * 2;
                    let a: u32 = [at, at + 1, at + w, at + w + 1].iter().map(|&i| cover[i] as u32).sum();
                    if a > 0 && a < 255 * 4 {
                        for p in pair {
                            *p = byte(128.0 + (*p as f32 - 128.0) * 1020.0 / a as f32);
                        }
                    }
                }
            }
        });
    }

    /// Draws a bitmap over a composed picture, clipped to it.
    pub(crate) fn overlay(&mut self, out: &mut frame::Video, b: &Bitmap) -> Result<()> {
        self.own(out)?;
        self.paint(out, b);
        Ok(())
    }

    fn paint(&self, out: &mut frame::Video, b: &Bitmap) {
        let (w, h) = (out.width() as i32, out.height() as i32);
        let colour = self.colour;
        // Colour and opacity of the bitmap at a canvas position.
        let at = |x: i32, y: i32| {
            let (bx, by) = (x - b.x, y - b.y);
            if bx < 0 || by < 0 || bx >= b.width as i32 || by >= b.height as i32 {
                return ([0.0; 3], 0.0);
            }
            let p = &b.rgba[(by as usize * b.width + bx as usize) * 4..][..4];
            let rgb = [p[0], p[1], p[2]].map(|v| v as f32 / 255.0);
            (from_rgb(rgb, colour), p[3] as f32 / 255.0)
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
        self.paint(out, &solid);
    }

    /// The common case, a picture that only needs fitting: swscale, or a plain copy at the same size.
    fn letterbox(&mut self, out: &mut frame::Video, picture: &frame::Video, from: (u32, u32)) -> Result<()> {
        let (x, y, w, h) = crate::fit(from, self.size);
        let scaled;
        let source = if from == (w, h) {
            // Nothing to change and nothing left of what is below: the picture itself.
            if from == self.size {
                *out = share(picture)?;
                return Ok(());
            }
            picture
        } else {
            if self
                .scaler
                .as_ref()
                .is_none_or(|(draft, s)| (*draft, s.from, s.to) != (self.draft, from, (w, h)))
            {
                let filter = if self.draft {
                    software::scaling::Flags::BILINEAR
                } else {
                    software::scaling::Flags::BICUBIC
                };
                self.scaler = Some((self.draft, Scaler::new(from, (w, h), filter)?));
            }
            scaled = self.scaler.as_mut().unwrap().1.run(picture)?;
            if (w, h) == self.size {
                *out = share(&scaled)?;
                return Ok(());
            }
            &scaled
        };
        self.own(out)?;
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
#[path = "tests/compose.rs"]
mod tests;
