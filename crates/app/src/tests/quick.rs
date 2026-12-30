use super::*;
use eframe::egui;
use one_core::{SECOND, VideoInfo};

fn app(name: &str) -> App {
    let data = crate::tests::support::data_dir(&format!("quick-{name}"));
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let video = Some(VideoInfo {
            width: 1920,
            height: 1080,
            rate: one_core::Rate { num: 60, den: 1 },
        });
        let id = p.add_media("a.mp4".into(), 10 * SECOND, video, 1);
        p.append(id);
    });
    app
}

#[test]
fn zoom_animates_the_picture_under_the_playhead_in_one_undo_step() {
    let mut app = app("zoom");
    app.zoom_clip(Zoom::SlowIn);
    assert_eq!(app.editor.project().tracks[0].clips[0].keys.len(), 2);
    app.editor.undo();
    assert!(app.editor.project().tracks[0].clips[0].keys.is_empty());
}

#[test]
fn a_choice_from_the_clip_menu_is_done_once() {
    let mut app = app("picked");
    app.timeline.picked = Some(Pick::Zoom(Zoom::SlowOut));
    app.run_picked();
    assert!(app.timeline.picked.is_none());
    assert_eq!(app.editor.project().tracks[0].clips[0].keys.len(), 2);
    app.timeline.picked = Some(Pick::Do(crate::keys::Action::Shortcuts));
    app.run_picked();
    assert!(app.shortcuts.window);
}

#[test]
fn number_keys_cut_between_the_cameras_of_a_multicam() {
    let mut app = app("multicam");
    let noise: Vec<u8> = (0..4000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let a = app.editor.project().tracks[0].clips[0].media;
    let mut b = 0;
    app.editor.edit(|p| {
        b = p.add_media("b.mp4".into(), 10 * SECOND, p.media(a).unwrap().video.clone(), 1);
        p.overlay(b, 2 * SECOND);
    });
    // `b` was started 0.7 s after `a`.
    app.library.peaks.insert((a, 0), noise.clone());
    app.library.peaks.insert((b, 0), noise[70..].to_vec());
    let p = app.editor.project();
    app.timeline.selected = [a, b].map(|m| p.clips().find(|c| c.media == m).unwrap().id).to_vec();
    app.run(Action::MakeMulticam);
    app.playhead = 3 * SECOND;
    app.run(Action::Angle2);
    let shown = |app: &App, t| app.editor.project().visible(t).unwrap().media;
    assert_eq!((shown(&app, 2 * SECOND), shown(&app, 3 * SECOND)), (a, b));
    app.run(Action::WholeAngle1);
    assert_eq!(shown(&app, 3 * SECOND), a);
    app.editor.undo();
    assert_eq!(shown(&app, 3 * SECOND), b);
}

#[test]
fn sound_is_only_lined_up_for_two_sound_clips() {
    let mut app = app("sync");
    let video = app.editor.project().tracks[0].clips[0].id;
    let sound = app.editor.project().tracks[1].clips[0].id;
    let before = app.editor.project().clone();
    app.timeline.selected = vec![sound];
    app.sync_sound();
    assert!(crate::tests::probe::failure(&app).contains("두 개를 선택"));
    app.timeline.selected = vec![video, sound];
    app.sync_sound();
    assert!(crate::tests::probe::failure(&app).contains("소리 클립만"));
    assert_eq!(*app.editor.project(), before);
}

#[test]
fn zooming_says_why_nothing_was_done() {
    let mut app = app("zoom-why");
    app.editor.edit(|p| p.tracks[0].locked = true);
    app.zoom_clip(Zoom::Punch);
    assert!(crate::tests::probe::failure(&app).contains("잠금을 푸세요"));
    app.editor.edit(|p| *p = Default::default());
    app.zoom_clip(Zoom::Punch);
    assert!(crate::tests::probe::failure(&app).contains("클립이 없습니다"));
}

#[test]
fn lining_up_sound_says_how_it_went() {
    let data = crate::tests::support::data_dir("quick-sync-said");
    let mut app = App::new(&egui::Context::default(), data);
    let noise: Vec<u8> = (0..4000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let (mut a, mut b) = (0, 0);
    app.editor.edit(|p| {
        a = p.add_media("a.wav".into(), 40 * SECOND, None, 1);
        b = p.add_media("b.wav".into(), 39 * SECOND, None, 1);
        p.append(a);
        p.overlay(b, 0);
    });
    let p = app.editor.project();
    app.timeline.selected = [a, b].map(|m| p.clips().find(|c| c.media == m).unwrap().id).to_vec();
    app.sync_sound();
    assert!(crate::tests::probe::failure(&app).contains("분석 중"));
    app.library.peaks.insert((a, 0), noise.clone());
    app.library.peaks.insert((b, 0), vec![60; 3900]);
    app.sync_sound();
    assert!(crate::tests::probe::failure(&app).contains("일치하지 않으니"));
    // `b` was started a second after `a`.
    app.library.peaks.insert((b, 0), noise[100..].to_vec());
    app.sync_sound();
    assert_eq!(app.message, "+1.000초 이동");
    app.sync_sound();
    assert_eq!(app.message, "이미 맞춰져 있습니다");
    app.editor.edit(|p| p.tracks.iter_mut().for_each(|t| t.locked = true));
    app.sync_sound();
    assert!(crate::tests::probe::failure(&app).contains("잠금을 푸세요"));
}

#[test]
fn an_angle_key_away_from_any_multicam_says_so() {
    let mut app = app("no-multicam");
    let before = app.editor.project().clone();
    app.show_angle(1, false);
    assert!(app.message.contains("멀티캠 클립이 없습니다"), "{}", app.message);
    assert_eq!(*app.editor.project(), before);
}

#[test]
fn zooming_a_sound_clip_asks_for_a_picture() {
    let mut app = app("zoom-sound");
    app.timeline.selected = vec![app.editor.project().tracks[1].clips[0].id];
    app.zoom_clip(Zoom::SlowIn);
    assert!(crate::tests::probe::failure(&app).contains("영상 클립을 선택하세요"));
}

/// The timeline is not what is on screen while a source is: the clip menu's own entries must not edit it
/// unseen, as `run` already stops the ordinary actions from doing.
#[test]
fn the_clip_menu_does_not_edit_the_timeline_while_a_source_is_shown() {
    let mut app = app("in-source");
    let media = app.editor.project().media[0].id;
    app.open_source(media);
    assert!(app.source.is_some(), "the source did not open");
    let keys = |app: &App| app.editor.project().tracks[0].clips[0].keys.len();
    let before = app.editor.revision();
    for pick in [
        crate::timeline::Pick::Zoom(Zoom::SlowIn),
        crate::timeline::Pick::SyncSound,
        crate::timeline::Pick::CloseGap(0),
    ] {
        app.timeline.picked = Some(pick);
        app.run_picked();
    }
    assert_eq!(
        (keys(&app), app.editor.revision()),
        (0, before),
        "the timeline was edited behind the source"
    );
    // With the source closed the same pick works.
    app.close_source();
    app.timeline.picked = Some(crate::timeline::Pick::Zoom(Zoom::SlowIn));
    app.run_picked();
    assert_eq!(keys(&app), 2);
    let _ = std::fs::remove_dir_all(&app.data);
}

/// Stabilization keyframes are dropped whole, and anything the user put on that clip goes with them, so a
/// change that does it says so.
#[test]
fn dropping_the_keys_that_steady_a_clip_is_told_about() {
    let mut app = app("steady");
    let clip = app.editor.project().clips().next().unwrap().id;
    let group = app.editor.project().clip(clip).unwrap().group;
    let key = one_core::Keyframe {
        at: 0,
        transform: Default::default(),
        ease: Default::default(),
    };
    app.editor.edit(|p| p.set_stabilized(clip, vec![key]));
    app.follow_edits();
    assert!(app.message.is_empty(), "nothing lost yet: {}", app.message);
    app.editor.edit(|p| {
        p.set_speed(group, -100);
    });
    assert!(app.editor.project().clip(clip).unwrap().keys.is_empty());
    app.follow_edits();
    assert!(app.message.contains("손떨림 보정"), "said nothing: {}", app.message);
    let _ = std::fs::remove_dir_all(&app.data);
}
