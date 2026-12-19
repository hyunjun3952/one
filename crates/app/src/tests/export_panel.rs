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
    assert!(slow_note(Codec::ProRes, "prores_aw").is_some());
    assert!(slow_note(Codec::ProRes, "prores_ks_vulkan").is_none());
    assert!(slow_note(Codec::H264, "prores_aw").is_none());
}

#[test]
fn a_passed_over_gpu_encoder_is_in_the_message_of_the_finished_export() {
    let path = Path::new("a.mov");
    assert_eq!(exported_message(path, None), "내보냈습니다: a.mov");
    let said = exported_message(path, Some("no memory"));
    assert!(said.contains("a.mov") && said.contains("no memory") && said.contains("프로세서"));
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
fn the_export_window_offers_what_the_format_can_do() {
    let data = crate::tests::support::data_dir("export-window");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    let show = |ui: &mut egui::Ui, app: &mut App| app.export_ui(&ui.ctx().clone());
    app.open_export_as(Codec::Mp3);
    let mut probe = crate::tests::probe::Probe::default();
    assert!(!probe.shows("비트레이트", |ui| show(ui, &mut app)));
    assert!(probe.shows("구간만 내보내려면", |ui| show(ui, &mut app)));
    probe.click("챕터 복사", |ui| show(ui, &mut app));
    assert_eq!(app.message, "챕터를 복사했습니다");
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
    }
    app.exporting.window = None;
    app.timeline.marks = (Some(0), None);
    app.open_export();
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("표시한 구간만", |ui| show(ui, &mut app));
    assert!(!app.exporting.window.unwrap().marked_only, "it starts ticked");
}
