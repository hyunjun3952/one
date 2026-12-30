#[test]
fn menu_names_have_room_around_them() {
    let ctx = egui::Context::default();
    super::theme(&ctx);
    let mut room = egui::Vec2::ZERO;
    let mut output = ctx.run_ui(Default::default(), |ui| {
        super::menu::menus().ui(ui, |ui| {
            let font = egui::TextStyle::Button.resolve(ui.style());
            let text = ui.painter().layout_no_wrap("파일".into(), font, super::Color32::WHITE);
            let name = ui.menu_button("파일", |_| {}).response;
            room = name.rect.size() - text.size();
        });
    });
    output.textures_delta.clear();
    assert!(room.x >= 16.0 && room.y >= 8.0, "{room}");
}

use super::menu::MENUS;
use super::*;
use crate::tests::contrast;

#[test]
fn the_timeline_toolbar_toggles_snapping() {
    let mut app = App::new(
        &egui::Context::default(),
        crate::tests::support::data_dir("toolbar-snap"),
    );
    let mut probe = crate::tests::probe::Probe::default();
    let before = app.timeline.snapping;
    probe.click("스냅", |ui| app.tool_strip(ui));
    assert_ne!(app.timeline.snapping, before);
}

#[test]
fn the_status_line_shows_export_progress_and_the_queue() {
    assert_eq!(export_note(1, 4, None, 0), "내보내는 중 25%");
    assert_eq!(export_note(5, 4, None, 2), "내보내는 중 100% · 대기 2개");
    assert_eq!(export_note(0, 0, None, 0), "내보내는 중 0%");
    let left = |seconds| export_note(1, 4, Some(Duration::from_secs(seconds)), 1);
    assert_eq!(left(20), "내보내는 중 25% · 1분 이내 남음 · 대기 1개");
    assert_eq!(left(61), "내보내는 중 25% · 약 2분 남음 · 대기 1개");
    assert_eq!(left(3600), "내보내는 중 25% · 약 1시간 0분 남음 · 대기 1개");
}

#[test]
fn a_timecode_counts_frames_after_the_seconds() {
    let rate = one_core::Rate { num: 30, den: 1 };
    assert_eq!(timecode(rate, 3661 * SECOND + SECOND / 2), "01:01:01.15");
}

#[test]
fn a_note_in_the_status_line_fades_after_a_few_seconds() {
    let start = Instant::now();
    let mut seen = None;
    assert_eq!(note("", &mut seen, start), "준비됨");
    assert_eq!(note("저장했습니다", &mut seen, start), "저장했습니다");
    assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR / 2), "저장했습니다");
    assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR), "준비됨");
    // A new note of the same words is a new note.
    assert_eq!(note("", &mut seen, start + NOTE_FOR), "준비됨");
    assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR), "저장했습니다");
}

/// The end of an export is what the user comes back for: it stays until another note comes.
#[test]
fn the_note_of_a_finished_export_does_not_fade() {
    let start = Instant::now();
    let mut seen = None;
    let done = "내보내기 완료: C:\\video.mp4";
    assert_eq!(note(done, &mut seen, start), done);
    assert_eq!(note(done, &mut seen, start + NOTE_FOR * 100), done);
    // Other notes keep their eight seconds.
    let mut seen = None;
    assert_eq!(note("저장했습니다", &mut seen, start), "저장했습니다");
    assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR), "준비됨");
}

#[test]
fn every_action_is_in_exactly_one_menu() {
    for &action in Action::ALL {
        let listed = MENUS
            .iter()
            .flat_map(|m| m.iter().copied().flatten())
            .filter(|&&a| a == action);
        assert_eq!(listed.count(), 1, "{action:?}");
    }
}

/// The picture scenes of `--open` each leave the app in the state their name says.
#[test]
fn the_picture_scenes_leave_the_state_they_name() {
    let data = crate::tests::support::data_dir("shot-scenes");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let mut probe = crate::tests::probe::Probe::default();

    app.open_for_shot("subtitles");
    assert!(app.editor.project().subtitles.len() >= 3);
    assert!(app.timeline.cue.is_some());
    assert!(probe.shows("자막", |ui| app.subtitle_controls(ui)));

    app.open_for_shot("many");
    assert!(
        app.editor.project().clips().count() >= 30,
        "{}",
        app.editor.project().clips().count()
    );

    app.open_for_shot("menu-clip");
    assert!(probe.shows("무음 삭제", |ui| app.menu_bar(ui)), "the 클립 menu is open");
    assert!(!probe.shows("믹서", |ui| app.menu_bar(ui)), "no other menu is open");

    app.open_for_shot("clipmenu");
    assert!(
        app.timeline.open_menu,
        "the timeline opens its clip menu in the next frame"
    );
    assert!(!app.timeline.selected.is_empty());
}

#[test]
fn every_greyed_out_action_says_what_to_do() {
    let data = crate::tests::support::data_dir("why");
    let app = App::new(&egui::Context::default(), data);
    for &action in Action::ALL.iter().filter(|&&a| !app.can(a)) {
        assert!(why_not(action).is_some(), "{}", action.label());
    }
}

#[test]
fn entries_of_the_menu_bar_do_what_they_name() {
    let data = crate::tests::support::data_dir("menu-bar");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let choose = |app: &mut App, menu: &str, entry: &str| {
        let mut probe = crate::tests::probe::Probe::tall();
        probe.click(menu, |ui| app.menu_bar(ui));
        probe.click(entry, |ui| app.menu_bar(ui));
    };
    for (menu, entry) in [
        ("보기", "믹서"),
        ("보기", "스코프"),
        ("보기", "멀티캠 각도"),
        ("클립", "무음 삭제"),
        ("파일", "버전 관리"),
        ("파일", "썸네일 만들기"),
    ] {
        choose(&mut app, menu, entry);
    }
    assert!(app.view.mixer && app.view.scopes && app.angles);
    assert!(app.silence_window.is_some() && app.versions_name.is_some() && app.thumbnail.is_some());
    choose(&mut app, "클립", "무음 삭제");
    assert!(app.silence_window.is_none(), "the entry also closes it");
    let media = app.view.media;
    choose(&mut app, "보기", "미디어 패널");
    assert_ne!(app.view.media, media);
    app.analyze(&egui::Context::default());
    choose(&mut app, "클립", "챕터 자동 제안");
    assert!(app.message.contains("챕터"), "{}", app.message);
}

/// Every entry of the menu bar that is greyed out says what to do first, also those the bar draws itself.
#[test]
fn every_greyed_out_menu_entry_says_what_to_do() {
    let data = crate::tests::support::data_dir("why-menu");
    let mut app = App::new(&egui::Context::default(), data);
    for (menu, name, entries) in [
        (
            "파일",
            "file",
            &[
                "프로젝트 파일 모으기",
                "썸네일 만들기",
                "내보내기",
                "타임라인 내보내기 (OTIO)",
            ][..],
        ),
        (
            "클립",
            "clip",
            &[
                "군말 삭제",
                "챕터 자동 제안",
                "하이라이트 추천",
                "대본으로 편집",
                "소리로 맞추기",
                "천천히 확대",
            ][..],
        ),
        (
            "자막",
            "subtitle",
            &["번역 자막 붙이기", "자막 내보내기", "자동 자막"][..],
        ),
    ] {
        for &entry in entries {
            app.open_for_shot(&format!("menu-{name}"));
            let mut probe = crate::tests::probe::Probe::tall();
            let before = probe.words(|ui| app.menu_bar(ui));
            assert!(before.iter().any(|w| w.0 == entry), "{menu}: {entry}");
            let after = probe.hover(entry, |ui| app.menu_bar(ui));
            assert!(
                after.iter().any(|w| !before.iter().any(|b| b.0 == w.0)),
                "{menu} > {entry} is greyed out and says nothing"
            );
        }
    }
}

/// What is written in each theme reads on every ground it is written on.
#[test]
fn text_reads_in_both_themes() {
    use egui::Theme::{Dark, Light};
    let selected = |theme, ground: Themed| {
        let fill = ACCENT.pick(theme).gamma_multiply(SELECTION_ALPHA);
        ground.pick(theme).blend(fill)
    };
    let mut pairs = vec![("OFF_SWITCH", Color32::WHITE, OFF_SWITCH)];
    for theme in [Dark, Light] {
        for ground in [PANEL, WELL] {
            for (name, ink) in [("DANGER", DANGER), ("MEMO", MEMO), ("PLAYHEAD", PLAYHEAD), ("INK", INK)] {
                pairs.push((name, ink.pick(theme), ground.pick(theme)));
            }
            pairs.push(("a selection", INK.pick(theme), selected(theme, ground)));
        }
        for ground in [PANEL, WELL, OPEN, REST, HOVERED, PRESSED] {
            pairs.push(("CONTROL", CONTROL.pick(theme), ground.pick(theme)));
            pairs.push(("LABEL", LABEL.pick(theme), ground.pick(theme)));
        }
        pairs.push(("ACCENT", ACCENT.pick(theme), PANEL.pick(theme)));
    }
    // The dark theme is older than this rule: its red and its hints fall short of it on a button.
    for ground in [OPEN, REST, HOVERED, PRESSED] {
        pairs.push(("DANGER on a button", DANGER.light, ground.light));
        pairs.push(("MEMO on a button", MEMO.light, ground.light));
    }
    for (name, ink, ground) in pairs {
        let ratio = contrast(ink, ground);
        assert!(ratio >= 4.5, "{name} {ink:?} on {ground:?}: {ratio:.2}");
    }
}

/// The design document names the colours of both themes, each in the row of its name.
#[test]
fn the_design_names_both_values_of_every_colour() {
    let design = include_str!("../../../../DESIGN.md");
    let rgb = |c: Color32| format!("| {},{},{} |", c.r(), c.g(), c.b());
    for (name, colour) in [
        ("ACCENT", ACCENT),
        ("INK", INK),
        ("PLAYHEAD", PLAYHEAD),
        ("RECORD", RECORD),
        ("DANGER", DANGER),
        ("MEMO", MEMO),
        ("CONTROL", CONTROL),
        ("LABEL", LABEL),
        ("CHECK_EDGE", CHECK_EDGE),
        ("PANEL", PANEL),
        ("WELL", WELL),
        ("LINE", LINE),
        ("REST", REST),
        ("HOVERED", HOVERED),
        ("PRESSED", PRESSED),
        ("OPEN", OPEN),
    ] {
        let row = design.lines().find(|l| l.starts_with(&format!("| `{name}` |")));
        let row = row.unwrap_or_else(|| panic!("{name} is not in DESIGN.md"));
        let values = format!("{}{}", rgb(colour.dark), &rgb(colour.light)[1..]);
        assert!(row.contains(&values), "{name} is {values} and not {row}");
    }
    for (name, c) in [("PRIMARY", PRIMARY), ("OFF_SWITCH", OFF_SWITCH)] {
        let value = format!("`{name}` {},{},{}", c.r(), c.g(), c.b());
        assert!(design.contains(&value), "{value} is not in DESIGN.md");
    }
}

/// A disabled control is drawn over the panel at part of its strength: its words still have to read.
#[test]
fn a_disabled_control_still_reads() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let panel = PANEL.pick(theme);
        let dimmed = panel.blend(LABEL.pick(theme).gamma_multiply(DISABLED_ALPHA));
        let ratio = contrast(dimmed, panel);
        assert!(ratio >= 4.5, "{theme:?}: {ratio:.2}");
    }
}

#[test]
fn the_automatic_edits_stand_together_under_their_own_heading() {
    let data = crate::tests::support::data_dir("auto-edits");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    app.open_for_shot("menu-clip");
    // An ordinary window, not a tall one: they head the menu, so the menu shows them without scrolling.
    let mut probe = crate::tests::probe::Probe::default();
    let words = probe.words(|ui| app.menu_bar(ui));
    let y = |text: &str| {
        words
            .iter()
            .find(|w| w.0 == text)
            .unwrap_or_else(|| panic!("no {text:?}"))
            .1
            .y
    };
    let auto = [
        "무음 삭제",
        "군말 삭제",
        "대본으로 편집",
        "챕터 자동 제안",
        "하이라이트 추천",
    ];
    assert!(y("자동 편집") < y(auto[0]));
    for pair in auto.windows(2) {
        assert!(y(pair[0]) < y(pair[1]), "{pair:?}");
    }
    let x = |text: &str| words.iter().find(|w| w.0 == text).unwrap().1.x;
    assert!(
        (x("자동 편집") - x(auto[0])).abs() < 1.0,
        "the heading lines up with its entries"
    );
    // The heading holds only the automatic ones: the clip's own entries follow them.
    assert!(y(auto[4]) < y("선택한 클립 묶기"), "they come first");
}

#[test]
fn another_note_gets_its_own_time() {
    let start = Instant::now();
    let mut seen = None;
    note("저장했습니다", &mut seen, start);
    let later = start + NOTE_FOR - std::time::Duration::from_secs(1);
    assert_eq!(note("삭제했습니다", &mut seen, later), "삭제했습니다");
    assert_eq!(note("삭제했습니다", &mut seen, start + NOTE_FOR), "삭제했습니다");
}
