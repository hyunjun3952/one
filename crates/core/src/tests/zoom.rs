use super::*;
use crate::tests::support::video_info;

fn project() -> (Project, u32) {
    let mut p = Project::default();
    let info = Some(video_info(1920, 1080));
    let m = p.add_media("a.mkv".into(), 10 * SECOND, info, 1);
    p.append(m).unwrap();
    let id = p.tracks[0].clips[0].id;
    (p, id)
}

fn scale(p: &Project, offset: Time) -> f32 {
    p.tracks[0].clips[0].transform_at(offset).scale
}

#[test]
fn a_slow_zoom_goes_from_the_picture_to_closer() {
    let (mut p, id) = project();
    assert!(p.zoom(id, Zoom::SlowIn, 0));
    assert_eq!(scale(&p, 0), 1.0);
    assert!((scale(&p, 10 * SECOND) - SLOW).abs() < 1e-5);
    assert!(scale(&p, 5 * SECOND) > 1.0 && scale(&p, 5 * SECOND) < SLOW);
    p.zoom(id, Zoom::SlowOut, 0);
    assert!((scale(&p, 0) - SLOW).abs() < 1e-5);
    assert_eq!(scale(&p, 10 * SECOND), 1.0);
}

#[test]
fn a_punch_zoom_returns_to_where_it_began_and_leaves_the_rest() {
    let (mut p, id) = project();
    p.zoom(id, Zoom::Punch, 4 * SECOND);
    assert_eq!(scale(&p, 3 * SECOND), 1.0);
    assert!((scale(&p, 5 * SECOND) - PUNCH).abs() < 1e-5);
    assert_eq!(scale(&p, 8 * SECOND), 1.0);
    // A second punch later keeps the first.
    p.zoom(id, Zoom::Punch, 7 * SECOND);
    assert!((scale(&p, 5 * SECOND) - PUNCH).abs() < 1e-5);
    assert!((scale(&p, 8 * SECOND) - PUNCH).abs() < 1e-5);
}

#[test]
fn a_slow_zoom_applied_again_does_not_add_up() {
    for second in [Zoom::SlowOut, Zoom::SlowIn] {
        let (mut p, id) = project();
        p.zoom(id, Zoom::SlowOut, 0);
        p.zoom(id, second, 0);
        let (a, b) = (scale(&p, 0), scale(&p, 10 * SECOND));
        assert!((a.min(b), a.max(b)) == (1.0, SLOW), "{second:?}: {a} {b}");
    }
}

#[test]
fn a_punch_before_another_keeps_it() {
    let (mut p, id) = project();
    p.zoom(id, Zoom::Punch, 7 * SECOND);
    p.zoom(id, Zoom::Punch, SECOND);
    assert!((scale(&p, 2 * SECOND) - PUNCH).abs() < 1e-5);
    assert!((scale(&p, 8 * SECOND) - PUNCH).abs() < 1e-5);
    assert_eq!(scale(&p, 5 * SECOND), 1.0);
}

#[test]
fn a_punch_over_another_takes_its_place() {
    for (first, second) in [(4, 5), (5, 4)] {
        let (mut p, id) = project();
        p.zoom(id, Zoom::Punch, first * SECOND);
        p.zoom(id, Zoom::Punch, second * SECOND);
        let keys = &p.tracks[0].clips[0].keys;
        assert_eq!(keys.len(), 4, "{keys:?}");
        assert_eq!(keys[0].at, second * SECOND);
        assert!((scale(&p, (second + 1) * SECOND) - PUNCH).abs() < 1e-5);
        assert_eq!(scale(&p, 10 * SECOND), 1.0);
    }
}

#[test]
fn a_punch_near_the_end_stays_inside_the_clip() {
    let (mut p, id) = project();
    assert!(p.zoom(id, Zoom::Punch, 9 * SECOND + SECOND / 2));
    let keys = &p.tracks[0].clips[0].keys;
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert!(keys.windows(2).all(|w| w[0].at < w[1].at));
    assert!(keys.iter().all(|k| k.at <= 10 * SECOND));
}

#[test]
fn a_punch_between_keyframes_stores_only_what_a_file_may_hold() {
    let mut x: u32 = 12345;
    let mut r = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 8) as f32 / (1 << 24) as f32
    };
    for _ in 0..500 {
        let (mut p, id) = project();
        for at in [0, 10 * SECOND] {
            let crop = [r(), r(), r(), r()];
            let t = Transform {
                x: r() * 4.0 - 2.0,
                scale: 0.05 + r() * 9.0,
                rotate: r() * 360.0 - 180.0,
                crop,
                ..Default::default()
            };
            p.set_key(id, at, t);
        }
        assert!(p.zoom(id, Zoom::Punch, (r() * 7.0 * SECOND as f32) as Time));
        let keys = &p.tracks[0].clips[0].keys;
        assert!(keys.iter().all(|k| k.transform == k.transform.clamped()), "{keys:?}");
    }
}

#[test]
fn sound_and_missing_clips_are_not_zoomed() {
    let (mut p, _) = project();
    let audio = p.tracks[1].clips[0].id;
    assert!(!p.zoom(audio, Zoom::SlowIn, 0));
    assert!(!p.zoom(9999, Zoom::SlowIn, 0));
}
