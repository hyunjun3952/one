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

/// `action` as the latest of `recent`, once.
fn used(recent: &mut Vec<Action>, action: Action) {
    recent.retain(|&a| a != action);
    recent.insert(0, action);
    recent.truncate(REMEMBERED);
}

impl App {
    pub fn palette_ui(&mut self, ctx: &egui::Context) {
        let Some(mut query) = self.palette.take() else {
            return;
        };
        let found = ranked(matches(&query), &self.palette_recent);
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
                        .hint_text("하려는 일을 입력 (예: 확대, 자막)")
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
                        .keys
                        .of(action)
                        .into_iter()
                        .next()
                        .map(keys::shown)
                        .unwrap_or_default();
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
                    ui.weak("맞는 동작이 없습니다");
                }
            });
        // A press anywhere else puts it away.
        if let (Some(window), Some(at)) = (window, ctx.input(|i| i.pointer.press_origin()))
            && ctx.input(|i| i.pointer.any_pressed())
        {
            close |= !window.response.rect.contains(at);
        }
        if run.is_none() && !close {
            self.palette = Some(query);
        }
        if let Some(action) = run {
            used(&mut self.palette_recent, action);
            self.run(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_part_of_a_name_finds_the_actions_in_any_case() {
        let zoom = matches("확대");
        assert!(zoom.contains(&Action::ZoomIn));
        assert!(!zoom.contains(&Action::Split));
        assert_eq!(matches("  타임라인 전체 ").first(), Some(&Action::ZoomFit));
        assert!(matches("zzzz").is_empty());
    }

    #[test]
    fn what_was_used_lately_comes_first_and_the_rest_keeps_menu_order() {
        let found = vec![Action::PlayPause, Action::Split, Action::ZoomFit, Action::Undo];
        let recent = [Action::ZoomFit, Action::Marker, Action::Split];
        // Marker is not in `found`, so it is not added.
        assert_eq!(
            ranked(found.clone(), &recent),
            [Action::ZoomFit, Action::Split, Action::PlayPause, Action::Undo]
        );
        assert_eq!(ranked(found.clone(), &[]), found);
    }

    #[test]
    fn using_an_action_again_moves_it_to_the_front_and_the_list_is_capped() {
        let mut recent = vec![Action::Split, Action::Undo];
        used(&mut recent, Action::Undo);
        assert_eq!(recent, [Action::Undo, Action::Split]);
        for &a in Action::ALL.iter().take(20) {
            used(&mut recent, a);
        }
        assert_eq!(recent.len(), REMEMBERED);
    }

    /// Runs the palette for a frame with `keys` pressed.
    fn frame(app: &mut App, ctx: &egui::Context, keys: &[egui::Key]) {
        let events = keys
            .iter()
            .flat_map(|&key| {
                [true, false].map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
            })
            .collect();
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.palette_ui(&ui.ctx().clone()));
        output.textures_delta.clear();
    }

    fn app() -> App {
        let data = std::env::temp_dir().join(format!("one-palette-{}", std::process::id()));
        App::new(&egui::Context::default(), data)
    }

    #[test]
    fn enter_runs_the_first_match_and_closes_the_palette() {
        let (mut app, ctx) = (app(), egui::Context::default());
        let before = app.timeline.zoom;
        app.palette = Some("확대".into());
        frame(&mut app, &ctx, &[]);
        assert!(app.palette.is_some());
        frame(&mut app, &ctx, &[egui::Key::Enter]);
        assert!(app.palette.is_none(), "still open");
        assert!(app.timeline.zoom > before, "zoom in was not run");
    }

    #[test]
    fn a_click_outside_closes_the_palette_and_one_inside_does_not() {
        let press = |at: egui::Pos2| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let input = |events| egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
            ..Default::default()
        };
        let (mut app, ctx) = (app(), egui::Context::default());
        app.palette = Some(String::new());
        let run = |app: &mut App, events| {
            let mut output = ctx.run_ui(input(events), |ui| app.palette_ui(&ui.ctx().clone()));
            output.textures_delta.clear();
        };
        run(&mut app, vec![]);
        // The window hangs at the top middle: 60 px down, 420 wide.
        run(&mut app, vec![press(egui::pos2(450.0, 80.0))]);
        assert!(app.palette.is_some(), "a click on the box closed it");
        run(&mut app, vec![press(egui::pos2(40.0, 560.0))]);
        assert!(app.palette.is_none());
    }

    #[test]
    fn escape_closes_the_palette_without_running_anything() {
        let (mut app, ctx) = (app(), egui::Context::default());
        let before = app.timeline.zoom;
        app.palette = Some("확대".into());
        frame(&mut app, &ctx, &[]);
        frame(&mut app, &ctx, &[egui::Key::Escape]);
        assert!(app.palette.is_none());
        assert_eq!(app.timeline.zoom, before);
    }

    #[test]
    fn an_empty_query_lists_everything_but_the_palette() {
        assert_eq!(matches("").len(), Action::ALL.len() - 1);
        assert!(!matches("").contains(&Action::Palette));
    }
}
