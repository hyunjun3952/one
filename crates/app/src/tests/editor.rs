use super::*;

fn data(name: &str) -> PathBuf {
    let d = crate::tests::support::data_dir(&format!("editor-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn saved_projects_are_listed_newest_first_once_each_and_only_so_many() {
    let dir = data("recent");
    assert!(Editor::recent(&dir).is_empty());
    let mut e = Editor::new(Project::default(), dir.join("a.one.json"));
    e.save_now(&dir).unwrap();
    e.path = dir.join("b.one.json");
    e.save_now(&dir).unwrap();
    e.path = dir.join("a.one.json");
    e.save_now(&dir).unwrap();
    assert_eq!(Editor::recent(&dir), [dir.join("a.one.json"), dir.join("b.one.json")]);
    let many: Vec<PathBuf> = (0..20).map(|i| PathBuf::from(format!("{i}.json"))).collect();
    assert_eq!(Editor::remember(many, Path::new("x.json")).len(), RECENT);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_write_that_fails_leaves_the_list_of_projects_as_it_was() {
    let dir = data("atomic");
    let mut e = Editor::new(Project::default(), dir.join("a.one.json"));
    e.save_now(&dir).unwrap();
    crate::tests::support::refuse_writes(&dir.join("last.txt"), true);
    e.path = dir.join("b.one.json");
    assert!(e.save_now(&dir).is_err());
    let last = std::fs::read_to_string(dir.join("last.txt")).unwrap();
    assert_eq!(PathBuf::from(last), dir.join("a.one.json"));
    crate::tests::support::refuse_writes(&dir.join("last.txt"), false);
    std::fs::remove_dir_all(dir).unwrap();
}

fn add_a_second(e: &mut Editor) {
    e.edit(|p| {
        let id = p.add_media("a.mp4".into(), one_core::SECOND, None, 1);
        p.append(id);
    });
}

#[test]
fn work_survives_a_restart() {
    let dir = data("restart");
    let (mut e, error, _) = Editor::restore(&dir, &Network::default());
    assert!(error.is_none());
    add_a_second(&mut e);
    e.save_now(&dir).unwrap();
    let (again, ..) = Editor::restore(&dir, &Network::default());
    assert_eq!(again.project, e.project);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_damaged_project_is_never_overwritten() {
    let dir = data("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("project.one.json");
    std::fs::write(&old, "half a fi").unwrap();
    let (mut e, error, _) = Editor::restore(&dir, &Network::default());
    assert!(error.is_some());
    assert_ne!(e.path, old);
    e.save_now(&dir).unwrap();
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "half a fi");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_saved_version_comes_back_and_the_return_can_be_undone() {
    let dir = data("versions");
    let mut e = Editor::new(Project::default(), dir.join("p.one.json"));
    assert!(e.versions().is_empty());
    let id = e.project.add_media("a.mp4".into(), one_core::SECOND, None, 1);
    e.edit(|p| {
        let _ = p.append(id);
    });
    let first = e.save_version("첫/판?").unwrap();
    assert!(first.file_name().unwrap().to_string_lossy().ends_with("-첫판.json"));
    let second = e.save_version("").unwrap();
    let third = e.save_version("").unwrap();
    assert_ne!(second, third, "two saves in one second");
    e.edit(|p| p.markers.push(one_core::Marker::new(0)));
    e.restore_version(load(&first).unwrap());
    assert!(e.project.markers.is_empty());
    e.undo();
    assert_eq!(e.project.markers.len(), 1);
    assert_eq!(e.versions().len(), 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sequence_is_edited_by_itself_saved_whole_and_returns_as_one_step() {
    let dir = data("sequence");
    let mut e = Editor::new(Project::default(), dir.join("p.one.json"));
    e.edit(|p| {
        let id = p.add_media("a.mp4".into(), 4 * one_core::SECOND, None, 1);
        p.append(id);
        let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
        p.nest(&clips);
    });
    let media = e.project.clips().next().unwrap().media;
    let before = e.project.clone();
    // Looking inside and leaving changes nothing.
    assert!(e.open_sequence(media) && e.nested() && !e.can_undo());
    assert!(e.close_sequence() && !e.nested());
    assert_eq!(e.project, before);
    e.undo();
    assert_eq!(e.project.clips().count(), 0, "the step before is the nesting");
    e.redo();

    e.open_sequence(media);
    e.edit(|p| p.markers.push(one_core::Marker::new(0)));
    e.save_now(&dir).unwrap();
    let saved = one_core::load(&e.path).unwrap();
    assert_eq!(saved.sequence(media).unwrap().markers.len(), 1);
    assert!(saved.markers.is_empty());
    e.close_sequence();
    assert_eq!(e.project, saved);
    e.undo();
    assert!(e.project.sequence(media).unwrap().markers.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_drag_is_one_undo_step() {
    let mut e = Editor::new(Project::default(), "unused".into());
    add_a_second(&mut e);
    let group = e.project.clips().next().unwrap().group;
    for d in 1..=5 {
        e.gesture(egui::Id::unique("drag"), |p| {
            p.move_group(group, d * one_core::SECOND);
        });
    }
    e.finish_gesture();
    assert_eq!(e.project.clips().next().unwrap().start, 5 * one_core::SECOND);
    e.undo();
    assert_eq!(e.project.clips().next().unwrap().start, 0);
}

#[test]
fn the_save_state_follows_the_autosave() {
    let dir = data("state");
    let mut e = Editor::new(Project::default(), dir.join("a.one.json"));
    assert_eq!(e.save_state(), SaveState::Saved);
    add_a_second(&mut e);
    assert_eq!(e.save_state(), SaveState::Pending);
    // A write that fails, and the state says so until it works.
    std::fs::create_dir_all(&dir).unwrap();
    crate::tests::support::refuse_writes(&dir.join("last.txt"), true);
    e.dirty_since = Some(Instant::now() - Duration::from_secs(2));
    assert!(e.autosave(&dir).is_err());
    assert_eq!(e.save_state(), SaveState::Failed);
    crate::tests::support::refuse_writes(&dir.join("last.txt"), false);
    e.dirty_since = Some(Instant::now() - Duration::from_secs(2));
    e.autosave(&dir).unwrap();
    assert_eq!(e.save_state(), SaveState::Saved);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_restored_version_does_not_give_out_ids_again() {
    let dir = data("version-ids");
    let mut e = Editor::new(Project::default(), dir.join("p.one.json"));
    let version = e.save_version("").unwrap();
    let mut first = 0;
    e.edit(|p| first = p.add_media("a.mp4".into(), one_core::SECOND, None, 1));
    e.restore_version(load(&version).unwrap());
    let mut second = 0;
    e.edit(|p| second = p.add_media("b.mp4".into(), one_core::SECOND, None, 1));
    assert_ne!(first, second);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_edit_undone_inside_a_sequence_is_no_step_outside_and_its_ids_stay_used() {
    let mut e = Editor::new(Project::default(), "unused".into());
    e.edit(|p| {
        let id = p.add_media("a.mp4".into(), 4 * one_core::SECOND, None, 1);
        p.append(id);
        let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
        p.nest(&clips);
    });
    let media = e.project.clips().next().unwrap().media;
    e.open_sequence(media);
    let mut inside = 0;
    e.edit(|p| inside = p.add_media("b.mp4".into(), one_core::SECOND, None, 1));
    e.undo();
    e.close_sequence();
    let mut outside = 0;
    e.edit(|p| outside = p.add_media("c.mp4".into(), one_core::SECOND, None, 1));
    assert_ne!(inside, outside);
    e.undo();
    e.undo();
    assert_eq!(e.project.clips().count(), 0, "the step before is the nesting");
}

#[test]
fn files_relinked_or_imported_inside_a_sequence_are_so_outside_it_too() {
    let video = Some(one_core::VideoInfo {
        width: 1920,
        height: 1080,
        rate: one_core::Rate { num: 60, den: 1 },
    });
    let mut project = Project::default();
    let id = project.add_media("a.mp4".into(), 10 * one_core::SECOND, video.clone(), 1);
    project.append(id);
    let clips: Vec<u32> = project.clips().map(|c| c.id).collect();
    project.nest(&clips);
    let sequence = project.media.iter().find(|m| m.generated.is_some()).unwrap().id;
    let mut editor = Editor::new(project, "unused".into());
    assert!(editor.open_sequence(sequence));
    editor.edit(|p| {
        p.relink(id, "moved.mp4".into(), 10 * one_core::SECOND, video, 1)
            .unwrap();
    });
    editor.edit(|p| {
        p.add_media("new.mp4".into(), one_core::SECOND, None, 1);
    });
    // What is saved while the sequence is open, and what is left after closing it.
    let saved = editor.root();
    editor.close_sequence();
    for p in [&saved, editor.project()] {
        assert_eq!(p.media(id).unwrap().path, PathBuf::from("moved.mp4"));
        assert!(p.media.iter().any(|m| m.path == Path::new("new.mp4")));
    }
    editor.undo();
    assert_eq!(editor.project().media(id).unwrap().path, PathBuf::from("a.mp4"));
}

#[test]
fn a_job_that_lands_during_a_drag_does_not_move_the_clips_twice() {
    let mut e = Editor::new(Project::default(), "unused".into());
    add_a_second(&mut e);
    let group = e.project.clips().next().unwrap().group;
    let at = |e: &Editor| e.project.clips().next().unwrap().start;
    let held = egui::Id::unique("timeline");
    // A drag measures from where it started, so every frame asks for the same place.
    e.start_gesture(held);
    e.drag_clips(held, |p| p.moved(&[group], one_core::SECOND, None).1);
    assert_eq!(at(&e), one_core::SECOND);
    // A background job finishes between two frames of the drag.
    e.edit(|p| p.markers.push(one_core::Marker::new(0)));
    e.drag_clips(held, |p| p.moved(&[group], one_core::SECOND, None).1);
    assert_eq!(at(&e), one_core::SECOND, "the drag's distance was applied twice");
}

#[test]
fn a_slider_keeps_what_was_typed_in_a_field_that_still_has_focus() {
    let mut e = Editor::new(Project::default(), "unused".into());
    e.edit(|p| p.toggle_marker(0));
    let color = e.project.markers[0].color;
    // Typing in the marker's note is one undo step that is still open.
    e.gesture(egui::Id::unique("note"), |p| p.set_marker(0, color, "챕터"));
    // The field keeps the focus while another control is dragged.
    e.gesture(egui::Id::unique("size"), |p| p.style.size = 40.0);
    assert_eq!(e.project.markers[0].note, "챕터", "what was typed was lost");
    assert_eq!(e.project.style.size, 40.0);
}

#[test]
fn changes_that_keep_coming_are_saved_even_so() {
    let dir = data("postpone");
    let mut e = Editor::new(Project::default(), dir.join("a.one.json"));
    // Thirty seconds of changes, each of them less than a second after the one before.
    for _ in 0..30 {
        add_a_second(&mut e);
        let ago = Duration::from_millis(900);
        e.dirty_since = Some(Instant::now() - ago);
        e.dirty_first = e.dirty_first.map(|t| t - ago);
        e.autosave(&dir).unwrap();
    }
    assert!(e.path.exists(), "nothing was written in thirty seconds of editing");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_drag_given_up_takes_nothing_more_until_the_button_is_let_go() {
    let mut e = Editor::new(Project::default(), data("given-up").join("a.one.json"));
    let owner = eframe::egui::Id::unique("slider");
    let add = |p: &mut Project| {
        p.add_media("a.mp4".into(), one_core::SECOND, None, 1);
    };
    e.gesture(owner, add);
    e.cancel_gesture();
    e.gesture(owner, add);
    assert!(e.project.media.is_empty());
}

/// The versions go with the project when its folder is moved, and still name the files where they were.
#[test]
fn a_version_restored_after_the_folder_was_moved_finds_its_media() {
    let dir = data("version-moved");
    let (old, new) = (dir.join("old"), dir.join("new"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("a.wav"), b"x").unwrap();
    let mut e = Editor::new(Project::default(), old.join("p.one.json"));
    e.edit(|p| _ = p.add_media(old.join("a.wav"), one_core::SECOND, None, 1));
    e.save_version("").unwrap();
    std::fs::rename(&old, &new).unwrap();
    let mut e = Editor::new(Project::default(), new.join("p.one.json"));
    let version = e.versions().remove(0);
    e.restore_version(load(&version).unwrap());
    assert_eq!(e.project.media[0].path, new.join("a.wav"));
    std::fs::remove_dir_all(dir).unwrap();
}
