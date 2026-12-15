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

#[test]
fn the_status_line_shows_export_progress_and_the_queue() {
    assert_eq!(export_note(1, 4, 0), "내보내는 중 25%");
    assert_eq!(export_note(5, 4, 2), "내보내는 중 100% (대기 2개)");
    assert_eq!(export_note(0, 0, 0), "내보내는 중 0%");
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

#[test]
fn every_greyed_out_action_says_what_to_do() {
    let data = crate::tests::support::data_dir("why");
    let app = App::new(&egui::Context::default(), data);
    for &action in Action::ALL.iter().filter(|&&a| !app.can(a)) {
        assert!(why_not(action).is_some(), "{}", action.label());
    }
}
