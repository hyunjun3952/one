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
    let clips: Vec<u32> = app.editor.project.clips().map(|c| c.id).collect();
    app.editor.edit(|p| {
        p.nest(&clips);
    });
    let version = app.editor.save_version("").unwrap();
    app.editor.edit(|p| p.markers.push(Marker::new(0)));
    app.timeline.selected = vec![app.editor.project.clips().next().unwrap().id];
    app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
    app.open_sequence();
    assert!(app.editor.nested());
    app.restore_version(&version);
    assert!(!app.editor.nested() && app.editor.project.markers.is_empty());
    assert!(app.returns.is_empty());
    assert_eq!(app.timeline.marks, (Some(SECOND), Some(2 * SECOND)));
    std::fs::remove_dir_all(data).unwrap();
}
