use super::*;

#[test]
fn a_glitch_does_not_report_the_recording_as_cut_off() {
    let errors = crate::playback::Errors::default();
    failed(&errors, cpal::Error::new(cpal::ErrorKind::Xrun));
    assert_eq!(*errors.lock().unwrap(), None);
    failed(&errors, cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
    assert!(errors.lock().unwrap().is_some());
}

/// What was picked up before the timeline was heard is dropped, a late start is filled with silence.
#[test]
fn a_take_is_named_after_the_whole_project_name() {
    let take = take_path(Path::new("/nowhere/v1.2 final.one.json"));
    assert_eq!(take, Path::new("/nowhere/v1.2 final-녹음-1.wav"));
}

#[test]
fn a_take_is_lined_up_with_what_was_heard() {
    let blocks = [vec![1.0, 2.0], vec![3.0, 4.0, 5.0]];
    for (lead, want) in [
        (3, vec![4.0, 5.0]),
        (0, vec![1.0, 2.0, 3.0, 4.0, 5.0]),
        (-2, vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0]),
    ] {
        let mut lead = lead;
        let written: Vec<f32> = blocks.iter().flat_map(|b| lined_up(b.clone(), &mut lead)).collect();
        assert_eq!(written, want);
    }
}

#[test]
#[ignore = "needs a microphone"]
fn a_second_of_the_microphone_is_a_second_of_sound() {
    one_media::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-mic-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let errors = crate::playback::Errors::default();
    let mut recording = Recording::open(path.clone(), 0, errors.clone()).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    recording.drain(Some(None)).unwrap();
    recording.wav.finish().unwrap();
    let seconds = one_media::probe(&path).unwrap().duration as f64 / one_core::SECOND as f64;
    println!("recorded {seconds:.2} s, error: {:?}", errors.lock().unwrap());
    assert!((seconds - 1.0).abs() < 0.3, "{seconds}");
    std::fs::remove_file(path).unwrap();
}
