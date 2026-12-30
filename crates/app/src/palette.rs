//! The command palette: type a few letters of what you want to do, press Enter.
use crate::App;
use crate::keys::{self, Action};
use eframe::egui;

/// The actions whose name has `query` in it (any case), in menu order. The palette itself is left out.
pub fn matches(query: &str) -> Vec<Action> {
    let query = query.trim().to_lowercase();
    Action::ALL
        .iter()
        .copied()
        .filter(|&a| a != Action::Palette && a.label().to_lowercase().contains(&query))
        .collect()
}

/// How many used actions the palette remembers.
const REMEMBERED: usize = 8;

/// `found` with the actions used lately first (latest first), the rest in menu order.
pub fn ranked(found: Vec<Action>, recent: &[Action]) -> Vec<Action> {
    let mut ranked: Vec<Action> = recent.iter().copied().filter(|a| found.contains(a)).collect();
    ranked.extend(found.into_iter().filter(|a| !recent.contains(a)));
    ranked
}

#[derive(Default)]
pub(crate) struct Palette {
    /// What is typed in it; None when it is closed.
    pub query: Option<String>,
    /// What it ran lately, latest first.
    pub recent: Vec<Action>,
}

impl Palette {
    /// Opens it, or closes it when it is open.
    pub fn toggle(&mut self) {
        self.query = self.query.is_none().then(String::new);
    }

    /// `action` as the latest, once.
    fn used(&mut self, action: Action) {
        self.recent.retain(|&a| a != action);
        self.recent.insert(0, action);
        self.recent.truncate(REMEMBERED);
    }
}

impl App {
    pub fn palette_ui(&mut self, ctx: &egui::Context) {
        let Some(mut query) = self.palette.query.take() else {
            return;
        };
        let found = ranked(matches(&query), &self.palette.recent);
        let found: Vec<Action> = found.into_iter().filter(|&a| self.can(a)).collect();
        let (mut run, mut close) = (None, ctx.input(|i| i.key_pressed(egui::Key::Escape)));
        let window = egui::Window::new("명령")
            .title_bar(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
            .fixed_size([420.0, 0.0])
            .show(ctx, |ui| {
                let input = ui.add(
                    egui::TextEdit::singleline(&mut query)
                        .hint_text("명령 검색")
                        .desired_width(f32::INFINITY),
                );
                input.request_focus();
                // Not `lost_focus`: asking for the focus above takes it back in the same frame.
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    run = found.first().copied();
                }
                ui.add_space(4.0);
                for &action in found.iter().take(10) {
                    let keys = self
                        .shortcuts
                        .map
                        .of(action)
                        .into_iter()
                        .next()
                        .map_or_default(keys::shown);
                    let row = ui.horizontal(|ui| {
                        ui.set_min_width(ui.available_width());
                        let r = ui.selectable_label(Some(&action) == found.first(), action.label());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(keys));
                        r
                    });
                    if row.inner.clicked() {
                        run = Some(action);
                    }
                }
                if found.is_empty() {
                    ui.weak("검색 결과 없음");
                }
            });
        // A press anywhere else puts it away.
        if let (Some(window), Some(at)) = (window, ctx.input(|i| i.pointer.press_origin()))
            && ctx.input(|i| i.pointer.any_pressed())
        {
            close |= !window.response.rect.contains(at);
        }
        if run.is_none() && !close {
            self.palette.query = Some(query);
        }
        if let Some(action) = run {
            self.palette.used(action);
            self.run(action);
        }
    }
}

#[cfg(test)]
#[path = "tests/palette.rs"]
mod tests;
