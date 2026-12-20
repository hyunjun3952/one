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
fn audio_a_second_of_the_microphone_is_a_second_of_sound() {
    one_media::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-mic-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let errors = crate::playback::Errors::default();
    let mut recording = Recording::open(path.clone(), 0, errors.clone(), None).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    recording.drain(Some(None)).unwrap();
    recording.wav.finish().unwrap();
    let seconds = one_media::probe(&path).unwrap().duration as f64 / one_core::SECOND as f64;
    println!("recorded {seconds:.2} s, error: {:?}", errors.lock().unwrap());
    assert!((seconds - 1.0).abs() < 0.3, "{seconds}");
    std::fs::remove_file(path).unwrap();
}

/// A take is timed on the timeline it was started on.
#[test]
#[ignore = "needs a microphone"]
fn audio_a_microphone_take_ends_where_it_began_when_the_sequence_changes() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("record-sequence");
    let _ = std::fs::remove_dir_all(&data);
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.editor.path = data.join("p.one.json");
    app.editor.edit(|p| {
        let id = p.add_media("a.mp4".into(), 4 * one_core::SECOND, None, 1);
        p.append(id);
    });
    let clips: Vec<u32> = app.editor.project.clips().map(|c| c.id).collect();
    app.editor.edit(|p| {
        p.nest(&clips);
    });
    app.timeline.selected = vec![app.editor.project.clips().next().unwrap().id];
    let second = || std::thread::sleep(std::time::Duration::from_millis(500));
    let takes = |p: &one_core::Project| {
        p.media
            .iter()
            .filter(|m| m.path.extension().is_some_and(|e| e == "wav"))
            .count()
    };
    app.toggle_recording();
    second();
    app.open_sequence();
    assert!(app.editor.nested() && !app.recording());
    assert_eq!((takes(&app.editor.project), takes(&app.editor.root())), (0, 1));
    app.toggle_recording();
    second();
    app.close_sequence();
    assert!(!app.editor.nested() && !app.recording());
    assert_eq!(takes(&app.editor.project), 1, "the second take stayed inside");
    std::fs::remove_dir_all(data).unwrap();
}

/// A pretend microphone: a callback that is still sending its last block when the recording ends. Like a cpal
/// stream, dropping it waits for the callback.
struct Late(Option<std::thread::JoinHandle<()>>);

impl Drop for Late {
    fn drop(&mut self) {
        let _ = self.0.take().map(std::thread::JoinHandle::join);
    }
}

/// The block the microphone was sending when the take ended is in the file.
#[test]
fn the_last_block_picked_up_is_in_the_take() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("take-last");
    std::fs::create_dir_all(&data).unwrap();
    let path = data.join("take.wav");
    let (tx, sound) = channel();
    tx.send(vec![0.1; 480]).unwrap();
    let callback = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = tx.send(vec![0.2; 480]);
    });
    let mut recording = Recording::fed(path.clone(), 48_000, Box::new(Late(Some(callback))), sound).unwrap();
    recording.drain(Some(None)).unwrap();
    let (drained, finished) = recording.end(Some(None));
    drained.unwrap();
    finished.unwrap();
    let seconds = one_media::probe(&path).unwrap().duration;
    assert_eq!(seconds, 960 * one_core::SECOND / 48_000);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_finished_take_is_laid_where_it_was_spoken() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("take-placed");
    std::fs::create_dir_all(&data).unwrap();
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let take = data.join("take.wav");
    let mut wav = Wav::create(&take, 48_000, 1).unwrap();
    wav.push(&[0.1; 48_000]).unwrap();
    wav.finish().unwrap();
    app.place_recording(take, 2 * one_core::SECOND);
    let id = app.timeline.selected[0];
    let clip = app.editor.project.clip(id).unwrap();
    assert_eq!((clip.start, clip.duration), (2 * one_core::SECOND, one_core::SECOND));
    let before = app.editor.project.clone();
    app.place_recording(data.join("nothing.wav"), 0);
    assert!(crate::tests::probe::failure(&app).contains("녹음한 소리가 없습니다"));
    assert_eq!(app.editor.project, before);
    std::fs::remove_dir_all(data).unwrap();
}
