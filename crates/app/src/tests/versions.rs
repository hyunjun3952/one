use crate::App;
use eframe::egui;
use one_core::{Marker, SECOND};

/// Restoring leaves the sequences, so what was remembered for the way out of them goes too: an export from
/// inside one opened later would otherwise take those old in and out marks.
#[test]
fn a_version_restored_inside_a_sequence_leaves_it_with_its_marks() {
    let data = crate::tests::support::data_dir("versions");
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.editor.edit(|p| {
        let id = p.add_media("a.mp4".into(), 4 * SECOND, None, 1);
        p.append(id);
    });
    let clips: Vec<u32> = app.editor.project().clips().map(|c| c.id).collect();
    app.editor.edit(|p| {
        p.nest(&clips);
    });
    let version = app.editor.save_version("").unwrap();
    app.editor.edit(|p| p.markers.push(Marker::new(0)));
    app.timeline.selected = vec![app.editor.project().clips().next().unwrap().id];
    app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
    app.open_sequence();
    assert!(app.editor.nested());
    app.restore_version(&version);
    assert!(!app.editor.nested() && app.editor.project().markers.is_empty());
    assert!(app.returns.is_empty());
    assert_eq!(app.timeline.marks, (Some(SECOND), Some(2 * SECOND)));
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_version_is_saved_and_brought_back_from_the_window() {
    let data = crate::tests::support::data_dir("versions-window");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    app.editor.path = data.join("p.one.json");
    app.versions_name = Some("first".to_owned());
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("지금 상태 저장", |ui| app.versions_ui(&ui.ctx().clone()));
    let saved = app.editor.versions();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        app.versions_name.as_deref(),
        Some(""),
        "the field is cleared for the next one"
    );
    let before = app.editor.project().clone();
    app.editor.edit(|p| p.markers.push(Marker::new(0)));
    probe.click("first · 방금", |ui| app.versions_ui(&ui.ctx().clone()));
    assert_eq!(app.editor.project().markers, before.markers);
    app.editor.undo();
    assert_eq!(app.editor.project().markers.len(), 1);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_version_is_listed_by_name_and_age() {
    assert_eq!(super::label("1000-초안", 1030), "초안 · 방금");
    assert_eq!(super::label("1000", 1000 + 7200), "2시간 전");
    assert_eq!(super::label("1000-a-b", 1000 + 3 * 86400), "a-b · 3일 전");
    assert_eq!(super::label("손으로 넣은 파일", 5000), "손으로 넣은 파일");
}
