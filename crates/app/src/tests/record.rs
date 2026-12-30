use super::*;
use crate::keys::Action;

#[test]
fn a_glitch_does_not_report_the_recording_as_cut_off() {
    let (errors, lost) = (crate::playback::Errors::default(), AtomicBool::new(false));
    failed(&errors, &lost, cpal::Error::new(cpal::ErrorKind::Xrun));
    assert!(errors.lock().unwrap().is_none() && !lost.load(Relaxed));
    failed(&errors, &lost, cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
    assert!(errors.lock().unwrap().is_some() && lost.load(Relaxed));
}

#[test]
fn a_take_is_named_after_the_whole_project_name() {
    let take = take_path(Path::new("/nowhere/v1.2 final.one.json"));
    assert_eq!(take, Path::new("/nowhere/v1.2 final-녹음-1.wav"));
}

/// What was picked up before the timeline was heard is dropped, a late start is filled with silence.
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
    let recording = Recording::open(path.clone(), 0, errors.clone(), None).unwrap();
    recording.heard.set(None).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    recording.end().unwrap();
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
    let clips: Vec<u32> = app.editor.project().clips().map(|c| c.id).collect();
    app.editor.edit(|p| {
        p.nest(&clips);
    });
    app.timeline.selected = vec![app.editor.project().clips().next().unwrap().id];
    let second = || std::thread::sleep(std::time::Duration::from_millis(500));
    let takes = |p: &one_core::Project| {
        // On the timeline: the list of media is shared with the sequences inside.
        p.clips()
            .filter(|c| {
                p.media(c.media)
                    .is_some_and(|m| m.path.extension().is_some_and(|e| e == "wav"))
            })
            .count()
    };
    app.toggle_recording();
    second();
    app.open_sequence();
    assert!(app.editor.nested() && !app.recording());
    assert_eq!((takes(app.editor.project()), takes(&app.editor.root())), (0, 1));
    app.toggle_recording();
    second();
    app.close_sequence();
    assert!(!app.editor.nested() && !app.recording());
    assert_eq!(takes(app.editor.project()), 1, "the second take stayed inside");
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
    let microphone = Box::new(Late(Some(callback)));
    let recording = Recording::fed(path.clone(), 48_000, microphone, sound, Default::default()).unwrap();
    recording.end().unwrap();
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
    let clip = app.editor.project().clip(id).unwrap();
    assert_eq!((clip.start, clip.duration), (2 * one_core::SECOND, one_core::SECOND));
    let before = app.editor.project().clone();
    app.place_recording(data.join("nothing.wav"), 0);
    assert!(crate::tests::probe::failure(&app).contains("녹음한 소리가 없습니다"));
    assert_eq!(*app.editor.project(), before);
    std::fs::remove_dir_all(data).unwrap();
}

/// An app with a take running that hears what is sent through the sender, and the file of the take.
fn recording(name: &str) -> (App, std::sync::mpsc::Sender<Vec<f32>>, PathBuf) {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir(name);
    std::fs::create_dir_all(&data).unwrap();
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let (tx, sound) = channel();
    let file = data.join("take.wav");
    app.recording = Some(Recording::fed(file.clone(), 48_000, Box::new(()), sound, Default::default()).unwrap());
    (app, tx, file)
}

/// The takes on the timeline, by their length in samples.
fn takes(p: &one_core::Project) -> Vec<Time> {
    let is_take = |m: &&one_core::Media| m.path.extension().is_some_and(|e| e == "wav");
    let length = |m: &one_core::Media| m.duration * 48_000 / one_core::SECOND;
    p.media.iter().filter(is_take).map(length).collect()
}

/// A hidden window, or one with a file dialog open, does not run: the sound goes to the disk all the same.
#[test]
fn a_take_is_written_while_the_window_does_nothing() {
    let (mut app, tx, file) = recording("take-blocked");
    app.recording_tick();
    for n in 1..=3 {
        tx.send(vec![0.1; 4800]).unwrap();
        let end = Instant::now() + std::time::Duration::from_secs(5);
        // Read as it would be after a crash.
        while one_media::probe(&file).map_or(0, |i| i.duration) != n * one_core::SECOND / 10 {
            assert!(Instant::now() < end, "block {n} is not in the file");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    drop(tx);
    app.toggle_recording();
    assert_eq!(takes(app.editor.project()), [14_400]);
}

#[test]
fn a_take_waits_to_learn_when_playback_was_heard() {
    let path = crate::tests::support::data_dir("take-lead").with_extension("wav");
    let _ = std::fs::remove_file(&path);
    let (tx, sound) = channel();
    let first = Instant::now();
    let captured = Arc::new(OnceLock::from(first));
    let recording = Recording::fed(path.clone(), 1000, Box::new(()), sound, captured).unwrap();
    tx.send(vec![0.1; 300]).unwrap();
    // The timeline was heard 200 samples after the first one was picked up.
    recording
        .heard
        .set(Some(first + std::time::Duration::from_millis(200)))
        .unwrap();
    tx.send(vec![0.1; 100]).unwrap();
    drop(tx);
    recording.end().unwrap();
    assert_eq!(std::fs::read(&path).unwrap().len(), 44 + 200 * 2);
    std::fs::remove_file(path).unwrap();
}

/// The microphone was pulled out: the take ends there, or what is said from then on is lost without a word.
#[test]
fn a_lost_microphone_ends_the_take_and_places_it() {
    let (mut app, tx, _) = recording("take-lost");
    tx.send(vec![0.1; 4800]).unwrap();
    app.recording_tick();
    assert!(app.recording());
    app.recording.as_ref().unwrap().lost.store(true, Relaxed);
    drop(tx);
    app.recording_tick();
    assert!(!app.recording());
    assert_eq!(takes(app.editor.project()), [4800]);
}

/// Opening the project that is open again reads its file: the take has to be in it by then.
#[test]
fn opening_the_open_project_during_a_take_keeps_the_take() {
    let (mut app, tx, _) = recording("take-reopen");
    app.save();
    tx.send(vec![0.1; 4800]).unwrap();
    drop(tx);
    app.open_project_at(app.editor.path.clone());
    assert!(!app.recording());
    assert_eq!(takes(app.editor.project()), [4800]);
}

/// A take that went on would no longer be lined up with the film.
#[test]
fn a_pause_or_a_jump_ends_the_take_and_playback_that_stops_by_itself_does_not() {
    for action in [Action::PlayPause, Action::Home, Action::StepForward, Action::Forward] {
        let (mut app, tx, _) = recording("take-pause");
        app.play(1);
        tx.send(vec![0.1; 4800]).unwrap();
        drop(tx);
        app.run(action);
        assert!(!app.recording(), "{action:?}");
        assert_eq!(takes(app.editor.project()), [4800], "{action:?}");
        let plays_on = matches!(action, Action::Home | Action::Forward);
        assert_eq!(app.speed() > 0, plays_on, "{action:?}");
    }
    let (mut app, tx, _) = recording("take-past-end");
    app.play(1);
    app.player
        .as_ref()
        .unwrap()
        .lose_device(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
    app.follow_player();
    assert!(app.recording() && app.speed() == 0, "playback stopped by itself");
    app.editor.edit(|p| p.toggle_marker(one_core::SECOND));
    assert!(!app.can(Action::Undo), "it would take back the take");
    drop(tx);
    app.run(Action::PlayPause);
    assert!(!app.recording() && app.speed() == 0);
}

/// Asking takes a while on some systems, so not on every frame; a chosen microphone can be tried whatever they say.
#[test]
fn a_microphone_is_asked_for_now_and_then_and_a_chosen_one_is_usable() {
    let mut microphone = Microphone::default();
    assert!(microphone.usable());
    let now = Instant::now();
    (microphone.there, microphone.asked) = (false, Some(now));
    microphone.look();
    assert!(
        !microphone.usable() && microphone.asked == Some(now),
        "asked again at once"
    );
    microphone.asked = now.checked_sub(std::time::Duration::from_secs(3));
    microphone.look();
    assert!(microphone.asked.is_some_and(|t| t >= now), "not asked again");
    microphone.there = false;
    assert!(!microphone.usable());
    microphone.chosen = Some(cpal::DeviceId::new(cpal::default_host().id(), "x"));
    assert!(microphone.usable());
}
