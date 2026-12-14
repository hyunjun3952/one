//! Turns a moment of the timeline into things to draw. Export, preview and the saved frame all go
//! through here; they differ only in how a file's pictures are decoded.
use crate::matte::Mattes;
use crate::{Canvas, Frame, Grader, Item, Subtitles, compose};
use anyhow::{Context as _, Result};
use one_core::{Generated, Look, Media, Project, Time, Title, Transform};
use std::collections::HashMap;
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
    /// By slot: the canvas of a nested sequence.
    canvases: HashMap<usize, Canvas>,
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

/// The matrix and range of a canvas holding made-up pictures.
fn colours(size: (u32, u32)) -> (bool, bool) {
    (size.1 >= 720, false)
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
        self.collect(project, t, fetch, &mut 0)
    }

    /// Draws the items on the canvas, black behind.
    pub fn compose(&mut self, canvas: &mut Canvas, items: &[Item]) -> Result<ffmpeg_next::frame::Video> {
        Ok(canvas.compose_items(items, &mut self.grader, false)?.0)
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
                    let mut look = layer.look.clone();
                    let [l, t, r, b] = look.area;
                    let (x, y, scale) = (layer.transform.x, layer.transform.y, layer.transform.scale);
                    // How much each side of the area moves out as it grows around its middle.
                    let wider = (scale - 1.0) * (1.0 - l - r) / 2.0;
                    let taller = (scale - 1.0) * (1.0 - t - b) / 2.0;
                    look.area = [l + x - wider, t + y - taller, r - x - wider, b - y - taller];
                    items.push(Item::Adjust {
                        look: Box::new(look),
                        opacity: layer.opacity,
                        angle: layer.transform.rotate.to_radians(),
                        slot: mine,
                    });
                    continue;
                }
                Some(Generated::Title(title)) => Some(self.title(mine, title, project.size)?),
                Some(Generated::Sequence(inner)) => {
                    // `source` aims half a frame in, and so does the sequence's own `layers`.
                    let at = (layer.source - project.rate.frame_time(1) / 2).max(0);
                    let below = self.collect(inner, at, fetch, slot)?;
                    let (bt709, full) = colours(inner.size);
                    let size = smaller(inner.size, self.divide);
                    let canvas = self
                        .canvases
                        .entry(mine)
                        .or_insert_with(|| Canvas::new(size, bt709, full));
                    if canvas.size() != size {
                        *canvas = Canvas::new(size, bt709, full);
                    }
                    let (nv12, alpha) = canvas.compose_items(&below, &mut self.grader, true)?;
                    Some(Arc::new(Frame {
                        pts: at,
                        nv12,
                        bt709,
                        full_range: full,
                        turn: 0,
                        alpha,
                    }))
                }
            };
            let Some(frame) = frame else { continue };
            let frame = match media.matte.as_ref().filter(|_| layer.look.matte) {
                Some(matte) => self.mattes.apply(mine, frame.clone(), &matte.path).unwrap_or_else(|e| {
                    self.problems.push(format!("{e:#}"));
                    frame
                }),
                None => frame,
            };
            let frame = self.look(mine, frame, layer.look)?;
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
        let (w, h) = (size.0 as usize, size.1 as usize);
        let (bt709, full) = colours(size);
        let mut nv12 = compose::blank(size.0, size.1, full);
        let mut alpha = vec![0; w * h];
        if let Some(b) = self.text.bitmap(&title.text, &title.style, size)? {
            // Colour everywhere under the bitmap, so that the edges of letters do not fade to black.
            Canvas::new(size, bt709, full).stamp(&mut nv12, &b);
            let across = (-b.x).max(0) as usize..b.width.min((w as i32 - b.x).max(0) as usize);
            for y in (-b.y).max(0) as usize..b.height.min((h as i32 - b.y).max(0) as usize) {
                for x in across.clone() {
                    let at = (b.y + y as i32) as usize * w + (b.x + x as i32) as usize;
                    alpha[at] = b.rgba[(y * b.width + x) * 4 + 3];
                }
            }
        }
        let frame = Arc::new(Frame {
            pts: 0,
            nv12,
            bt709,
            full_range: full,
            turn: 0,
            alpha: Some(alpha),
        });
        self.titles.insert(slot, (title.clone(), size, frame.clone()));
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use one_core::{Look, SECOND};

    fn nothing() -> impl FnMut(usize, &Media, Time) -> Result<Option<Arc<Frame>>> {
        |_, _, _| panic!("no file to decode")
    }

    fn brightness(project: &Project, renderer: &mut Renderer) -> (u8, usize) {
        let items = renderer.items(project, SECOND / 2, &mut nothing()).unwrap();
        let mut canvas = Canvas::new(project.size, true, false);
        let out = renderer.compose(&mut canvas, &items).unwrap();
        let stride = out.stride(0);
        let rows = out.data(0).chunks(stride).take(project.size.1 as usize);
        let pixels: Vec<u8> = rows.flat_map(|r| r[..project.size.0 as usize].to_vec()).collect();
        let max = *pixels.iter().max().unwrap();
        (max, pixels.iter().filter(|&&p| p > 100).count())
    }

    #[test]
    fn a_title_is_drawn_over_black_and_an_adjustment_darkens_it() {
        let mut p = Project::default();
        p.size = (640, 360);
        p.add_title(0, SECOND, Title::default()).unwrap();
        let mut r = Renderer::default();
        let (max, lit) = brightness(&p, &mut r);
        assert!(max > 220 && lit > 200, "{max} {lit}");
        let adjust = p.add_adjustment(0, SECOND).unwrap();
        p.set_look(
            adjust,
            Look {
                exposure: -3.0,
                ..Look::default()
            },
        );
        assert!(brightness(&p, &mut r).0 < 120);
    }

    #[test]
    fn moving_an_adjustment_moves_where_its_blur_goes() {
        let mut p = Project::default();
        let adjust = p.add_adjustment(0, SECOND).unwrap();
        p.set_look(
            adjust,
            Look {
                mosaic: 0.5,
                area: [0.1, 0.2, 0.6, 0.5],
                ..Look::default()
            },
        );
        p.set_transform(
            adjust,
            Transform {
                x: 0.2,
                y: -0.1,
                ..Transform::default()
            },
        );
        let items = Renderer::default().items(&p, SECOND / 2, &mut nothing()).unwrap();
        let Item::Adjust { look, .. } = &items[0] else { panic!() };
        let want = [0.3, 0.1, 0.4, 0.6];
        assert!(
            look.area.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6),
            "{:?}",
            look.area
        );
    }

    #[test]
    fn a_nested_title_looks_the_same_and_leaves_the_rest_see_through() {
        let mut p = Project::default();
        p.size = (640, 360);
        let title = p.add_title(0, SECOND, Title::default()).unwrap();
        let mut r = Renderer::default();
        let direct = brightness(&p, &mut r);
        p.nest(&[title]).unwrap();
        let nested = brightness(&p, &mut r);
        assert!(direct.1.abs_diff(nested.1) * 20 < direct.1, "{direct:?} {nested:?}");
        let items = r.items(&p, SECOND / 2, &mut nothing()).unwrap();
        let Item::Picture { frame, .. } = &items[0] else {
            panic!()
        };
        assert_eq!(frame.alpha.as_ref().unwrap()[0], 0);
        assert!(plain(&items).is_none());
    }
}
