//! Speed, freezing, overlays, zooms and mattes at their edges.
mod common;
use common::*;
use one_core::{Edge, Keyed, Keyframe, Project, SECOND, TrackKind, Transform, Transition, TransitionKind, Zoom};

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
    let media = p.add_media("a.mkv".into(), 4 * S, Some(video(640, 360)), 0);
    for _ in 0..2 {
        p.add_track(TrackKind::Video);
    }
    let up = p.overlay(media, 0).unwrap();
    assert!(p.shift_track(&[up], 1), "to V3, with V2 free");
    let top = p.overlay(media, 0).unwrap();
    assert_eq!(p.layers(S).last().unwrap().clip.group, top);
}

/// A clip whose keys take a shake out: a new place every frame, a little zoomed in.
fn steadied() -> (Project, u32) {
    let (mut p, _) = film(10);
    let clip = p.tracks[0].clips[0].id;
    let keys = (0..600).map(|n| Keyframe {
        at: n * FRAME,
        value: Transform {
            x: if n % 2 == 0 { 0.02 } else { -0.02 },
            scale: 1.1,
            ..Default::default()
        },
        ease: Default::default(),
    });
    p.set_stabilized(clip, keys.collect());
    (p, clip)
}

/// S1-11: the zoom multiplies what steadies the picture, moves included.
#[test]
fn a_punch_zoom_keeps_a_stabilized_picture_steady() {
    let (mut p, clip) = steadied();
    let before = p.clip(clip).unwrap().clone();
    // The second one takes the place of the first, as on any clip.
    for start in [3 * S, 4 * S] {
        assert!(p.zoom(clip, Zoom::Punch, start));
    }
    let after = p.clip(clip).unwrap();
    assert!(after.stabilized && after.keys.is_sorted_by(|a, b| a.at < b.at));
    let mut most = 0.0f32;
    for n in 0..600 {
        let (was, now) = (before.transform_at(n * FRAME), after.transform_at(n * FRAME));
        let zoom = now.scale / was.scale;
        assert!((now.x - was.x * zoom).abs() < 1e-3, "frame {n}: {now:?} after {was:?}");
        if !(240..=396).contains(&n) {
            assert!((zoom - 1.0).abs() < 1e-3, "frame {n}: {zoom}");
        }
        most = most.max(zoom);
    }
    assert!((most - 1.3).abs() < 1e-3, "{most}");
}

/// S1-30: a clip that the next one dissolves from plays on past its end, and that has to be analysed too.
#[test]
fn a_matte_has_to_reach_as_far_as_the_dissolve_after_the_clip() {
    let (mut p, group) = film(10);
    p.split(4 * S, None);
    let [first, second] = [0, 1].map(|i| p.tracks[0].clips[i].id);
    let media = p.media[0].id;
    p.set_matte(media, one_core::Matte::default().with((0, 4 * S)));
    assert!(p.matte_analysed(first));
    let kind = TransitionKind::Dissolve;
    p.set_transition(second, Some(Transition { kind, duration: S }));
    assert!(!p.matte_analysed(first));
    assert_eq!(p.matte_range(first), Some((0, 5 * S)));
    // Backwards it plays on towards the start of the file, and never past it.
    p.slip(first, S / 2);
    p.set_speed(group, -100);
    assert_eq!(p.matte_range(first), Some((0, 9 * S / 2)));
}

/// The keys steady the shake of the footage frame by frame. Showing other footage, or showing it at
/// another rate or backwards, leaves them matching nothing, so they go.
#[test]
fn keys_that_steady_the_footage_go_when_other_footage_is_shown() {
    type Edit = fn(&mut Project, u32, u32);
    let edits: [(&str, Edit); 4] = [
        ("slip", |p, clip, _| {
            assert!(p.trim(clip, Edge::End, 6 * S));
            assert!(p.slip(clip, 2 * S));
        }),
        ("freeze", |p, _, group| assert!(p.freeze(group, 0))),
        ("reverse", |p, _, group| assert!(p.set_speed(group, -100))),
        // A ramp spreads the source over the clip unevenly, so stretching the keys does not line them up.
        ("ramp", |p, _, group| assert!(p.set_ramp(group, 100, 200))),
    ];
    for (name, edit) in edits {
        let (mut p, clip) = steadied();
        let group = p.clip(clip).unwrap().group;
        edit(&mut p, clip, group);
        let after = p.clip(clip).unwrap();
        assert!(!after.stabilized, "{name}");
        assert!(after.keys.is_empty(), "{name}: {} keys left", after.keys.len());
    }
}

/// Keys the user set are not the footage's: a slip leaves them where they are.
#[test]
fn a_slip_keeps_keys_that_the_user_set() {
    let (mut p, clip) = steadied();
    assert!(p.trim(clip, Edge::End, 6 * S));
    let keys = p.clip(clip).unwrap().keys.clone();
    p.set_keys(clip, keys.clone());
    assert!(p.slip(clip, 2 * S));
    assert_eq!(p.clip(clip).unwrap().keys, keys);
}

/// Placing the area of a tracked adjustment at one time moves it there and leaves its path at the others.
#[test]
fn placing_a_tracked_area_keeps_its_path() {
    let mut p = Project::default();
    let id = p.add_adjustment(0, 10 * SECOND);
    let mut look = p.clip(id).unwrap().look.clone();
    look.area = [0.1, 0.2, 0.5, 0.4];
    p.set_look(id, look.into_inner());
    for (t, x) in [(0, 0.0), (8 * SECOND, 0.2)] {
        p.set_key(
            id,
            t,
            Transform {
                x,
                ..Transform::default()
            },
        );
    }
    // Where the middle of the area shows.
    let shown = |p: &Project, t| {
        let c = p.clip(id).unwrap();
        let [l, top, r, b] = c.look.area;
        let now = c.transform_at(t);
        [(l + 1.0 - r) / 2.0 + now.x, (top + 1.0 - b) / 2.0 + now.y]
    };
    let ends = [shown(&p, 0), shown(&p, 8 * SECOND)];
    p.place_area(id, 4 * SECOND, [0.7, 0.3], [0.2, 0.2]);
    let near =
        |a: [f32; 2], b: [f32; 2]| assert!((a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5, "{a:?} {b:?}");
    near(shown(&p, 4 * SECOND), [0.7, 0.3]);
    near(shown(&p, 0), ends[0]);
    near(shown(&p, 8 * SECOND), ends[1]);
}

/// A position past what a file may hold would leave a project that does not open again.
#[test]
fn an_area_placed_near_the_limits_of_the_canvas_can_be_saved() {
    let dir = Folder::new("area");
    let mut p = Project::default();
    let id = p.add_adjustment(0, 4 * S);
    let mut look = p.clip(id).unwrap().look.clone();
    look.area = [0.9, 0.0, 0.0, 0.0];
    p.set_look(id, look.into_inner());
    for t in [0, 2 * S] {
        let x = 1.9;
        p.set_key(
            id,
            t,
            Transform {
                x,
                ..Default::default()
            },
        );
    }
    p.place_area(id, 2 * S, [0.5, 0.5], [0.2, 0.2]);
    assert_eq!(dir.round_trip(&p).unwrap(), p);
}

/// With the last key that steadied the picture gone, a key set after is the user's own.
#[test]
fn a_key_set_after_the_steadying_ones_were_removed_survives_a_slip() {
    let (mut p, _) = film(10);
    let clip = p.tracks[0].clips[0].id;
    assert!(p.trim(clip, Edge::End, 6 * S));
    let key = |at| Keyframe {
        at,
        value: Default::default(),
        ease: Default::default(),
    };
    p.set_stabilized(clip, vec![key(0)]);
    p.remove_key(clip, 0, Keyed::Transform);
    p.set_key(clip, S, Transform::default());
    assert!(p.slip(clip, S));
    assert_eq!(p.clip(clip).unwrap().keys.len(), 1);
}
