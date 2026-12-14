//! One-click zoom animations, made of ordinary keyframes.
use crate::{Clip, Ease, Keyframe, Project, SECOND, Time, TrackKind, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// Over the whole clip, slowly closer.
    SlowIn,
    /// Over the whole clip, slowly back.
    SlowOut,
    /// From the playhead: quickly closer, held, quickly back. For emphasis.
    Punch,
}

const SLOW: f32 = 1.15;
const PUNCH: f32 = 1.3;
const PUNCH_RAMP: Time = SECOND * 3 / 10;
const PUNCH_HOLD: Time = SECOND * 2;

impl Project {
    /// Replaces the animation of a picture clip with `kind`, `t` being the timeline time of the playhead.
    /// A punch multiplies the picture's size where it starts, and takes the place of punches it overlaps.
    pub fn zoom(&mut self, clip: u32, kind: Zoom, t: Time) -> bool {
        let on_picture = self
            .tracks
            .iter()
            .any(|tr| tr.kind == TrackKind::Video && tr.clips.iter().any(|c| c.id == clip));
        let Some(c) = self.clip_mut(clip).filter(|_| on_picture) else {
            return false;
        };
        let end = c.duration;
        let from = match kind {
            Zoom::Punch => (t - c.start).clamp(0, end),
            _ => 0,
        };
        let until = from + 2 * PUNCH_RAMP + PUNCH_HOLD;
        // A slow zoom replaces the animation: it starts from the least zoomed framing, or zooms add up.
        let base = match kind {
            Zoom::Punch => {
                drop_punches(c, from, until);
                c.keys.retain(|k| k.at < from || k.at > until);
                // Between keyframes the mix of two can land a rounding past what a file may hold.
                c.transform_at(from).clamped()
            }
            _ => c
                .keys
                .iter()
                .map(|k| k.transform)
                .min_by(|a, b| a.scale.total_cmp(&b.scale))
                .unwrap_or(c.transform),
        };
        let bigger = |factor: f32| {
            Transform {
                scale: base.scale * factor,
                ..base
            }
            .clamped()
        };
        let (smooth, linear) = (Ease::Smooth, Ease::Linear);
        let points: Vec<(Time, Transform, Ease)> = match kind {
            Zoom::SlowIn => vec![(0, base, smooth), (end, bigger(SLOW), linear)],
            Zoom::SlowOut => vec![(0, bigger(SLOW), smooth), (end, base, linear)],
            Zoom::Punch => {
                let closer = bigger(PUNCH);
                vec![
                    (from, base, smooth),
                    (from + PUNCH_RAMP, closer, linear),
                    (until - PUNCH_RAMP, closer, smooth),
                    (until, base, linear),
                ]
            }
        };
        if kind != Zoom::Punch {
            c.keys.clear();
            c.stabilized = false;
        }
        for (at, transform, ease) in points {
            // A clip too short for the whole zoom ends it early.
            let at = at.min(end);
            if c.keys.iter().all(|k| k.at != at) {
                c.keys.push(Keyframe { at, transform, ease });
            }
        }
        c.keys.sort_by_key(|k| k.at);
        true
    }
}

/// Takes out whole punches that reach into `from..until`: half of one left behind would zoom on its own.
fn drop_punches(c: &mut Clip, from: Time, until: Time) {
    let is_punch = |k: &[Keyframe]| {
        k[1].at - k[0].at == PUNCH_RAMP
            && k[2].at - k[1].at == PUNCH_HOLD
            && k[3].at - k[2].at == PUNCH_RAMP
            && k[1].transform == k[2].transform
            && k[1].transform.scale > k[0].transform.scale
    };
    let mut i = 0;
    while i + 4 <= c.keys.len() {
        let k = &c.keys[i..i + 4];
        if is_punch(k) && k[0].at < until && k[3].at > from {
            // What the clip shows once its last keyframe is gone.
            c.transform = k[0].transform;
            c.keys.drain(i..i + 4);
        } else {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VideoInfo;

    fn project() -> (Project, u32) {
        let mut p = Project::default();
        let info = Some(VideoInfo {
            width: 1920,
            height: 1080,
            rate: crate::Rate { num: 60, den: 1 },
        });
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
        p.zoom(id, Zoom::Punch, 9 * SECOND + SECOND / 2);
        let keys = &p.tracks[0].clips[0].keys;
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
            p.zoom(id, Zoom::Punch, (r() * 7.0 * SECOND as f32) as Time);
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
}
