use crate::tests::support::press;
use crate::{Action, App};
use eframe::egui;
use one_core::{Project, SECOND, Time, VideoInfo};

/// A 10 s file, on the timeline once.
fn app(name: &str) -> (App, u32) {
    let data = crate::tests::support::data_dir(&format!("src-{name}"));
    let mut app = App::new(&egui::Context::default(), data);
    let mut media = 0;
    app.editor.edit(|p| {
        *p = Project::default();
        let info = VideoInfo {
            width: 640,
            height: 360,
            rate: one_core::Rate { num: 30, den: 1 },
        };
        media = p.add_media("v.mp4".into(), 10 * SECOND, Some(info), 1);
        p.append(media);
    });
    (app, media)
}

fn mark(app: &mut App, from: Time, to: Time) {
    app.seek(from);
    app.run(Action::MarkIn);
    app.seek(to);
    app.run(Action::MarkOut);
}

/// Start, length and source start of the picture clips, in seconds.
fn picture(app: &App) -> Vec<(Time, Time, Time)> {
    let clips = &app.editor.project().tracks[0].clips;
    clips
        .iter()
        .map(|c| (c.start / SECOND, c.duration / SECOND, c.source_in / SECOND))
        .collect()
}

#[test]
fn the_marked_part_of_a_source_goes_in_at_the_timeline_playhead_as_one_step() {
    let (mut app, media) = app("insert");
    app.playhead = 4 * SECOND;
    app.open_source(media);
    mark(&mut app, 2 * SECOND, 5 * SECOND);
    assert_eq!(app.timeline.marks, (None, None), "the export range is not touched");
    assert_eq!(app.playhead, 4 * SECOND, "seeking in the source leaves the timeline");
    press(&mut app, &egui::Context::default(), egui::Key::B);
    assert_eq!(picture(&app), [(0, 4, 0), (4, 3, 2), (7, 6, 4)]);
    assert_eq!(app.playhead, 7 * SECOND, "the next one goes after it");
    assert!(app.source.is_some(), "for another part of the same file");
    app.run(Action::Undo);
    assert_eq!(picture(&app), [(0, 10, 0)]);
}

#[test]
fn the_marked_part_of_a_source_is_appended() {
    let (mut app, media) = app("append");
    app.open_source(media);
    mark(&mut app, SECOND, 3 * SECOND);
    press(&mut app, &egui::Context::default(), egui::Key::A);
    assert_eq!(picture(&app), [(0, 10, 0), (10, 2, 1)]);
}

#[test]
fn the_right_click_menu_says_that_the_source_is_in_the_way() {
    let (mut app, media) = app("menu-reason");
    app.open_source(media);
    let split = app.menu_state().into_iter().find(|a| a.0 == Action::Split).unwrap();
    assert!(!split.2);
    assert!(split.3.is_some_and(|why| why.contains("원본 보기")), "{:?}", split.3);
}

#[test]
fn a_source_cannot_be_edited_by_timeline_keys_and_escape_goes_back() {
    let (mut app, media) = app("escape");
    app.playhead = 4 * SECOND;
    app.open_source(media);
    press(&mut app, &egui::Context::default(), egui::Key::S);
    assert_eq!(picture(&app), [(0, 10, 0)]);
    assert!(!app.can(Action::Split));
    app.run(Action::End);
    assert_eq!(app.head(), 10 * SECOND);
    press(&mut app, &egui::Context::default(), egui::Key::Escape);
    assert!(app.source.is_none());
    assert_eq!((app.head(), app.playhead), (4 * SECOND, 4 * SECOND));
}

#[test]
fn a_source_plays_on_its_own_and_an_edit_does_not_restart_it() {
    let (mut app, media) = app("play");
    app.open_source(media);
    app.run(Action::PlayPause);
    assert_eq!(app.speed(), 1);
    let started = app.player.as_ref().unwrap().begun();
    app.editor.edit(|p| p.tracks[1].muted = true);
    app.follow_edits();
    assert_eq!(app.player.as_ref().unwrap().begun(), started);
}

#[test]
fn a_source_taken_out_of_the_list_is_closed() {
    let (mut app, _) = app("gone");
    let mut other = 0;
    app.editor
        .edit(|p| other = p.add_media("b.wav".into(), 5 * SECOND, None, 1));
    app.open_source(other);
    app.editor.undo();
    app.follow_edits();
    assert!(app.source.is_none());
}

#[test]
fn the_match_frame_key_opens_the_file_of_the_clip() {
    let (mut app, media) = app("match");
    let shift = egui::Modifiers::SHIFT;
    let key = egui::Event::Key {
        key: egui::Key::V,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: shift,
    };
    crate::tests::support::send(
        &mut app,
        &egui::Context::default(),
        vec![egui::Event::ModifiersChanged(shift), key],
    );
    assert_eq!(app.source.as_ref().map(|s| s.media), Some(media));
}

#[test]
fn dragging_the_bar_under_a_source_scrubs_it() {
    let (mut app, media) = app("scrub");
    app.open_source(media);
    let ctx = egui::Context::default();
    let button =
        |pos, pressed| crate::tests::support::pointer(pos, egui::PointerButton::Primary, pressed, Default::default());
    let mut frame = |events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.source_bar(ui));
        output.textures_delta.clear();
        (app.head(), app.scrubbing())
    };
    let (from, to) = (egui::pos2(100.0, 8.0), egui::pos2(300.0, 8.0));
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
    let (at, scrubbing) = frame(vec![egui::Event::PointerMoved(to)]);
    assert!(scrubbing, "the preview may show a nearby picture until the drag stops");
    let (_, scrubbing) = frame(vec![button(to, false)]);
    assert!((7 * SECOND..8 * SECOND).contains(&at), "{}", at / SECOND);
    assert!(!scrubbing);
}

/// The "제목 추가" button and menu do not go through `run`, which keeps the timeline as it is under a source.
#[test]
fn no_title_or_adjustment_is_added_while_a_source_is_open() {
    let (mut app, media) = app("title");
    app.open_source(media);
    let before = app.editor.project().clone();
    app.add_title(0);
    app.add_adjustment();
    assert_eq!(*app.editor.project(), before);
}

#[test]
fn the_source_bar_marks_both_ends_of_the_clip() {
    let (mut app, media) = app("mark-buttons");
    app.open_source(media);
    let mut probe = crate::tests::probe::Probe::default();
    *app.head_mut() = SECOND;
    probe.click("시작점", |ui| app.source_bar(ui));
    *app.head_mut() = 2 * SECOND;
    probe.click("끝점", |ui| app.source_bar(ui));
    assert_eq!(app.marks(), (Some(SECOND), Some(2 * SECOND)));
}

#[test]
fn the_timeline_gets_its_height_back_when_the_source_closes() {
    let (mut app, media) = app("height");
    app.view.sizes[0] = 300;
    let ctx = egui::Context::default();
    let draw = |app: &mut App| {
        for _ in 0..15 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0))),
                ..Default::default()
            };
            crate::tests::support::frame(&ctx, input, |ui| app.workspace(ui));
        }
    };
    draw(&mut app);
    assert_eq!(app.view.sizes[0], 300);
    app.open_source(media);
    draw(&mut app);
    app.close_source();
    draw(&mut app);
    assert_eq!(app.view.sizes[0], 300);
}
