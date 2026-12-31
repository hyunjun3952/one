use super::*;

#[test]
fn the_layout_survives_a_restart_and_a_missing_file_gives_the_default() {
    let dir = crate::tests::support::data_dir("layout");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(Layout::load(&dir).unwrap(), Layout::default());
    let layout = Layout {
        media: false,
        mixer: true,
        quality: Quality::Fast,
        sizes: [210, 240, 0],
        ..Layout::default()
    };
    layout.save(&dir, false).unwrap();
    assert_eq!(Layout::load(&dir).unwrap(), layout);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sizes_line_that_is_not_three_numbers_is_ignored() {
    assert_eq!(Layout::parse("sizes=1,2").sizes, [0; 3]);
    assert_eq!(Layout::parse("sizes=1,x,3").sizes, [0; 3]);
    assert_eq!(Layout::parse("sizes=200,210,250").sizes, [200, 210, 250]);
}

#[test]
fn a_damaged_layout_file_does_not_stop_the_start() {
    let text = "media=maybe\nquality=99\ngarbage\nfuture=1\n";
    assert_eq!(
        Layout::parse(text),
        Layout {
            media: false,
            ..Layout::default()
        }
    );
}

#[test]
fn preferences_survive_a_restart_and_a_damaged_file_gives_the_defaults() {
    let dir = crate::tests::support::data_dir("prefs");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(Prefs::load(&dir).unwrap(), Prefs::default());
    let prefs = Prefs {
        row: 96,
        zoom: 130,
        theme: eframe::egui::ThemePreference::Light,
        language: "en".to_owned(),
        closed: vec!["소리".to_owned()],
        snap: false,
        guides: true,
        looping: true,
        recent: vec![Action::Undo, Action::Split],
        proxies: false,
        microphone: Some(cpal::DeviceId::new(cpal::default_host().id(), "{0.0.1}.{a=b}")),
        codec: Codec::ProRes,
        mbps: Some(22.5),
        updates: false,
    };
    prefs.save(&dir, false).unwrap();
    assert_eq!(Prefs::load(&dir).unwrap(), prefs);
    assert_eq!(Prefs::parse("recent=Gone,Undo\njunk").recent, [Action::Undo]);
    assert!(Prefs::parse("recent=").recent.is_empty());
    assert_eq!(Prefs::parse("microphone=nonsense").microphone, None);
    assert_eq!(Prefs::parse("theme=Gone").theme, Prefs::default().theme);
    assert_eq!(Prefs::parse("codec=Gone\nmbps=900").mbps, None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A new user is not shown every part of the inspector at once: the ones that are seldom needed start folded. What a
/// settings file says is kept, also when it says nothing is folded.
#[test]
fn the_seldom_used_inspector_parts_start_folded() {
    let fresh = Prefs::default().closed;
    for name in ["속도", "불투명도", "전환", "화질·색", "움직임"] {
        assert!(fresh.iter().any(|c| c == name), "{name} starts folded");
    }
    for name in ["화면", "소리"] {
        assert!(!fresh.iter().any(|c| c == name), "{name} starts open");
    }
    assert!(Prefs::parse("closed=").closed.is_empty());
    assert_eq!(Prefs::parse("snap=true").closed, fresh);
}

/// The panel grows with what does not fit it: its number must not push a slider's row past the default width.
#[test]
fn the_longest_volume_fits_the_inspector_at_its_default_width() {
    use eframe::egui;
    let ctx = egui::Context::default();
    crate::startup::korean_font(&ctx);
    crate::chrome::theme(&ctx);
    // What an inspector of 276 points leaves a row inside a section.
    let room = 243.0;
    for mut db in [0.0, -6.0, -60.0] {
        let mut used = 0.0;
        for _ in 0..3 {
            crate::tests::support::frame(&ctx, Default::default(), |ui| {
                ui.set_max_width(room);
                let row = |ui: &mut egui::Ui| {
                    crate::inspector::number_slider(ui, "클립 볼륨", &mut db, -60.0..=20.0, 1, " dB")
                };
                used = ui.scope(row).response.rect.width();
            });
        }
        assert!(used <= room, "{db} dB takes {used}");
    }
}

/// A backup or a virus scanner that holds the files while the program starts.
#[test]
#[cfg(windows)]
fn settings_that_could_not_be_read_are_not_written_over() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = crate::tests::support::data_dir("settings-held");
    std::fs::create_dir_all(&dir).unwrap();
    let files = [Layout::FILE, Prefs::FILE].map(|name| dir.join(name));
    std::fs::write(&files[0], "mixer=true\n").unwrap();
    std::fs::write(&files[1], "theme=Light\n").unwrap();
    let held = files
        .each_ref()
        .map(|file| std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap());
    let mut app = App::new(&egui::Context::default(), dir.clone());
    drop(held);
    app.view.media = false;
    app.keep_layout();
    assert!(crate::tests::probe::failure(&app).contains("화면 배치 저장 실패"));
    app.run(Action::UiLarger);
    app.keep_prefs();
    assert!(crate::tests::probe::failure(&app).contains("설정 저장 실패"));
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "mixer=true\n");
    assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), "theme=Light\n");
    std::fs::remove_dir_all(dir).unwrap();
}
