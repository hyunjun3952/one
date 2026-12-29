use super::*;

#[test]
fn every_name_a_settings_file_may_hold_still_finds_its_action() {
    // Settings files keep these. Renaming an action must keep its old name working: do not edit them away.
    const RELEASED: &str = "PlayPause Backward Stop Forward StepBack StepForward SecondBack SecondForward PreviousCut \
         NextCut Home End Split TrimStart TrimEnd SelectAtPlayhead RippleDelete Delete RippleMarks \
         CloseGap SelectAll SelectAfter Copy Paste Duplicate Roll SlipBack SlipForward SlideBack \
         SlideForward LayerUp LayerDown AddVideoTrack AddAudioTrack RemoveEmptyTracks Link Unlink \
         Marker PreviousMarker NextMarker ZoomIn ZoomOut Loop Guides Snap ZoomFit UiLarger UiSmaller \
         UiReset Undo Redo Save SaveFrame AddSubtitle MarkIn MarkOut ClearMarks AddTitle \
         AddAdjustment Nest Unnest OpenSequence CloseSequence Record Fullscreen Shortcuts Palette Cut Import Export ToolSelect ToolRazor ToolHand ToolZoom \
         OpenSource InsertSource AppendSource CloseSource MakeMulticam Angle1 Angle2 Angle3 Angle4 \
         Angle5 Angle6 Angle7 Angle8 Angle9 WholeAngle1 WholeAngle2 WholeAngle3 WholeAngle4 \
         WholeAngle5 WholeAngle6 WholeAngle7 WholeAngle8 WholeAngle9 SplitSubtitle MergeSubtitle \
         ThemeSystem ThemeDark ThemeLight";
    for name in RELEASED.split_whitespace() {
        assert!(Action::from_name(name).is_some(), "{name}");
    }
}

#[test]
fn signs_show_as_signs_but_are_saved_by_name() {
    assert_eq!(shown((NONE, Key::Equals)), "=");
    assert_eq!(shown((CTRL_SHIFT, Key::Minus)), "Ctrl+Shift+-");
    assert_eq!(shown((NONE, Key::Comma)), ",");
    assert_eq!(shown((NONE, Key::Space)), "Space");
    assert_eq!(shown((CTRL, Key::K)), "Ctrl+K");
    assert_eq!(shown((NONE, Key::ArrowLeft)), "←");
    assert_eq!(shown((NONE, Key::ArrowRight)), "→");
    assert_eq!(shown((NONE, Key::ArrowUp)), "↑");
    assert_eq!(shown((Modifiers::SHIFT, Key::ArrowDown)), "Shift+↓");
    assert_eq!(name((NONE, Key::Equals)), "Equals");
    assert_eq!(parse(&name((NONE, Key::Equals))), Some((NONE, Key::Equals)));
}

#[test]
fn a_changed_shortcut_is_kept_and_takes_the_key_from_others() {
    let dir = crate::tests::support::data_dir("keymap");
    std::fs::create_dir_all(&dir).unwrap();
    let mut keys = Keymap::default();
    let s = (Modifiers::NONE, Key::S);
    assert_eq!(keys.of(Action::Split)[0], s);
    assert_eq!(
        keys.bind(Action::Marker, s),
        Some(Action::Split),
        "says who lost the key"
    );
    assert_eq!(keys.bind(Action::Marker, s), None, "its own key is no loss");
    assert_eq!(
        (keys.of(Action::Marker), keys.of(Action::Split)),
        (vec![s], vec![(Modifiers::COMMAND, Key::K)])
    );
    keys.save(&dir).unwrap();
    assert_eq!(Keymap::load(&dir).of(Action::Marker), [s]);
    assert_eq!(Keymap::load(&dir).of(Action::Split), [(Modifiers::COMMAND, Key::K)]);
    keys.bind(Action::Marker, (Modifiers::COMMAND, Key::K));
    keys.save(&dir).unwrap();
    assert!(
        Keymap::load(&dir).of(Action::Split).is_empty(),
        "an emptied action stays empty"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ctrl_as_the_window_reports_it_is_the_same_key() {
    let mut keys = Keymap::default();
    let pressed = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    keys.bind(Action::Marker, (pressed, Key::Z));
    assert!(keys.of(Action::Undo).is_empty());
}

#[test]
fn every_default_shortcut_is_used_once() {
    let keys = Keymap::default();
    let all: Vec<_> = Action::ALL.iter().flat_map(|&a| keys.of(a)).collect();
    for (i, s) in all.iter().enumerate() {
        assert!(!all[i + 1..].contains(s), "{s:?}");
    }
    // A theme is chosen once, not while editing: no key is spent on it.
    let bare: Vec<_> = Action::ALL.iter().filter(|&&a| keys.of(a).is_empty()).collect();
    assert_eq!(bare, [&Action::ThemeSystem, &Action::ThemeDark, &Action::ThemeLight]);
}

#[test]
fn a_write_that_fails_leaves_the_shortcuts_as_they_were() {
    let dir = crate::tests::support::data_dir("keys-atomic");
    let _ = std::fs::remove_dir_all(&dir);
    let mut keys = Keymap::default();
    keys.save(&dir).unwrap();
    let before = std::fs::read_to_string(dir.join("keys.txt")).unwrap();
    crate::tests::support::refuse_writes(&dir.join("keys.txt"), true);
    keys.bind(Action::Split, (Modifiers::NONE, Key::Y));
    assert!(keys.save(&dir).is_err());
    assert_eq!(std::fs::read_to_string(dir.join("keys.txt")).unwrap(), before);
    crate::tests::support::refuse_writes(&dir.join("keys.txt"), false);
    std::fs::remove_dir_all(dir).unwrap();
}

fn all(keys: &Keymap) -> Vec<Vec<(Modifiers, Key)>> {
    Action::ALL.iter().map(|&a| keys.of(a)).collect()
}

#[test]
fn a_key_is_rebound_from_the_shortcut_window_kept_and_put_back() {
    let data = crate::tests::support::data_dir("keys-window");
    let ctx = eframe::egui::Context::default();
    let mut app = crate::App::new(&ctx, data.clone());
    app.shortcuts.window = true;
    app.shortcuts.search = Action::Split.label().to_owned();
    let usual: Vec<String> = app.shortcuts.map.of(Action::Split).into_iter().map(shown).collect();
    let usual = usual.join(", ");
    let mut probe = crate::tests::probe::Probe::default();
    probe.click(&usual, |ui| app.keys_ui(&ui.ctx().clone()));
    assert!(app.shortcuts.rebinding == Some(Action::Split));
    crate::tests::support::press(&mut app, &ctx, Key::Escape);
    assert!(app.shortcuts.rebinding.is_none());
    assert_eq!(
        all(&app.shortcuts.map),
        all(&Keymap::default()),
        "Escape changes nothing"
    );
    probe.click(&usual, |ui| app.keys_ui(&ui.ctx().clone()));
    crate::tests::support::press(&mut app, &ctx, Key::Y);
    assert_eq!(app.shortcuts.map.of(Action::Split), [(Modifiers::NONE, Key::Y)]);
    assert_eq!(all(&Keymap::load(&data)), all(&app.shortcuts.map));
    probe.click("초기화", |ui| app.keys_ui(&ui.ctx().clone()));
    assert_eq!(
        app.shortcuts.map.of(Action::Split),
        [(Modifiers::NONE, Key::Y)],
        "asked first"
    );
    app.shortcuts.window = false;
    probe.click("초기화", |ui| app.keys_ui(&ui.ctx().clone()));
    assert_eq!(all(&app.shortcuts.map), all(&Keymap::default()));
    assert_eq!(all(&Keymap::load(&data)), all(&Keymap::default()));
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn the_names_of_the_marks_and_the_fine_edits_say_what_they_do() {
    use Action::*;
    // The marks serve export, delete, repeat and the source part: none of those is in their names.
    assert_eq!(MarkIn.label(), "구간 시작 표시");
    assert_eq!(MarkOut.label(), "구간 끝 표시");
    assert_eq!(ClearMarks.label(), "구간 표시 삭제");
    assert_eq!(RippleMarks.label(), "표시한 구간 삭제하고 당기기");
    // The editors' words stay, in brackets, after what happens.
    assert_eq!(Roll.label(), "롤: 편집점을 재생 위치로");
    assert_eq!(SlipBack.label(), "슬립 -1프레임");
    assert_eq!(SlipForward.label(), "슬립 +1프레임");
    assert_eq!(SlideBack.label(), "슬라이드 -1프레임");
    assert_eq!(SlideForward.label(), "슬라이드 +1프레임");
}

#[test]
#[cfg(windows)]
fn shortcuts_that_could_not_be_read_are_not_written_over() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = crate::tests::support::data_dir("keys-held");
    let mut kept = Keymap::default();
    kept.bind(Action::Split, (Modifiers::NONE, Key::Y));
    kept.save(&dir).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join(FILE))
        .unwrap();
    let mut unread = Keymap::load(&dir);
    drop(held);
    unread.bind(Action::Marker, (Modifiers::NONE, Key::U));
    assert!(unread.save(&dir).is_err());
    assert_eq!(all(&Keymap::load(&dir)), all(&kept));
}
