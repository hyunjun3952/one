use super::*;
use one_core::SECOND;

/// `canonicalize` rewrites the path (on Windows into a `\\\\?\\` form FFmpeg may refuse).
#[cfg(unix)]
#[test]
fn an_import_keeps_the_path_the_user_picked() {
    let dir = std::env::temp_dir().join(format!("one-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("real.mp4"), b"x").unwrap();
    std::os::unix::fs::symlink(dir.join("real.mp4"), dir.join("picked.mp4")).unwrap();
    assert_eq!(stored_path(dir.join("picked.mp4")), dir.join("picked.mp4"));
    assert!(stored_path("relative.mp4".into()).is_absolute());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_project_is_the_one_opened_next_time() {
    let data = std::env::temp_dir().join(format!("one-new-{}", std::process::id()));
    let mut app = App::new(&egui::Context::default(), data.clone());
    // An edit that autosave has not written yet.
    app.editor.edit(|p| {
        p.add_media("a.mp4".into(), SECOND, None, 1);
    });
    app.new_project_at(data.join("second.one.json"));
    let (next, _) = Editor::restore(&data);
    assert_eq!(next.path, data.join("second.one.json"));
    assert_eq!(
        load(&data.join("project.one.json")).unwrap().media.len(),
        1,
        "the old work is saved"
    );
    std::fs::remove_dir_all(data).unwrap();
}

/// WCAG 2 contrast between two colours.
fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let light = |c: egui::Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (hi, lo) = (light(a).max(light(b)), light(a).min(light(b)));
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn the_words_on_the_main_button_can_be_read() {
    let ratio = contrast(egui::Color32::WHITE, chrome::PRIMARY);
    assert!(ratio >= 4.5, "{ratio}");
}

#[test]
fn the_size_of_the_interface_is_changed_by_actions_and_kept() {
    let ctx = egui::Context::default();
    chrome::theme(&ctx);
    let mut app = app("ui-size");
    app.run(Action::UiLarger);
    app.run(Action::UiLarger);
    app.apply_zoom(&ctx);
    let mut output = ctx.run_ui(Default::default(), |_| {});
    output.textures_delta.clear();
    assert_eq!(ctx.zoom_factor(), 1.2);
    app.keep_prefs();
    assert_eq!(layout::Prefs::load(&app.data).zoom, 120);
    for _ in 0..30 {
        app.run(Action::UiSmaller);
    }
    assert_eq!(app.zoom, 80, "it stops before it is too small to read");
    app.run(Action::UiReset);
    assert_eq!(app.zoom, 100);
}

#[test]
fn buttons_that_are_pictures_have_names() {
    let ctx = egui::Context::default();
    chrome::theme(&ctx);
    ctx.enable_accesskit();
    let mut app = app("names");
    let mut output = ctx.run_ui(Default::default(), |ui| {
        app.tool_strip(ui);
        app.transport(ui);
    });
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.unwrap();
    let names: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    use Action::*;
    for action in [Undo, Redo, Split, PlayPause, Home, End, Fullscreen] {
        assert!(names.contains(&action.label()), "{action:?} in {names:?}");
    }
}

fn app(name: &str) -> App {
    let data = std::env::temp_dir().join(format!("one-{name}-{}", std::process::id()));
    // A process id comes round again, with what that run left: its preferences among it.
    let _ = std::fs::remove_dir_all(&data);
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let id = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
        p.append(id);
    });
    app
}

#[test]
fn a_cut_edit_needs_only_the_keyboard() {
    let mut app = app("keys");
    app.playhead = 4 * SECOND;
    app.run(Action::Split);
    app.playhead = 7 * SECOND;
    app.run(Action::TrimStart);
    assert_eq!((app.playhead, app.editor.project.duration()), (4 * SECOND, 7 * SECOND));
    app.run(Action::PreviousCut);
    assert_eq!(app.playhead, 0);
    app.run(Action::SelectAtPlayhead);
    app.run(Action::RippleDelete);
    assert_eq!(app.editor.project.duration(), 3 * SECOND);
    app.run(Action::Marker);
    assert_eq!(app.editor.project.markers.len(), 1);
}

#[test]
fn a_clip_is_copied_and_pasted_with_the_keys_the_window_turns_into_events() {
    let mut app = app("clipboard");
    app.run(Action::SelectAtPlayhead);
    let ctx = egui::Context::default();
    let press = |app: &mut App, event| {
        let input = egui::RawInput {
            events: vec![event],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
        output.textures_delta.clear();
    };
    press(&mut app, egui::Event::Copy);
    app.playhead = 10 * SECOND;
    // Copying nothing keeps what was copied.
    app.timeline.selected.clear();
    press(&mut app, egui::Event::Copy);
    press(&mut app, egui::Event::Paste("anything".into()));
    assert_eq!(app.editor.project.duration(), 20 * SECOND);
    assert_eq!(app.editor.project.tracks.len(), 2);
}

#[test]
fn a_duplicate_follows_the_selection_and_is_selected() {
    let mut app = app("duplicate");
    app.run(Action::SelectAtPlayhead);
    app.run(Action::Duplicate);
    app.run(Action::Duplicate);
    assert_eq!(app.editor.project.duration(), 30 * SECOND);
    assert_eq!(app.editor.project.tracks.len(), 2);
    let selected = app.selected_clip().unwrap();
    assert_eq!(app.editor.project.clip(selected).unwrap().start, 20 * SECOND);
    app.run(Action::Undo);
    assert_eq!(app.editor.project.duration(), 20 * SECOND);
}

#[test]
fn a_subtitle_is_added_and_deleted_from_the_keyboard() {
    let mut app = app("cue");
    app.playhead = SECOND;
    app.run(Action::AddSubtitle);
    assert_eq!(
        (app.editor.project.subtitles.len(), app.timeline.cue),
        (1, Some(SECOND))
    );
    app.run(Action::RippleDelete);
    assert!(app.editor.project.subtitles.is_empty());
    assert_eq!(app.editor.project.duration(), 10 * SECOND, "no clip was touched");
}

#[test]
fn a_control_dragged_while_playing_does_not_stop_playback_for_good() {
    let mut app = app("adjust");
    app.play(1);
    let before = app.editor.revision;
    app.adjust(|p| p.set_mix(1, Default::default()));
    app.adjust(|p| p.toggle_marker(SECOND));
    app.follow_edits(before);
    app.editor.finish_gesture();
    app.follow_edits(app.editor.revision);
    assert_eq!(app.speed(), 1);
}

#[test]
fn only_the_marked_stretch_is_exported() {
    let mut app = app("range");
    let marked = |app: &App| export_panel::ranged(&app.editor.project, app.timeline.marks);
    app.playhead = 2 * SECOND;
    app.run(Action::MarkIn);
    app.playhead = 5 * SECOND;
    app.run(Action::MarkOut);
    assert_eq!(marked(&app), (2 * SECOND, 5 * SECOND));
    app.run(Action::ClearMarks);
    assert_eq!(app.timeline.marks, (None, None));
    assert_eq!(marked(&app), (0, 10 * SECOND));
}

#[test]
fn silent_stretches_are_cut_from_the_whole_timeline() {
    let mut app = app("silence");
    let mut wave = vec![200u8; 1000];
    wave[300..600].fill(0);
    app.peaks.insert((app.editor.project.media[0].id, 0), wave);
    let found = app.found_silences(&sound::Silence::default()).unwrap();
    assert_eq!(found.len(), 1);
    app.cut_ranges(&found);
    assert!((app.editor.project.duration() - (7 * SECOND + 3 * SECOND / 10)).abs() <= SECOND / 30);
    app.editor.undo();
    assert_eq!(app.editor.project.duration(), 10 * SECOND);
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
    assert_eq!(app.selected_clip(), Some(app.editor.project.tracks[0].clips[1].id));
}

fn video() -> one_core::VideoInfo {
    one_core::VideoInfo {
        width: 1920,
        height: 1080,
        rate: one_core::Rate { num: 60, den: 1 },
    }
}

#[test]
fn a_bad_lut_is_refused_and_the_clip_keeps_its_look() {
    let mut app = app("lut");
    let clip = app.editor.project.tracks[1].clips[0].id;
    let file = std::env::temp_dir().join(format!("one-bad-{}.cube", std::process::id()));
    std::fs::write(&file, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
    app.set_lut(clip, file.clone());
    assert!(app.errors.lock().unwrap().is_some());
    assert_eq!(app.editor.project.clip(clip).unwrap().look.lut, None);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn actions_with_nothing_to_act_on_are_off() {
    let data = std::env::temp_dir().join(format!("one-off-{}", std::process::id()));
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

/// The texts drawn in a few frames of `draw`, with where each starts.
fn texts(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<(String, egui::Pos2)> {
    let mut found = Vec::new();
    for _ in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 3000.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, &mut draw);
        output.textures_delta.clear();
        found = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                _ => None,
            })
            .collect();
    }
    found
}

#[test]
fn menus_panels_and_the_status_line_start_on_one_edge() {
    let mut app = app("edge");
    let ctx = egui::Context::default();
    crate::chrome::theme(&ctx);
    let found = texts(&ctx, |ui| app.workspace(ui));
    let left = |name: &str| found.iter().find(|(t, _)| t == name).unwrap().1.x;
    // A menu name sits inside its button, so its hover fill reaches past the edge.
    assert_eq!((left("파일"), left("미디어"), left("준비됨")), (16.0, 16.0, 16.0));
}

fn with_a_clip(name: &str) -> App {
    let mut app = app(name);
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
        p.append(id);
    });
    app.timeline.selected = vec![app.editor.project.tracks[0].clips[0].id];
    app
}

#[test]
fn every_inspector_section_offers_its_defaults() {
    let mut app = with_a_clip("defaults");
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let offered = drawn.iter().filter(|t| t.0 == "기본값으로").count();
    assert_eq!(offered, 5, "speed, picture, sound, transition, colour: {drawn:?}");
}

#[test]
fn inspector_values_stand_in_one_column_after_their_names() {
    let mut app = with_a_clip("columns");
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let left = |name: &str| drawn.iter().find(|t| t.0 == name).map(|t| t.1.x);
    for name in ["속도", "크기 %", "볼륨", "페이드 인", "페이드 아웃"] {
        assert!(left(name).is_some(), "no label {name:?} of its own: {drawn:?}");
    }
    assert_eq!(left("페이드 인"), left("크기 %"));
}

#[test]
fn a_dialog_opens_in_the_middle_with_its_labels_in_front() {
    let mut app = with_a_clip("dialog");
    app.open_export();
    let ctx = egui::Context::default();
    let drawn = texts(&ctx, |ui| app.export_ui(ui.ctx()));
    // The title stands in the middle of its window.
    let title = drawn.iter().find(|t| t.0 == "내보내기").unwrap().1.x;
    assert!((440.0..500.0).contains(&title), "{title}");
    let at = |part: &str| drawn.iter().find(|t| t.0.contains(part)).unwrap().1.x;
    assert!(at("형식") < at("H.264"), "{drawn:?}");
}

#[test]
fn the_add_buttons_say_that_they_add() {
    let mut app = with_a_clip("strip");
    let ctx = egui::Context::default();
    let drawn = texts(&ctx, |ui| app.tool_strip(ui));
    for name in ["제목 추가", "자막 추가", "전체 보기"] {
        assert!(drawn.iter().any(|t| t.0 == name), "{name}: {drawn:?}");
    }
}

#[test]
fn a_section_is_put_back_and_a_folded_one_stays_folded() {
    let mut app = with_a_clip("reset");
    let audio = app.editor.project.tracks[1].clips[0].id;
    app.editor.edit(|p| p.set_sound(audio, 0.5, SECOND, SECOND));
    app.reset(inspector::Section::Sound);
    let c = app.editor.project.clip(audio).unwrap();
    assert_eq!((c.volume, c.fade_in, c.fade_out), (1.0, 0, 0));
    app.editor.undo();
    assert_eq!(app.editor.project.clip(audio).unwrap().volume, 0.5);

    let ctx = egui::Context::default();
    let shown = |app: &mut App| texts(&ctx, |ui| app.inspector(ui)).iter().any(|t| t.0 == "볼륨");
    assert!(shown(&mut app));
    app.closed = vec!["소리".to_owned()];
    // A new window, so that the fold is not still on its way.
    let ctx = egui::Context::default();
    assert!(!texts(&ctx, |ui| app.inspector(ui)).iter().any(|t| t.0 == "볼륨"));
}

#[test]
fn the_inspector_draws_every_section_without_changing_the_project() {
    let mut app = app("inspector");
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
        p.append(id);
    });
    app.timeline.selected = vec![app.editor.project.tracks[0].clips[0].id];
    let before = app.editor.project.clone();
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ctx.run_ui(Default::default(), |ui| app.inspector(ui))
            .textures_delta
            .clear();
    }
    assert_eq!(app.editor.project, before);
}

#[test]
fn the_marker_under_the_playhead_is_shown_in_the_inspector_and_left_alone() {
    let mut app = app("marker");
    app.editor.edit(|p| {
        p.toggle_marker(2 * SECOND);
        p.set_marker(2 * SECOND, one_core::MarkerColor::Blue, "소개");
    });
    app.playhead = 2 * SECOND;
    let before = app.editor.project.clone();
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ctx.run_ui(Default::default(), |ui| app.inspector(ui))
            .textures_delta
            .clear();
    }
    assert_eq!(app.editor.project, before);
}

/// Recognised and imported times fall between frames.
#[test]
fn typing_in_a_subtitle_that_is_off_the_frame_grid_keeps_it_selected() {
    let mut app = app("typing");
    let start = SECOND + 1234;
    app.editor.edit(|p| {
        p.set_cues(vec![one_core::Cue {
            start,
            duration: SECOND,
            text: "a".into(),
            words: Vec::new(),
        }])
    });
    app.timeline.cue = Some(start);
    app.set_cue_text(start, "ab");
    let cue = &app.editor.project.subtitles[0];
    assert_eq!((cue.start, cue.text.as_str()), (start, "ab"));
}

#[test]
fn a_colour_dragged_in_the_picker_is_one_undo_step() {
    let mut app = app("colour");
    for red in [10, 20, 30] {
        let style = one_core::SubtitleStyle {
            color: [red, 0, 0],
            ..Default::default()
        };
        app.pick(Some(style), true);
    }
    app.pick(None, false);
    assert!(!app.editor.dragging());
    app.editor.undo();
    assert_eq!(app.editor.project.style, Default::default());
}

#[test]
fn recognised_speech_does_not_land_on_a_changed_timeline() {
    let mut app = app("stale");
    let heard = app.editor.snapshot.clone();
    let cues = vec![one_core::Cue {
        start: SECOND,
        duration: SECOND,
        text: "말".into(),
        words: Vec::new(),
    }];
    app.editor.edit(|p| p.style.size = 0.1);
    app.recognised(&heard, cues.clone());
    assert_eq!(app.editor.project.subtitles, cues, "the look is not timing");
    app.editor.edit(|p| {
        p.set_cues(Vec::new());
        p.remove_ranges(&[(0, SECOND)]);
    });
    app.recognised(&heard, cues.clone());
    assert!(app.editor.project.subtitles.is_empty());
    let saved = std::fs::read_to_string(app.data.join("speech.srt")).unwrap();
    assert_eq!(one_core::srt::parse(&saved).unwrap(), cues);
    std::fs::remove_dir_all(&app.data).unwrap();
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
fn the_guides_are_the_thirds_and_a_box_five_percent_in() {
    let canvas = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), vec2(300.0, 150.0));
    let lines = App::guide_lines(canvas);
    assert_eq!(lines.len(), 8);
    // The first vertical third.
    assert_eq!(lines[0], [egui::pos2(110.0, 20.0), egui::pos2(110.0, 170.0)]);
    // The box starts 15 px in from the left and 7.5 px from the top.
    assert!(lines.contains(&[egui::pos2(25.0, 27.5), egui::pos2(295.0, 27.5)]));
}

#[test]
fn side_panels_give_way_when_the_middle_would_be_too_narrow() {
    let both = ((true, 236.0), (true, 307.0));
    assert_eq!(side_panels(1400.0, both.0, both.1), (Some(236.0), Some(307.0)));
    // 640 wide: the media list fits, not even a narrow properties panel does.
    assert_eq!(side_panels(640.0, both.0, both.1), (Some(236.0), None));
    assert_eq!(side_panels(470.0, both.0, both.1), (None, None));
    // A panel that is switched off takes no room.
    assert_eq!(side_panels(640.0, (false, 236.0), both.1), (None, Some(307.0)));
}

#[test]
fn a_side_panel_saved_too_wide_is_narrowed_not_hidden() {
    assert_eq!(side_panels(900.0, (true, 600.0), (false, 0.0)).0, Some(580.0));
    assert_eq!(side_panels(900.0, (false, 0.0), (true, 800.0)).1, Some(580.0));
    // The media list leaves room for the narrowest properties panel.
    assert_eq!(
        side_panels(900.0, (true, 600.0), (true, 300.0)),
        (Some(380.0), Some(200.0))
    );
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
fn shortcuts_wait_while_the_mouse_is_held() {
    let mut app = app("held");
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        events: vec![
            egui::Event::PointerButton {
                pos: egui::pos2(5.0, 5.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Key {
                key: egui::Key::M,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
    output.textures_delta.clear();
    assert!(app.editor.project.markers.is_empty());
}

#[test]
fn playback_resumes_after_a_drag() {
    let mut app = app("resume");
    app.play(1);
    let before = app.editor.revision;
    app.editor.gesture(|p| p.toggle_marker(SECOND));
    app.follow_edits(before);
    assert_eq!(app.speed(), 0, "no sound device churn during the drag");
    app.editor.finish_gesture();
    app.follow_edits(app.editor.revision);
    assert_eq!(app.speed(), 1);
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
    assert_eq!(app.editor.project.clip(title).unwrap().start, SECOND);
    app.run(Action::Nest);
    let nest = app.selected_clip().unwrap();
    let media = app.editor.project.clip(nest).unwrap().media;
    assert!(app.editor.project.sequence(media).is_some());
    app.run(Action::Unnest);
    assert!(app.editor.project.sequence(media).is_none());
    assert_eq!(app.editor.project.clips().count(), 2, "the title and the sound");
}

#[test]
fn the_inspector_draws_titles_adjustments_and_ramps_without_changing_them() {
    let mut app = app("studio");
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
        let group = p.append(id).unwrap();
        p.set_ramp(group, 50, 200);
        p.add_title(0, SECOND, Default::default());
        p.add_adjustment(0, SECOND);
    });
    let clips: Vec<u32> = app.editor.project.clips().map(|c| c.id).collect();
    let before = app.editor.project.clone();
    let ctx = egui::Context::default();
    app.scopes = true;
    for id in clips {
        app.timeline.selected = vec![id];
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                app.inspector(ui);
                app.scopes_ui(&ui.ctx().clone());
            });
            output.textures_delta.clear();
        }
    }
    assert_eq!(app.editor.project, before);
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

fn press(app: &mut App, ctx: &egui::Context, key: egui::Key) {
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
    output.textures_delta.clear();
}

#[test]
fn escape_closes_one_window_at_a_time() {
    let mut app = with_a_clip("escape");
    let ctx = egui::Context::default();
    app.open_export();
    app.mixer_window = true;
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(app.export_window.is_none() && app.mixer_window);
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.mixer_window);
}

#[test]
fn escape_closes_the_window_in_front() {
    let mut app = with_a_clip("escape-front");
    let ctx = egui::Context::default();
    let frame = |app: &mut App| {
        let mut output = ctx.run_ui(Default::default(), |ui| {
            app.versions_ui(ui.ctx());
            app.mixer_ui(ui.ctx());
        });
        output.textures_delta.clear();
    };
    app.versions_name = Some(String::new());
    frame(&mut app);
    app.mixer_window = true;
    frame(&mut app);
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.mixer_window && app.versions_name.is_some());
}

#[test]
fn full_screen_is_for_watching_and_escape_leaves_it() {
    let mut app = app("fullscreen");
    let ctx = egui::Context::default();
    press(&mut app, &ctx, egui::Key::F);
    assert!(app.fullscreen);
    // The timeline is out of sight: nothing may change it.
    app.playhead = SECOND;
    press(&mut app, &ctx, egui::Key::S);
    assert_eq!(app.editor.project.clips().count(), 1);
    press(&mut app, &ctx, egui::Key::ArrowRight);
    assert!(app.playhead > SECOND, "playback keys still work");
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.fullscreen);
}

#[test]
fn a_double_click_on_the_picture_fills_the_screen() {
    let mut app = app("double");
    let ctx = egui::Context::default();
    for (frame, pressed) in [None, Some(true), Some(false), Some(true), Some(false)]
        .into_iter()
        .enumerate()
    {
        let pos = egui::pos2(400.0, 300.0);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        events.extend(pressed.map(|pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
            time: Some(frame as f64 * 0.05),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.viewer(ui));
        output.textures_delta.clear();
    }
    assert!(app.fullscreen);
}

#[test]
fn an_empty_preview_names_the_next_step() {
    let mut app = app("next");
    assert_eq!(app.next_step(), None);
    app.editor.edit(|p| *p = Project::default());
    assert_eq!(app.next_step(), Some(NextStep::Import));
    app.editor.edit(|p| {
        p.add_media("a.mp4".into(), SECOND, None, 1);
    });
    assert_eq!(app.next_step(), Some(NextStep::Add(app.editor.project.media[0].id)));
}

#[test]
fn what_was_asked_for_the_old_project_does_not_reach_the_new_one() {
    let mut app = app("jobs");
    let old = app.jobs.0.clone();
    app.replace(Editor::new(Project::default(), app.data.join("other.one.json")));
    let _ = old.send(Job::Peaks(1, 0, 0, vec![1]));
    app.analyze(&egui::Context::default());
    assert!(app.peaks.is_empty());
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn a_file_that_changes_loses_its_old_pictures() {
    let mut app = app("stale-art");
    let ctx = egui::Context::default();
    app.analyze(&ctx);
    let id = app.editor.project.media[0].id;
    app.peaks.insert((id, 0), vec![9]);
    app.editor.edit(|p| p.media[0].path = "b.mp4".into());
    app.analyze(&ctx);
    assert!(app.peaks.is_empty());
}

#[test]
fn a_late_result_of_an_old_analysis_is_dropped() {
    let mut app = app("late");
    let ctx = egui::Context::default();
    app.analyze(&ctx);
    let id = app.editor.project.media[0].id;
    let old = app.analyzed[&id].1;
    app.editor.edit(|p| p.media[0].path = "b.mp4".into());
    app.analyze(&ctx);
    let _ = app.jobs.0.send(Job::Peaks(id, old, 0, vec![1]));
    app.analyze(&ctx);
    assert!(app.peaks.is_empty());
    let _ = app.jobs.0.send(Job::Peaks(id, app.analyzed[&id].1, 0, vec![1]));
    app.analyze(&ctx);
    assert_eq!(app.peaks.len(), 1);
}

#[test]
fn going_to_the_end_while_playing_stays_there() {
    let mut app = app("end");
    app.play(1);
    app.run(Action::End);
    assert_eq!((app.playhead, app.speed()), (10 * SECOND, 0));
    app.playhead = 5 * SECOND;
    app.play(1);
    let before = app.editor.revision;
    app.playhead = 10 * SECOND;
    app.editor
        .edit(|p| p.remove_ranges(&[(8 * SECOND, 10 * SECOND)]).then_some(()).unwrap());
    app.follow_edits(before);
    assert_eq!((app.playhead, app.speed()), (8 * SECOND, 0));
}

#[test]
fn a_missing_last_project_is_not_silently_replaced() {
    let data = std::env::temp_dir().join(format!("one-gone-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let gone = data.join("elsewhere").join("film.one.json");
    std::fs::write(data.join("last.txt"), gone.to_string_lossy().as_bytes()).unwrap();
    let (editor, message) = Editor::restore(&data);
    assert_ne!(editor.path, gone);
    assert!(message.is_some());
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_failed_save_as_keeps_the_old_file() {
    let mut app = app("save-as");
    std::fs::create_dir_all(&app.data).unwrap();
    std::fs::write(app.data.join("file"), b"").unwrap();
    let old = app.editor.path.clone();
    app.save_as_at(app.data.join("file").join("p.one.json"));
    assert_eq!(app.editor.path, old);
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn a_control_let_go_ends_its_undo_step_and_not_before() {
    let mut app = app("release");
    let ctx = egui::Context::default();
    let held = egui::RawInput {
        events: vec![egui::Event::PointerButton {
            pos: egui::pos2(5.0, 5.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    app.adjust(|p| p.toggle_marker(SECOND));
    let mut output = ctx.run_ui(held, |ui| {
        app.release_gesture(ui.ctx());
        let mut changed = ui.button("x");
        changed.mark_changed();
        assert!(!inspector::finished(&changed), "a colour is still being dragged");
    });
    output.textures_delta.clear();
    assert!(app.editor.dragging());
    let let_go = egui::RawInput {
        events: vec![egui::Event::PointerButton {
            pos: egui::pos2(5.0, 5.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(let_go, |ui| app.release_gesture(ui.ctx()));
    output.textures_delta.clear();
    assert!(!app.editor.dragging());
}

#[test]
fn escape_leaves_full_screen_during_an_export() {
    let mut app = app("export-esc");
    app.fullscreen = true;
    app.export = Some(Running {
        done: Default::default(),
        total: Default::default(),
        cancel: Default::default(),
        result: Default::default(),
        thread: None,
    });
    press(&mut app, &egui::Context::default(), egui::Key::Escape);
    assert!(!app.fullscreen);
}

fn running() -> Running {
    Running {
        done: Default::default(),
        total: Default::default(),
        cancel: Default::default(),
        result: Default::default(),
        thread: None,
    }
}

/// Whether the app refused to close when the window's close button was pressed.
fn close_refused(app: &mut App, ctx: &egui::Context) -> bool {
    let mut input = egui::RawInput::default();
    let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    root.events.push(egui::ViewportEvent::Close);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| eframe::App::logic(app, ui.ctx(), &mut frame));
    output.textures_delta.clear();
    let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
    commands.contains(&egui::ViewportCommand::CancelClose)
}

#[test]
fn only_one_copy_holds_the_data_folder() {
    let data = std::env::temp_dir().join(format!("one-lock-{}", std::process::id()));
    let first = lock_data(&data).unwrap();
    assert!(lock_data(&data).is_err());
    drop(first);
    assert!(lock_data(&data).is_ok());
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn closing_during_an_export_asks_first() {
    let mut app = app("close-export");
    let ctx = egui::Context::default();
    app.editor.save_now(&app.data).unwrap();
    assert!(!close_refused(&mut app, &ctx), "nothing to lose");
    app.export = Some(running());
    assert!(close_refused(&mut app, &ctx));
}

#[test]
fn closing_when_the_project_cannot_be_saved_asks_first() {
    let mut app = app("close-unsaved");
    std::fs::create_dir_all(&app.data).unwrap();
    // A folder where the file should go.
    app.editor.path = app.data.clone();
    assert!(close_refused(&mut app, &egui::Context::default()));
}

/// A hidden window draws nothing, so the next export must not wait for a drawing.
#[test]
fn the_next_export_starts_without_a_drawing() {
    let mut app = app("queue");
    app.open_export();
    app.queue_export(app.export_window.unwrap(), app.data.join("out.mp4"));
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::logic(&mut app, &ctx, &mut frame);
    assert!(app.export.is_some());
    app.export.take().and_then(|r| r.thread).unwrap().join().unwrap();
}

#[test]
fn shortcuts_work_during_an_export() {
    let mut app = app("export-keys");
    app.export = Some(running());
    app.playhead = 4 * SECOND;
    press(&mut app, &egui::Context::default(), egui::Key::S);
    assert_eq!(app.editor.project.clips().count(), 2);
}

/// A file rendered again under the same name and imported again is read again.
#[test]
fn importing_a_changed_file_takes_its_new_length() {
    one_media::init().unwrap();
    let data = std::env::temp_dir().join(format!("one-reimport-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("intro.wav");
    let write = |seconds: usize| {
        let _ = std::fs::remove_file(&file);
        let mut wav = one_media::Wav::create(&file, 8000, 1).unwrap();
        wav.push(&vec![0.0; 8000 * seconds]).unwrap();
        wav.finish().unwrap();
    };
    let mut app = App::new(&egui::Context::default(), data.clone());
    write(2);
    app.import(vec![file.clone()]);
    write(3);
    app.import(vec![file.clone()]);
    assert_eq!(app.editor.project.media.len(), 1);
    assert_eq!(app.editor.project.media[0].duration, 3 * SECOND);
    // Shorter than the clip that uses it: refused and said so.
    write(1);
    app.import(vec![file.clone()]);
    assert_eq!(app.editor.project.media[0].duration, 3 * SECOND);
    assert!(app.errors.lock().unwrap().is_some());
    std::fs::remove_dir_all(data).unwrap();
}

/// Same length and streams, other sound: what was worked out from the old file goes.
#[test]
fn importing_a_file_again_drops_what_was_made_from_the_old_one() {
    one_media::init().unwrap();
    let data = std::env::temp_dir().join(format!("one-resound-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("intro.wav");
    let mut wav = one_media::Wav::create(&file, 8000, 1).unwrap();
    wav.push(&vec![0.0; 16000]).unwrap();
    wav.finish().unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.import(vec![file.clone()]);
    let id = app.editor.project.media[0].id;
    app.peaks.insert((id, 0), vec![0; 200]);
    let settings = sound::Silence::default();
    assert!(app.found_silences(&settings).is_some());
    app.import(vec![file]);
    assert!(app.peaks.is_empty());
    assert_eq!(app.found_silences(&settings), None, "waits for the new waveform");
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn closing_during_an_export_still_tells_of_a_project_that_cannot_be_saved() {
    let mut app = app("close-both");
    std::fs::create_dir_all(&app.data).unwrap();
    app.editor.path = app.data.clone();
    app.export = Some(running());
    assert!(close_refused(&mut app, &egui::Context::default()));
    let why = app.quit_question.unwrap();
    assert!(why.contains("내보내기") && why.contains("저장하지 못했습니다"), "{why}");
}

#[test]
fn found_silences_are_kept_until_the_project_changes() {
    let mut app = app("silence-kept");
    let media = app.editor.project.media[0].id;
    app.peaks.insert((media, 0), vec![0; 1000]);
    let settings = sound::Silence::default();
    let found = app.found_silences(&settings).unwrap();
    assert!(!found.is_empty());
    app.peaks.insert((media, 0), vec![255; 1000]);
    assert_eq!(app.found_silences(&settings), Some(found), "not worked out again");
    app.editor.edit(|p| p.toggle_marker(SECOND));
    assert_eq!(app.found_silences(&settings), Some(Vec::new()));
}

#[test]
fn silences_are_found_when_a_file_is_missing() {
    let mut app = app("gone-wave");
    assert_eq!(app.found_silences(&sound::Silence::default()), Some(Vec::new()));
    app.editor.edit(|p| p.media[0].path = env!("CARGO_MANIFEST_DIR").into());
    assert_eq!(
        app.found_silences(&sound::Silence::default()),
        None,
        "still being analysed"
    );
}

#[test]
fn a_second_is_thirty_frames_at_ntsc_rate() {
    let mut app = app("ntsc");
    app.editor.edit(|p| p.rate = one_core::Rate { num: 30000, den: 1001 });
    app.run(Action::SecondForward);
    assert_eq!(app.editor.project.rate.frame_at(app.playhead), 30);
}

#[test]
fn another_project_keeps_snapping_off_and_takes_no_pending_speech_request() {
    let mut app = app("switch");
    app.timeline.snapping = false;
    app.ask_fetch = Some((false, false));
    app.replace(Editor::new(Project::default(), app.data.join("b.one.json")));
    assert!(!app.timeline.snapping);
    assert_eq!(app.ask_fetch, None);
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
fn shift_delete_that_windows_turns_into_a_cut_still_deletes() {
    let ctx = egui::Context::default();
    let cut = |app: &mut App, modifiers| {
        let input = egui::RawInput {
            events: vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Cut],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
        output.textures_delta.clear();
    };
    let mut app = app("shift-delete");
    app.run(Action::SelectAtPlayhead);
    cut(&mut app, egui::Modifiers::COMMAND);
    assert_eq!(app.editor.project.clips().count(), 1, "Ctrl+X is not Shift+Delete");
    cut(&mut app, egui::Modifiers::SHIFT);
    assert_eq!(app.editor.project.clips().count(), 0);
}

fn inside_a_sequence(name: &str) -> App {
    let mut app = with_a_clip(name);
    app.run(Action::Nest);
    app.run(Action::OpenSequence);
    assert!(app.editor.nested());
    app
}

#[test]
fn the_export_is_of_the_whole_project_after_entering_a_sequence() {
    let mut app = with_a_clip("export-nest");
    app.run(Action::Nest);
    app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
    app.open_export();
    app.run(Action::OpenSequence);
    app.timeline.marks = (Some(3 * SECOND), None);
    let mut form = app.export_window.unwrap();
    form.marked_only = true;
    app.queue_export(form, "/nowhere/x.mp4".into());
    let queued = &app.queue[0];
    assert!(
        queued.project.media.iter().any(|m| m.generated.is_some()),
        "the sequence clip"
    );
    assert_eq!(queued.settings.range, Some((SECOND, 2 * SECOND)));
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
    assert!(app.editor.project.subtitles.is_empty());
    app.run(Action::CloseSequence);
    assert!(app.editor.project.subtitles.is_empty());
}

#[test]
fn a_file_missing_at_the_start_is_analysed_when_it_comes_back() {
    one_media::init().unwrap();
    let data = std::env::temp_dir().join(format!("one-back-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let wav = data.join("voice.wav");
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    app.editor.edit(|p| {
        let id = p.add_media(wav.clone(), 2 * SECOND, None, 1);
        p.append(id);
    });
    app.analyze(&ctx);
    assert!(app.errors.lock().unwrap().take().is_some());
    app.analyze(&ctx);
    assert_eq!(*app.errors.lock().unwrap(), None, "said once");
    let mut w = one_media::Wav::create(&wav, 48_000, 1).unwrap();
    w.push(&vec![0.0; 96_000]).unwrap();
    w.finish().unwrap();
    for _ in 0..100 {
        app.analyze(&ctx);
        if !app.peaks.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.peaks.len(), 1);
    std::fs::remove_dir_all(data).unwrap();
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

#[test]
fn the_font_picker_writes_a_name_in_its_own_font() {
    let builtin = egui::FontDefinitions::default();
    let file = std::env::temp_dir().join(format!("one-face-{}.ttf", std::process::id()));
    std::fs::write(&file, &*builtin.font_data["Hack"].font).unwrap();
    let path = file.to_str().unwrap().to_owned();
    let stem = file.file_stem().unwrap().to_str().unwrap().to_owned();
    let ctx = egui::Context::default();
    let mut families = Vec::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::subtitles::font_picker(ui, "face", &path);
        });
        output.textures_delta.clear();
        families = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == stem => {
                    Some(t.galley.job.sections[0].format.font_id.family.clone())
                }
                _ => None,
            })
            .collect();
    }
    assert_eq!(families, [egui::FontFamily::Name(path.into())]);
    std::fs::remove_file(file).unwrap();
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
    let mut output = ctx.run_ui(input, |ui| app.inspector(ui));
    output.textures_delta.clear();
    assert_eq!(app.editor.project.subtitles[0].text, "안녕");
}

#[test]
fn the_font_is_chosen_before_the_sliders() {
    let mut app = app("font-row");
    app.run(Action::AddSubtitle);
    let found = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let height = |name: &str| found.iter().find(|(t, _)| t == name).unwrap().1.y;
    assert!(height("글꼴") < height("크기 %"));
}

#[test]
fn the_shortcut_window_can_be_searched() {
    let mut app = app("key-search");
    app.keys_window = true;
    app.keys_search = "자막".into();
    let ctx = egui::Context::default();
    let found = texts(&ctx, |ui| app.keys_ui(ui.ctx()));
    let shows = |a: Action| found.iter().any(|(t, _)| t == a.label());
    assert!(shows(Action::AddSubtitle) && !shows(Action::PlayPause));
}

#[test]
fn without_a_microphone_recording_is_off_and_says_why() {
    let mut app = app("no-mic");
    app.microphone = false;
    assert!(!app.can(Action::Record));
    app.microphone = true;
    assert!(app.can(Action::Record));
}

#[test]
fn the_buttons_of_a_media_card_can_be_clicked() {
    for still in [false, true] {
        let mut app = app(if still { "card-still" } else { "card-take" });
        let file = app.data.join("take.wav");
        std::fs::create_dir_all(&app.data).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let duration = if still { one_core::SECOND } else { 3 * one_core::SECOND };
        app.editor.edit(|p| {
            p.add_media(file.clone(), duration, None, 1);
        });
        let ctx = egui::Context::default();
        let found = texts(&ctx, |ui| app.media_list(ui));
        let at = found.iter().find(|t| t.0 == "타임라인에 추가").unwrap().1 + egui::vec2(20.0, 6.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut cursor = egui::CursorIcon::Default;
        let shaky = egui::Event::PointerMoved(at + egui::vec2(9.0, 0.0));
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![shaky],
            vec![button(false)],
            vec![],
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 3000.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.media_list(ui));
            output.textures_delta.clear();
            cursor = output.platform_output.cursor_icon;
        }
        assert_eq!(app.editor.project.clips().count(), 1);
        assert_ne!(cursor, egui::CursorIcon::Grab);
    }
}

#[test]
fn a_menu_taller_than_the_window_scrolls_to_its_last_item() {
    let mut app = with_a_clip("tall-menu");
    let ctx = egui::Context::default();
    crate::chrome::theme(&ctx);
    let mut frame = |events: Vec<egui::Event>| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 600.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.workspace(ui));
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => Some((t.galley.text().to_owned(), t.pos)),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    let at = frame(vec![]).iter().find(|t| t.0 == "클립").unwrap().1 + egui::vec2(8.0, 6.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for events in [
        vec![egui::Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
        vec![],
    ] {
        frame(events);
    }
    // Under the bar, not over it: the other menu names stay in reach.
    for _ in 0..5 {
        let open = frame(vec![]);
        let first = open.iter().find(|t| t.0 == "선택한 클립 묶기");
        assert!(first.is_some_and(|t| t.1.y > at.y + 20.0), "{first:?}");
    }
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -4000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Default::default(),
    };
    frame(vec![egui::Event::PointerMoved(at + egui::vec2(20.0, 200.0)), wheel]);
    let mut shown = Vec::new();
    for _ in 0..30 {
        shown = frame(vec![]);
    }
    let last = shown.iter().find(|t| t.0 == "천천히 축소");
    assert!(last.is_some_and(|t| t.1.y < 600.0), "{shown:?}");
}

#[test]
fn double_clicking_the_subtitle_on_the_picture_edits_it() {
    let mut app = app("cue-on-picture");
    app.run(Action::AddSubtitle);
    (app.timeline.cue, app.timeline.type_cue) = (None, false);
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 540.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.viewer(ui));
        output.textures_delta.clear();
        output.shapes
    };
    let shapes = frame(&mut app, vec![]);
    let words = shapes
        .iter()
        .rev()
        .find_map(|s| match &s.shape {
            egui::Shape::Mesh(m) => Some(m.calc_bounds()),
            egui::Shape::Rect(r) if r.brush.is_some() => Some(r.rect),
            _ => None,
        })
        .expect("the subtitle is drawn");
    let mut double = |app: &mut App, at: egui::Pos2| {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        // Long after the last one, or three clicks in a row are counted.
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ] {
            frame(app, events);
        }
        frame(app, vec![button(true)]);
        frame(app, vec![button(false)]);
    };
    double(&mut app, words.center());
    assert_eq!(
        (app.timeline.cue, app.timeline.type_cue, app.fullscreen),
        (Some(0), true, false)
    );
}

#[test]
fn asking_to_type_in_a_subtitle_unfolds_its_section() {
    let mut app = app("folded-cue");
    app.closed.push("자막".into());
    app.run(Action::AddSubtitle);
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    assert!(drawn.iter().any(|t| t.0 == "자막 지우기"), "{drawn:?}");
}

#[test]
fn asking_to_type_in_a_subtitle_brings_back_the_properties_panel() {
    let mut app = app("hidden-properties");
    app.show_inspector = false;
    app.run(Action::AddSubtitle);
    texts(&egui::Context::default(), |ui| app.workspace(ui));
    assert!(app.show_inspector);
}

/// A decoder for every file, or an encoder session for every proxy, would run out.
#[test]
fn many_files_are_read_and_proxied_one_at_a_time() {
    let mut app = app("in-line");
    let dir = app.data.clone();
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..3 {
        let path = dir.join(format!("{n}.mp4"));
        std::fs::write(&path, b"x").unwrap();
        app.editor.edit(|p| {
            let info = one_core::VideoInfo {
                width: 640,
                height: 360,
                rate: one_core::Rate { num: 30, den: 1 },
            };
            p.add_media(path, SECOND, Some(info), 1);
        });
    }
    let ctx = app.ctx.clone();
    app.analyze(&ctx);
    for m in app.editor.project.media.clone() {
        app.make_proxy(&ctx, m.id);
    }
    assert!(app.decoding.is_empty(), "a thread for each file");
    assert_eq!(app.making.len(), 3);
    eframe::App::on_exit(&mut app);
}

#[test]
fn every_clip_or_those_from_the_playhead_on_are_selected_with_one_key() {
    let mut app = app("select-all");
    app.run(Action::AddVideoTrack);
    for t in [2, 4, 6] {
        app.playhead = t * SECOND;
        app.run(Action::Split);
    }
    let all = app.editor.project.clips().count();
    app.run(Action::SelectAll);
    assert_eq!(app.timeline.selected.len(), all);
    app.playhead = 5 * SECOND;
    app.run(Action::SelectAfter);
    let p = &app.editor.project;
    assert!(
        app.timeline
            .selected
            .iter()
            .all(|&id| p.clip(id).unwrap().end() > 5 * SECOND)
    );
    // 4 to 6 s and 6 to 10 s.
    assert_eq!(app.timeline.selected.len(), 2);
    // A locked track is left alone.
    let sound = app.editor.project.clips().next().unwrap().id;
    let locked = app
        .editor
        .project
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
    assert_eq!(app.editor.project.duration(), 10 * SECOND, "nothing is marked");
    app.timeline.marks = (Some(2 * SECOND), Some(5 * SECOND));
    app.run(Action::RippleMarks);
    assert_eq!(app.editor.project.duration(), 7 * SECOND);
    assert_eq!((app.playhead, app.timeline.marks), (2 * SECOND, (None, None)));
    app.run(Action::Undo);
    assert_eq!(app.editor.project.duration(), 10 * SECOND);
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
    assert_eq!(app.editor.project.duration(), 10 * SECOND, "a clip is there");
    app.playhead = 3 * SECOND;
    app.run(Action::CloseGap);
    assert_eq!(app.editor.project.duration(), 8 * SECOND);
    assert_eq!(app.playhead, 2 * SECOND);
}

/// A 10 s clip with picture and sound, cut at 2 and 6 s, the middle piece selected.
fn three_pieces(name: &str) -> (App, u32) {
    let mut app = with_a_clip(name);
    app.timeline.selected.clear();
    for t in [2, 6] {
        app.playhead = t * SECOND;
        app.run(Action::Split);
    }
    let middle = app.editor.project.tracks[0].clips[1].id;
    app.timeline.selected = vec![middle];
    (app, middle)
}

#[test]
fn slip_slide_and_roll_move_the_cuts_of_the_selected_clip() {
    let (mut app, middle) = three_pieces("trim-keys");
    let at = |app: &App| {
        let c = app.editor.project.clip(middle).unwrap();
        (c.start, c.source_in, c.duration)
    };
    let frame = app.editor.project.rate.frame_time(1);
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
    let tracks = app.editor.project.tracks.len();
    let track_of = |app: &App| {
        let p = &app.editor.project;
        p.tracks.iter().position(|t| t.clips.iter().any(|c| c.id == middle))
    };
    let below = track_of(&app);
    app.run(Action::LayerUp);
    assert_ne!(track_of(&app), below);
    app.run(Action::LayerDown);
    assert_eq!(track_of(&app), below);
    let group = |app: &App| app.editor.project.clip(middle).unwrap().group;
    let sound = app.editor.project.tracks[1].clips[1].id;
    app.run(Action::Unlink);
    assert_ne!(group(&app), app.editor.project.clip(sound).unwrap().group);
    app.timeline.selected = vec![middle, sound];
    app.run(Action::Link);
    assert_eq!(group(&app), app.editor.project.clip(sound).unwrap().group);
    app.run(Action::AddAudioTrack);
    assert_eq!(app.editor.project.tracks.len(), tracks + 1);
    app.run(Action::RemoveEmptyTracks);
    assert_eq!(app.editor.project.tracks.len(), 2);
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
    let frame = app.editor.project.rate.frame_time(1);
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
    assert_eq!((app.editor.project.duration(), app.playhead), (9 * SECOND, 2 * SECOND));
    app.playhead = 4 * SECOND;
    app.run(Action::TrimEnd);
    assert_eq!(app.editor.project.duration(), 8 * SECOND);
}

#[test]
fn switches_of_the_view_flip_and_say_so() {
    let mut app = app("switches");
    let (guides, snapping, zoom) = (app.guides, app.timeline.snapping, app.timeline.zoom);
    app.run(Action::Guides);
    app.run(Action::Snap);
    assert_eq!((app.guides, app.timeline.snapping), (!guides, !snapping));
    assert_eq!(app.message, "자석 끔");
    app.run(Action::Snap);
    assert_eq!(app.message, "자석 켬");
    app.run(Action::Loop);
    assert_eq!((app.looping, app.message.as_str()), (true, "구간 반복 켬"));
    app.run(Action::Loop);
    assert_eq!(app.message, "구간 반복 끔");
    app.run(Action::ZoomIn);
    assert!(app.timeline.zoom > zoom);
    app.run(Action::ZoomOut);
    app.run(Action::ZoomOut);
    assert!(app.timeline.zoom < zoom);
    app.run(Action::Stop);
    assert!(app.player.is_none());
}

/// A test program without a console gets a window on the screen for every ffmpeg it starts. The app is
/// built without one in release, so this is checked with the release tests.
#[test]
#[ignore]
#[cfg(windows)]
fn the_test_program_has_a_console_for_what_it_starts() {
    let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let header = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    // IMAGE_OPTIONAL_HEADER.Subsystem: 2 is a window program, 3 a console one.
    assert_eq!(u16::from_le_bytes(exe[header + 92..header + 94].try_into().unwrap()), 3);
}
