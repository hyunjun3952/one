//! The tool strip over the timeline, the transport under the preview and their icons.
use super::*;

impl App {
    /// A button that runs an action, with its name and shortcut as the tooltip.
    fn tool(&mut self, ui: &mut egui::Ui, text: &str, action: Action) {
        let hint = self.hint(action);
        let button = egui::Button::new(text);
        let response = ui.add_enabled(self.can(action), button).on_hover_text(hint);
        if self.with_reason(response, action).clicked() {
            self.run(action);
        }
    }

    /// A tool button: a small picture and the name, the shortcut in the tooltip.
    fn tool_icon(&mut self, ui: &mut egui::Ui, text: &str, action: Action) {
        let hint = self.hint(action);
        let enabled = self.can(action);
        let on = matches!(action, Record) && self.recording();
        let response = self.with_reason(icon_button(ui, text, action, enabled, on).on_hover_text(hint), action);
        if enabled && response.clicked() {
            self.run(action);
        }
    }

    /// The mouse tools, in a column at the left of the tracks.
    pub fn tool_column(&mut self, ui: &mut egui::Ui) {
        use crate::timeline::Tool;
        crate::chrome::flat(ui);
        ui.vertical_centered(|ui| {
            for (tool, action) in [
                (Tool::Select, ToolSelect),
                (Tool::Razor, ToolRazor),
                (Tool::Hand, ToolHand),
                (Tool::Zoom, ToolZoom),
            ] {
                let on = self.timeline.tool == tool;
                let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
                let style = ui.style().interact_selectable(&response, on);
                ui.painter().rect_filled(rect, style.corner_radius, style.weak_bg_fill);
                tool_glyph(ui.painter(), rect.center(), action, false, style.fg_stroke.color);
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, action.label()));
                let hint = self.hint(action);
                if response.on_hover_text(hint).clicked() {
                    self.run(action);
                }
            }
        });
    }

    /// The edits used most, right above the tracks.
    pub fn tool_strip(&mut self, ui: &mut egui::Ui) {
        // Air above and below, between the picture and the tracks.
        let margin = egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 12));
        // Wraps to a second row in a narrow window, instead of running off the edge.
        margin.show(ui, |ui| {
            // Names beside the icons come before the zoom slider: an icon alone does not say what it does.
            let named = ui.available_width() >= 880.0;
            let zooms = ui.available_width() >= 1060.0;
            let caption = |text| if named { text } else { "" };
            ui.horizontal_wrapped(|ui| {
                crate::chrome::flat(ui);
                // Close within a group, apart between groups.
                ui.spacing_mut().item_spacing.x = 4.0;
                let between = || egui::Separator::default().spacing(17.0);
                // Arrows everyone knows: no names, so that the row stays one.
                self.tool_icon(ui, "", Undo);
                self.tool_icon(ui, "", Redo);
                ui.add(between());
                self.tool_icon(ui, caption("자르기"), Split);
                self.tool_icon(ui, caption("삭제하고 당기기"), RippleDelete);
                self.tool_icon(ui, caption("마커"), Marker);
                if ui
                    .selectable_label(self.timeline.snapping, "스냅")
                    .on_hover_text(self.hint(Snap))
                    .clicked()
                {
                    self.run(Snap);
                }
                ui.add(between());
                let title = icon_button(ui, caption("제목 추가"), AddTitle, self.can(AddTitle), false)
                    .on_hover_text(AddTitle.label());
                let title = self.with_reason(title, AddTitle);
                egui::Popup::menu(&title).show(|ui| self.title_templates(ui));
                self.tool_icon(ui, caption("자막 추가"), AddSubtitle);
                let record = if self.recording() { "녹음 끝" } else { "녹음" };
                self.tool_icon(ui, record, Record);
                self.recording_controls(ui);
                ui.add(between());
                // In line with the rest: pinned to the right it would lie over them in a narrow window.
                // A narrow row keeps only "show all", to stay one and leave the tracks their room.
                if zooms {
                    magnifier(ui);
                    self.tool(ui, "−", ZoomOut);
                    let mut zoom = self.timeline.zoom;
                    let slider = egui::Slider::new(&mut zoom, crate::timeline::ZOOM)
                        .logarithmic(true)
                        .show_value(false);
                    if ui.add(slider).changed() {
                        self.timeline.zoom_to(zoom, self.playhead);
                    }
                    self.tool(ui, "+", ZoomIn);
                }
                self.tool(ui, "전체 보기", ZoomFit);
            })
        });
    }

    /// Playback controls and the time, centred under the picture.
    pub fn transport(&mut self, ui: &mut egui::Ui) {
        // Five playback buttons and the full screen one, all of one width, so the row can be centred.
        let (width, gap) = (36.0, 4.0);
        let buttons = 6.0 * width + 5.0 * gap;
        // In a narrow window the buttons get a row of their own under the time.
        if ui.available_width() < buttons + 230.0 {
            ui.horizontal(|ui| self.clock(ui));
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - buttons).max(0.0) / 2.0);
                self.playback_buttons(ui, width, gap);
            });
        } else {
            ui.horizontal(|ui| {
                let (left, full) = (ui.cursor().left(), ui.available_width());
                self.clock(ui);
                // Under the middle of the picture, or after the time when there is no room for that.
                let centred = left + (full - buttons) / 2.0;
                ui.add_space((centred - ui.cursor().left()).max(0.0));
                self.playback_buttons(ui, width, gap);
            });
        }
    }

    fn clock(&self, ui: &mut egui::Ui) {
        let rate = self.watched().rate;
        digits(ui, &timecode(rate, self.head()), 18.0, PLAYHEAD.of(ui.ctx()));
        let quiet = ui.visuals().weak_text_color();
        let total = format!("/ {}", timecode(rate, self.watched().duration()));
        digits(ui, &total, 13.0, quiet);
        if !matches!(self.speed(), 0 | 1) {
            ui.monospace(format!("{}x", self.speed()));
        }
    }

    fn playback_buttons(&mut self, ui: &mut egui::Ui, width: f32, gap: f32) {
        ui.spacing_mut().item_spacing.x = gap;
        crate::chrome::flat(ui);
        for action in [Home, StepBack, PlayPause, StepForward, End, Fullscreen] {
            let hint = self.hint(action);
            let button = ui.add(egui::Button::new("").min_size(vec2(width, 28.0)));
            let color = ui.style().interact(&button).fg_stroke.color;
            let on = match action {
                Fullscreen => self.view.fullscreen,
                _ => self.player.is_some(),
            };
            glyph(ui.painter(), button.rect.center(), action, on, color);
            named(&button, true, action);
            // Above, so that it does not cover the tool strip.
            let mut tip = egui::Tooltip::for_enabled(&button);
            tip.popup = tip.popup.align(egui::RectAlign::TOP);
            tip.show(|ui| ui.label(hint));
            if button.clicked() {
                self.run(action);
            }
        }
    }
}

/// Says that the slider and its buttons are the timeline's zoom.
fn magnifier(ui: &mut egui::Ui) {
    let (rect, response) = ui.allocate_exact_size(vec2(14.0, 28.0), egui::Sense::hover());
    response.on_hover_text("타임라인 확대/축소");
    let pen = Stroke::new(1.5, ui.visuals().weak_text_color());
    let c = rect.center() - vec2(1.5, 1.5);
    ui.painter().circle_stroke(c, 4.5, pen);
    ui.painter().line_segment([c + vec2(3.2, 3.2), c + vec2(7.0, 7.0)], pen);
}

fn icon_button(ui: &mut egui::Ui, text: &str, action: Action, enabled: bool, on: bool) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    let (icon, pad) = (14.0, 10.0);
    let gap = if text.is_empty() { 0.0 } else { 6.0 };
    // Drawn, not written: the arrow character comes out wrong with some system fonts.
    let menu = if action == AddTitle { 14.0 } else { 0.0 };
    let size = vec2(pad * 2.0 + icon + gap + galley.size().x + menu, 28.0);
    // Disabled as a widget, so that the pointer on it is told why and not what it would do.
    let response = ui.add_enabled(enabled, |ui: &mut egui::Ui| {
        ui.allocate_exact_size(size, egui::Sense::click()).1
    });
    let rect = response.rect;
    let style = *ui.style().interact(&response);
    let ink = if enabled {
        style.fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    ui.painter().rect_filled(rect, style.corner_radius, style.weak_bg_fill);
    let centre = egui::pos2(rect.left() + pad + icon / 2.0, rect.center().y);
    tool_glyph(ui.painter(), centre, action, on, ink);
    let at = egui::pos2(rect.left() + pad + icon + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, ink);
    if menu > 0.0 {
        let c = egui::pos2(rect.right() - pad - 3.0, rect.center().y);
        let points = vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)];
        ui.painter().add(egui::Shape::convex_polygon(points, ink, Stroke::NONE));
    }
    named(&response, enabled, action);
    response
}

/// A drawn button has no words of its own for a screen reader.
fn named(response: &egui::Response, enabled: bool, action: Action) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, action.label()));
}

/// The tool strip symbols, in a 14 pixel square around `c`.
fn tool_glyph(painter: &egui::Painter, c: egui::Pos2, action: Action, on: bool, color: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y);
    let pen = Stroke::new(1.5, color);
    let line = |points: Vec<egui::Pos2>| painter.add(egui::Shape::line(points, pen));
    // An arc round to an arrowhead, mirrored for redo: `s` is 1 for undo and -1 for redo.
    let turn = |s: f32| {
        let p = |t: f32| at(s * 5.5 * t.cos(), 5.5 * t.sin() + 1.0);
        let arc: Vec<_> = (0..=8).map(|i| p(1.2 - 3.6 * i as f32 / 8.0)).collect();
        let tip = p(-2.4);
        let d = (tip - arc[7]).normalized();
        let side = vec2(-d.y, d.x) * 3.0;
        line(arc);
        line(vec![tip - d * 3.0 + side, tip, tip - d * 3.0 - side]);
    };
    match action {
        // An arrow pointer.
        ToolSelect => {
            let points = [
                (-4.0, -7.0),
                (-4.0, 5.0),
                (-1.0, 2.0),
                (1.5, 7.0),
                (3.5, 6.0),
                (1.0, 1.0),
                (5.0, 1.0),
            ];
            painter.add(egui::Shape::closed_line(points.map(|(x, y)| at(x, y)).to_vec(), pen));
        }
        // A razor blade with its slot.
        ToolRazor => {
            let blade = egui::Rect::from_center_size(c, vec2(14.0, 9.0));
            painter.rect_stroke(blade, 1.0, pen, egui::StrokeKind::Inside);
            line(vec![at(-3.5, 0.0), at(3.5, 0.0)]);
        }
        // Arrows both ways: the tracks are dragged along.
        ToolHand => {
            line(vec![at(-7.0, 0.0), at(7.0, 0.0)]);
            line(vec![at(-4.0, -3.0), at(-7.0, 0.0), at(-4.0, 3.0)]);
            line(vec![at(4.0, -3.0), at(7.0, 0.0), at(4.0, 3.0)]);
        }
        ToolZoom => {
            painter.circle_stroke(at(-1.5, -1.5), 4.5, pen);
            line(vec![at(1.7, 1.7), at(6.0, 6.0)]);
        }
        Undo => turn(1.0),
        Redo => turn(-1.0),
        // Scissors: two blades crossing above their rings.
        Split => {
            for s in [-1.0, 1.0] {
                line(vec![at(s * 4.5, -7.0), at(-s * 2.0, 2.5)]);
                painter.circle_stroke(at(-s * 3.5, 4.5), 2.3, pen);
            }
        }
        AddTitle => {
            line(vec![at(-5.5, -3.5), at(-5.5, -6.0), at(5.5, -6.0), at(5.5, -3.5)]);
            line(vec![at(0.0, -6.0), at(0.0, 6.0)]);
            line(vec![at(-2.5, 6.0), at(2.5, 6.0)]);
        }
        // A screen with two lines of words at the bottom.
        AddSubtitle => {
            let screen = egui::Rect::from_center_size(c, vec2(14.0, 12.0));
            painter.rect_stroke(screen, 2.0, pen, egui::StrokeKind::Inside);
            line(vec![at(-4.0, 0.5), at(4.0, 0.5)]);
            line(vec![at(-4.0, 3.5), at(1.5, 3.5)]);
        }
        RippleDelete => {
            line(vec![at(-6.0, -4.5), at(6.0, -4.5)]);
            line(vec![at(-2.0, -4.5), at(-2.0, -7.0), at(2.0, -7.0), at(2.0, -4.5)]);
            line(vec![at(-4.5, -4.5), at(-3.8, 7.0), at(3.8, 7.0), at(4.5, -4.5)]);
        }
        Marker => {
            line(vec![at(-4.0, 7.0), at(-4.0, -7.0)]);
            let flag = vec![at(-4.0, -7.0), at(6.0, -3.5), at(-4.0, 0.0)];
            painter.add(egui::Shape::convex_polygon(flag, color, Stroke::NONE));
        }
        Record if on => {
            painter.rect_filled(
                egui::Rect::from_center_size(c, vec2(10.0, 10.0)),
                2.0,
                RECORD.of(painter.ctx()),
            );
        }
        _ => {
            painter.circle_filled(c, 5.5, RECORD.of(painter.ctx()));
        }
    }
}

/// The transport symbols, drawn here: the font's media characters come out as coloured emoji.
fn glyph(painter: &egui::Painter, c: egui::Pos2, action: Action, on: bool, color: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y);
    // A triangle with its flat side at `base` and its tip at `tip`.
    let triangle = |base: f32, tip: f32| {
        let points = vec![at(base, -6.0), at(tip, 0.0), at(base, 6.0)];
        painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    };
    let bar = |x: f32, width: f32| {
        let rect = egui::Rect::from_center_size(at(x, 0.0), vec2(width, 12.0));
        painter.rect_filled(rect, 0.0, color);
    };
    let chevron = |back: f32, tip: f32| {
        let points = vec![at(back, -5.0), at(tip, 0.0), at(back, 5.0)];
        painter.add(egui::Shape::line(points, Stroke::new(1.8, color)));
    };
    match action {
        Home => {
            bar(-5.0, 2.0);
            triangle(5.0, -4.0);
        }
        // One frame: a step up to a line, unlike the filled jumps to the ends.
        StepBack => {
            bar(-3.5, 1.8);
            chevron(3.5, -0.5);
        }
        PlayPause if on => {
            bar(-3.0, 3.0);
            bar(3.0, 3.0);
        }
        PlayPause => triangle(-4.0, 6.0),
        StepForward => {
            bar(3.5, 1.8);
            chevron(-3.5, 0.5);
        }
        // Four corners, pointing out to fill the screen and in to leave it.
        Fullscreen => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let (corner, arm) = if on { (2.5, 4.0) } else { (6.5, -4.0) };
                let points = vec![
                    at(x * (corner + arm), y * corner),
                    at(x * corner, y * corner),
                    at(x * corner, y * (corner + arm)),
                ];
                painter.add(egui::Shape::line(points, Stroke::new(1.8, color)));
            }
        }
        _ => {
            triangle(-5.0, 4.0);
            bar(5.0, 2.0);
        }
    }
}
