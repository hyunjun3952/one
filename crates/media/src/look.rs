//! Colour and filters, applied to a decoded picture before it is placed. Preview and export both go
//! through here, so there is no second version of any effect in a shader.
mod filters;
mod lut;

use crate::compose::{byte, cores, from_rgb, parallel_rows, to_rgb, turned, upright_size, weights};
use crate::pool::{Pool, make_room};
use crate::{Colour, Frame};
use anyhow::Result;
use ff::{frame, util::format::Pixel};
use ffmpeg_next as ff;
use filters::{filters, vignette};
pub use lut::Lut;
use one_core::{Key, Look, Mask};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Room for what is worked out on the way to a picture, used again for the next.
#[derive(Default)]
struct Room {
    pool: Option<Pool>,
    bytes: Vec<u8>,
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
fn cut_out(source: &Frame, key: Option<Key>, mask: Option<Mask>) -> Result<Vec<u8>> {
    let (w, h) = (source.nv12.width() as usize, source.nv12.height() as usize);
    let mut alpha = Vec::new();
    make_room(&mut alpha, w * h)?;
    alpha.resize(w * h, 0);
    let key = key.map(|k| {
        let rgb = k.color.map(|v| v as f32 / 255.0);
        let [_, cb, cr] = from_rgb(rgb, source.colour);
        (cb, cr, k.tolerance, k.softness.max(0.001))
    });
    let (chroma, stride) = (source.nv12.data(1), source.nv12.stride(1));
    // The mask is given on the upright picture.
    let (uw, uh) = upright_size((w, h), source.turn);
    let side = uw.min(uh) as f32;
    let shape = |x: usize, y: usize, mut keep: f32| {
        if let Some(m) = mask {
            let decoded = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            let [u, v] = turned(decoded, (4 - source.turn % 4) % 4);
            let [l, t, r, b] = m.area;
            // Distance inside the shape in pixels, negative outside.
            let inside = if m.ellipse {
                let (rx, ry) = ((1.0 - l - r) / 2.0, (1.0 - t - b) / 2.0);
                let (dx, dy) = ((u - l - rx) / rx, (v - t - ry) / ry);
                (1.0 - length(dx, dy)) * (rx * uw as f32).min(ry * uh as f32)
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
        keep
    };
    parallel_rows(&mut alpha, w, |first, rows| {
        // How much of each chroma sample the key keeps: two pixels across share one.
        let mut keeps = vec![1.0; w.div_ceil(2)];
        for (j, line) in rows.chunks_mut(w).enumerate() {
            let y = first + j;
            if let Some((kcb, kcr, tolerance, softness)) = key
                && (j == 0 || y % 2 == 0)
            {
                let pairs = chroma[y / 2 * stride..].as_chunks::<2>().0;
                for (keep, &[cb, cr]) in keeps.iter_mut().zip(pairs) {
                    let far = length(cb as f32 - kcb, cr as f32 - kcr);
                    *keep = ((far / 112.0 - tolerance) / softness).clamp(0.0, 1.0);
                }
            }
            let before = source.alpha.as_ref().map(|alpha| &alpha[y * w..][..w]);
            for (x, a) in line.iter_mut().enumerate() {
                *a = byte(before.map_or(255.0, |b| b[x] as f32) * shape(x, y, keeps[x / 2]));
            }
        }
    });
    Ok(alpha)
}

/// `hypot` takes many times as long, to be right for numbers far from any here.
fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// Takes the cast of the keyed colour off what stays: the rim around a person picks it up from the screen.
/// Hues within some 25 degrees of the key lose it all, further ones less, those past 60 nothing.
fn despill(picture: &mut frame::Video, colour: Colour, key: Key) {
    let [_, cb, cr] = from_rgb(key.color.map(|v| v as f32 / 255.0), colour);
    let far = length(cb - 128.0, cr - 128.0);
    // A grey key has no cast.
    if far < 8.0 {
        return;
    }
    let (kb, kr) = ((cb - 128.0) / far, (cr - 128.0) / far);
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
                let taken = along * ((along / length(b, r) - 0.5) / 0.4).clamp(0.0, 1.0);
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

/// Pixels across graded in one go.
const STRIP: usize = 32;

/// Two rows of `STRIP` pixels graded, before they are rounded. All four numbers of the table are kept in memory, though
/// the last is not used: otherwise the compiler takes them apart and works on one or two at a time, half as quick.
struct Strip([[[f32; 4]; STRIP]; 2]);

impl Strip {
    /// Grades one or two `rows` of luma, which share the chroma `uv`.
    fn look_up<'a>(&mut self, table: &Baked, uv: &[u8], rows: impl Iterator<Item = &'a [u8]> + Clone) {
        // The two luma points last looked up, as a value and a slope.
        let (mut last, mut low, mut slope) = (usize::MAX, [0.0; 4], [0.0; 4]);
        for (x, pair) in uv.as_chunks::<2>().0.iter().enumerate() {
            let ((cb, fb), (cr, fr)) = (cell(pair[0]), cell(pair[1]));
            // The luma axis of the table at the four chroma points around. Of a fixed length, so that no luma needs a
            // check of the bounds.
            let axis = |cb: usize, cr: usize| {
                let axis = table.0[(cr * GRID + cb) * GRID..].first_chunk::<GRID>();
                axis.expect("the table has every point")
            };
            let corners = [
                (axis(cb, cr), (1.0 - fb) * (1.0 - fr)),
                (axis(cb + 1, cr), fb * (1.0 - fr)),
                (axis(cb, cr + 1), (1.0 - fb) * fr),
                (axis(cb + 1, cr + 1), fb * fr),
            ];
            let key = |luma: u8| pair[0] as usize | (pair[1] as usize) << 8 | cell(luma).0 << 16;
            for (values, row) in self.0.iter_mut().zip(rows.clone()) {
                for (value, &luma) in values[x * 2..].iter_mut().zip(&row[x * 2..(x * 2 + 2).min(row.len())]) {
                    let (y, fy) = cell(luma);
                    if key(luma) != last {
                        last = key(luma);
                        (low, slope) = ([0.0; 4], [0.0; 4]);
                        for (axis, weight) in corners {
                            let (a, b) = (axis[y], axis[y + 1]);
                            for i in 0..4 {
                                low[i] += a[i] * weight;
                                slope[i] += (b[i] - a[i]) * weight;
                            }
                        }
                    }
                    *value = std::array::from_fn(|i| low[i] + slope[i] * fy);
                }
            }
        }
    }

    /// Writes the rows graded last: the luma of each pixel, and the mean chroma of each two by two.
    fn store<'a>(&self, uv: &mut [u8], rows: impl Iterator<Item = &'a mut [u8]>) {
        let (mut down, mut across) = (0, 0);
        for (values, row) in self.0.iter().zip(rows) {
            (down, across) = (down + 1, row.len());
            for (out, value) in row.iter_mut().zip(values) {
                *out = byte(value[0]);
            }
        }
        for (x, pair) in uv.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let (mut sum, mut count) = ([0.0; 2], 0.0);
            for values in &self.0[..down] {
                for value in &values[x * 2..(x * 2 + 2).min(across)] {
                    sum = [sum[0] + value[1], sum[1] + value[2]];
                    count += 1.0;
                }
            }
            *pair = [byte(sum[0] / count), byte(sum[1] / count)];
        }
    }
}

/// `from` with the grade applied, written to `to` of the same size: a plane is read where it is and written
/// where it goes, with no copy of the picture first.
fn colour(from: &frame::Video, to: &mut frame::Video, table: &Baked, chroma_to: &mut Vec<u8>) {
    let (w, h) = (from.width() as usize, from.height() as usize);
    let ((ys, uvs), (yt, uvt)) = ((from.stride(0), from.stride(1)), (to.stride(0), to.stride(1)));
    let band = h.div_ceil(2).div_ceil(cores()).max(1);
    // One plane at a time can be borrowed from the frame.
    chroma_to.resize(uvt * h.div_ceil(2), 0);
    let luma_to = &mut to.data_mut(0)[..yt * h];
    let (luma, chroma) = (&from.data(0)[..ys * h], &from.data(1)[..uvs * h.div_ceil(2)]);
    rayon::scope(|scope| {
        let bands = luma_to
            .chunks_mut(yt * 2 * band)
            .zip(chroma_to.chunks_mut(uvt * band))
            .zip(luma.chunks(ys * 2 * band).zip(chroma.chunks(uvs * band)));
        for ((rows_to, uv_to), (rows, uv_from)) in bands {
            scope.spawn(move |_| {
                let mut graded = Strip([[[0.0; 4]; STRIP]; 2]);
                // One chroma row and the (up to) two luma rows it colours.
                let lines = rows_to.chunks_mut(yt * 2).zip(rows.chunks(ys * 2));
                for ((rows_to, rows), (uv_to, uv)) in lines.zip(uv_to.chunks_mut(uvt).zip(uv_from.chunks(uvs))) {
                    let pairs = w.div_ceil(2) * 2;
                    let strips = uv_to[..pairs].chunks_mut(STRIP).zip(uv[..pairs].chunks(STRIP));
                    for (i, (uv_to, uv)) in strips.enumerate() {
                        let from = i * STRIP;
                        let across = from..(from + STRIP).min(w);
                        graded.look_up(table, uv, rows.chunks(ys).map(|row| &row[across.clone()]));
                        graded.store(uv_to, rows_to.chunks_mut(yt).map(|row| &mut row[across.clone()]));
                    }
                }
            });
        }
    });
    to.data_mut(1)[..chroma_to.len()].copy_from_slice(chroma_to);
}

fn grade(source: &Frame, look: &Look, table: Option<&Baked>, room: &mut Room) -> Result<Frame> {
    let Room { pool, bytes } = room;
    let (w, h) = (source.nv12.width(), source.nv12.height());
    // The luma of a picture from the pool: no step works on more at once.
    make_room(bytes, (w as usize).next_multiple_of(64) * h as usize)?;
    let mut despilled = None;
    if let Some(key) = look.key {
        let picture = despilled.insert(Pool::copy(pool, &source.nv12)?);
        despill(picture, source.colour, key);
    }
    let mut nv12 = match table {
        // The grade writes the whole picture: no copy of the source first.
        Some(table) => {
            let mut out = Pool::picture(pool, Pixel::NV12, (w, h))?;
            colour(despilled.as_ref().unwrap_or(&source.nv12), &mut out, table, bytes);
            out
        }
        None => match despilled {
            Some(picture) => picture,
            None => Pool::copy(pool, &source.nv12)?,
        },
    };
    filters(&mut nv12, source.turn, look, bytes);
    if look.vignette > 0.0 {
        vignette(&mut nv12, source.colour.full_range, look.vignette);
    }
    let alpha = if look.key.is_some() || look.mask.is_some() {
        Some(Arc::new(cut_out(source, look.key, look.mask)?))
    } else {
        source.alpha.clone()
    };
    Ok(Frame {
        alpha,
        pts: source.pts,
        nv12,
        colour: source.colour,
        turn: source.turn,
    })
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
    room: Room,
}

impl Grader {
    pub(crate) fn lut(&mut self, path: &Path) -> Result<Arc<Lut>> {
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

    /// `frame` on its way to black (-1) or white (1), as see-through as it was.
    pub(crate) fn veiled(&mut self, frame: &Frame, veil: f32) -> Result<Frame> {
        let luma = match (veil > 0.0, frame.colour.full_range) {
            (true, true) => 255.0,
            (true, false) => 235.0,
            (false, true) => 0.0,
            (false, false) => 16.0,
        };
        let mut nv12 = Pool::copy(&mut self.room.pool, &frame.nv12)?;
        for (plane, full) in [(0, luma), (1, 128.0)] {
            let table: [u8; 256] = std::array::from_fn(|v| byte(v as f32 + (full - v as f32) * veil.abs()));
            let stride = nv12.stride(plane);
            parallel_rows(nv12.data_mut(plane), stride, |_, rows| {
                rows.iter_mut().for_each(|v| *v = table[*v as usize]);
            });
        }
        Ok(Frame {
            pts: frame.pts,
            nv12,
            colour: frame.colour,
            turn: frame.turn,
            alpha: frame.alpha.clone(),
        })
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
        let result = Arc::new(grade(frame, look, table, &mut self.room)?);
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
