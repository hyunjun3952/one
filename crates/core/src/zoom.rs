//! One-click zoom animations, made of ordinary keyframes.
use crate::{Ease, Keyframe, Project, SECOND, Time, TrackKind, Transform};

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
    /// The zoom multiplies the picture's size as it is where the zoom starts.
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
        let base = c.transform_at(from);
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
                let (a, b) = (from + PUNCH_RAMP, from + PUNCH_RAMP + PUNCH_HOLD);
                vec![
                    (from, base, smooth),
                    (a, closer, linear),
                    (b, closer, smooth),
                    (b + PUNCH_RAMP, base, linear),
                ]
            }
        };
        let kept = c.keys.iter().copied();
        let outside = |k: &Keyframe| match kind {
            Zoom::Punch => k.at < from,
            _ => false,
        };
        let mut keys: Vec<Keyframe> = kept.filter(outside).collect();
        for (at, transform, ease) in points {
            // A clip too short for the whole zoom ends it early.
            let at = at.min(end);
            if keys.last().is_none_or(|k| k.at < at) {
                keys.push(Keyframe { at, transform, ease });
            }
        }
        c.keys = keys;
        true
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
    fn a_punch_near_the_end_stays_inside_the_clip() {
        let (mut p, id) = project();
        p.zoom(id, Zoom::Punch, 9 * SECOND + SECOND / 2);
        let keys = &p.tracks[0].clips[0].keys;
        assert!(keys.windows(2).all(|w| w[0].at < w[1].at));
        assert!(keys.iter().all(|k| k.at <= 10 * SECOND));
    }

    #[test]
    fn sound_and_missing_clips_are_not_zoomed() {
        let (mut p, _) = project();
        let audio = p.tracks[1].clips[0].id;
        assert!(!p.zoom(audio, Zoom::SlowIn, 0));
        assert!(!p.zoom(9999, Zoom::SlowIn, 0));
    }
}
