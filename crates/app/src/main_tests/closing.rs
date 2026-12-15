//! Exporting, and closing the window while there is something to lose.
use super::*;

#[test]
fn only_the_marked_stretch_is_exported() {
    let mut app = app("range");
    let marked = |app: &App| export_panel::ranged(&app.editor.project, app.timeline.marks);
    app.playhead = 2 * SECOND;
    app.run(Action::MarkIn);
    app.playhead = 5 * SECOND;
    app.run(Action::MarkOut);
    assert_eq!(marked(&app), (2 * SECOND, 5 * SECOND));
    app.run(Action::ClearMarks);
    assert_eq!(app.timeline.marks, (None, None));
    assert_eq!(marked(&app), (0, 10 * SECOND));
}

#[test]
fn escape_leaves_full_screen_during_an_export() {
    let mut app = app("export-esc");
    app.view.fullscreen = true;
    app.exporting.running = Some(Running {
        done: Default::default(),
        total: Default::default(),
        cancel: Default::default(),
        result: Default::default(),
        thread: None,
    });
    press(&mut app, &egui::Context::default(), egui::Key::Escape);
    assert!(!app.view.fullscreen);
}

#[test]
fn closing_during_an_export_asks_first() {
    let mut app = app("close-export");
    let ctx = egui::Context::default();
    app.editor.save_now(&app.data).unwrap();
    assert!(!close_refused(&mut app, &ctx), "nothing to lose");
    app.exporting.running = Some(running());
    assert!(close_refused(&mut app, &ctx));
}

#[test]
fn closing_when_the_project_cannot_be_saved_asks_first() {
    let mut app = app("close-unsaved");
    std::fs::create_dir_all(&app.data).unwrap();
    // A folder where the file should go.
    app.editor.path = app.data.clone();
    assert!(close_refused(&mut app, &egui::Context::default()));
}

/// A hidden window draws nothing, so the next export must not wait for a drawing.
#[test]
fn the_next_export_starts_without_a_drawing() {
    let mut app = app("queue");
    app.open_export();
    app.queue_export(app.exporting.window.unwrap(), app.data.join("out.mp4"));
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::logic(&mut app, &ctx, &mut frame);
    assert!(app.exporting.running.is_some());
    app.exporting
        .running
        .take()
        .and_then(|r| r.thread)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn shortcuts_work_during_an_export() {
    let mut app = app("export-keys");
    app.exporting.running = Some(running());
    app.playhead = 4 * SECOND;
    press(&mut app, &egui::Context::default(), egui::Key::S);
    assert_eq!(app.editor.project.clips().count(), 2);
}

#[test]
fn closing_during_an_export_still_tells_of_a_project_that_cannot_be_saved() {
    let mut app = app("close-both");
    std::fs::create_dir_all(&app.data).unwrap();
    app.editor.path = app.data.clone();
    app.exporting.running = Some(running());
    assert!(close_refused(&mut app, &egui::Context::default()));
    let why = app.quit_question.unwrap();
    assert!(why.contains("내보내기") && why.contains("저장하지 못했습니다"), "{why}");
}

#[test]
fn the_export_is_of_the_whole_project_after_entering_a_sequence() {
    let mut app = with_a_clip("export-nest");
    app.run(Action::Nest);
    app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
    app.open_export();
    app.run(Action::OpenSequence);
    app.timeline.marks = (Some(3 * SECOND), None);
    let mut form = app.exporting.window.unwrap();
    form.marked_only = true;
    app.queue_export(form, "/nowhere/x.mp4".into());
    let queued = &app.exporting.queue[0];
    assert!(
        queued.project.media.iter().any(|m| m.generated.is_some()),
        "the sequence clip"
    );
    assert_eq!(queued.settings.range, Some((SECOND, 2 * SECOND)));
}
