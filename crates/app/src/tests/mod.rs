use super::*;
use crate::tests::support::press;
use one_core::SECOND;

// The window, its panels and dialogs are tested here; the rest is beside, by topic. `timeline.rs` and
// `playback.rs` are declared by the modules they test, to see what is private there.
mod closing;
mod editing;
mod playing;
pub(crate) mod probe;
mod project;
pub(crate) mod support;

/// WCAG 2 contrast between two colours.
pub(crate) fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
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
    assert_eq!(layout::Prefs::load(&app.data).unwrap().zoom, 120);
    for _ in 0..30 {
        app.run(Action::UiSmaller);
    }
    assert_eq!(app.view.zoom, 80, "it stops before it is too small to read");
    app.run(Action::UiReset);
    assert_eq!(app.view.zoom, 100);
}

/// One frame while the system shows `system`, and what the window is told in it.
fn frame_under(app: &mut App, system: egui::Theme) -> Vec<egui::ViewportCommand> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        system_theme: Some(system),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.keep_title_bar(ui.ctx()));
    output.textures_delta.clear();
    output.viewport_output.remove(&egui::ViewportId::ROOT).unwrap().commands
}

#[test]
fn the_theme_is_dark_until_another_is_chosen_and_then_kept() {
    use egui::Theme::{Dark, Light};
    let mut app = app("theme");
    frame_under(&mut app, Light);
    assert_eq!(app.ctx.theme(), Dark, "whatever the system shows");
    app.run(Action::ThemeSystem);
    for system in [Light, Dark, Light] {
        frame_under(&mut app, system);
        assert_eq!(app.ctx.theme(), system, "it follows the system while the app runs");
    }
    app.keep_prefs();
    assert_eq!(
        layout::Prefs::load(&app.data).unwrap().theme,
        egui::ThemePreference::System
    );
    app.run(Action::ThemeLight);
    frame_under(&mut app, Dark);
    assert_eq!(app.ctx.theme(), Light);
}

/// winit gives the title bar the theme of the system whenever that changes.
#[test]
fn the_title_bar_stays_dark_when_the_system_turns_light() {
    use egui::{SystemTheme, Theme, ViewportCommand};
    let mut app = app("title-bar");
    frame_under(&mut app, Theme::Dark);
    assert!(frame_under(&mut app, Theme::Dark).is_empty(), "nothing changed");
    let told = frame_under(&mut app, Theme::Light);
    assert!(told.contains(&ViewportCommand::SetTheme(SystemTheme::Dark)), "{told:?}");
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
    let data = crate::tests::support::data_dir(name);
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let id = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
        p.append(id);
    });
    app
}

fn video() -> one_core::VideoInfo {
    one_core::VideoInfo {
        width: 1920,
        height: 1080,
        rate: one_core::Rate { num: 60, den: 1 },
    }
}

/// The texts drawn in a few frames of `draw`, with where each starts.
pub(crate) fn texts(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<(String, egui::Pos2)> {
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
    assert_eq!(left("파일"), left("미디어"));
    assert_eq!(left("미디어"), left("준비됨"));
}

fn with_a_clip(name: &str) -> App {
    let mut app = app(name);
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
        p.append(id);
    });
    app.timeline.selected = vec![app.editor.project().tracks[0].clips[0].id];
    app
}

#[test]
fn every_inspector_section_offers_its_defaults() {
    let mut app = with_a_clip("defaults");
    // Some start folded, and a folded part draws none of its controls.
    app.view.closed.clear();
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let offered = drawn.iter().filter(|t| t.0 == "기본값으로").count();
    assert_eq!(
        offered, 6,
        "speed, picture, opacity, sound, transition, colour: {drawn:?}"
    );
}

#[test]
fn a_sound_alone_is_offered_a_crossfade_and_no_picture_transition() {
    let mut app = app("crossfade");
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("m.wav".into(), 10 * SECOND, None, 1);
        p.append(id);
    });
    app.timeline.selected = vec![app.editor.project().clips().next().unwrap().id];
    app.view.closed.clear();
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let offered = |name: &str| drawn.iter().any(|t| t.0 == name);
    assert!(offered("크로스페이드") && !offered("와이프"), "{drawn:?}");
}

#[test]
fn a_transition_is_picked_with_its_direction() {
    use one_core::{Direction, TransitionKind};
    let mut app = with_a_clip("transitions");
    app.view.closed.clear();
    let mut probe = crate::tests::probe::Probe::tall();
    let kind = |app: &App| app.editor.project().tracks[0].clips[0].transition.map(|t| t.kind);
    probe.click("와이프", |ui| app.inspector(ui));
    assert_eq!(kind(&app), Some(TransitionKind::Wipe(Direction::Right)));
    assert!(probe.shows("방향", |ui| app.inspector(ui)));
    app.editor.edit(|p| {
        let id = p.tracks[0].clips[0].id;
        let mut transition = p.tracks[0].clips[0].transition.unwrap();
        transition.kind = TransitionKind::Wipe(Direction::Up);
        p.set_transition(id, Some(transition));
    });
    probe.click("밀어내기", |ui| app.inspector(ui));
    assert_eq!(
        kind(&app),
        Some(TransitionKind::Push(Direction::Up)),
        "the direction stays"
    );
    probe.click("검은색 페이드", |ui| app.inspector(ui));
    assert_eq!(kind(&app), Some(TransitionKind::Black));
    assert!(!probe.shows("방향", |ui| app.inspector(ui)));
    app.editor.undo();
    assert_eq!(kind(&app), Some(TransitionKind::Push(Direction::Up)));
}

#[test]
fn a_sound_effect_of_the_mixer_is_dragged_to_a_strength_in_one_undo_step() {
    let mut app = with_a_clip("strength");
    app.view.mixer = true;
    let mut probe = crate::tests::probe::Probe::tall();
    let duck = |app: &App| app.editor.project().tracks[1].mix.duck;
    // Of the track under the heading.
    let words = probe.words(|ui| app.mixer_ui(&ui.ctx().clone()));
    let find = |name: &str| words.iter().find(|w| w.0 == name).unwrap().1;
    let down = find("A1 · v.mp4").y - find("덕킹 %").y;
    probe.drag("덕킹 %", vec2(0.0, down), |ui| app.mixer_ui(&ui.ctx().clone()));
    assert!(duck(&app) > 0.0 && duck(&app) <= 2.0, "{}", duck(&app));
    app.editor.undo();
    assert_eq!(duck(&app), 0.0);
}

/// The fold under a file lists what is in it on hover, including how to remove the file.
#[test]
fn the_fold_under_a_file_names_what_it_holds() {
    let mut app = with_a_clip("fold");
    // A file that is gone gets no fold, only a way to find it again.
    let file = std::env::temp_dir().join(format!("one-fold-{}.mp4", std::process::id()));
    std::fs::write(&file, b"").unwrap();
    app.editor.edit(|p| p.media[0].path = file.clone());
    app.timeline.selected.clear();
    app.library.selected.insert(app.editor.project().media[0].id);
    let mut probe = crate::tests::probe::Probe::default();
    let drawn = probe.hover("더 보기", |ui| app.media_list(ui));
    assert!(drawn.iter().any(|t| t.0.contains("목록에서 제거")), "{drawn:?}");
    std::fs::remove_file(file).unwrap();
}

#[test]
fn inspector_values_stand_in_one_column_after_their_names() {
    let mut app = with_a_clip("columns");
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let left = |name: &str| drawn.iter().find(|t| t.0 == name).map(|t| t.1.x);
    for name in ["속도", "크기 %", "클립 볼륨", "페이드 인", "페이드 아웃"] {
        assert!(left(name).is_some(), "no label {name:?} of its own: {drawn:?}");
    }
    assert_eq!(left("페이드 인"), left("크기 %"));
}

#[test]
fn the_two_volumes_and_the_two_cuts_are_told_apart() {
    let mut app = with_a_clip("told-apart");
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    assert!(drawn.iter().any(|t| t.0 == "클립 볼륨"), "{drawn:?}");
    assert!(!drawn.iter().any(|t| t.0 == "볼륨"), "{drawn:?}");
    // The picture's crop is not the split of the timeline.
    assert!(drawn.iter().any(|t| t.0 == "크롭"), "{drawn:?}");
    assert!(!drawn.iter().any(|t| t.0 == "자르기"), "{drawn:?}");
    app.view.mixer = true;
    let mut probe = crate::tests::probe::Probe::tall();
    assert!(probe.shows("트랙 볼륨 %", |ui| app.mixer_ui(&ui.ctx().clone())));
    for (name, says) in [("압축 %", "큰 소리"), ("노이즈 제거 %", "잡음")] {
        let hovered = probe.hover(name, |ui| app.mixer_ui(&ui.ctx().clone()));
        assert!(hovered.iter().any(|w| w.0.contains(says)), "{name}: {hovered:?}");
    }
}

#[test]
fn a_mixer_row_names_the_file_on_its_track() {
    let mut app = with_a_clip("mixer-names");
    app.view.mixer = true;
    let mut probe = crate::tests::probe::Probe::tall();
    assert!(probe.shows("A1 · v.mp4", |ui| app.mixer_ui(&ui.ctx().clone())));
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("a-very-long-name-of-a-recording.wav".into(), SECOND, None, 1);
        p.append(id);
    });
    let words = probe.words(|ui| app.mixer_ui(&ui.ctx().clone()));
    assert!(
        words
            .iter()
            .any(|w| w.0.starts_with("A1 · a-very-long") && w.0.ends_with('…')),
        "{words:?}"
    );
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
fn the_delete_button_says_that_it_pulls_the_gap_shut() {
    let mut app = with_a_clip("strip-delete");
    let ctx = egui::Context::default();
    let drawn = texts(&ctx, |ui| app.tool_strip(ui));
    assert!(drawn.iter().any(|t| t.0 == "삭제하고 당기기"), "{drawn:?}");
    // The longer name still leaves the strip one row: it wraps where it does not fit.
    let top = drawn.iter().map(|t| t.1.y).fold(f32::MAX, f32::min);
    assert!(drawn.iter().all(|t| t.1.y - top < 8.0), "{drawn:?}");
}

#[test]
fn a_section_is_put_back_and_a_folded_one_stays_folded() {
    let mut app = with_a_clip("reset");
    let audio = app.editor.project().tracks[1].clips[0].id;
    app.editor.edit(|p| p.set_sound(audio, 0.5, SECOND, SECOND));
    app.editor.edit(|p| p.add_key(audio, SECOND, one_core::Keyed::Volume));
    app.reset(inspector::Section::Sound);
    let c = app.editor.project().clip(audio).unwrap();
    assert_eq!((c.volume, c.fade_in, c.fade_out), (1.0, 0, 0));
    assert!(c.volume_keys.is_empty());
    app.editor.undo();
    assert_eq!(app.editor.project().clip(audio).unwrap().volume, 0.5);

    let ctx = egui::Context::default();
    let shown = |app: &mut App| texts(&ctx, |ui| app.inspector(ui)).iter().any(|t| t.0 == "클립 볼륨");
    assert!(shown(&mut app));
    app.view.closed = vec!["소리".to_owned()];
    // A new window, so that the fold is not still on its way.
    let ctx = egui::Context::default();
    assert!(!texts(&ctx, |ui| app.inspector(ui)).iter().any(|t| t.0 == "클립 볼륨"));
}

/// The inspector only shows: a few frames of it make no edit.
fn draws_the_inspector_and_changes_nothing(app: &mut App) {
    let before = app.editor.project().clone();
    let ctx = egui::Context::default();
    for _ in 0..3 {
        crate::tests::support::frame(&ctx, Default::default(), |ui| app.inspector(ui));
    }
    assert_eq!(*app.editor.project(), before);
}

#[test]
fn the_clip_volume_is_shown_in_db_and_left_alone() {
    let mut app = with_a_clip("decibels");
    let audio = app.editor.project().tracks[1].clips[0].id;
    // Raised past what the slider reached before, silent, and between two of its steps.
    for (volume, shown) in [(10.0, "20.0"), (0.0, "-60.0"), (0.5, "-6.0")] {
        app.editor.edit(|p| p.set_sound(audio, volume, 0, 0));
        let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
        assert!(drawn.iter().any(|t| t.0 == shown), "{shown}: {drawn:?}");
        draws_the_inspector_and_changes_nothing(&mut app);
    }
}

#[test]
fn a_volume_slider_value_is_a_level() {
    use inspector::{decibels, level};
    assert_eq!((level(0.0), level(20.0), level(-60.0)), (1.0, 10.0, 0.0));
    assert_eq!((decibels(1.0), decibels(10.0), decibels(0.0)), (0.0, 20.0, -60.0));
}

#[test]
fn the_marker_under_the_playhead_is_shown_in_the_inspector_and_left_alone() {
    let mut app = app("marker");
    app.editor.edit(|p| {
        p.toggle_marker(2 * SECOND);
        p.set_marker(2 * SECOND, one_core::MarkerColor::Blue, "소개");
    });
    app.playhead = 2 * SECOND;
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    assert!(drawn.iter().any(|t| t.0.contains("소개")), "{drawn:?}");
    draws_the_inspector_and_changes_nothing(&mut app);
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
            style: Default::default(),
        }]);
    });
    app.timeline.cue = Some(start);
    app.set_cue_text(start, "ab");
    let cue = &app.editor.project().subtitles[0];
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
        app.pick(true, true, |p| p.style = style);
    }
    app.pick(false, false, |_| ());
    assert!(!app.editor.dragging());
    app.editor.undo();
    assert_eq!(app.editor.project().style, Default::default());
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
fn the_timeline_leaves_room_for_the_preview() {
    assert_eq!(crate::view::timeline_range(600.0, false), 150.0..=360.0);
    assert_eq!(crate::view::timeline_range(240.0, false), 120.0..=120.0);
    assert_eq!(crate::view::timeline_range(512.0, true), 150.0..=182.0);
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
fn shortcuts_wait_while_the_mouse_is_held() {
    let mut app = app("held");
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        events: vec![
            crate::tests::support::pointer(
                egui::pos2(5.0, 5.0),
                egui::PointerButton::Primary,
                true,
                egui::Modifiers::NONE,
            ),
            crate::tests::support::key_event(egui::Key::M, true),
        ],
        ..Default::default()
    };
    crate::tests::support::frame(&ctx, input, |ui| app.keyboard(&ui.ctx().clone()));
    assert!(app.editor.project().markers.is_empty());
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
    let clips: Vec<u32> = app.editor.project().clips().map(|c| c.id).collect();
    let before = app.editor.project().clone();
    let ctx = egui::Context::default();
    // The speed ramp is in a section that starts folded.
    app.view.closed.clear();
    app.view.scopes = true;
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
    assert_eq!(*app.editor.project(), before);
}

#[test]
fn escape_closes_one_window_at_a_time() {
    let mut app = with_a_clip("escape");
    let ctx = egui::Context::default();
    app.open_export();
    app.view.mixer = true;
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(app.exporting.window.is_none() && app.view.mixer);
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.view.mixer);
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
    app.view.mixer = true;
    frame(&mut app);
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.view.mixer && app.versions_name.is_some());
}

#[test]
fn full_screen_is_for_watching_and_escape_leaves_it() {
    let mut app = app("fullscreen");
    let ctx = egui::Context::default();
    press(&mut app, &ctx, egui::Key::F);
    assert!(app.view.fullscreen);
    // The timeline is out of sight: nothing may change it.
    app.playhead = SECOND;
    press(&mut app, &ctx, egui::Key::S);
    assert_eq!(app.editor.project().clips().count(), 1);
    press(&mut app, &ctx, egui::Key::ArrowRight);
    assert!(app.playhead > SECOND, "playback keys still work");
    press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.view.fullscreen);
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
        events.extend(pressed.map(|pressed| {
            crate::tests::support::pointer(pos, egui::PointerButton::Primary, pressed, egui::Modifiers::NONE)
        }));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
            time: Some(frame as f64 * 0.05),
            events,
            ..Default::default()
        };
        crate::tests::support::frame(&ctx, input, |ui| app.viewer(ui));
    }
    assert!(app.view.fullscreen);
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
    assert_eq!(app.next_step(), Some(NextStep::Add(app.editor.project().media[0].id)));
}

#[test]
fn a_control_let_go_ends_its_undo_step_and_not_before() {
    let mut app = app("release");
    let ctx = egui::Context::default();
    let held = egui::RawInput {
        events: vec![crate::tests::support::pointer(
            egui::pos2(5.0, 5.0),
            egui::PointerButton::Primary,
            true,
            egui::Modifiers::NONE,
        )],
        ..Default::default()
    };
    app.adjust(egui::Id::unique("test"), |p| p.toggle_marker(SECOND));
    let mut output = ctx.run_ui(held, |ui| {
        app.release_gesture(ui.ctx());
        let mut changed = ui.button("x");
        changed.mark_changed();
        assert!(!inspector::finished(&changed), "a colour is still being dragged");
    });
    output.textures_delta.clear();
    assert!(app.editor.dragging());
    let let_go = egui::RawInput {
        events: vec![crate::tests::support::pointer(
            egui::pos2(5.0, 5.0),
            egui::PointerButton::Primary,
            false,
            egui::Modifiers::NONE,
        )],
        ..Default::default()
    };
    crate::tests::support::frame(&ctx, let_go, |ui| app.release_gesture(ui.ctx()));
    assert!(!app.editor.dragging());
}

fn running() -> Running {
    Running {
        path: Default::default(),
        done: Default::default(),
        total: Default::default(),
        work: Default::default(),
        levelled: false,
        pace: None,
    }
}

/// What a minimised or covered window runs: no drawing.
fn hidden(app: &mut App, ctx: &egui::Context) {
    let mut frame = eframe::Frame::_new_kittest();
    let _ = ctx.run_logic(&Default::default(), |ctx| eframe::App::logic(app, ctx, &mut frame));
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

fn inside_a_sequence(name: &str) -> App {
    let mut app = with_a_clip(name);
    app.run(Action::Nest);
    app.run(Action::OpenSequence);
    assert!(app.editor.nested());
    app
}

#[test]
fn the_font_picker_writes_a_name_in_its_own_font() {
    let builtin = egui::FontDefinitions::default();
    let file = std::env::temp_dir().join(format!("one-face-{}.ttf", std::process::id()));
    std::fs::write(&file, &*builtin.font_data["Hack"].font).unwrap();
    let path = file.to_str().unwrap().to_owned();
    let stem = file.file_stem().unwrap().to_str().unwrap().to_owned();
    let ctx = egui::Context::default();
    let mut app = app("face");
    let mut families = Vec::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::subtitles::font_picker(&mut app, ui, "face", &path, |_, _| {});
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
fn the_font_is_chosen_before_the_sliders() {
    let mut app = app("font-row");
    app.run(Action::AddSubtitle);
    let found = texts(&egui::Context::default(), |ui| app.inspector(ui));
    let height = |name: &str| found.iter().find(|(t, _)| t == name).unwrap().1.y;
    assert!(height("글꼴") < height("외곽선 %"));
}

#[test]
fn the_shortcut_window_can_be_searched() {
    let mut app = app("key-search");
    app.shortcuts.window = true;
    app.shortcuts.search = "자막".into();
    let ctx = egui::Context::default();
    let found = texts(&ctx, |ui| app.keys_ui(ui.ctx()));
    let shows = |a: Action| found.iter().any(|(t, _)| t == a.label());
    assert!(shows(Action::AddSubtitle) && !shows(Action::PlayPause));
}

#[test]
fn without_a_microphone_recording_is_off_and_says_why() {
    let mut app = app("no-mic");
    app.microphone.there = false;
    assert!(!app.can(Action::Record));
    app.microphone.there = true;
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
            let id = p.add_media(file.clone(), duration, None, 1);
            app.library.selected.insert(id);
        });
        let ctx = egui::Context::default();
        let found = texts(&ctx, |ui| app.media_list(ui));
        let at = found.iter().find(|t| t.0 == "끝에 붙이기").unwrap().1 + egui::vec2(20.0, 6.0);
        let button =
            |pressed| crate::tests::support::pointer(at, egui::PointerButton::Primary, pressed, Default::default());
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
            let output = crate::tests::support::frame(&ctx, input, |ui| app.media_list(ui));
            cursor = output.platform_output.cursor_icon;
        }
        assert_eq!(app.editor.project().clips().count(), 1);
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
        let output = crate::tests::support::frame(&ctx, input, |ui| app.workspace(ui));
        let texts = output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => Some((t.galley.text().to_owned(), t.pos)),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    let at = frame(vec![]).iter().find(|t| t.0 == "클립").unwrap().1 + egui::vec2(8.0, 6.0);
    let button =
        |pressed| crate::tests::support::pointer(at, egui::PointerButton::Primary, pressed, Default::default());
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
        let button =
            |pressed| crate::tests::support::pointer(at, egui::PointerButton::Primary, pressed, Default::default());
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
        (app.timeline.cue, app.timeline.type_cue, app.view.fullscreen),
        (Some(0), true, false)
    );
}

#[test]
fn asking_to_type_in_a_subtitle_unfolds_its_section() {
    let mut app = app("folded-cue");
    app.view.closed.push("자막".into());
    app.run(Action::AddSubtitle);
    let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
    assert!(drawn.iter().any(|t| t.0 == "자막 삭제"), "{drawn:?}");
}

#[test]
fn asking_to_type_in_a_subtitle_brings_back_the_properties_panel() {
    let mut app = app("hidden-properties");
    app.view.inspector = false;
    app.run(Action::AddSubtitle);
    texts(&egui::Context::default(), |ui| app.workspace(ui));
    assert!(app.view.inspector);
}

/// A 10 s clip with picture and sound, cut at 2 and 6 s, the middle piece selected.
fn three_pieces(name: &str) -> (App, u32) {
    let mut app = with_a_clip(name);
    app.timeline.selected.clear();
    for t in [2, 6] {
        app.playhead = t * SECOND;
        app.run(Action::Split);
    }
    let middle = app.editor.project().tracks[0].clips[1].id;
    app.timeline.selected = vec![middle];
    (app, middle)
}

#[test]
fn switches_of_the_view_flip_and_say_so() {
    let mut app = app("switches");
    let (guides, snapping, zoom) = (app.view.guides, app.timeline.snapping, app.timeline.zoom);
    app.run(Action::Guides);
    app.run(Action::Snap);
    assert_eq!((app.view.guides, app.timeline.snapping), (!guides, !snapping));
    assert_eq!(app.message, "스냅 끔");
    app.run(Action::Snap);
    assert_eq!(app.message, "스냅 켬");
    app.run(Action::Loop);
    assert_eq!((app.looping, app.message.as_str()), (true, "구간 반복 켬"));
    app.run(Action::Loop);
    assert_eq!(app.message, "구간 반복 끔");
    app.run(Action::ZoomIn);
    assert!(app.timeline.zoom > zoom);
    app.run(Action::ZoomOut);
    app.run(Action::ZoomOut);
    assert!(app.timeline.zoom < zoom);
    app.play(1);
    app.run(Action::Stop);
    assert!(app.player.is_none());
}

#[test]
fn looking_at_values_between_the_steps_of_a_slider_changes_nothing() {
    // A picture between two keyframes, as stabilizing or a zoom leaves it.
    let mut app = with_a_clip("between-steps");
    app.view.closed.clear();
    let video = app.editor.project().tracks[0].clips[0].id;
    let placed = |scale: f32| one_core::Transform {
        scale,
        ..Default::default()
    };
    app.editor.edit(|p| {
        p.set_key(video, 0, placed(1.0));
        p.set_key(video, 2 * SECOND, placed(1.25));
    });
    app.playhead = SECOND;
    draws_the_inspector_and_changes_nothing(&mut app);

    // The usual subtitle size is 6.5 %, which its slider shows as a whole number.
    app.editor.edit(|p| {
        p.add_cue(0, 2 * SECOND, "말");
    });
    app.timeline.selected.clear();
    app.timeline.cue = Some(0);
    draws_the_inspector_and_changes_nothing(&mut app);

    // A volume set on the timeline or by an older version, between two tenths of a decibel.
    app.timeline.cue = None;
    let audio = app.editor.project().tracks[1].clips[0].id;
    app.timeline.selected = vec![audio];
    app.editor.edit(|p| p.set_sound(audio, 0.333, 0, 0));
    draws_the_inspector_and_changes_nothing(&mut app);

    // Opacity, colour and volume between two keyframes, and past the end of the clip.
    app.editor.edit(|p| {
        for (t, v) in [(0, 0.111), (3 * SECOND, 0.777)] {
            use one_core::Keyed::{Colour, Opacity, Volume};
            p.add_key(video, t, Opacity);
            p.set_opacity(video, t, v);
            p.add_key(video, t, Colour);
            let look = one_core::Look {
                contrast: v,
                ..Default::default()
            };
            p.set_look_at(video, t, look);
            p.add_key(audio, t, Volume);
            p.set_volume(audio, t, v);
        }
    });
    for at in [SECOND, 20 * SECOND] {
        app.playhead = at;
        draws_the_inspector_and_changes_nothing(&mut app);
    }
}

/// Each value gets and loses keyframes of its own with the buttons under its slider.
#[test]
fn volume_opacity_and_colour_are_keyed_in_their_own_sections() {
    use one_core::Keyed::{Colour, Opacity, Transform, Volume};
    let mut app = with_a_clip("own-keys");
    let [video, audio] = [0, 1].map(|t| app.editor.project().tracks[t].clips[0].id);
    app.playhead = 2 * SECOND;
    for (section, id, of) in [
        ("소리", audio, Volume),
        ("불투명도", video, Opacity),
        ("화질·색", video, Colour),
        ("화면", video, Transform),
    ] {
        let all = ["속도", "화면", "불투명도", "소리", "전환", "화질·색"];
        app.view.closed = all.iter().filter(|s| **s != section).map(|s| s.to_string()).collect();
        let mut probe = probe::Probe::tall();
        let keys = |app: &App| app.editor.project().clip(id).unwrap().keyframes(of).len();
        probe.click("추가", |ui| app.inspector(ui));
        assert_eq!(keys(&app), 1, "{section}");
        assert!(probe.shows("키프레임 1개", |ui| app.inspector(ui)), "{section}");
        probe.click("유지", |ui| app.inspector(ui));
        assert_eq!(
            app.editor.project().ease_at(id, 2 * SECOND, of),
            Some(one_core::Ease::Hold),
            "{section}"
        );
        probe.click("삭제", |ui| app.inspector(ui));
        assert_eq!(keys(&app), 0, "{section}");
        app.editor.undo();
        assert_eq!(keys(&app), 1, "{section}");
        app.editor.undo();
        app.editor.undo();
        assert_eq!(keys(&app), 0, "{section}");
    }
}

#[test]
fn dragging_the_volume_between_keyframes_adds_one_as_one_step() {
    use one_core::Keyed::Volume;
    let mut app = with_a_clip("volume-drag");
    let audio = app.editor.project().tracks[1].clips[0].id;
    app.view.closed.clear();
    app.editor.edit(|p| {
        for t in [0, 4 * SECOND] {
            p.add_key(audio, t, Volume);
        }
    });
    let before = app.editor.project().clone();
    let mut probe = probe::Probe::tall();
    let beside = egui::vec2(100.0, 0.0);
    // Past the clip there is nothing to change.
    app.playhead = 20 * SECOND;
    probe.drag("클립 볼륨", beside, |ui| app.inspector(ui));
    assert_eq!(*app.editor.project(), before);
    app.playhead = 2 * SECOND;
    probe.drag("클립 볼륨", beside, |ui| app.inspector(ui));
    let c = app.editor.project().clip(audio).unwrap();
    let values: Vec<_> = c.volume_keys.iter().map(|k| (k.at / SECOND, k.value == 1.0)).collect();
    assert_eq!(values, [(0, true), (2, false), (4, true)]);
    app.editor.undo();
    assert_eq!(*app.editor.project(), before);
}
