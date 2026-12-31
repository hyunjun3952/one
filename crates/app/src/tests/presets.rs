use super::*;

fn dir(name: &str) -> std::path::PathBuf {
    let d = crate::tests::support::data_dir(&format!("presets-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn a_saved_look_comes_back_and_the_same_name_is_replaced() {
    let d = dir("roundtrip");
    let mut p = Presets::default();
    let warm = Look {
        temperature: 0.4,
        ..Look::default()
    };
    assert!(put(&mut p.looks, " 따뜻하게 ", warm.clone()));
    assert!(put(
        &mut p.looks,
        "따뜻하게",
        Look {
            temperature: 0.6,
            ..warm
        }
    ));
    assert!(!put(&mut p.looks, "   ", Look::default()));
    assert_eq!(p.looks.len(), 1);
    put(&mut p.styles, "굵게", SubtitleStyle::default());
    p.save(&d).unwrap();
    let again = Presets::load(&d);
    assert_eq!(again, p);
    assert_eq!(again.looks[0].1.temperature, 0.6);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_damaged_file_gives_no_presets_and_is_kept_aside_from_the_next_save() {
    let d = dir("damaged");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(FILE), "{ half").unwrap();
    assert_eq!(Presets::load(&d), Presets::default());
    let mut saved = Presets::default();
    put(&mut saved.styles, "굵게", SubtitleStyle::default());
    saved.save(&d).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("presets.json.broken")).unwrap(),
        "{ half"
    );
    assert_eq!(Presets::load(&d), saved);
    // Bytes that are no text at all are kept the same way.
    std::fs::write(d.join(FILE), b"\xff\xfe{").unwrap();
    assert_eq!(Presets::load(&d), Presets::default());
    assert_eq!(std::fs::read(d.join("presets.json.broken-2")).unwrap(), b"\xff\xfe{");
    // And the one before stays.
    assert_eq!(
        std::fs::read_to_string(d.join("presets.json.broken")).unwrap(),
        "{ half"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_look_and_a_style_are_saved_applied_and_deleted_from_their_rows() {
    let data = dir("rows");
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.editor.edit(|p| {
        let video = one_core::VideoInfo {
            width: 640,
            height: 360,
            rate: one_core::Rate { num: 30, den: 1 },
        };
        let id = p.add_media("v.mp4".into(), one_core::SECOND, Some(video), 0);
        p.append(id);
    });
    let clip = app.editor.project().tracks[0].clips[0].id;
    let look = Look {
        lift: [0.2, 0.0, 0.0],
        ..Look::default()
    };
    app.preset_name = "  따뜻하게 ".to_owned();
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("저장", |ui| app.look_presets(ui, (clip, 0), &look));
    assert_eq!(Presets::load(&data).looks, [("따뜻하게".to_owned(), look.clone())]);
    probe.click("프리셋", |ui| app.look_presets(ui, (clip, 0), &Look::default()));
    probe.click("따뜻하게", |ui| app.look_presets(ui, (clip, 0), &Look::default()));
    assert_eq!(*app.editor.project().tracks[0].clips[0].look, look);
    probe.click("프리셋", |ui| app.look_presets(ui, (clip, 0), &Look::default()));
    probe.click("삭제", |ui| app.look_presets(ui, (clip, 0), &Look::default()));
    assert_eq!(Presets::load(&data).looks.len(), 1, "asked about first");
    probe.click("삭제", |ui| app.look_presets(ui, (clip, 0), &Look::default()));
    assert!(Presets::load(&data).looks.is_empty());

    app.editor.edit(|p| p.style.size = 0.11);
    app.style_name = "크게".to_owned();
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("저장", |ui| app.style_presets(ui));
    app.editor.edit(|p| p.style.size = 0.05);
    probe.click("프리셋", |ui| app.style_presets(ui));
    // The name field shows it too: the list is what was drawn last.
    app.style_name.clear();
    probe.click("크게", |ui| app.style_presets(ui));
    assert_eq!(app.editor.project().style.size, 0.11);
    // One edited by hand past the limits: a project with it would save but not open again.
    app.presets.styles[0].1.size = 0.9;
    app.style_name.clear();
    probe.click("프리셋", |ui| app.style_presets(ui));
    probe.click("크게", |ui| app.style_presets(ui));
    let style = &app.editor.project().style;
    assert_eq!((style.size, style), (0.3, &style.clamped()));
    probe.click("프리셋", |ui| app.style_presets(ui));
    probe.click("삭제", |ui| app.style_presets(ui));
    assert_eq!(Presets::load(&data).styles.len(), 1, "asked about first");
    probe.click("삭제", |ui| app.style_presets(ui));
    assert!(Presets::load(&data).styles.is_empty());
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_preset_that_could_not_be_written_is_not_said_to_be_saved() {
    let data = dir("refused");
    std::fs::create_dir_all(&data).unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    crate::tests::support::refuse_writes(&data.join(FILE), true);
    app.style_name = "크게".to_owned();
    crate::tests::probe::Probe::default().click("저장", |ui| app.style_presets(ui));
    assert_eq!(app.message, "");
    assert!(crate::tests::probe::failure(&app).contains("프리셋 저장 실패"));
    crate::tests::support::refuse_writes(&data.join(FILE), false);
    std::fs::remove_dir_all(data).unwrap();
}

/// A backup or a virus scanner that holds the file while the program starts.
#[test]
#[cfg(windows)]
fn presets_that_could_not_be_read_are_not_written_over() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let d = dir("held");
    let mut kept = Presets::default();
    put(&mut kept.styles, "굵게", SubtitleStyle::default());
    kept.save(&d).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(d.join(FILE))
        .unwrap();
    let mut unread = Presets::load(&d);
    drop(held);
    put(&mut unread.styles, "얇게", SubtitleStyle::default());
    assert!(unread.save(&d).is_err());
    assert_eq!(Presets::load(&d), kept);
}
