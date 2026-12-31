//! Turns a moment of the timeline into things to draw. Export, preview and the saved frame all go
//! through here; they differ only in how a file's pictures are decoded.
use crate::matte::Mattes;
use crate::pool::filled;
use crate::{Bitmap, Canvas, Colour, Frame, Grader, Item, Subtitles, compose};
use anyhow::{Context as _, Result};
use one_core::{Generated, Look, Media, Project, Time, Title, Transform};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Decodes the picture of a file at a source time. `slot` tells layers apart. None leaves the layer out.
pub type Fetch<'a> = dyn FnMut(usize, &Media, Time) -> Result<Option<Arc<Frame>>> + 'a;

/// A drawn title and what it was drawn from.
type Drawn = (Title, (u32, u32), Arc<Frame>);

#[derive(Default)]
pub struct Renderer {
    grader: Grader,
    mattes: Mattes,
    text: Subtitles,
    /// By slot: the last title drawn there.
    titles: HashMap<usize, Drawn>,
    /// By slot: the canvas of a nested sequence and the colours it was made for.
    canvases: HashMap<usize, (Canvas, Colour)>,
    /// The slots of titles, nested sequences and mattes in the call to `items` under way.
    used: [HashSet<usize>; 3],
    /// Nested sequences are composed at their size divided by this: playback trades detail for speed.
    pub divide: u32,
    /// Looks that could only be applied in part, for instance with a missing LUT.
    pub problems: Vec<String>,
}

/// A canvas size divided for playback. Both sides stay even.
pub fn smaller(size: (u32, u32), divide: u32) -> (u32, u32) {
    let side = |v: u32| if divide > 1 { (v / divide).max(2) & !1 } else { v };
    (side(size.0), side(size.1))
}

/// Pictures that can go straight to the GPU: nothing that needs the pixels below.
pub fn plain(items: &[Item]) -> Option<Vec<(Arc<Frame>, Transform, f32)>> {
    items
        .iter()
        .map(|item| match item {
            Item::Picture {
                frame,
                transform,
                opacity,
                blend: one_core::Blend::Normal,
            } if frame.alpha.is_none() => Some((frame.clone(), *transform, *opacity)),
            _ => None,
        })
        .collect()
}

impl Renderer {
    /// What shows at `t`, bottom first, with looks applied.
    pub fn items(&mut self, project: &Project, t: Time, fetch: &mut Fetch) -> Result<Vec<Item>> {
        let mut slots = 0;
        self.used.iter_mut().for_each(HashSet::clear);
        let items = self.collect(project, t, fetch, &mut slots)?;
        // The layers gone, or now of another kind, and what was kept for them with them: a 4K layer holds its
        // source and graded pictures, a nested sequence its canvas. Every layer has a look.
        let [titles, canvases, mattes] = &self.used;
        self.titles.retain(|slot, _| titles.contains(slot));
        self.canvases.retain(|slot, _| canvases.contains(slot));
        self.mattes.keep(|slot| mattes.contains(&slot));
        self.grader.keep_slots(slots);
        Ok(items)
    }

    /// Draws the items on the canvas, black behind.
    pub fn compose(&mut self, canvas: &mut Canvas, items: &[Item]) -> Result<ffmpeg_next::frame::Video> {
        Ok(canvas.compose_items(items, &mut self.grader, false)?.0)
    }

    /// Draws the items over nothing, with the opacity of what comes out, in YUVA420P.
    pub(crate) fn compose_clear(&mut self, canvas: &mut Canvas, items: &[Item]) -> Result<ffmpeg_next::frame::Video> {
        let (nv12, cover) = canvas.compose_items(items, &mut self.grader, true)?;
        compose::with_alpha(&nv12, &cover.context("no opacity")?)
    }

    fn collect(&mut self, project: &Project, t: Time, fetch: &mut Fetch, slot: &mut usize) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for layer in project.layers(t) {
            let media = project.media(layer.clip.media).context("clip without media")?;
            let mine = *slot;
            *slot += 1;
            let frame = match &media.generated {
                None => fetch(mine, media, layer.source)?,
                Some(Generated::Adjustment) => {
                    // Its position, size and rotation say where the blur and mosaic go, which is what
                    // tracking animates.
                    let mut look = Look::clone(&layer.look);
                    let [l, t, r, b] = look.area;
                    let (x, y, scale) = (layer.transform.x, layer.transform.y, layer.transform.scale);
                    // How much each side of the area moves out as it grows around its middle.
                    let wider = (scale - 1.0) * (1.0 - l - r) / 2.0;
                    let taller = (scale - 1.0) * (1.0 - t - b) / 2.0;
                    look.area = [l + x - wider, t + y - taller, r - x - wider, b - y - taller];
                    // As for a clip: without its LUT the rest of the look still shows.
                    if let Some(path) = look.lut.as_deref()
                        && let Err(e) = self.grader.lut(path)
                    {
                        self.problems.push(format!("{e:#}"));
                        look.lut = None;
                    }
                    items.push(Item::Adjust {
                        look: Box::new(look),
                        opacity: layer.opacity,
                        angle: layer.transform.rotate.to_radians(),
                        slot: mine,
                    });
                    continue;
                }
                Some(Generated::Title(title)) => {
                    self.used[0].insert(mine);
                    Some(self.title(mine, title, project.size)?)
                }
                Some(Generated::Sequence(inner)) => {
                    let at = project.sequence_time(layer.source);
                    let below = self.collect(inner, at, fetch, slot)?;
                    let colour = Colour::usual(inner.size.1);
                    let size = smaller(inner.size, self.divide);
                    self.used[1].insert(mine);
                    let made = || (Canvas::new(size, colour), colour);
                    let kept = self.canvases.entry(mine).or_insert_with(made);
                    if (kept.0.size(), kept.1) != (size, colour) {
                        *kept = made();
                    }
                    let canvas = &mut kept.0;
                    canvas.draft = self.divide > 1;
                    let (nv12, alpha) = canvas.compose_items(&below, &mut self.grader, true)?;
                    Some(Arc::new(Frame {
                        pts: at,
                        nv12,
                        colour,
                        turn: 0,
                        alpha: alpha.map(Arc::new),
                    }))
                }
            };
            let Some(frame) = frame else { continue };
            let frame = match media.matte.as_ref().filter(|_| layer.look.matte) {
                Some(matte) => {
                    self.used[2].insert(mine);
                    self.mattes.apply(mine, frame.clone(), &matte.path).unwrap_or_else(|e| {
                        self.problems.push(format!("{e:#}"));
                        frame
                    })
                }
                None => frame,
            };
            let mut frame = self.look(mine, frame, &layer.look)?;
            if layer.veil != 0.0 {
                frame = Arc::new(self.grader.veiled(&frame, layer.veil)?);
            }
            items.push(Item::Picture {
                frame,
                transform: layer.transform,
                opacity: layer.opacity,
                blend: layer.blend,
            });
        }
        Ok(items)
    }

    fn look(&mut self, slot: usize, frame: Arc<Frame>, look: &Look) -> Result<Arc<Frame>> {
        match self.grader.apply(slot, &frame, look) {
            Ok(done) => Ok(done),
            // The rest of the look still shows.
            Err(e) => {
                self.problems.push(format!("{e:#}"));
                let rest = Look {
                    lut: None,
                    ..look.clone()
                };
                self.grader.apply(slot, &frame, &rest)
            }
        }
    }

    /// The text of a title on an otherwise see-through picture of the canvas size.
    fn title(&mut self, slot: usize, title: &Title, size: (u32, u32)) -> Result<Arc<Frame>> {
        if let Some((_, _, frame)) = self.titles.get(&slot).filter(|d| d.0 == *title && d.1 == size) {
            return Ok(frame.clone());
        }
        let text = self.text.bitmap(&title.text, &title.style, size)?;
        let frame = Arc::new(lettering(text.as_deref(), size)?);
        self.titles.insert(slot, (title.clone(), size, frame.clone()));
        Ok(frame)
    }
}

/// Drawn text on an otherwise see-through picture of the canvas size.
pub(crate) fn lettering(text: Option<&Bitmap>, size: (u32, u32)) -> Result<Frame> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let colour = Colour::usual(size.1);
    let mut nv12 = compose::blank(size.0, size.1, colour.full_range)?;
    let mut alpha = filled(w * h)?;
    if let Some(b) = text {
        // Colour everywhere under the bitmap, so that the edges of letters do not fade to black.
        Canvas::new(size, colour).stamp(&mut nv12, b);
        let across = (-b.x).max(0) as usize..b.width.min((w as i32 - b.x).max(0) as usize);
        for y in (-b.y).max(0) as usize..b.height.min((h as i32 - b.y).max(0) as usize) {
            for x in across.clone() {
                let at = (b.y + y as i32) as usize * w + (b.x + x as i32) as usize;
                alpha[at] = b.rgba[(y * b.width + x) * 4 + 3];
            }
        }
    }
    Ok(Frame {
        pts: 0,
        nv12,
        colour,
        turn: 0,
        alpha: Some(Arc::new(alpha)),
    })
}

#[cfg(test)]
#[path = "tests/render.rs"]
mod tests;
