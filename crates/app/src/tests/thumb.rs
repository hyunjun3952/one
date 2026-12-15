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
    assert!(app.message.starts_with("저장했습니다"), "{}", app.message);
}
