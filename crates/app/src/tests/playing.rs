//! Playing, looping and the playhead.
use super::*;

/// A track mix that can be told from the usual one.
fn quiet() -> one_core::TrackMix {
    one_core::TrackMix {
        volume: 0.5,
        ..Default::default()
    }
}

#[test]
fn a_control_dragged_while_playing_does_not_stop_playback_for_good() {
    let mut app = app("adjust");
    app.play(1);
    app.adjust(egui::Id::unique("marker"), |p| p.toggle_marker(SECOND));
    app.adjust(egui::Id::unique("mix"), |p| p.set_mix(1, quiet()));
    app.follow_edits();
    assert_eq!(app.speed(), 0);
    app.editor.finish_gesture();
    app.follow_edits();
    assert_eq!(app.speed(), 1);
}

#[test]
fn jkl_changes_speed_in_steps() {
    assert_eq!(faster(0, 1), 1);
    assert_eq!(faster(1, 1), 2);
    assert_eq!(faster(4, 1), 4);
    assert_eq!(faster(4, -1), -1);
    assert_eq!(faster(-1, -1), -2);
}

#[test]
fn looping_goes_round_the_marks_only_when_on_and_playing_from_before_the_out_point() {
    let marks = (Some(2 * SECOND), Some(5 * SECOND));
    let d = 10 * SECOND;
    assert_eq!(cycle(true, marks, d, 0, 1), Some((2 * SECOND, 5 * SECOND)));
    assert_eq!(cycle(true, marks, d, 4 * SECOND, 1), Some((2 * SECOND, 5 * SECOND)));
    assert_eq!(cycle(false, marks, d, 0, 1), None);
    assert_eq!(cycle(true, marks, d, 5 * SECOND, 1), None, "already past it");
    assert_eq!(cycle(true, (Some(2 * SECOND), None), d, 0, 1), None);
    assert_eq!(cycle(true, (Some(7 * SECOND), Some(5 * SECOND)), d, 0, 1), None);
    assert_eq!(cycle(true, (None, Some(5 * SECOND)), d, 0, 1), Some((0, 5 * SECOND)));
    // An out point past the end is the end.
    assert_eq!(cycle(true, (None, Some(99 * SECOND)), d, 0, 1), Some((0, d)));
    // Backwards it goes round from anywhere after the in point, and not from at or before it.
    assert_eq!(cycle(true, marks, d, 5 * SECOND, -1), Some((2 * SECOND, 5 * SECOND)));
    assert_eq!(cycle(true, marks, d, 8 * SECOND, -2), Some((2 * SECOND, 5 * SECOND)));
    assert_eq!(cycle(true, marks, d, 2 * SECOND, -1), None);
}

#[test]
fn playback_resumes_after_a_drag() {
    let mut app = app("resume");
    app.play(1);
    app.editor.gesture(egui::Id::unique("mix"), |p| p.set_mix(1, quiet()));
    app.follow_edits();
    assert_eq!(app.speed(), 0, "no sound device churn during the drag");
    app.editor.finish_gesture();
    app.follow_edits();
    assert_eq!(app.speed(), 1);
}

#[test]
fn a_recording_lands_where_it_started() {
    let mut app = app("narration");
    let file = std::env::temp_dir().join(format!("one-take-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let mut wav = one_media::Wav::create(&file, 48_000, 1).unwrap();
    wav.push(&vec![0.1; 96_000]).unwrap();
    wav.finish().unwrap();
    app.place_recording(file.clone(), 3 * SECOND);
    let group = app.selected_group().unwrap();
    let clip = app.editor.project.group(group).next().unwrap();
    assert_eq!((clip.start, clip.duration), (3 * SECOND, 2 * SECOND));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn going_to_the_end_while_playing_stays_there() {
    let mut app = app("end");
    app.play(1);
    app.run(Action::End);
    assert_eq!((app.playhead, app.speed()), (10 * SECOND, 0));
    app.playhead = 5 * SECOND;
    app.play(1);
    app.playhead = 10 * SECOND;
    app.editor
        .edit(|p| p.remove_ranges(&[(8 * SECOND, 10 * SECOND)]).then_some(()).unwrap());
    app.follow_edits();
    assert_eq!((app.playhead, app.speed()), (8 * SECOND, 0));
}

#[test]
fn a_second_is_thirty_frames_at_ntsc_rate() {
    let mut app = app("ntsc");
    app.editor.edit(|p| p.rate = one_core::Rate { num: 30000, den: 1001 });
    app.run(Action::SecondForward);
    assert_eq!(app.editor.project.rate.frame_at(app.playhead), 30);
}

#[test]
fn marking_the_out_point_while_looping_goes_back_to_the_in_point() {
    let mut app = app("mark-loop");
    let rate = app.editor.project.rate;
    app.looping = true;
    app.timeline.marks = (Some(SECOND), None);
    // Between two frames, nearer the later one, as the playhead is during playback.
    app.playhead = 3 * SECOND + rate.frame_time(1) * 6 / 10;
    let out = rate.snap(app.playhead);
    app.play(1);
    app.run(Action::MarkOut);
    assert_eq!(app.timeline.marks, (Some(SECOND), Some(out)));
    assert_eq!((app.speed(), app.playhead), (1, SECOND));
}

#[test]
fn a_recording_does_not_loop() {
    let mut app = app("record-loop");
    app.looping = true;
    app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
    assert!(app.cycle_for(0, 1, false).is_some());
    assert_eq!(app.cycle_for(0, 1, true), None);
}

#[test]
fn stopping_leaves_the_playhead_on_the_frame_on_screen() {
    let mut app = app("pause-frame");
    let rate = app.editor.project.rate;
    app.play(1);
    // Where the clock leaves the playhead between two frames.
    app.playhead = rate.frame_time(100) + rate.frame_time(1) * 6 / 10;
    app.run(Action::PlayPause);
    assert_eq!(app.playhead, rate.frame_time(100));
    app.run(Action::Split);
    assert!(app.editor.project.clips().any(|c| c.start == rate.frame_time(100)));
}

#[test]
fn a_lost_sound_device_stops_playback_and_says_so() {
    let mut app = app("device-lost");
    app.play(1);
    *app.errors.lock().unwrap() = None;
    app.player
        .as_ref()
        .unwrap()
        .lose_device(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
    app.follow_player();
    assert_eq!(app.speed(), 0);
    assert!(app.errors.lock().unwrap().is_some());
}

/// The picture asked for while playing is a small draft: stopping must ask again, on the same frame too.
#[test]
fn stopping_asks_for_the_picture_again_even_on_the_frame_already_asked_for() {
    let mut app = app("draft");
    app.play(1);
    app.request_preview();
    let while_playing = app.requested;
    // The clock moved on one frame, to the one that was asked for ahead, and playback stopped there.
    app.player = None;
    app.playhead = app.editor.project.rate.frame_time(1);
    app.request_preview();
    assert_ne!(app.requested, while_playing);
}

/// An edit made with a key while playing is heard, as one made with the menu is.
#[test]
fn an_edit_by_shortcut_while_playing_is_heard() {
    let mut app = app("edit-heard");
    let ctx = egui::Context::default();
    app.editor.edit(|p| {
        let id = p.add_media("b.mp4".into(), 10 * SECOND, None, 1);
        p.append(id);
    });
    app.play(1);
    app.follow_edits();
    let started = app.player.as_ref().unwrap().begun();
    app.timeline.selected = vec![app.editor.project.clips().next().unwrap().id];
    let input = egui::RawInput {
        events: vec![crate::tests::support::key_event(egui::Key::Delete, true)],
        ..Default::default()
    };
    let mut frame = eframe::Frame::_new_kittest();
    crate::tests::support::frame(&ctx, input, |ui| {
        eframe::App::logic(&mut app, ui.ctx(), &mut frame);
        eframe::App::ui(&mut app, ui, &mut frame);
    });
    assert_eq!(app.editor.project.clips().count(), 1);
    assert_ne!(app.player.unwrap().begun(), started, "the deleted clip plays on");
}

/// Switching cameras or dragging a colour is not heard: opening the sound device again would be.
#[test]
fn an_edit_of_the_picture_leaves_the_sound_playing() {
    let mut app = with_a_clip("edit-seen");
    app.play(1);
    app.follow_edits();
    let started = app.player.as_ref().unwrap().begun();
    let picture = app.editor.project.tracks[0].clips[0].id;
    app.editor.edit(|p| p.set_blend(picture, one_core::Blend::Screen));
    app.follow_edits();
    assert_eq!(app.player.as_ref().unwrap().begun(), started);
    app.editor.edit(|p| p.set_mix(1, quiet()));
    app.follow_edits();
    assert_ne!(app.player.as_ref().unwrap().begun(), started);
}

/// During a take playback goes on as it began: made longer meanwhile, the timeline still ends where it did.
#[test]
fn playback_during_a_take_ends_where_the_timeline_did() {
    let mut app = app("take-longer");
    app.play(1);
    let end = app.player.as_ref().unwrap().end();
    app.editor.edit(|p| {
        let id = p.add_media("b.mp4".into(), 10 * SECOND, None, 1);
        p.append(id);
    });
    assert_eq!((end, app.editor.project.duration()), (10 * SECOND, 20 * SECOND));
    app.player.as_mut().unwrap().finish();
    assert!(!app.follow_player(), "it plays on for ever");
    assert_eq!((app.speed(), app.playhead), (0, 10 * SECOND));
}
