use super::*;
use crate::tests::support::{app_with_a_file, data_dir, frame};
use eframe::{App as _, egui};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Runs what the app does on every frame, drawn or not, until `done`.
fn run_until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let (ctx, began) = (app.ctx.clone(), Instant::now());
    while !done(app) {
        assert!(began.elapsed() < Duration::from_secs(30), "{what}");
        frame(&ctx, egui::RawInput::default(), |ui| {
            app.logic(ui.ctx(), &mut eframe::Frame::_new_kittest());
        });
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_open_file_dialog_holds_up_neither_the_autosave_nor_the_next_export() {
    let (mut app, _) = app_with_a_file(data_dir("file-dialog"));
    let (choose, chosen) = channel::<&str>();
    app.ask_file(move |_| chosen.recv().ok(), |app, name| app.message = name.to_owned());
    assert!(app.editor.pending_save());
    run_until(&mut app, "autosave", |app| !app.editor.pending_save());

    app.open_export_as(one_media::Codec::Wav);
    let form = app.exporting.window.unwrap();
    for name in ["one.wav", "two.wav"] {
        app.queue_export(form, app.data.join(name));
    }
    // The clip's file does not exist: each export ends with that, and the next one starts.
    run_until(&mut app, "exports", |app| {
        app.exporting.queue.is_empty() && app.exporting.running.is_none()
    });

    // A second dialog is not opened over the first, whose answer still arrives.
    app.ask_file(|_| Some(()), |_, ()| panic!("a second dialog"));
    assert!(app.asking.is_some());
    choose.send("picked").unwrap();
    run_until(&mut app, "the answer", |app| app.asking.is_none());
    assert_eq!(app.message, "picked");
}

#[test]
fn a_dismissed_or_broken_dialog_lets_the_next_one_open() {
    let (mut app, _) = app_with_a_file(data_dir("file-dialog-dismissed"));
    app.ask_file(|_| None, |_, ()| panic!("nothing was chosen"));
    run_until(&mut app, "dismissed", |app| app.asking.is_none());
    app.ask_file(|_| -> Option<()> { panic!("no dialog") }, |_, ()| {});
    run_until(&mut app, "broken", |app| app.asking.is_none());
    assert!(app.errors.lock().unwrap().as_ref().unwrap().contains("no dialog"));
}

/// Its answer was for the project that was left, where the ids mean other clips.
#[test]
fn a_dialog_of_the_last_project_is_not_answered_in_the_next() {
    let (mut app, _) = app_with_a_file(data_dir("file-dialog-left"));
    app.ask_file(|_| Some(()), |_, ()| panic!("answered in the next project"));
    let next = app.data.join("next.one.json");
    app.new_project_at(next);
    assert!(app.asking.is_none());
}
