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
