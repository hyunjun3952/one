//! Exporting, and closing the window while there is something to lose.
use super::*;

#[test]
fn only_the_marked_stretch_is_exported() {
    let mut app = app("range");
    let marked = |app: &App| export_panel::ranged(app.editor.project(), app.timeline.marks);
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
    app.exporting.running = Some(running());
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
    app.exporting.running = None;
    app.workers.decoding.pop().unwrap().join().unwrap();
}

#[test]
fn shortcuts_work_during_an_export() {
    let mut app = app("export-keys");
    app.exporting.running = Some(running());
    app.playhead = 4 * SECOND;
    press(&mut app, &egui::Context::default(), egui::Key::S);
    assert_eq!(app.editor.project().clips().count(), 2);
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

/// A minimised window gets `logic` only, and that only when it was asked for: autosave must go on and keep asking.
#[test]
fn a_hidden_window_saves_and_asks_to_be_woken_until_it_has() {
    let mut app = app("hidden-save");
    let ctx = egui::Context::default();
    hidden(&mut app, &ctx);
    assert!(app.editor.pending_save() && ctx.has_requested_repaint());
    std::thread::sleep(Duration::from_millis(1100));
    hidden(&mut app, &ctx);
    assert!(!app.editor.pending_save() && app.editor.path.is_file());
}

#[test]
fn playback_ends_in_a_hidden_window() {
    let mut app = app("hidden-end");
    let ctx = egui::Context::default();
    app.play(1);
    hidden(&mut app, &ctx);
    assert!(app.speed() == 1 && ctx.has_requested_repaint());
    app.player
        .as_ref()
        .unwrap()
        .lose_device(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
    hidden(&mut app, &ctx);
    assert_eq!(app.speed(), 0);
}

/// What a background job came to is taken in without a drawing: the download of the speech model goes on to
/// what it was for.
#[test]
fn a_finished_job_is_taken_in_by_a_hidden_window() {
    let mut app = app("hidden-job");
    let job = crate::subtitles::Listening::idle(app.editor.snapshot());
    job.done(vec![one_core::Cue {
        start: 0,
        duration: SECOND,
        text: "a".into(),
        words: Vec::new(),
        style: Default::default(),
    }]);
    app.speech.listening = Some(job);
    hidden(&mut app, &egui::Context::default());
    assert_eq!(app.editor.project().subtitles.len(), 1);
}

/// The last edit is on the disk, and the sound off, before anything slow is waited for: a window that looks frozen
/// gets killed.
#[test]
fn quitting_saves_before_it_waits() {
    let mut app = app("quit-save");
    let (file, path) = (app.editor.path.clone(), app.editor.path.clone());
    let (go, wait) = channel::<()>();
    app.workers.keep(std::thread::spawn(move || {
        let _ = wait.recv_timeout(Duration::from_secs(10));
    }));
    app.play(1);
    app.speech.listening = Some(crate::subtitles::Listening::idle(app.editor.snapshot()));
    let seen = std::thread::spawn(move || {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !path.is_file() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        let saved = path.is_file();
        let _ = go.send(());
        saved
    });
    eframe::App::on_exit(&mut app);
    assert!(seen.join().unwrap(), "saved only after the wait");
    assert!(app.player.is_none(), "still playing");
    assert!(app.speech.listening.is_none(), "still waited for as long as it takes");
    assert_eq!(load(&file).unwrap().clips().count(), 1);
}
