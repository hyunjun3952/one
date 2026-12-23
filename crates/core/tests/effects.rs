//! Speed, freezing, overlays, zooms and mattes at their edges.
mod common;
use common::*;
use one_core::{Project, SECOND, TrackKind};

const FRAME: i64 = SECOND / 60;

/// S1-8: the frame held is the one on the screen, whichever way the clip runs.
#[test]
fn a_freeze_holds_the_picture_on_the_screen() {
    for speed in [100, 200, -100, -200, -50] {
        for at in [0, FRAME, 2 * S, 2 * S + FRAME] {
            let (mut p, group) = film(10);
            p.set_speed(group, speed);
            let shown = p.layers(at)[0].source;
            assert!(p.freeze(group, at));
            assert_eq!(p.layers(at)[0].source, shown, "{speed} at {at}");
        }
    }
}

/// S1-9: a speed that leaves less than a frame would use footage that was cut away.
#[test]
fn a_clip_of_a_few_frames_is_not_sped_up_past_one_frame() {
    let (mut p, _) = film(10);
    p.split(3 * FRAME, None);
    let group = p.tracks[0].clips[0].group;
    let before = p.clone();
    assert!(!p.set_speed(group, 800));
    assert!(!p.set_speed(group, -800));
    assert!(!p.set_ramp(group, 400, 800));
    assert_eq!(p, before);
    assert!(p.set_speed(group, 300));
    assert_eq!(p.tracks[0].clips[0].duration, FRAME);
    assert!(p.set_speed(group, 100));
    assert_eq!(p.tracks[0].clips[0].duration, 3 * FRAME);
}

/// S1-9 for a clip frozen near the end of its file: nothing past the end is used.
#[test]
fn a_clip_frozen_on_the_last_frame_does_not_run_past_the_file() {
    let (mut p, group) = film(10);
    assert!(p.freeze(group, 10 * S - FRAME));
    assert!(!p.set_speed(group, 800));
    assert!(p.set_speed(group, 100));
    let c = &p.tracks[0].clips[0];
    assert!(c.source_in + c.source_len() <= 10 * S, "{c:?}");
}

/// S1-10: over what is there, as the name says.
#[test]
fn an_overlay_goes_over_every_picture_that_is_there() {
    let mut p = Project::default();
    let media = p.add_media("a.mkv".into(), 4 * S, video(640, 360), 0);
    for _ in 0..2 {
        p.add_track(TrackKind::Video);
    }
    let up = p.overlay(media, 0).unwrap();
    assert!(p.shift_track(up, 1), "to V3, with V2 free");
    let top = p.overlay(media, 0).unwrap();
    assert_eq!(p.layers(S).last().unwrap().clip.group, top);
}
