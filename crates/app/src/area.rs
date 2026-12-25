//! The blur and mosaic area on the preview: dragged to move it, pulled at a corner to size it.
use crate::App;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, vec2};
use one_core::Generated;

/// How near a corner a press must be to take hold of it.
const REACH: f32 = 10.0;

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

    /// The box after the pointer went from `from` to `to`. A corner leaves the opposite one where it is.
    fn dragged(self, grab: Grab, from: Pos2, to: Pos2, least: Vec2) -> Self {
        match grab {
            Grab::Move => Self {
                centre: self.centre + (to - from),
                ..self
            },
            Grab::Corner(way) => {
                let fixed = self.corner(-way);
                let reach = self.local(self.corner(way) + (to - from) - fixed) * way;
                let size = reach.max(least);
                Self {
                    centre: fixed + self.screen(way * size / 2.0),
                    size,
                    ..self
                }
            }
        }
    }
}

/// What the area is measured against: the canvas for an adjustment layer, the picture itself for a clip.
#[derive(Clone, Copy)]
enum Within {
    Canvas(Rect),
    Picture(Boxed),
}

impl App {
    /// Draws the area of the selected clip over the preview in `canvas` and lets it be dragged.
    pub(crate) fn area_overlay(&mut self, ui: &mut egui::Ui, canvas: Rect) {
        let Some((id, within, shown)) = self.area_on(canvas) else {
            return;
        };
        let held = ui.scope_id().with("preview-area");
        let around = Rect::from_points(&shown.corners().map(|c| c.1)).expand(REACH);
        let response = ui.interact(around, held, egui::Sense::drag());
        let press = ui.input(|i| i.pointer.press_origin());
        let grabbed = |ui: &mut egui::Ui| ui.data_mut(|d| d.remove::<(u32, Grab, Boxed, Pos2)>(held));
        // A drag that ended unseen, with the clip deselected under it, must not be taken up again.
        if response.drag_started() {
            grabbed(ui);
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(from) = press
            && let Some(grab) = shown.grab(from)
        {
            self.editor.start_gesture(held);
            ui.data_mut(|d| d.insert_temp(held, (id, grab, shown, from)));
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape))
            && ui.data(|d| d.get_temp::<(u32, Grab, Boxed, Pos2)>(held).is_some())
        {
            grabbed(ui);
            self.editor.cancel_gesture();
        }
        let start: Option<(u32, Grab, Boxed, Pos2)> = ui.data(|d| d.get_temp(held));
        if let Some((clip, grab, before, from)) = start
            && clip == id
            && let Some(to) = response.interact_pointer_pos()
        {
            self.put_area(held, id, within, before.dragged(grab, from, to, canvas.size() * 0.05));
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
        for i in 0..4 {
            ui.painter()
                .line_segment([corners[i], corners[(i + 1) % 4]], Stroke::new(1.0, line));
        }
        for corner in corners {
            ui.painter().rect(
                Rect::from_center_size(corner, Vec2::splat(8.0)),
                1.0,
                line,
                Stroke::new(1.0, crate::chrome::PANEL),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// The selected clip, when blur or mosaic of it shows at the playhead, and where its area is.
    fn area_on(&self, canvas: Rect) -> Option<(u32, Within, Boxed)> {
        if self.source.is_some() || self.view.fullscreen {
            return None;
        }
        let project = &self.editor.project;
        let id = self.selected_clip()?;
        let clip = project.clip(id)?;
        let filtered = clip.look.blur > 0.0 || clip.look.mosaic > 0.0;
        if !filtered || !clip.contains(self.playhead) || project.locked(id) {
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
        let placed = one_media::place((video.width, video.height), 0, project.size, &t);
        let scale = canvas.width() / project.size.0 as f32;
        let picture = Boxed {
            centre: canvas.min + vec2(placed.centre[0], placed.centre[1]) * scale,
            size: vec2(placed.size[0], placed.size[1]) * scale,
            angle,
        };
        let shown = Boxed {
            centre: picture.centre + picture.screen(vec2(l - r, top - b) / 2.0 * picture.size),
            size: vec2(1.0 - l - r, 1.0 - top - b) * picture.size,
            angle,
        };
        Some((id, Within::Picture(picture), shown))
    }

    fn put_area(&mut self, held: egui::Id, id: u32, within: Within, to: Boxed) {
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
                        p.set_look(id, look);
                    }
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/area.rs"]
mod tests;
