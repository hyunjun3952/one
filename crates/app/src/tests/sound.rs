use crate::App;
use eframe::egui;
use one_core::SECOND;

#[test]
fn highlights_wait_for_the_waveform_and_come_off_in_one_undo() {
    let data = crate::tests::support::data_dir("highlights");
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let id = p.add_media(env!("CARGO_MANIFEST_DIR").into(), 600 * SECOND, None, 1);
        p.append(id);
    });
    app.suggest_highlights();
    assert!(app.editor.project.markers.is_empty(), "no waveform yet");
    let mut wave = vec![60u8; 60_000];
    wave[20_000..21_000].fill(230);
    app.library.peaks.insert((app.editor.project.media[0].id, 0), wave);
    app.suggest_highlights();
    let marked: Vec<_> = app.editor.project.markers.iter().map(|m| m.note.as_str()).collect();
    assert_eq!(marked, ["하이라이트 1", "하이라이트 1 끝"]);
    app.editor.undo();
    assert!(app.editor.project.markers.is_empty());
}
