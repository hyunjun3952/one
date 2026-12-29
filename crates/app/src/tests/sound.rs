use crate::App;
use crate::sound::Silence;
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
    assert!(app.editor.project().markers.is_empty(), "no waveform yet");
    let mut wave = vec![60u8; 60_000];
    wave[20_000..21_000].fill(230);
    app.library.peaks.insert((app.editor.project().media[0].id, 0), wave);
    app.suggest_highlights();
    let marked: Vec<_> = app.editor.project().markers.iter().map(|m| m.note.as_str()).collect();
    assert_eq!(marked, ["하이라이트 1", "하이라이트 1 끝"]);
    app.editor.undo();
    assert!(app.editor.project().markers.is_empty());
}

/// A minute-long file that exists, so that its waveform is waited for, with `wave` as that waveform.
fn with_wave(name: &str, seconds: i64, wave: Vec<u8>) -> App {
    let data = crate::tests::support::data_dir(name);
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let id = p.add_media(env!("CARGO_MANIFEST_DIR").into(), seconds * SECOND, None, 1);
        p.append(id);
    });
    app.library.peaks.insert((app.editor.project().media[0].id, 0), wave);
    app
}

#[test]
fn the_silence_window_cuts_the_quiet_part_out() {
    // 100 peaks a second: ten seconds, silent from the fourth to the seventh.
    let mut wave = vec![200u8; 1000];
    wave[400..700].fill(0);
    let mut app = with_wave("silence-window", 10, wave);
    app.silence_window = Some(Silence::default());
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("모든 트랙에서 잘라내고 당기기", |ui| {
        app.silence_ui(&ui.ctx().clone());
    });
    let left = app.editor.project().duration();
    assert!((left - (7 * SECOND + 3 * SECOND / 10)).abs() <= SECOND / 30, "{left}");
    assert!(app.message.starts_with("무음 1곳 삭제, 2.7초"), "{}", app.message);
    app.editor.undo();
    assert_eq!(app.editor.project().duration(), 10 * SECOND);
}

#[test]
fn chapters_are_suggested_after_long_pauses_only() {
    let mut app = with_wave("chapters", 300, vec![200u8; 30_000]);
    app.suggest_chapters();
    assert!(app.editor.project().markers.is_empty());
    assert!(app.message.contains("쉼이 없습니다"), "{}", app.message);
    let mut wave = vec![200u8; 30_000];
    wave[10_000..10_300].fill(0);
    let id = app.editor.project().media[0].id;
    app.library.peaks.insert((id, 0), wave);
    // What was found before was for the old waveform.
    app.silences = None;
    app.suggest_chapters();
    assert!(!app.editor.project().markers.is_empty(), "{}", app.message);
}

#[test]
fn cutting_no_silence_says_none_was_found() {
    let mut app = with_wave("silence-none", 10, vec![200u8; 1000]);
    app.cut_silences(&[]);
    assert_eq!(app.message, "무음 구간 없음");
    assert_eq!(app.editor.project().duration(), 10 * SECOND);
}

/// A sound stream that cannot be read never gets a waveform: waiting for it would never end.
#[test]
fn a_sound_that_cannot_be_read_is_not_waited_for() {
    let data = crate::tests::support::data_dir("unreadable");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("broken.wav");
    std::fs::write(&file, b"not a sound").unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data);
    app.editor.edit(|p| {
        let id = p.add_media(file, 10 * SECOND, None, 1);
        p.append(id);
    });
    app.analyze(&ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.found_silences(&Silence::default()).is_none() {
        assert!(std::time::Instant::now() < end, "still waiting for the waveform");
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.analyze(&ctx);
    }
}

#[test]
fn chapters_without_a_sound_track_say_so() {
    let mut app = App::new(&egui::Context::default(), crate::tests::support::data_dir("no-sound"));
    app.suggest_chapters();
    assert!(crate::tests::probe::failure(&app).contains("소리 트랙이 없습니다"));
}
