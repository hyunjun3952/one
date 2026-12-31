//! Titles, adjustment layers, nesting, grading wheels and curves, keying, masks and scopes.
use crate::App;
use crate::chrome::{INK, PANEL, Themed, themed};
use crate::inspector::{changed, finished, slider};
use crate::keys::Action;
use crate::playback::Layers;
use eframe::egui::{self, Color32, Pos2, Sense, Stroke, vec2};
use one_core::{Anim, Blend, Generated, Key, Look, Mask, SECOND, SubtitleStyle, Title, TrackKind};
use one_media::{Canvas, Colour, VECTOR, WAVE, vectorscope, waveform};
use std::sync::Arc;

/// How long a new title or adjustment layer lasts.
const NEW: one_core::Time = 3 * SECOND;

impl App {
    fn selected_media(&self) -> Option<(u32, &Generated)> {
        let clip = self.editor.project().clip(self.selected_clip()?)?;
        let media = self.editor.project().media(clip.media)?;
        Some((media.id, media.generated.as_ref()?))
    }

    pub fn selected_adjustment(&self) -> bool {
        matches!(self.selected_media(), Some((_, Generated::Adjustment)))
    }

    pub fn selected_sequence(&self) -> bool {
        matches!(self.selected_media(), Some((_, Generated::Sequence(_))))
    }

    fn select_new(&mut self, clip: Option<u32>) {
        if let Some(id) = clip {
            self.timeline.selected = vec![id];
            self.timeline.cue = None;
        }
    }

    pub fn add_title(&mut self, template: usize) {
        // Its button and menu do not go through `run`: nothing is added to a timeline under a source.
        if !self.can(Action::AddTitle) {
            return;
        }
        let (at, mut clip) = (self.playhead, None);
        let title = Title::templates()[template].1.clone();
        self.editor.edit(|p| clip = Some(p.add_title(at, NEW, title)));
        self.select_new(clip);
    }

    pub fn add_adjustment(&mut self) {
        if !self.can(Action::AddAdjustment) {
            return;
        }
        let (at, mut clip) = (self.playhead, None);
        self.editor.edit(|p| clip = Some(p.add_adjustment(at, NEW)));
        self.select_new(clip);
    }

    /// Shows the selected nested sequence by itself, to be edited like a project.
    pub fn open_sequence(&mut self) {
        let Some((media, Generated::Sequence(_))) = self.selected_media() else {
            return;
        };
        self.pause();
        let marks = std::mem::take(&mut self.timeline.marks);
        self.returns
            .push((self.playhead, self.timeline.selected.clone(), marks));
        self.editor.open_sequence(media);
        (self.playhead, self.timeline.cue) = (0, None);
        self.timeline.selected.clear();
    }

    pub fn close_sequence(&mut self) {
        if !self.editor.nested() {
            return;
        }
        self.pause();
        self.editor.close_sequence();
        let (playhead, selected, marks) = self.returns.pop().unwrap_or_default();
        self.playhead = self.editor.clamp(playhead);
        self.timeline.marks = marks;
        // Clips that the shorter sequence took with it are not selected.
        self.timeline.selected = selected
            .into_iter()
            .filter(|&c| self.editor.project().clip(c).is_some())
            .collect();
        self.timeline.cue = None;
    }

    /// Puts a take that is running where it was spoken.
    pub(crate) fn end_take(&mut self) {
        if self.recording() {
            self.toggle_recording();
        }
    }

    pub fn leave_sequences(&mut self) {
        while self.editor.nested() {
            self.close_sequence();
        }
    }

    pub fn nest(&mut self) {
        let clips = self.timeline.selected.clone();
        let mut group = None;
        self.pause();
        self.editor.edit(|p| group = p.nest(&clips));
        let first = group.and_then(|g| self.editor.project().group(g).next()).map(|c| c.id);
        self.select_new(first);
    }

    pub fn unnest(&mut self) {
        if !self.selected_sequence() {
            return;
        }
        let Some(group) = self.selected_group() else { return };
        let mut done = false;
        self.pause();
        self.editor.edit(|p| done = p.unnest(group));
        if done {
            self.timeline.selected.clear();
        } else {
            self.fail("속도를 100%로 되돌린 뒤 중첩을 푸세요".to_owned());
        }
    }

    pub fn title_controls(&mut self, ui: &mut egui::Ui) {
        let Some((media, Generated::Title(title))) = self.selected_media() else {
            return;
        };
        let mut title = title.clone();
        let before = title.clone();
        self.section(ui, "제목", "제목", |app, ui| {
            let field = ui.add(
                egui::TextEdit::multiline(&mut title.text)
                    .id_salt(("title", media))
                    .desired_rows(2),
            );
            ui.horizontal_wrapped(|ui| {
                for (name, template) in Title::templates() {
                    if ui.button(name).clicked() {
                        let font = title.style.font.clone();
                        title.style = template.style;
                        title.style.font = font;
                    }
                }
            });
            crate::subtitles::font_picker(app, ui, "title font", &title.style.font, move |app, font| {
                app.editor.edit(|p| {
                    if let Some(Generated::Title(title)) = p.media(media).and_then(|m| m.generated.clone()) {
                        let style = SubtitleStyle { font, ..title.style };
                        p.set_title(media, Title { style, ..title });
                    }
                });
            });
            let mut responses = Vec::new();
            slider(ui, &mut responses, &mut title.style.size, 0.03..=0.3, "크기 %", 100.0);
            slider(ui, &mut responses, &mut title.style.bottom, 0.1..=1.0, "높이 %", 100.0);
            slider(
                ui,
                &mut responses,
                &mut title.style.outline,
                0.0..=0.15,
                "외곽선 %",
                100.0,
            );
            slider(
                ui,
                &mut responses,
                &mut title.style.background,
                0.0..=1.0,
                "배경 %",
                100.0,
            );
            ui.horizontal(|ui| {
                responses.push(ui.color_edit_button_srgb(&mut title.style.color));
                ui.label("글자색");
            });
            if title != before {
                let held = changed(&responses).unwrap_or(field.id);
                app.adjust(held, |p| p.set_title(media, title));
            }
            // The colour picker reports no end of a drag: its step ends when the button is up.
            let released = !ui.input(|i| i.pointer.any_down()) && !field.has_focus();
            if field.lost_focus() || responses.iter().any(finished) || (released && app.editor.dragging()) {
                app.editor.finish_gesture();
            }
        });
    }

    /// How the picture comes in and mixes with what is below.
    pub fn layer_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, _)) = self.linked(TrackKind::Video) else {
            return;
        };
        let clip = self.editor.project().clip(id).unwrap();
        let (mut enter, mut blend) = (clip.enter, clip.blend);
        choose(
            ui,
            "등장",
            &mut enter,
            &[
                (Anim::None, "없음"),
                (Anim::Fade, "페이드"),
                (Anim::Rise, "떠오름"),
                (Anim::Pop, "커짐"),
                (Anim::Reveal, "써 내려감"),
            ],
        )
        .then(|| self.editor.edit(|p| p.set_enter(id, enter)));
        choose(
            ui,
            "블렌드",
            &mut blend,
            &[
                (Blend::Normal, "보통"),
                (Blend::Multiply, "곱하기"),
                (Blend::Screen, "스크린"),
                (Blend::Overlay, "오버레이"),
                (Blend::Add, "더하기"),
            ],
        )
        .then(|| self.editor.edit(|p| p.set_blend(id, blend)));
    }

    /// Colour wheels and curves, inside the colour section.
    pub fn grading_controls(&mut self, ui: &mut egui::Ui, responses: &mut Vec<egui::Response>, look: &mut Look) {
        ui.label("색 휠");
        ui.horizontal(|ui| {
            for (name, value) in [
                ("어두움", &mut look.lift),
                ("중간", &mut look.gamma),
                ("밝음", &mut look.gain),
            ] {
                ui.vertical(|ui| {
                    ui.label(name);
                    wheel(ui, responses, value);
                });
            }
        });
        ui.horizontal(|ui| {
            ui.label("곡선");
            for (i, name) in ["전체", "R", "G", "B"].into_iter().enumerate() {
                ui.selectable_value(&mut self.view.curve, i, name);
            }
        });
        curve(ui, responses, &mut look.curves[self.view.curve]);
    }

    pub fn cut_out_controls(ui: &mut egui::Ui, responses: &mut Vec<egui::Response>, look: &mut Look) {
        let mut keyed = look.key.is_some();
        let toggled = crate::chrome::check(ui, &mut keyed, "크로마키");
        if toggled.changed() {
            look.key = keyed.then(Key::default);
        }
        responses.push(toggled);
        if let Some(key) = &mut look.key {
            ui.horizontal(|ui| {
                responses.push(ui.color_edit_button_srgb(&mut key.color));
                ui.label("지울 색");
            });
            slider(ui, responses, &mut key.tolerance, 0.0..=1.0, "범위", 100.0);
            slider(ui, responses, &mut key.softness, 0.0..=0.5, "부드럽게", 100.0);
        }
        let mut masked = look.mask.is_some();
        let toggled = crate::chrome::check(ui, &mut masked, "마스크");
        if toggled.changed() {
            look.mask = masked.then(Mask::default);
        }
        responses.push(toggled);
        if let Some(mask) = &mut look.mask {
            ui.horizontal(|ui| {
                responses.push(ui.radio_value(&mut mask.ellipse, false, "사각형"));
                responses.push(ui.radio_value(&mut mask.ellipse, true, "타원"));
                responses.push(crate::chrome::check(ui, &mut mask.invert, "반전"));
            });
            for (i, name) in crate::inspector::SIDES.into_iter().enumerate() {
                slider(ui, responses, &mut mask.area[i], 0.0..=0.9, &format!("{name} %"), 100.0);
            }
            slider(ui, responses, &mut mask.feather, 0.0..=0.5, "가장자리 흐림", 100.0);
        }
    }

    /// Whether the scopes have to be drawn again: another picture than last time.
    fn measure(&mut self, layers: &Layers, size: (u32, u32)) -> bool {
        let same = self.view.measured.as_ref().is_some_and(|(before, at)| {
            *at == size
                && before.len() == layers.len()
                && before
                    .iter()
                    .zip(layers)
                    .all(|(a, b)| Arc::ptr_eq(&a.0, &b.0) && (a.1, a.2) == (b.1, b.2))
        });
        if !same {
            self.view.measured = Some((layers.clone(), size));
        }
        !same
    }

    fn draw_scopes(&mut self, ctx: &egui::Context, layers: &Layers, (w, h): (u32, u32)) {
        let refs: Vec<_> = layers.iter().map(|(f, t, o)| (f.as_ref(), *t, *o)).collect();
        let colour = Colour {
            bt709: layers.first().is_none_or(|l| l.0.colour.bt709),
            full_range: false,
        };
        // A small copy is enough to measure.
        let size = (480, (480 * h / w.max(1)).clamp(2, 960) & !1);
        match Canvas::new(size, colour).compose(&refs) {
            Ok(picture) => {
                let grey = |data: Vec<u8>, width, height| egui::ColorImage::from_gray([width, height], &data);
                let images = [
                    grey(waveform(&picture), WAVE.0, WAVE.1),
                    grey(vectorscope(&picture), VECTOR, VECTOR),
                ];
                match &mut self.view.scope_images {
                    Some(textures) => {
                        for (texture, image) in textures.iter_mut().zip(images) {
                            texture.set(image, Default::default());
                        }
                    }
                    None => {
                        let mut n = 0;
                        self.view.scope_images = Some(images.map(|image| {
                            n += 1;
                            ctx.load_texture(format!("scope{n}"), image, Default::default())
                        }));
                    }
                }
            }
            Err(e) => self.fail(format!("스코프 표시 실패: {e:#}")),
        }
    }

    /// Waveform and vectorscope of the picture in the preview, without subtitles.
    pub fn scopes_ui(&mut self, ctx: &egui::Context) {
        if !self.view.scopes {
            return;
        }
        let mut open = true;
        let (w, h) = self.watched().size;
        let layers = self.preview.layers();
        if self.measure(&layers, (w, h)) {
            self.draw_scopes(ctx, &layers, (w, h));
        }
        egui::Window::new("스코프")
            .open(&mut open)
            // Beside the media list, clear of the toolbar.
            .default_pos([200.0, 110.0])
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                let Some([wave, vector]) = &self.view.scope_images else {
                    return;
                };
                ui.label("파형").on_hover_text("아래가 검정, 위가 흰색입니다");
                ui.add(egui::Image::new(wave).fit_to_exact_size(vec2(384.0, 192.0)));
                ui.label("벡터스코프").on_hover_text("가운데가 무채색입니다");
                ui.add(egui::Image::new(vector).fit_to_exact_size(vec2(192.0, 192.0)));
            });
        self.view.scopes = open;
    }
}

/// One of a few named values, in the column the sliders use. True when another one was picked.
fn choose<T: Copy + PartialEq>(ui: &mut egui::Ui, name: &str, value: &mut T, all: &[(T, &str)]) -> bool {
    let before = *value;
    let shown = all.iter().find(|a| a.0 == before).map_or("", |a| a.1);
    crate::inspector::row(ui, name, |ui| {
        egui::ComboBox::from_id_salt(name)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for &(v, label) in all {
                    ui.selectable_value(value, v, label);
                }
            });
    });
    *value != before
}

/// The rim of a colour wheel, the diagonal a curve bends away from, and the points of the curve.
const RIM: Themed = themed([160; 3], [118, 121, 130]);
const DIAGONAL: Themed = themed([70; 3], [190; 3]);
const POINT: Themed = themed([255, 255, 0], [40, 98, 200]);

/// Where red, green and blue point on a wheel.
const HUES: [[f32; 2]; 3] = [[0.0, 1.0], [-0.866, -0.5], [0.866, -0.5]];

/// A colour wheel with its brightness: drag the dot towards a colour.
fn wheel(ui: &mut egui::Ui, responses: &mut Vec<egui::Response>, rgb: &mut [f32; 3]) {
    let mut master = rgb.iter().sum::<f32>() / 3.0;
    // The inverse of `rgb = master + hues * puck`.
    let mut puck = [0, 1].map(|axis| (0..3).map(|i| HUES[i][axis] * (rgb[i] - master)).sum::<f32>() * 2.0 / 3.0);
    let (rect, mut response) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::click_and_drag());
    let (centre, radius) = (rect.center(), rect.width() / 2.0);
    // Half of the full range at the rim, so that small drags stay small.
    const REACH: f32 = 0.5;
    let to_screen = |p: [f32; 2]| centre + vec2(p[0], -p[1]) * (radius / REACH);
    let painter = ui.painter();
    painter.circle(centre, radius, PANEL.of(ui.ctx()), Stroke::new(1.0, RIM.of(ui.ctx())));
    for (hue, colour) in HUES.iter().zip([Color32::RED, Color32::GREEN, Color32::BLUE]) {
        painter.circle_filled(to_screen([hue[0] * REACH, hue[1] * REACH]), 3.0, colour);
    }
    let mut moved = false;
    if response.double_clicked() {
        (puck, moved) = ([0.0; 2], true);
    } else if let Some(p) = response.interact_pointer_pos()
        && (response.dragged_by(egui::PointerButton::Primary) || response.clicked())
    {
        let d = (p - centre) / (radius / REACH);
        let length = d.length().max(REACH) / REACH;
        (puck, moved) = ([d.x / length, -d.y / length], true);
    }
    painter.circle_stroke(to_screen(puck), 4.0, Stroke::new(2.0, INK.of(ui.ctx())));
    let slid = ui.add(
        egui::DragValue::new(&mut master)
            .range(-1.0..=1.0)
            .speed(0.01)
            .fixed_decimals(2),
    );
    if moved || slid.changed() {
        for (i, v) in rgb.iter_mut().enumerate() {
            *v = (master + HUES[i][0] * puck[0] + HUES[i][1] * puck[1]).clamp(-1.0, 1.0);
        }
    }
    if moved {
        response.mark_changed();
    }
    responses.push(response);
    responses.push(slid);
}

/// Five points dragged up and down. A double click straightens the curve.
fn curve(ui: &mut egui::Ui, responses: &mut Vec<egui::Response>, points: &mut [f32; 5]) {
    let side = ui.available_width().min(200.0);
    let (rect, mut response) = ui.allocate_exact_size(vec2(side, side), Sense::click_and_drag());
    let at = |x: f32, y: f32| Pos2::new(rect.left() + x * rect.width(), rect.bottom() - y * rect.height());
    if response.double_clicked() {
        *points = [0.0; 5];
        response.mark_changed();
    } else if let Some(p) = response.interact_pointer_pos()
        && (response.dragged_by(egui::PointerButton::Primary) || response.clicked())
    {
        let x = (p.x - rect.left()) / rect.width();
        let i = (x * 4.0).round().clamp(0.0, 4.0) as usize;
        let y = ((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0);
        points[i] = y - i as f32 / 4.0;
        response.mark_changed();
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, PANEL.of(ui.ctx()));
    painter.line_segment([at(0.0, 0.0), at(1.0, 1.0)], Stroke::new(1.0, DIAGONAL.of(ui.ctx())));
    let line: Vec<Pos2> = (0..=48)
        .map(|n| {
            let x = n as f32 / 48.0;
            at(x, (x + Look::bend(points, x)).clamp(0.0, 1.0))
        })
        .collect();
    painter.line(line, Stroke::new(1.5, INK.of(ui.ctx())));
    for (i, offset) in points.iter().enumerate() {
        let x = i as f32 / 4.0;
        painter.circle_filled(at(x, (x + offset).clamp(0.0, 1.0)), 4.0, POINT.of(ui.ctx()));
    }
    responses.push(response);
}

#[cfg(test)]
#[path = "tests/studio.rs"]
mod tests;
