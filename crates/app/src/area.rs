//! The box of the selected clip on the preview, around its picture or around its blur and mosaic area: dragged to move
//! it, pulled at a corner to size it.
use crate::App;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, vec2};
use one_core::{Generated, TrackKind, Transform};

/// How near a corner a press must be to take hold of it.
const REACH: f32 = 10.0;

/// The scales a clip can have, as `Transform::clamped` keeps them.
const SCALES: (f32, f32) = (0.05, 10.0);

/// A turned rectangle on the screen.
#[derive(Clone, Copy)]
struct Boxed {
    centre: Pos2,
    size: Vec2,
    /// Radians, clockwise.
    angle: f32,
}

#[derive(Clone, Copy)]
enum Grab {
    Move,
    /// Which way the corner lies from the middle: -1 or 1 on each axis.
    Corner(Vec2),
}

impl Boxed {
    /// `v` as seen along the sides of the box.
    fn local(&self, v: Vec2) -> Vec2 {
        egui::emath::Rot2::from_angle(-self.angle) * v
    }

    /// The other way round: from along the sides to the screen.
    fn screen(&self, v: Vec2) -> Vec2 {
        egui::emath::Rot2::from_angle(self.angle) * v
    }

    fn corner(&self, way: Vec2) -> Pos2 {
        self.centre + self.screen(way * self.size / 2.0)
    }

    fn corners(&self) -> [(Vec2, Pos2); 4] {
        [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0)].map(|way| (way, self.corner(way)))
    }

    fn grab(&self, at: Pos2) -> Option<Grab> {
        if let Some((way, _)) = self.corners().into_iter().find(|c| c.1.distance(at) <= REACH) {
            return Some(Grab::Corner(way));
        }
        let v = self.local(at - self.centre);
        (v.x.abs() <= self.size.x / 2.0 && v.y.abs() <= self.size.y / 2.0).then_some(Grab::Move)
    }

    /// The part of the box inside these fractions of it: left, top, right, bottom.
    fn part(&self, [l, t, r, b]: [f32; 4]) -> Self {
        Self {
            centre: self.centre + self.screen(vec2(l - r, t - b) / 2.0 * self.size),
            size: vec2(1.0 - l - r, 1.0 - t - b) * self.size,
            ..*self
        }
    }

    /// The box after the pointer went from `from` to `to`. A corner leaves the opposite one where it is; `allowed`
    /// makes the size it is pulled to one the box can have.
    fn dragged(self, grab: Grab, from: Pos2, to: Pos2, allowed: impl FnOnce(Vec2) -> Vec2) -> Self {
        match grab {
            Grab::Move => Self {
                centre: self.centre + (to - from),
                ..self
            },
            Grab::Corner(way) => {
                let fixed = self.corner(-way);
                let reach = self.local(self.corner(way) + (to - from) - fixed) * way;
                let size = allowed(reach);
                Self {
                    centre: fixed + self.screen(way * size / 2.0),
                    size,
                    ..self
                }
            }
        }
    }
}

/// What the box is around and measured against.
#[derive(Clone, Copy)]
enum Within {
    /// The area of an adjustment layer, on the canvas.
    Canvas(Rect),
    /// The area of a clip, on its picture.
    Picture(Boxed),
    /// What is seen of the picture itself, which keeps its shape.
    Whole { canvas: Rect, picture: Boxed, scale: f32 },
}

/// A drag of the box: the clip, what was taken hold of, and the box and the pointer then.
type Held = (u32, Grab, Within, Boxed, Pos2);

impl App {
    /// Draws the box of the selected clip over the preview in `canvas` and lets it be dragged. Clicks on it are for the
    /// preview, which gets none through it.
    pub(crate) fn area_overlay(&mut self, ui: &mut egui::Ui, canvas: Rect) -> Option<egui::Response> {
        let (id, within, shown) = self.area_on(canvas)?;
        let held = ui.scope_id().with("preview-area");
        let around = Rect::from_points(&shown.corners().map(|c| c.1)).expand(REACH);
        let response = ui.interact(around, held, egui::Sense::click_and_drag());
        let press = ui.input(|i| i.pointer.press_origin());
        let grabbed = |ui: &mut egui::Ui| ui.data_mut(|d| d.remove::<Held>(held));
        // A drag that ended unseen, with the clip deselected under it, must not be taken up again.
        if response.drag_started() {
            grabbed(ui);
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(from) = press
            && let Some(grab) = shown.grab(from)
        {
            self.editor.start_gesture(held);
            ui.data_mut(|d| d.insert_temp::<Held>(held, (id, grab, within, shown, from)));
        }
        if let Some((clip, grab, within, before, from)) = ui.data(|d| d.get_temp::<Held>(held))
            && clip == id
            && let Some(to) = response.interact_pointer_pos()
        {
            let to = before.dragged(grab, from, to, |size| match within {
                Within::Canvas(_) | Within::Picture(_) => size.max(canvas.size() * 0.05),
                Within::Whole { scale, .. } => {
                    let one = before.size / scale;
                    one * (size.dot(one) / one.length_sq()).clamp(SCALES.0, SCALES.1)
                }
            });
            self.put_box(held, id, within, before, to);
        }
        if response.drag_stopped() {
            grabbed(ui);
            self.editor.finish_gesture();
        }
        if let Some(at) = response.hover_pos()
            && let Some(grab) = shown.grab(at)
        {
            ui.ctx().set_cursor_icon(match grab {
                Grab::Move => egui::CursorIcon::Move,
                Grab::Corner(_) => egui::CursorIcon::Crosshair,
            });
        }
        let line = Color32::from_rgb(236, 237, 240);
        let corners = shown.corners().map(|c| c.1);
        // The light ground beside the picture would hide the line: it gets the dark edge that the corners have.
        if !ui.visuals().dark_mode {
            let edge = Stroke::new(3.0, crate::chrome::PANEL.dark);
            ui.painter().add(egui::Shape::closed_line(corners.to_vec(), edge));
        }
        for i in 0..4 {
            ui.painter()
                .line_segment([corners[i], corners[(i + 1) % 4]], Stroke::new(1.0, line));
        }
        for corner in corners {
            ui.painter().rect(
                Rect::from_center_size(corner, Vec2::splat(8.0)),
                1.0,
                line,
                Stroke::new(1.0, crate::chrome::PANEL.dark),
                egui::StrokeKind::Outside,
            );
        }
        Some(response)
    }

    /// The selected clip at the playhead and where its box is: the area of its blur or mosaic, else its picture.
    fn area_on(&mut self, canvas: Rect) -> Option<(u32, Within, Boxed)> {
        if self.source.is_some() || self.view.fullscreen {
            return None;
        }
        // The picture's own clip: with the sound of a film selected, its blur is still the one to move.
        let (id, _) = self.linked(TrackKind::Video)?;
        let look = &self.editor.project().clip(id)?.look;
        if look.blur <= 0.0 && look.mosaic <= 0.0 {
            return self.picture_on(canvas);
        }
        let project = self.editor.project();
        let clip = project.clip(id)?;
        if !clip.contains(self.playhead) || project.locked(id) {
            return None;
        }
        let media = project.media(clip.media)?;
        let t = clip.transform_at(self.playhead - clip.start);
        let [l, top, r, b] = clip.look.area;
        let angle = t.rotate.to_radians();
        if matches!(media.generated, Some(Generated::Adjustment)) {
            // The same sums as the renderer's.
            let centre = vec2((l + 1.0 - r) / 2.0 + t.x, (top + 1.0 - b) / 2.0 + t.y);
            let size = vec2(1.0 - l - r, 1.0 - top - b) * t.scale;
            let shown = Boxed {
                centre: canvas.min + centre * canvas.size(),
                size: size * canvas.size(),
                angle,
            };
            return Some((id, Within::Canvas(canvas), shown));
        }
        // The area of a clip is measured on the picture as decoded: a phone's sideways one is left to the sliders.
        let turned = self.preview.layers().iter().any(|layer| layer.0.turn != 0);
        let video = media.video.as_ref().filter(|_| media.generated.is_none() && !turned)?;
        let picture = placed((video.width, video.height), project.size, &t, canvas);
        Some((id, Within::Picture(picture), picture.part(clip.look.area)))
    }

    /// The picture that goes with the selection and what is seen of it: what the crop leaves, of a title its text.
    /// Not while playing, where it would only be in the way.
    fn picture_on(&mut self, canvas: Rect) -> Option<(u32, Within, Boxed)> {
        if self.player.is_some() {
            return None;
        }
        let (id, _) = self.linked(TrackKind::Video)?;
        let project = self.editor.project();
        let (clip, at) = (project.clip(id)?, project.rate.snap(self.playhead));
        if !clip.contains(at) || project.locked(id) {
            return None;
        }
        let media = project.media(clip.media)?;
        let t = clip.transform_at(at - clip.start);
        let (size, seen) = match &media.generated {
            Some(Generated::Adjustment) => return None,
            Some(Generated::Title(title)) => {
                let size = project.size;
                let text = self.overlay.titles.bitmap(&title.text, &title.style, size).ok()??;
                let (left, top) = (text.x as f32 / size.0 as f32, text.y as f32 / size.1 as f32);
                let right = 1.0 - left - text.width as f32 / size.0 as f32;
                let bottom = 1.0 - top - text.height as f32 / size.1 as f32;
                let text = [left, top, right, bottom];
                (size, std::array::from_fn(|i| t.crop[i].max(text[i])))
            }
            None | Some(Generated::Sequence(_)) => {
                let video = media.video.as_ref()?;
                ((video.width, video.height), t.crop)
            }
        };
        let picture = placed(size, project.size, &t, canvas);
        let shown = picture.part(seen);
        let within = Within::Whole {
            canvas,
            picture,
            scale: t.scale,
        };
        (shown.size.min_elem() > 0.0).then_some((id, within, shown))
    }

    /// Makes the box `to`, which was `before` when it was taken hold of.
    fn put_box(&mut self, held: egui::Id, id: u32, within: Within, before: Boxed, to: Boxed) {
        match within {
            Within::Canvas(canvas) => {
                let at = self.playhead;
                let centre = (to.centre - canvas.min) / canvas.size();
                let size = to.size / canvas.size();
                self.adjust(held, |p| p.place_area(id, at, centre.into(), size.into()));
            }
            Within::Picture(picture) => {
                let size = (to.size / picture.size).min(Vec2::splat(1.0));
                // Kept on the picture: there is nothing to blur beside it.
                let spare = (Vec2::splat(1.0) - size) / 2.0;
                let off = (picture.local(to.centre - picture.centre) / picture.size).clamp(-spare, spare);
                let (from, until) = (spare + off, spare - off);
                self.adjust(held, |p| {
                    if let Some(mut look) = p.clip(id).map(|c| c.look.clone()) {
                        look.area = [from.x, from.y, until.x, until.y];
                        p.set_look(id, look.into_inner());
                    }
                });
            }
            Within::Whole { canvas, picture, .. } => {
                let zoom = to.size.x / before.size.x;
                // The middle of the picture is not that of the box when only a part of it is seen.
                let by = (to.centre - before.centre) - (before.centre - picture.centre) * (zoom - 1.0);
                let by = by / canvas.size();
                let at = self.editor.project().rate.snap(self.playhead);
                self.adjust(held, |p| {
                    let Some(t) = p.clip(id).map(|c| c.transform_at(at - c.start)) else {
                        return;
                    };
                    let moved = Transform {
                        x: t.x + by.x,
                        y: t.y + by.y,
                        scale: t.scale * zoom,
                        ..t
                    };
                    // Held still, or brought back, it gets no keyframe.
                    if moved != t {
                        p.place_at(id, at, moved);
                    }
                });
            }
        }
    }
}

/// Where a picture of `size` stands on the screen, with the project's canvas in `canvas`.
fn placed(size: (u32, u32), project: (u32, u32), t: &Transform, canvas: Rect) -> Boxed {
    let placed = one_media::place(size, 0, project, t);
    let scale = canvas.width() / project.0 as f32;
    Boxed {
        centre: canvas.min + vec2(placed.centre[0], placed.centre[1]) * scale,
        size: vec2(placed.size[0], placed.size[1]) * scale,
        angle: placed.angle,
    }
}

#[cfg(test)]
#[path = "tests/area.rs"]
mod tests;
