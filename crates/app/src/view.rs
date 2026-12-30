//! The window around the timeline: the panels, the preview and what lies over it.
use super::*;
use crate::sync::Locked;

/// What an empty preview asks the user to do.
#[derive(Debug, PartialEq)]
pub(crate) enum NextStep {
    Import,
    /// Put this file on the empty timeline.
    Add(u32),
}

/// The least width the picture and its transport need between the side panels.
pub(crate) const CENTRE_MIN: f32 = 320.0;

pub(crate) const MEDIA_MIN: f32 = 160.0;
pub(crate) const INSPECTOR_MIN: f32 = 200.0;

/// The least height the picture and its transport keep above the timeline, and the timeline's own least:
/// the tool strip, the ruler and one track.
pub(crate) const STAGE_MIN: f32 = 240.0;
pub(crate) const TIMELINE_MIN: f32 = 150.0;
// Source trimming adds a scrubber, edit buttons and the marked range to the transport.
const SOURCE_STAGE_MIN: f32 = 330.0;

/// The heights the timeline may take in a window whose work area is `height` tall: it gives way to the
/// picture, and in a very short window the two share.
pub(crate) fn timeline_range(height: f32, source: bool) -> std::ops::RangeInclusive<f32> {
    let stage_min = if source { SOURCE_STAGE_MIN } else { STAGE_MIN };
    let most = (height - stage_min).max(TIMELINE_MIN.min(height * 0.5));
    TIMELINE_MIN.min(most)..=most
}

impl App {
    pub(crate) fn next_step(&self) -> Option<NextStep> {
        let p = self.editor.project();
        if p.duration() > 0 {
            return None;
        }
        let file = p.media.iter().find(|m| m.generated.is_none());
        Some(file.map_or(NextStep::Import, |m| NextStep::Add(m.id)))
    }

    /// The one thing to do next, in the middle of an empty preview.
    pub(crate) fn next_step_ui(&mut self, ui: &mut egui::Ui, canvas: egui::Rect) {
        let Some(step) = self.next_step() else { return };
        let (text, note) = match step {
            NextStep::Import if ui.input(|i| !i.raw.hovered_files.is_empty()) => ("놓으면 가져옵니다", "미디어에 추가"),
            NextStep::Import => ("미디어 가져오기", "또는 파일을 끌어다 놓기"),
            NextStep::Add(_) => ("타임라인에 추가", "또는 미디어에서 끌어다 놓기"),
        };
        let button =
            egui::Button::new(egui::RichText::new(text).size(15.0).color(Color32::WHITE)).fill(chrome::PRIMARY);
        let at = egui::Rect::from_center_size(canvas.center(), vec2(200.0, 40.0));
        if ui.put(at, button).clicked() {
            match step {
                NextStep::Import => self.import_dialog(),
                NextStep::Add(id) => self.editor.edit(|p| {
                    p.append(id);
                }),
            }
        }
        ui.painter().text(
            at.center_bottom() + vec2(0.0, 12.0),
            egui::Align2::CENTER_TOP,
            note,
            egui::FontId::proportional(13.0),
            // On the black of the picture in both themes.
            chrome::MEMO.dark,
        );
    }

    /// Lines that help to place things in a picture: the thirds, and a box 5 % in from every side.
    pub(crate) fn guide_lines(canvas: egui::Rect) -> Vec<[egui::Pos2; 2]> {
        let (l, t, r, b) = (canvas.left(), canvas.top(), canvas.right(), canvas.bottom());
        let (w, h) = (canvas.width(), canvas.height());
        let mut lines = Vec::new();
        for i in 1..3 {
            let (x, y) = (l + w * i as f32 / 3.0, t + h * i as f32 / 3.0);
            lines.push([egui::pos2(x, t), egui::pos2(x, b)]);
            lines.push([egui::pos2(l, y), egui::pos2(r, y)]);
        }
        let safe = egui::Rect::from_min_max(
            egui::pos2(l + w * 0.05, t + h * 0.05),
            egui::pos2(r - w * 0.05, b - h * 0.05),
        );
        let c = [
            safe.left_top(),
            safe.right_top(),
            safe.right_bottom(),
            safe.left_bottom(),
        ];
        for i in 0..4 {
            lines.push([c[i], c[(i + 1) % 4]]);
        }
        lines
    }

    pub(crate) fn viewer(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let picture = ui.interact(area, ui.scope_id().with("viewer"), egui::Sense::click());
        let (w, h) = self.watched().size;
        let scale = (area.width() / w as f32).min(area.height() / h as f32);
        let canvas = egui::Rect::from_center_size(area.center(), vec2(w as f32, h as f32) * scale);
        ui.painter().rect_filled(canvas, 0.0, Color32::BLACK);
        // Also without any layer: what the last ones held is let go when nothing is drawn.
        gpu::paint(ui.painter(), canvas, (w, h), self.preview.layers(), self.errors.clone());
        let words = match self.source {
            None => self.paint_subtitle(ui, canvas),
            Some(_) => None,
        };
        if self.view.guides {
            let stroke = egui::Stroke::new(1.0, Color32::from_white_alpha(110));
            for [a, b] in Self::guide_lines(canvas) {
                ui.painter().line_segment([a, b], stroke);
            }
        }
        let picture = match self.area_overlay(ui, canvas) {
            Some(over) => picture | over,
            None => picture,
        };
        if picture.double_clicked() {
            let on_words = picture
                .interact_pointer_pos()
                .zip(words)
                .is_some_and(|(at, r)| r.contains(at));
            // In full screen there is no box to type in.
            if on_words && !self.view.fullscreen {
                self.edit_cue_at_playhead(ui.ctx());
            } else {
                self.run(Action::Fullscreen);
            }
        }
        if self.source.is_none() {
            self.next_step_ui(ui, canvas);
        }
    }

    /// The transport with the picture above it.
    pub(crate) fn stage(&mut self, ui: &mut egui::Ui) {
        // Black around the picture in full screen, like a player.
        let (behind, margin) = if self.view.fullscreen {
            (Color32::BLACK, 0)
        } else {
            (chrome::WELL.of(ui.ctx()), 12)
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(behind))
            .show(ui, |ui| {
                if !self.view.fullscreen && self.source.is_some() {
                    egui::Panel::top("monitor-header")
                        .frame(
                            egui::Frame::new()
                                .fill(chrome::PANEL.of(ui.ctx()))
                                .inner_margin(egui::Margin::symmetric(12, 4)),
                        )
                        .show(ui, |ui| self.monitor_header(ui));
                }
                egui::Panel::bottom("transport")
                    .frame(chrome::bar(chrome::PANEL.of(ui.ctx())))
                    .show(ui, |ui| {
                        self.source_bar(ui);
                        self.transport(ui);
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(behind).inner_margin(margin))
                    .show(ui, |ui| self.viewer(ui));
            });
    }

    /// Menus, timeline and side panels.
    pub(crate) fn workspace(&mut self, ui: &mut egui::Ui) {
        // Less on the left: the first menu name sits 12 in from its button's edge.
        let margin = egui::Margin {
            left: 4,
            right: 16,
            top: 8,
            bottom: 8,
        };
        egui::Panel::top("menu")
            .frame(chrome::bar(chrome::PANEL.of(ui.ctx())).inner_margin(margin))
            .show(ui, |ui| self.menu_bar(ui));
        self.status_bar(ui);
        self.error_bar(ui);
        // Shorter in a short window, so that the picture keeps its room.
        let (width, height) = (ui.available_width(), ui.available_height());
        // Not in the first frames, when the window has not got its size yet.
        let settled = ui.ctx().cumulative_frame_nr() > 10;
        let (still, saved) = (settled && !ui.input(|i| i.pointer.any_down()), self.view.sizes);
        let size = |n: usize, fallback: f32| if saved[n] > 0 { saved[n] as f32 } else { fallback };
        let range = timeline_range(height, self.source.is_some());
        let max_timeline = *range.end();
        // egui remembers a panel at the height it was cut to. Once there is room again, forget that.
        let id = ui.scope_id().with_salt(egui::IdSalt::new("timeline"));
        let wanted = f32::from(saved[0]).min(max_timeline);
        if still && egui::PanelState::load(ui, id).is_some_and(|s| s.size().y < wanted - 1.0) {
            ui.data_mut(|d| d.remove::<egui::PanelState>(id));
        }
        let timeline = egui::Panel::bottom("timeline")
            // No margin of its own: the project panel starts on the same edge as the menus.
            .frame(egui::Frame::new().fill(chrome::PANEL.of(ui.ctx())))
            .resizable(true)
            .default_size(size(0, (height * 0.36).clamp(220.0, 340.0)).clamp(*range.start(), *range.end()))
            .size_range(range)
            .show(ui, |ui| {
                // The mouse tools sit beside the tracks, as in other editors.
                egui::Panel::left("tools")
                    .resizable(false)
                    .exact_size(44.0)
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 12)))
                    .show(ui, |ui| self.tool_column(ui));
                self.tool_strip(ui);
                self.timeline.actions = self.menu_state();
                let before = self.playhead;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .scroll_source(egui::containers::scroll_area::ScrollSource::SCROLL_BAR)
                    .show(ui, |ui| {
                        self.timeline.show(
                            ui,
                            &mut self.editor,
                            (&self.library.thumbnails, &self.library.peaks),
                            &mut self.playhead,
                            self.player.is_some() && self.source.is_none(),
                        );
                    });
                // The user dragged the playhead.
                if self.playhead != before {
                    self.close_source();
                    self.pause();
                }
            });
        // Measured when no button is down, so that a drag does not write the file at every step.
        let capped = timeline.response.rect.height() >= max_timeline - 1.0;
        if still && !(capped && f32::from(saved[0]) > timeline.response.rect.height()) {
            self.view.sizes[0] = timeline.response.rect.height().round() as u16;
        }
        // A subtitle asked to be typed: the box for it is in the properties.
        self.view.inspector |= self.timeline.type_cue;
        // The panels may be hidden from the View menu, to give the picture the room, and give way in a narrow
        // window.
        let (media_width, inspector_width) = side_panels(
            width,
            (self.view.media, size(1, (width * 0.19).clamp(180.0, 300.0))),
            (self.view.inspector, size(2, (width * 0.23).clamp(240.0, 300.0))),
        );
        // Not hidden by a selection, so that the picture does not jump when something is selected.
        if let Some(shown) = inspector_width {
            let most = (ui.available_width() - CENTRE_MIN).max(INSPECTOR_MIN);
            let inspector = egui::Panel::right("inspector")
                .default_size(shown)
                .size_range(INSPECTOR_MIN..=most)
                .frame(chrome::side(ui.ctx()))
                .show(ui, |ui| self.inspector(ui));
            if still {
                self.view.sizes[2] = inspector.response.rect.width().round() as u16;
            }
        }
        // Files to the left of the picture and properties to its right, the tracks under all three.
        if let Some(shown) = media_width {
            let most = (ui.available_width() - CENTRE_MIN).max(MEDIA_MIN);
            let media = egui::Panel::left("media")
                .default_size(shown)
                .size_range(MEDIA_MIN..=most)
                .frame(chrome::side(ui.ctx()))
                .show(ui, |ui| self.media_list(ui));
            if still {
                self.view.sizes[1] = media.response.rect.width().round() as u16;
            }
        }
    }

    // Only errors take a row of their own; other notes sit in the status bar.
    pub(crate) fn error_bar(&mut self, ui: &mut egui::Ui) {
        let error = self.errors.locked().clone();
        if let Some(e) = error {
            egui::Panel::bottom("status").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("닫기").clicked() {
                        dismiss(&self.errors, &e);
                    }
                    ui.colored_label(chrome::DANGER.of(ui.ctx()), e);
                });
            });
        }
    }
}

/// Closes the error `shown`, unless another came meanwhile: that one has not been seen yet. The same words again
/// say nothing new, so they go too.
pub(crate) fn dismiss(errors: &crate::playback::Errors, shown: &str) {
    let mut error = errors.locked();
    if error.as_deref() == Some(shown) {
        *error = None;
    }
}

/// The widths the side panels get in a window `width` wide, given whether each is on and the width asked
/// for, leaving the middle `CENTRE_MIN`. Too wide is narrowed; None when off or when not even the narrowest
/// fits. The media list goes first, but leaves room for a narrow properties panel.
pub(crate) fn side_panels(width: f32, media: (bool, f32), inspector: (bool, f32)) -> (Option<f32>, Option<f32>) {
    let room = width - CENTRE_MIN;
    let beside = if inspector.0 && room - INSPECTOR_MIN >= MEDIA_MIN {
        INSPECTOR_MIN
    } else {
        0.0
    };
    let media = (media.0 && room >= MEDIA_MIN).then(|| media.1.min(room - beside));
    let room = room - media.unwrap_or(0.0);
    let inspector = (inspector.0 && room >= INSPECTOR_MIN).then(|| inspector.1.min(room));
    (media, inspector)
}

#[cfg(test)]
#[path = "tests/view.rs"]
mod tests;
