use super::*;

#[test]
fn marks_set_during_playback_land_on_frames() {
    let mut p = Project::default();
    let id = p.add_media("a".into(), 10 * one_core::SECOND, None, 1);
    p.append(id);
    let t = one_core::SECOND + 5;
    assert_eq!(ranged(&p, (Some(t), Some(2 * t))), (p.rate.snap(t), p.rate.snap(2 * t)));
}

#[test]
fn a_dot_in_the_name_is_not_taken_for_the_format() {
    let name = |p: &str| named(p.into(), Codec::H264);
    assert_eq!(name("v1.2"), PathBuf::from("v1.2.mp4"));
    assert_eq!(name("a"), PathBuf::from("a.mp4"));
    assert_eq!(name("a.MKV"), PathBuf::from("a.MKV"));
}

#[test]
fn only_a_processor_encoded_prores_gets_the_slow_note() {
    assert!(encoder_note(Codec::ProRes, Some("prores_aw")).is_some());
    assert!(encoder_note(Codec::ProRes, Some("prores_ks_vulkan")).is_none());
    assert!(encoder_note(Codec::Vp9, Some("libvpx-vp9")).is_none());
}

#[test]
fn h264_on_the_processor_gets_the_slow_note_and_a_card_none() {
    let slow = encoder_note(Codec::H264, Some("libopenh264")).unwrap();
    assert!(slow.contains("CPU") && slow.contains("느릴"), "{slow}");
    for card in ["h264_nvenc", "h264_amf", "h264_qsv", "h264_mf"] {
        assert!(encoder_note(Codec::H264, Some(card)).is_none(), "{card}");
    }
    assert!(can_export(Codec::H264, Some("libopenh264")));
}

#[test]
fn hevc_without_an_encoder_says_why_and_does_not_start() {
    let why = encoder_note(Codec::Hevc, None).unwrap();
    assert!(why.contains("HEVC") && why.contains("H.264"), "{why}");
    assert!(!can_export(Codec::Hevc, None));
    assert!(can_export(Codec::Hevc, Some("hevc_amf")));
    assert!(can_export(Codec::Wav, None));
}

/// While the encoders are still being tried behind the window, it says nothing of them and lets the export
/// start: the export tries them itself.
#[test]
fn while_the_encoder_is_still_being_found_the_window_says_nothing_and_starts() {
    assert_eq!(encoder_state(Codec::Hevc, None), (None, true));
    assert_eq!(encoder_state(Codec::H264, None), (None, true));
    // Once known, as before.
    let (note, start) = encoder_state(Codec::Hevc, Some(None));
    assert!(note.is_some() && !start);
    assert_eq!(encoder_state(Codec::H264, Some(Some("h264_nvenc"))), (None, true));
}

/// The trial encodes run on a thread of their own, which holds a GPU encoder and so is joined on exit.
#[test]
fn the_encoders_are_tried_behind_the_window_and_waited_for_on_exit() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("find-encoders");
    let mut app = App::new(&egui::Context::default(), data.clone());
    let before = app.workers.decoding.len();
    app.find_encoders();
    assert_eq!(app.workers.decoding.len(), before + 1);
    for thread in app.workers.decoding.drain(..) {
        thread.join().unwrap();
    }
    for codec in [Codec::H264, Codec::Hevc, Codec::ProRes] {
        assert!(one_media::encoder_known(codec).is_some(), "{codec:?}");
    }
    drop(app);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_passed_over_gpu_encoder_is_in_the_message_of_the_finished_export() {
    let path = Path::new("a.mov");
    assert_eq!(exported_message(path, None), "내보내기 완료: a.mov");
    let said = exported_message(path, Some("no memory"));
    assert!(said.contains("a.mov") && said.contains("no memory") && said.contains("CPU"));
}

#[test]
fn a_name_without_the_format_gets_it_and_takes_no_file_that_is_there() {
    let data = crate::tests::support::data_dir("named");
    std::fs::create_dir_all(&data).unwrap();
    let ext = Codec::Hevc.extensions()[0];
    let plain = data.join("v1.2");
    assert_eq!(named(plain.clone(), Codec::Hevc), data.join(format!("v1.2.{ext}")));
    std::fs::write(data.join(format!("v1.2.{ext}")), b"x").unwrap();
    assert_eq!(named(plain.clone(), Codec::Hevc), data.join(format!("v1.2 (2).{ext}")));
    std::fs::write(data.join(format!("v1.2 (2).{ext}")), b"x").unwrap();
    assert_eq!(named(plain, Codec::Hevc), data.join(format!("v1.2 (3).{ext}")));
    let given = data.join(format!("a.{}", ext.to_uppercase()));
    assert_eq!(named(given.clone(), Codec::Hevc), given);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn the_export_queue_shows_destinations_and_can_remove_one_job() {
    let data = crate::tests::support::data_dir("export-queue");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    app.open_export_as(Codec::Mp3);
    let form = app.exporting.window.unwrap();
    let first = data.join("first.mp3");
    let second = data.join("second.wav");
    app.queue_export(form, first);
    app.queue_export(
        Form {
            codec: Codec::Wav,
            ..form
        },
        second.clone(),
    );
    let show = |ui: &mut egui::Ui, app: &mut App| app.export_ui(&ui.ctx().clone());
    let mut probe = crate::tests::probe::Probe::default();
    assert!(probe.shows("first.mp3", |ui| show(ui, &mut app)));
    assert!(probe.shows("second.wav", |ui| show(ui, &mut app)));
    probe.click("대기 취소", |ui| show(ui, &mut app));
    assert_eq!(app.exporting.queue.len(), 1);
    assert_eq!(app.exporting.queue[0].settings.path, second);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn the_export_window_offers_what_the_format_can_do() {
    let data = crate::tests::support::data_dir("export-window");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let show = |ui: &mut egui::Ui, app: &mut App| app.export_ui(&ui.ctx().clone());
    app.open_export_as(Codec::Mp3);
    let mut probe = crate::tests::probe::Probe::default();
    assert!(!probe.shows("비트레이트", |ui| show(ui, &mut app)));
    assert!(probe.shows("구간 내보내기", |ui| show(ui, &mut app)));
    probe.click("챕터 복사", |ui| show(ui, &mut app));
    assert_eq!(app.message, "", "no markers, no chapters to copy");
    app.editor.edit(|p| p.toggle_marker(one_core::SECOND));
    probe.click("챕터 복사", |ui| show(ui, &mut app));
    assert_eq!(app.message, "챕터 복사됨");
    for codec in Codec::ALL {
        app.exporting.window = None;
        app.open_export_as(codec);
        let mut probe = crate::tests::probe::Probe::default();
        let shown = probe.shows(format_name(codec), |ui| show(ui, &mut app));
        assert!(shown, "{codec:?}");
        let bit_rate = probe.shows("비트레이트", |ui| show(ui, &mut app));
        assert_eq!(bit_rate, codec.has_bit_rate(), "{codec:?}");
        let quality = probe.shows("품질", |ui| show(ui, &mut app));
        assert_eq!(quality, codec == Codec::ProRes, "{codec:?}");
        let clear = probe.shows("투명 배경", |ui| show(ui, &mut app));
        assert_eq!(clear, matches!(codec, Codec::ProRes | Codec::Gif), "{codec:?}");
    }
    app.exporting.window = None;
    app.timeline.marks = (Some(one_core::SECOND), None);
    app.open_export();
    // What the chapters are of: the marked part, or everything once that is unticked.
    let of = |app: &App| {
        app.exporting
            .window
            .unwrap()
            .range(app.editor.project(), app.timeline.marks)
    };
    let end = app.editor.project().duration();
    assert_eq!(of(&app), (one_core::SECOND, end));
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("표시한 구간만", |ui| show(ui, &mut app));
    assert!(!app.exporting.window.unwrap().marked_only, "it starts ticked");
    assert_eq!(of(&app), (0, end));
}

/// An export that is over, as its thread leaves it.
fn finished(app: &mut App) {
    app.exporting.running = Some(Running {
        path: "a.mp3".into(),
        done: Default::default(),
        total: Default::default(),
        cancel: Default::default(),
        result: Arc::new(Mutex::new(Some(Ok(("a.mp3".into(), None))))),
        thread: None,
        levelled: false,
        pace: None,
    });
}

#[test]
fn playback_stops_when_an_export_is_asked_for_and_not_when_its_turn_comes() {
    let data = crate::tests::support::data_dir("export-turn");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    app.open_export_as(Codec::Mp3);
    app.play(1);
    app.queue_export(app.exporting.window.unwrap(), data.join("a.mp3"));
    assert_eq!(app.speed(), 0);
    app.play(1);
    app.export_tick(&egui::Context::default());
    assert!(app.exporting.running.is_some() && app.speed() == 1);
    let thread = app.exporting.running.take().and_then(|r| r.thread);
    thread.unwrap().join().unwrap();
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_finished_export_closes_its_window_but_not_one_where_the_next_is_being_set_up() {
    let data = crate::tests::support::data_dir("export-next");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    app.open_export_as(Codec::Mp3);
    app.queue_export(app.exporting.window.unwrap(), data.join("a.mp3"));
    app.exporting.queue.clear();
    if let Some(form) = &mut app.exporting.window {
        form.codec = Codec::Wav;
    }
    finished(&mut app);
    app.collect_finished();
    assert!(app.exporting.window.is_some_and(|f| f.codec == Codec::Wav));
    app.queue_export(app.exporting.window.unwrap(), data.join("b.wav"));
    app.exporting.queue.clear();
    finished(&mut app);
    app.collect_finished();
    assert!(app.exporting.window.is_none());
    // The way to the file stands beside the note, and goes with it.
    let mut probe = crate::tests::probe::Probe::default();
    assert!(probe.shows("폴더 열기", |ui| app.status_bar(ui)));
    app.message = "클립 복사됨".to_owned();
    assert!(!probe.shows("폴더 열기", |ui| app.status_bar(ui)));
}

#[test]
fn a_marked_part_past_the_end_says_so_instead_of_failing() {
    let data = crate::tests::support::data_dir("export-outside");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let end = app.editor.project().duration();
    app.timeline.marks = (Some(end + one_core::SECOND), Some(end + 2 * one_core::SECOND));
    app.open_export_as(Codec::Mp3);
    let show = |ui: &mut egui::Ui, app: &mut App| app.export_ui(&ui.ctx().clone());
    let mut probe = crate::tests::probe::Probe::default();
    let words = probe.hover("저장 위치 선택", |ui| show(ui, &mut app));
    assert!(
        words.iter().any(|w| w.0 == "타임라인 안에 구간을 표시하세요"),
        "{words:?}"
    );
    probe.click("표시한 구간만", |ui| show(ui, &mut app));
    let words = probe.hover("저장 위치 선택", |ui| show(ui, &mut app));
    assert!(!words.iter().any(|w| w.0.contains("구간을 표시하세요")), "{words:?}");
}

#[test]
fn the_window_opens_with_the_last_format_and_the_bit_rate_that_was_chosen() {
    let data = crate::tests::support::data_dir("export-again");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let again = |app: &mut App, form: Form, name: &str| {
        app.queue_export(form, data.join(name));
        app.exporting.window = None;
        app.open_export();
        app.exporting.window.unwrap()
    };
    app.open_export_as(Codec::Vp9);
    let form = app.exporting.window.unwrap();
    let next = again(&mut app, form, "a.webm");
    assert!(next == form && app.exporting.mbps.is_none(), "as the size asks for");
    let form = Form { mbps: 30.0, ..form };
    assert_eq!(again(&mut app, form, "b.webm").mbps, 30.0);
    // A format without a bit rate says nothing of the one to use.
    let form = Form {
        codec: Codec::Wav,
        ..next
    };
    let next = again(&mut app, form, "c.wav");
    assert!(next.codec == Codec::Wav && next.mbps == 30.0);
}

#[test]
fn the_time_left_is_that_of_the_pictures_and_starts_over_with_the_encoder() {
    let data = crate::tests::support::data_dir("export-left");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    finished(&mut app);
    let mut running = app.exporting.running.take().unwrap();
    running.levelled = true;
    running.total.store(1200, Relaxed);
    let start = Instant::now();
    let mut at = |seconds, done| {
        let now = start + Duration::from_secs(seconds);
        running.done.store(done, Relaxed);
        running.keep_pace(now);
        running.left(now).map(|left| left.as_secs())
    };
    // The level of the sound is measured in no time, which says nothing of the pictures.
    assert_eq!((at(1, 100), at(8, 199)), (None, None));
    assert_eq!((at(10, 200), at(12, 220)), (None, None), "too early to tell");
    assert_eq!(at(20, 300), Some(90));
    assert_eq!((at(21, 0), at(30, 200)), (None, None), "the next encoder");
    assert_eq!(at(40, 700), Some(10));
}

#[test]
fn a_finished_export_calls_the_user_back_from_another_program() {
    let data = crate::tests::support::data_dir("export-call");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let ctx = app.ctx.clone();
    let mut called = |focused| {
        finished(&mut app);
        let input = egui::RawInput {
            focused,
            ..Default::default()
        };
        let output = crate::tests::support::frame(&ctx, input, |_| app.collect_finished());
        let asks = |c: &egui::ViewportCommand| matches!(c, egui::ViewportCommand::RequestUserAttention(_));
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(asks)
    };
    assert!(called(false));
    assert!(!called(true), "it is seen already");
}
