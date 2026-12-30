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
    let mut palette = Palette {
        recent: vec![Action::Split, Action::Undo],
        ..Default::default()
    };
    palette.used(Action::Undo);
    assert_eq!(palette.recent, [Action::Undo, Action::Split]);
    for &a in Action::ALL.iter().take(20) {
        palette.used(a);
    }
    assert_eq!(palette.recent.len(), REMEMBERED);
}

#[test]
fn the_same_shortcut_opens_an_empty_palette_and_closes_it() {
    let mut palette = Palette::default();
    palette.toggle();
    assert_eq!(palette.query.as_deref(), Some(""));
    palette.query = Some("a".into());
    palette.toggle();
    assert_eq!(palette.query, None);
}

/// Runs the palette for a frame with `keys` pressed.
fn frame(app: &mut App, ctx: &egui::Context, keys: &[egui::Key]) {
    let events = keys
        .iter()
        .flat_map(|&key| [true, false].map(|pressed| crate::tests::support::key_event(key, pressed)))
        .collect();
    let input = screen(events);
    crate::tests::support::frame(ctx, input, |ui| app.palette_ui(&ui.ctx().clone()));
}

fn screen(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
        ..Default::default()
    }
}

/// An app with the palette open on query, drawn once.
fn asking(query: &str) -> (App, egui::Context) {
    let (mut app, ctx) = (app(), egui::Context::default());
    app.palette.query = Some(query.into());
    frame(&mut app, &ctx, &[]);
    (app, ctx)
}

fn app() -> App {
    let data = crate::tests::support::data_dir("palette");
    App::new(&egui::Context::default(), data)
}

#[test]
fn enter_runs_the_first_match_and_closes_the_palette() {
    let (mut app, ctx) = asking("확대");
    let before = app.timeline.zoom;
    assert!(app.palette.query.is_some());
    frame(&mut app, &ctx, &[egui::Key::Enter]);
    assert!(app.palette.query.is_none(), "still open");
    assert!(app.timeline.zoom > before, "zoom in was not run");
}

#[test]
fn a_click_outside_closes_the_palette_and_one_inside_does_not() {
    let press =
        |at: egui::Pos2| crate::tests::support::pointer(at, egui::PointerButton::Primary, true, egui::Modifiers::NONE);
    let (mut app, ctx) = (app(), egui::Context::default());
    app.palette.query = Some(String::new());
    let run = |app: &mut App, events| {
        crate::tests::support::frame(&ctx, screen(events), |ui| app.palette_ui(&ui.ctx().clone()));
    };
    run(&mut app, vec![]);
    // The window hangs at the top middle: 60 px down, 420 wide.
    run(&mut app, vec![press(egui::pos2(450.0, 80.0))]);
    assert!(app.palette.query.is_some(), "a click on the box closed it");
    run(&mut app, vec![press(egui::pos2(40.0, 560.0))]);
    assert!(app.palette.query.is_none());
}

#[test]
fn escape_closes_the_palette_without_running_anything() {
    let (mut app, ctx) = asking("확대");
    let before = app.timeline.zoom;
    frame(&mut app, &ctx, &[egui::Key::Escape]);
    assert!(app.palette.query.is_none());
    assert_eq!(app.timeline.zoom, before);
}
