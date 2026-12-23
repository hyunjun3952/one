use super::*;

#[test]
fn a_picture_is_written_off_the_ui_thread_and_reported() {
    let data = crate::tests::support::data_dir("picture");
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    let ui = std::thread::current().id();
    app.save_picture(data.join("frame.png"), move |_, _| {
        assert_ne!(std::thread::current().id(), ui);
        Ok(())
    });
    for thread in app.workers.decoding.drain(..) {
        thread.join().unwrap();
    }
    app.analyze(&ctx);
    assert!(app.message.starts_with("저장:"), "{}", app.message);
}

/// Each preview has decoders of its own, and one given up is still being made.
#[test]
fn a_thumbnail_preview_is_not_started_beside_another() {
    let data = crate::tests::support::data_dir("thumb-twice");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let alive = std::sync::Arc::new(());
    app.thumbnail = Some(Thumbnail {
        making: std::sync::Arc::downgrade(&alive),
        ..Default::default()
    });
    let mut probe = crate::tests::probe::Probe::default();
    let before = app.workers.decoding.len();
    probe.click("미리보기", |ui| app.thumbnail_ui(ui.ctx()));
    assert_eq!(app.workers.decoding.len(), before);
    drop(alive);
    probe.click("미리보기", |ui| app.thumbnail_ui(ui.ctx()));
    assert_eq!(app.workers.decoding.len(), before + 1);
    eframe::App::on_exit(&mut app);
}
