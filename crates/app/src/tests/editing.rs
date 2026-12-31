//! Cutting, selecting and the other edits.
use super::*;

#[test]
fn a_cut_edit_needs_only_the_keyboard() {
    let mut app = app("keys");
    app.playhead = 4 * SECOND;
    app.run(Action::Split);
    app.playhead = 7 * SECOND;
    app.run(Action::TrimStart);
    assert_eq!(
        (app.playhead, app.editor.project().duration()),
        (4 * SECOND, 7 * SECOND)
    );
    app.run(Action::PreviousCut);
    assert_eq!(app.playhead, 0);
    app.run(Action::SelectAtPlayhead);
    app.run(Action::RippleDelete);
    assert_eq!(app.editor.project().duration(), 3 * SECOND);
    app.run(Action::Marker);
    assert_eq!(app.editor.project().markers.len(), 1);
}

#[test]
fn a_clip_is_copied_and_pasted_with_the_keys_the_window_turns_into_events() {
    let mut app = app("clipboard");
    app.run(Action::SelectAtPlayhead);
    let ctx = egui::Context::default();
    let press = |app: &mut App, event| crate::tests::support::send(app, &ctx, vec![event]);
    press(&mut app, egui::Event::Copy);
    app.playhead = 10 * SECOND;
    // Copying nothing keeps what was copied.
    app.timeline.selected.clear();
    press(&mut app, egui::Event::Copy);
    press(&mut app, egui::Event::Paste("anything".into()));
    assert_eq!(app.editor.project().duration(), 20 * SECOND);
    assert_eq!(app.editor.project().tracks.len(), 2);
}

#[test]
fn a_duplicate_follows_the_selection_and_is_selected() {
    let mut app = app("duplicate");
    app.run(Action::SelectAtPlayhead);
    app.run(Action::Duplicate);
    app.run(Action::Duplicate);
    assert_eq!(app.editor.project().duration(), 30 * SECOND);
    assert_eq!(app.editor.project().tracks.len(), 2);
    let selected = app.selected_clip().unwrap();
    assert_eq!(app.editor.project().clip(selected).unwrap().start, 20 * SECOND);
    app.run(Action::Undo);
    assert_eq!(app.editor.project().duration(), 20 * SECOND);
}

/// Another frame rate leaves the clips where they were, between its frames.
#[test]
fn a_duplicate_of_a_clip_that_ends_between_frames_stays_on_its_track() {
    let mut app = app("duplicate_between");
    let clip = app.editor.project().tracks[1].clips[0].id;
    app.editor.edit(|p| {
        p.trim(clip, one_core::Edge::End, 5 * SECOND + p.rate.frame_time(1));
        p.set_format(p.size, one_core::Rate { num: 24, den: 1 });
    });
    app.run(Action::SelectAtPlayhead);
    app.run(Action::Duplicate);
    assert_eq!(app.editor.project().tracks.len(), 2);
}

/// The playhead stops on a frame, so a cut between two frames is never where it is.
#[test]
fn a_cut_between_frames_does_not_hold_the_playhead() {
    let mut app = app("jump_between");
    app.editor.edit(|p| {
        p.split(5 * SECOND + p.rate.frame_time(1), None);
        p.set_format(p.size, one_core::Rate { num: 24, den: 1 });
    });
    app.run(Action::NextCut);
    app.run(Action::NextCut);
    assert_eq!(app.playhead, 10 * SECOND);
    app.editor
        .edit(|p| p.set_format(p.size, one_core::Rate { num: 25, den: 1 }));
    app.run(Action::PreviousCut);
    app.run(Action::PreviousCut);
    assert_eq!(app.playhead, 0);
}

#[test]
fn a_subtitle_is_added_and_deleted_from_the_keyboard() {
    let mut app = app("cue");
    app.playhead = SECOND;
    app.run(Action::AddSubtitle);
    assert_eq!(
        (app.editor.project().subtitles.len(), app.timeline.cue),
        (1, Some(SECOND))
    );
    app.run(Action::RippleDelete);
    assert!(app.editor.project().subtitles.is_empty());
    assert_eq!(app.editor.project().duration(), 10 * SECOND, "no clip was touched");
}

#[test]
fn a_dissolving_clip_is_selected_only_where_it_is() {
    let mut app = app("select");
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 0);
        p.append(id);
        p.split(4 * SECOND, None);
        let second = p.tracks[0].clips[1].id;
        p.set_transition(
            second,
            Some(one_core::Transition {
                kind: one_core::TransitionKind::Dissolve,
                duration: SECOND,
            }),
        );
    });
    app.playhead = 4 * SECOND + SECOND / 2;
    app.run(Action::SelectAtPlayhead);
    assert_eq!(app.selected_clip(), Some(app.editor.project().tracks[0].clips[1].id));
}

#[test]
fn a_bad_lut_is_refused_and_the_clip_keeps_its_look() {
    let mut app = app("lut");
    let clip = app.editor.project().tracks[1].clips[0].id;
    let file = std::env::temp_dir().join(format!("one-bad-{}.cube", std::process::id()));
    std::fs::write(&file, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
    app.set_lut(clip, file.clone());
    assert!(app.errors.lock().unwrap().is_some());
    assert_eq!(app.editor.project().clip(clip).unwrap().look.lut, None);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn actions_with_nothing_to_act_on_are_off() {
    let data = crate::tests::support::data_dir("off");
    let mut app = App::new(&egui::Context::default(), data);
    for action in [Action::Undo, Action::Redo, Action::Split] {
        assert!(!app.can(action), "{action:?}");
    }
    app.editor.edit(|p| {
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
        p.append(id);
    });
    assert!(app.can(Action::Undo));
    assert!(!app.can(Action::Split), "the playhead is on the first cut");
    app.playhead = SECOND;
    assert!(app.can(Action::Split));
    app.editor.undo();
    assert!(app.can(Action::Redo));
}

#[test]
fn recognised_speech_does_not_land_on_a_changed_timeline() {
    let mut app = app("stale");
    let heard = app.editor.snapshot().clone();
    let cues = vec![one_core::Cue {
        start: SECOND,
        duration: SECOND,
        text: "말".into(),
        words: Vec::new(),
        style: Default::default(),
    }];
    app.editor.edit(|p| p.style.size = 0.1);
    app.recognised(&heard, cues.clone());
    assert_eq!(*app.editor.project().subtitles, cues, "the look is not timing");
    app.editor.edit(|p| {
        p.set_cues(Vec::new());
        p.remove_ranges(&[(0, SECOND)]);
    });
    app.recognised(&heard, cues.clone());
    assert!(app.editor.project().subtitles.is_empty());
    let saved = std::fs::read_to_string(app.data.join("speech.srt")).unwrap();
    assert_eq!(one_core::srt::parse(&saved).unwrap(), cues);
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn a_nested_sequence_opens_from_the_keyboard_and_leaving_returns_to_where_you_were() {
    let mut app = app("open-nest");
    app.run(Action::AddTitle);
    app.run(Action::Nest);
    let nest = app.selected_clip().unwrap();
    app.playhead = SECOND;
    app.run(Action::OpenSequence);
    assert!(app.editor.nested() && app.selected_clip().is_none());
    assert_eq!(app.playhead, 0);
    assert!(!app.can(Action::AddSubtitle) && !app.can(Action::OpenSequence));
    app.run(Action::CloseSequence);
    assert!(!app.editor.nested());
    assert_eq!((app.playhead, app.selected_clip()), (SECOND, Some(nest)));

    // The export is of the whole project, so it leaves the sequence first.
    app.run(Action::OpenSequence);
    app.open_export();
    assert!(!app.editor.nested());
}

#[test]
fn titles_and_nesting_work_from_the_keyboard() {
    let mut app = app("nesting");
    app.playhead = SECOND;
    app.run(Action::AddTitle);
    let title = app.selected_clip().unwrap();
    assert_eq!(app.editor.project().clip(title).unwrap().start, SECOND);
    app.run(Action::Nest);
    let nest = app.selected_clip().unwrap();
    let media = app.editor.project().clip(nest).unwrap().media;
    assert!(app.editor.project().sequence(media).is_some());
    app.run(Action::Unnest);
    assert!(app.editor.project().sequence(media).is_none());
    assert_eq!(app.editor.project().clips().count(), 2, "the title and the sound");
}

#[test]
fn found_silences_are_kept_until_the_project_changes() {
    let mut app = app("silence-kept");
    let media = app.editor.project().media[0].id;
    app.library.peaks.insert((media, 0), vec![0; 1000]);
    let settings = sound::Silence::default();
    let found = app.found_silences(&settings).unwrap();
    assert!(!found.is_empty());
    app.library.peaks.insert((media, 0), vec![255; 1000]);
    assert_eq!(app.found_silences(&settings), Some(found), "not worked out again");
    app.editor.edit(|p| p.toggle_marker(SECOND));
    assert_eq!(app.found_silences(&settings), Some(Vec::new()));
}

#[test]
fn silences_are_found_when_a_file_is_missing() {
    let mut app = app("gone-wave");
    app.analyze(&egui::Context::default());
    assert_eq!(app.found_silences(&sound::Silence::default()), Some(Vec::new()));
    app.editor.edit(|p| p.media[0].path = env!("CARGO_MANIFEST_DIR").into());
    assert_eq!(
        app.found_silences(&sound::Silence::default()),
        None,
        "still being analysed"
    );
}

#[test]
fn ctrl_x_cuts_the_clip_and_shift_delete_that_arrives_as_a_cut_only_deletes() {
    let ctx = egui::Context::default();
    let cut = |app: &mut App, modifiers| {
        let events = vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Cut];
        crate::tests::support::send(app, &ctx, events);
    };
    let mut app = app("shift-delete");
    app.run(Action::SelectAtPlayhead);
    cut(&mut app, egui::Modifiers::SHIFT);
    assert_eq!(app.editor.project().clips().count(), 0);
    assert!(app.copied.is_empty(), "Shift+Delete copies nothing");
    app.editor.undo();
    app.run(Action::SelectAtPlayhead);
    cut(&mut app, egui::Modifiers::COMMAND);
    assert_eq!(app.editor.project().clips().count(), 0);
    assert!(!app.copied.is_empty());
}

#[test]
fn marks_set_inside_a_sequence_stay_there() {
    let mut app = with_a_clip("marks-nest");
    app.run(Action::Nest);
    app.timeline.marks = (Some(SECOND), None);
    app.run(Action::OpenSequence);
    assert_eq!(app.timeline.marks, (None, None));
    app.playhead = 2 * SECOND;
    app.run(Action::MarkOut);
    app.run(Action::CloseSequence);
    assert_eq!(app.timeline.marks, (Some(SECOND), None));
}

#[test]
fn no_subtitle_is_made_inside_a_sequence() {
    let mut app = inside_a_sequence("cue-nest");
    app.playhead = SECOND;
    app.run(Action::AddSubtitle);
    assert!(app.editor.project().subtitles.is_empty());
    app.run(Action::CloseSequence);
    assert!(app.editor.project().subtitles.is_empty());
}

#[test]
fn typing_right_after_adding_a_subtitle_replaces_its_placeholder() {
    let mut app = app("type-cue");
    let ctx = egui::Context::default();
    app.run(Action::AddSubtitle);
    texts(&ctx, |ui| app.inspector(ui));
    let input = egui::RawInput {
        events: vec![egui::Event::Text("안녕".into())],
        ..Default::default()
    };
    crate::tests::support::frame(&ctx, input, |ui| app.inspector(ui));
    assert_eq!(app.editor.project().subtitles[0].text, "안녕");
}

#[test]
fn every_clip_or_those_from_the_playhead_on_are_selected_with_one_key() {
    let mut app = app("select-all");
    app.run(Action::AddVideoTrack);
    for t in [2, 4, 6] {
        app.playhead = t * SECOND;
        app.run(Action::Split);
    }
    let all = app.editor.project().clips().count();
    app.run(Action::SelectAll);
    assert_eq!(app.timeline.selected.len(), all);
    app.playhead = 5 * SECOND;
    app.run(Action::SelectAfter);
    let p = app.editor.project();
    assert!(
        app.timeline
            .selected
            .iter()
            .all(|&id| p.clip(id).unwrap().end() > 5 * SECOND)
    );
    // 4 to 6 s and 6 to 10 s.
    assert_eq!(app.timeline.selected.len(), 2);
    // A locked track is left alone.
    let sound = app.editor.project().clips().next().unwrap().id;
    let locked = app
        .editor
        .project()
        .tracks
        .iter()
        .position(|x| x.clips.iter().any(|c| c.id == sound))
        .unwrap();
    app.editor.edit(|p| p.tracks[locked].locked = true);
    app.run(Action::SelectAll);
    assert!(app.timeline.selected.is_empty());
}

#[test]
fn the_marked_part_is_deleted_and_the_rest_pulled_together() {
    let mut app = app("ripple-marks");
    app.run(Action::RippleMarks);
    assert_eq!(app.editor.project().duration(), 10 * SECOND, "nothing is marked");
    app.timeline.marks = (Some(2 * SECOND), Some(5 * SECOND));
    app.run(Action::RippleMarks);
    assert_eq!(app.editor.project().duration(), 7 * SECOND);
    assert_eq!((app.playhead, app.timeline.marks), (2 * SECOND, (None, None)));
    app.run(Action::Undo);
    assert_eq!(app.editor.project().duration(), 10 * SECOND);
}

#[test]
fn the_gap_at_the_playhead_is_closed() {
    let mut app = app("close-gap");
    for t in [2, 4] {
        app.playhead = t * SECOND;
        app.run(Action::Split);
    }
    app.playhead = 3 * SECOND;
    app.run(Action::SelectAtPlayhead);
    app.run(Action::Delete);
    app.playhead = SECOND;
    app.run(Action::CloseGap);
    assert_eq!(app.editor.project().duration(), 10 * SECOND, "a clip is there");
    app.playhead = 3 * SECOND;
    app.run(Action::CloseGap);
    assert_eq!(app.editor.project().duration(), 8 * SECOND);
    assert_eq!(app.playhead, 2 * SECOND);
}

#[test]
fn slip_slide_and_roll_move_the_cuts_of_the_selected_clip() {
    let (mut app, middle) = three_pieces("trim-keys");
    let at = |app: &App| {
        let c = app.editor.project().clip(middle).unwrap();
        (c.start, c.source_in, c.duration)
    };
    let frame = app.editor.project().rate.frame_time(1);
    app.run(Action::SlipForward);
    assert_eq!(at(&app), (2 * SECOND, 2 * SECOND + frame, 4 * SECOND));
    app.run(Action::SlipBack);
    app.run(Action::SlideForward);
    assert_eq!(at(&app).0, 2 * SECOND + frame);
    app.run(Action::SlideBack);
    assert_eq!(at(&app), (2 * SECOND, 2 * SECOND, 4 * SECOND));
    // The nearer edge goes to the playhead: the start, then the end.
    app.playhead = 3 * SECOND;
    app.run(Action::Roll);
    assert_eq!((at(&app).0, at(&app).2), (3 * SECOND, 3 * SECOND));
    app.playhead = 5 * SECOND;
    app.run(Action::Roll);
    assert_eq!((at(&app).0, at(&app).2), (3 * SECOND, 2 * SECOND));
}

#[test]
fn clips_change_layers_and_are_tied_and_untied_from_the_keyboard() {
    let (mut app, middle) = three_pieces("layer-keys");
    app.run(Action::AddVideoTrack);
    let tracks = app.editor.project().tracks.len();
    let track_of = |app: &App| {
        let p = app.editor.project();
        p.tracks.iter().position(|t| t.clips.iter().any(|c| c.id == middle))
    };
    let below = track_of(&app);
    app.run(Action::LayerUp);
    assert_ne!(track_of(&app), below);
    app.run(Action::LayerDown);
    assert_eq!(track_of(&app), below);
    let group = |app: &App| app.editor.project().clip(middle).unwrap().group;
    let sound = app.editor.project().tracks[1].clips[1].id;
    app.run(Action::Unlink);
    assert_ne!(group(&app), app.editor.project().clip(sound).unwrap().group);
    app.timeline.selected = vec![middle, sound];
    app.run(Action::Link);
    assert_eq!(group(&app), app.editor.project().clip(sound).unwrap().group);
    app.run(Action::AddAudioTrack);
    assert_eq!(app.editor.project().tracks.len(), tracks + 1);
    app.run(Action::RemoveEmptyTracks);
    assert_eq!(app.editor.project().tracks.len(), 2);
    for _ in 0..20 {
        app.run(Action::AddAudioTrack);
    }
    assert!(app.message.contains("16"), "{}", app.message);
}

#[test]
fn the_playhead_goes_to_cuts_markers_and_both_ends() {
    let (mut app, _) = three_pieces("jump-keys");
    app.playhead = 3 * SECOND;
    app.run(Action::Marker);
    app.playhead = 8 * SECOND;
    app.run(Action::Marker);
    app.run(Action::Home);
    assert_eq!(app.playhead, 0);
    for (action, at) in [
        (Action::NextCut, 2),
        (Action::NextMarker, 3),
        (Action::NextCut, 6),
        (Action::NextMarker, 8),
        (Action::PreviousMarker, 3),
        (Action::PreviousCut, 2),
        (Action::End, 10),
        (Action::SecondBack, 9),
        (Action::SecondForward, 10),
    ] {
        app.run(action);
        assert_eq!(app.playhead, at * SECOND, "{action:?}");
    }
    let frame = app.editor.project().rate.frame_time(1);
    app.run(Action::StepBack);
    assert_eq!(app.playhead, 10 * SECOND - frame);
    app.run(Action::StepForward);
    assert_eq!(app.playhead, 10 * SECOND);
}

#[test]
fn trimming_to_the_playhead_pulls_the_rest_in() {
    let (mut app, _) = three_pieces("trim-to-playhead");
    app.playhead = 3 * SECOND;
    app.run(Action::TrimStart);
    assert_eq!(
        (app.editor.project().duration(), app.playhead),
        (9 * SECOND, 2 * SECOND)
    );
    app.playhead = 4 * SECOND;
    app.run(Action::TrimEnd);
    assert_eq!(app.editor.project().duration(), 8 * SECOND);
}

#[test]
fn each_section_goes_back_to_how_a_new_clip_has_it_in_one_step() {
    use crate::inspector::Section;
    use one_core::{Anim, Blend, Look, SECOND, Transition};
    let data = crate::tests::support::data_dir("reset-sections");
    let (mut app, _) = crate::tests::support::app_with_a_file(data);
    app.editor.edit(|p| {
        *p = Default::default();
        let video = one_core::VideoInfo {
            width: 640,
            height: 360,
            rate: one_core::Rate { num: 30, den: 1 },
        };
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video), 1);
        p.append(id);
    });
    let clip = app.editor.project().tracks[0].clips[0].id;
    let group = app.editor.project().tracks[0].clips[0].group;
    app.timeline.selected = vec![clip];
    let fresh = app.editor.project().clone();
    let look = Look {
        lift: [0.2, 0.0, 0.0],
        ..Look::default()
    };
    type Change = Box<dyn Fn(&mut one_core::Project)>;
    let changes: [(Section, Change); 4] = [
        (
            Section::Speed,
            Box::new(move |p| {
                p.set_speed(group, 200);
                p.set_keep_pitch(group, true);
            }),
        ),
        (
            Section::Picture,
            Box::new(move |p| {
                p.set_enter(clip, Anim::Fade);
                p.set_blend(clip, Blend::Screen);
            }),
        ),
        (
            Section::Transition,
            Box::new(move |p| {
                let kind = one_core::TransitionKind::Dissolve;
                p.set_transition(clip, Some(Transition { kind, duration: SECOND }));
            }),
        ),
        (
            Section::Colour,
            Box::new(move |p| {
                p.set_look(clip, look.clone());
            }),
        ),
    ];
    for (section, change) in changes {
        app.editor.edit(|p| change(p));
        assert_ne!(*app.editor.project(), fresh);
        app.reset(section);
        assert_eq!(*app.editor.project(), fresh);
        app.editor.undo();
        assert_ne!(*app.editor.project(), fresh, "one step");
        app.reset(section);
    }
}

#[test]
fn a_locked_clip_in_the_selection_does_not_keep_the_others_from_being_deleted() {
    // Music alone on its own track, which is then locked, beside the film.
    let mut app = with_a_clip("delete-beside-locked");
    app.editor.edit(|p| {
        let music = p.add_media("m.wav".into(), 3 * SECOND, None, 1);
        p.overlay(music, 4 * SECOND);
    });
    let music = app.editor.project().clips().find(|c| c.start == 4 * SECOND).unwrap().id;
    let film = app.editor.project().tracks[0].clips[0].id;
    app.editor.edit(|p| {
        let track = p
            .tracks
            .iter()
            .position(|t| t.clips.iter().any(|c| c.id == music))
            .unwrap();
        p.tracks[track].locked = true;
    });
    for action in [Action::Delete, Action::RippleDelete] {
        app.timeline.selected = vec![film, music];
        app.run(action);
        assert!(app.editor.project().clip(film).is_none(), "{action:?}");
        assert!(app.editor.project().clip(music).is_some());
        app.editor.undo();
    }
}

/// The key says why nothing happens, and a cut does not say that it copied what it leaves behind.
#[test]
fn a_command_on_a_locked_clip_is_off_and_says_to_unlock_the_track() {
    let (mut app, _) = three_pieces("locked-commands");
    app.playhead = 4 * SECOND;
    app.editor.edit(|p| p.tracks.iter_mut().for_each(|t| t.locked = true));
    let before = app.editor.project().clone();
    for action in [
        Action::Cut,
        Action::Delete,
        Action::RippleDelete,
        Action::Unlink,
        Action::LayerUp,
        Action::Nest,
        Action::Split,
        Action::SlipForward,
        Action::SlideForward,
        Action::Roll,
    ] {
        app.message.clear();
        assert!(!app.can(action), "{action:?}");
        app.run(action);
        assert_eq!(app.message, "트랙 잠금을 푸세요", "{action:?}");
    }
    assert_eq!(*app.editor.project(), before);
    assert!(app.can(Action::Copy) && app.copied.is_empty());
    // The sound is linked and still open: the picture stays and the sound goes.
    app.editor.edit(|p| p.tracks[1].locked = false);
    assert!(app.can(Action::Delete) && app.can(Action::Split));
    assert!(!app.can(Action::LayerUp), "only the picture has layers");
}

#[test]
fn a_paste_with_nothing_copied_keeps_the_selection_and_the_playback() {
    let mut app = with_a_clip("paste-nothing");
    let selected = app.timeline.selected.clone();
    app.play(1);
    app.run(Action::Paste);
    assert_eq!((app.speed(), app.timeline.selected.clone()), (1, selected));
    assert_eq!(app.message, "클립을 복사하세요");
}

#[test]
fn unlinking_and_moving_a_layer_work_on_every_selected_clip() {
    let (mut app, _) = three_pieces("many-layers");
    let ids: Vec<u32> = app.editor.project().tracks[0].clips.iter().map(|c| c.id).collect();
    app.timeline.selected = ids.clone();
    let on_track = |app: &App, i: usize| -> Vec<u32> {
        let video = app.editor.project().tracks_of(TrackKind::Video);
        let track = video.get(i).map(|&t| &app.editor.project().tracks[t]);
        track.map_or(Vec::new(), |t| t.clips.iter().map(|c| c.id).collect())
    };
    app.run(Action::LayerUp);
    assert_eq!((on_track(&app, 0), on_track(&app, 1)), (vec![], ids.clone()));
    app.editor.undo();
    assert_eq!(on_track(&app, 0), ids, "one step");

    // One over the other: they move up together, and down again.
    let film = app.editor.project().clip(ids[0]).unwrap().media;
    let mut over = 0;
    app.editor.edit(|p| over = p.overlay(film, 0).unwrap());
    let over = (app.editor.project().group(over)).find(|c| on_track(&app, 1).contains(&c.id));
    let over = over.unwrap().id;
    app.timeline.selected = vec![over, ids[0]];
    app.run(Action::LayerUp);
    assert_eq!((on_track(&app, 1), on_track(&app, 2)), (vec![ids[0]], vec![over]));
    app.run(Action::LayerDown);
    assert_eq!((on_track(&app, 0)[0], on_track(&app, 1)), (ids[0], vec![over]));

    app.timeline.selected = ids.clone();
    app.run(Action::Unlink);
    for id in ids {
        let group = app.editor.project().clip(id).unwrap().group;
        assert_eq!(app.editor.project().group(group).count(), 1);
    }
}

#[test]
fn picture_and_colour_settings_go_to_every_selected_clip_as_one_step() {
    use one_core::{Blend, Look, Project, Transform};
    let mut app = with_a_clip("apply-to-selected");
    app.editor.edit(|p| {
        p.split(SECOND, None);
        p.split(2 * SECOND, None);
        p.split(3 * SECOND, None);
    });
    let ids: Vec<u32> = app.editor.project().tracks[0].clips.iter().map(|c| c.id).collect();
    let [first, second, shown, left] = ids[..] else {
        panic!("{ids:?}")
    };
    let mut layer = 0;
    app.editor.edit(|p| layer = p.add_adjustment(0, SECOND));
    let small = Transform {
        scale: 0.5,
        ..Default::default()
    };
    app.editor.edit(|p| {
        p.set_transform(shown, small);
        p.set_blend(shown, Blend::Screen);
        p.set_key(second, SECOND, Transform::default());
        let contrast = 0.5;
        p.set_look(
            shown,
            Look {
                contrast,
                ..Default::default()
            },
        );
    });
    app.timeline.selected = vec![first, second, layer, shown];
    let before = app.editor.project().clone();
    app.apply_to_selected(shown, Project::copy_picture);
    let p = app.editor.project();
    for id in [first, second] {
        let c = p.clip(id).unwrap();
        assert_eq!(
            (c.transform_at(0), c.blend, c.look.contrast),
            (small, Blend::Screen, 0.0)
        );
    }
    // The position of an adjustment layer is that of its blur.
    for id in [left, layer] {
        assert_eq!(p.clip(id), before.clip(id));
    }
    app.editor.undo();
    assert_eq!(*app.editor.project(), before, "one step");
    app.editor.edit(|p| {
        let blur = 0.5;
        p.set_look(
            first,
            Look {
                blur,
                ..Default::default()
            },
        );
    });
    app.apply_to_selected(shown, Project::copy_look);
    let look = &app.editor.project().clip(first).unwrap().look;
    assert_eq!(
        (look.contrast, look.blur),
        (0.5, 0.5),
        "the colour comes, the blur stays"
    );
    app.editor.undo();
    app.editor.undo();
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let offered = |drawn: &[(String, egui::Pos2)]| drawn.iter().any(|t| t.0 == "선택한 클립에 적용");
    assert!(offered(&drawn), "{drawn:?}");
    app.timeline.selected = vec![shown];
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    assert!(!offered(&drawn), "{drawn:?}");
}

/// Random actions, and drags on the timeline and the properties. Every edit is one undo step, drawing the window
/// changes nothing, and what is left loads from its file.
#[test]
fn random_editing_keeps_the_project_whole() {
    use Action::*;
    let dialogs_and_sound = [
        Import, Export, Save, SaveFrame, Record, PlayPause, Forward, Backward, OpenSource,
    ];
    let actions: Vec<Action> = (Action::ALL.iter().copied())
        .filter(|a| !dialogs_and_sound.contains(a))
        .collect();
    let once = |app: &mut App, mut before: Project, what: String| {
        let after = app.editor.project().clone();
        if after != before {
            app.editor.undo();
            // Undo keeps the counter of ids.
            before.keep_ids(&after);
            assert!(*app.editor.project() == before, "{what}: undone");
            app.editor.redo();
            assert!(*app.editor.project() == after, "{what}: redone");
        }
        what
    };
    let fixed = std::env::var("ONE_FUZZ_SEED").ok().map(|s| s.parse::<u64>().unwrap());
    let seeds = fixed.map_or(1..=5, |s| s..=s);
    for seed in seeds {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut app = with_a_clip("random");
        app.editor.edit(|p| {
            let sound = p.add_media("a.wav".into(), 7 * SECOND, None, 1);
            p.append(sound);
        });
        // A file dialog that stays open: no button opens another.
        app.asking = Some(Default::default());
        let ctx = egui::Context::default();
        let draw = |app: &mut App, events| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            crate::tests::support::frame(&ctx, input, |ui| app.workspace(ui));
        };
        draw(&mut app, vec![]);
        for step in 0..120 {
            let before = app.editor.project().clone();
            let what = if below(2) == 0 {
                // The properties at the right, or the tracks between the tool strip and the status line.
                let (corner, size) = [((930, 50), (260, 400)), ((60, 600), (1100, 150))][below(2)];
                let mut at = || egui::pos2((corner.0 + below(size.0)) as f32, (corner.1 + below(size.1)) as f32);
                let (from, to) = (at(), at());
                let button = |pos, pressed| {
                    let modifiers = egui::Modifiers::NONE;
                    crate::tests::support::pointer(pos, egui::PointerButton::Primary, pressed, modifiers)
                };
                draw(&mut app, vec![egui::Event::PointerMoved(from)]);
                draw(&mut app, vec![button(from, true)]);
                draw(&mut app, vec![egui::Event::PointerMoved(to)]);
                draw(&mut app, vec![button(to, false)]);
                draw(&mut app, vec![]);
                once(
                    &mut app,
                    before,
                    format!("seed {seed} step {step}: drag {from} to {to}"),
                )
            } else {
                app.playhead = (below(12 * 60) as Time * SECOND / 60).min(before.duration());
                let action = actions[below(actions.len())];
                app.run(action);
                let what = format!("seed {seed} step {step}: {action:?}");
                match action {
                    Undo | Redo | OpenSequence | CloseSequence => what,
                    _ => once(&mut app, before, what),
                }
            };
            let after = app.editor.project().clone();
            draw(&mut app, vec![]);
            assert!(*app.editor.project() == after, "{what}: drawing changed the project");
            one_core::save(&app.editor.root(), &app.editor.path).unwrap();
            one_core::load(&app.editor.path).unwrap_or_else(|e| panic!("{what}: {e:#}"));
        }
    }
}

/// The whole window and the edits of all of a long film at once.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn timing_editing_a_film_with_every_clip_selected() {
    let ms = |start: std::time::Instant| start.elapsed().as_secs_f64() * 1000.0;
    for clips in [3000, 10_000] {
        let selected = || {
            let mut app = app("long-selection");
            app.editor
                .edit(|p| *p = one_core::sample::cut_up("a.mp4".as_ref(), clips, 1));
            app.run(Action::SelectAll);
            app.run(Action::ZoomFit);
            app
        };
        for (locked, name) in [(false, "selected"), (true, "selected and locked")] {
            let mut app = selected();
            app.editor.edit(|p| p.tracks.iter_mut().for_each(|t| t.locked = locked));
            let ctx = egui::Context::default();
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0)));
            let mut frames = [0.0; 15].map(|_: f64| {
                let input = egui::RawInput {
                    screen_rect,
                    ..Default::default()
                };
                let start = std::time::Instant::now();
                crate::tests::support::frame(&ctx, input, |ui| app.workspace(ui));
                ms(start)
            });
            frames.sort_by(f64::total_cmp);
            println!("ONE_METRIC|window {clips} clips, all {name}, frame ms|{:.4}", frames[7]);
        }
        for action in [
            Action::Duplicate,
            Action::Unlink,
            Action::LayerUp,
            Action::Delete,
            Action::RippleDelete,
        ] {
            let mut app = selected();
            let before = app.editor.project().clone();
            let start = std::time::Instant::now();
            app.run(action);
            println!("ONE_METRIC|edit {clips} clips, {action:?} all ms|{:.4}", ms(start));
            assert!(*app.editor.project() != before, "{action:?}: nothing changed");
        }
    }
}

/// Where the sliders are, first to last, as a screen reader is told.
fn sliders(output: &egui::FullOutput) -> Vec<egui::Rect> {
    let nodes = &output.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let found = nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Slider);
    let mut found: Vec<egui::Rect> = found
        .map(|(_, n)| n.bounds().unwrap())
        .map(|b| egui::Rect::from_x_y_ranges(b.x0 as f32..=b.x1 as f32, b.y0 as f32..=b.y1 as f32))
        .collect();
    found.sort_by(|a, b| a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left())));
    found
}

/// Types "50" as the number of slider `first`, then drags slider `second`: the number is let go only after that began.
fn type_then_drag(app: &mut App, draw: fn(&mut App, &mut egui::Ui), first: usize, second: usize) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 3000.0))),
            events,
            ..Default::default()
        };
        support::frame(&ctx, input, |ui| draw(app, ui))
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    let found = sliders(&frame(vec![]));
    let number = found[first].right_center() + egui::vec2(30.0, 0.0);
    let rail = found[second].left_center() + egui::vec2(30.0, 0.0);
    let end = rail + egui::vec2(20.0, 0.0);
    let button = |at, down| support::pointer(at, egui::PointerButton::Primary, down, egui::Modifiers::NONE);
    for events in [
        vec![egui::Event::PointerMoved(number)],
        vec![button(number, true)],
        vec![button(number, false)],
        vec![],
        vec![egui::Event::Text("50".into())],
        vec![egui::Event::PointerMoved(rail)],
        vec![button(rail, true)],
        vec![egui::Event::PointerMoved(end)],
        vec![button(end, false)],
        vec![],
    ] {
        frame(events);
    }
}

#[test]
fn a_number_typed_and_the_next_slider_dragged_are_two_undo_steps() {
    let mut app = with_a_clip("two-sliders");
    // The colours alone, so that their sliders are the first.
    app.view.closed = ["화면", "불투명도", "소리", "전환"].map(str::to_owned).to_vec();
    let look = |app: &App| {
        let look = &app.editor.project().tracks[0].clips[0].look;
        (look.sharpen, look.contrast != 0.0)
    };
    type_then_drag(&mut app, App::inspector, 0, 2);
    assert_eq!(look(&app), (0.5, true));
    app.editor.undo();
    assert_eq!(look(&app), (0.5, false), "only the slider");
    app.editor.undo();
    assert_eq!(look(&app), (0.0, false));
}

#[test]
fn a_number_typed_for_one_track_stays_when_another_track_is_changed() {
    let mut app = with_a_clip("two-tracks");
    app.editor.edit(|p| {
        let id = p.add_media("b.mp4".into(), 10 * SECOND, None, 1);
        p.overlay(id, 0);
    });
    app.view.mixer = true;
    let compress = |app: &App| {
        let tracks = app.editor.project().tracks.iter();
        let sound = tracks.filter(|t| t.kind == one_core::TrackKind::Audio);
        sound.map(|t| t.mix.compress).collect::<Vec<_>>()
    };
    // Three sliders for each track.
    type_then_drag(&mut app, |app, ui| app.mixer_ui(&ui.ctx().clone()), 0, 3);
    let now = compress(&app);
    assert_eq!((now.len(), now[0]), (2, 0.5));
    assert!(now[1] > 0.0);
    app.editor.undo();
    assert_eq!(compress(&app), [0.5, 0.0]);
}
