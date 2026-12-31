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
    /// A punch multiplies the picture's size where it starts, and takes the place of punches it overlaps. On a
    /// stabilized clip it multiplies the keys that hold the picture still.
    pub fn zoom(&mut self, clip: u32, kind: Zoom, t: Time) -> bool {
        let frame = self.rate.frame_time(1);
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
        if kind == Zoom::Punch && c.stabilized {
            punch_steady(c, from, until, frame);
            return true;
        }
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
                .map(|k| k.value)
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
                c.keys.push(Keyframe {
                    at,
                    value: transform,
                    ease,
                });
            }
        }
        c.keys.sort_by_key(|k| k.at);
        true
    }
}

/// The whole picture `by` times as large around the middle of the canvas, so that its moves grow with it.
fn grow(t: &mut Transform, by: f32) {
    *t = Transform {
        x: t.x * by,
        y: t.y * by,
        scale: t.scale * by,
        ..*t
    }
    .clamped();
}

/// A punch over keys that steady the picture: they stay, each made larger by as much as the punch is there.
fn punch_steady(c: &mut Clip, from: Time, until: Time, frame: Time) {
    // Stabilizing zooms in by one amount, so what is larger is an earlier punch. One that reaches into this one
    // goes first.
    let still = c.keys.iter().map(|k| k.value.scale).fold(f32::INFINITY, f32::min);
    let larger = |k: &Keyframe| k.value.scale > still * 1.0001;
    let (first, last) = (
        c.keys.partition_point(|k| k.at < from),
        c.keys.partition_point(|k| k.at <= until),
    );
    let start = c.keys[..first].iter().rposition(|k| !larger(k)).map_or(0, |i| i + 1);
    let more = c.keys[last..].iter().take_while(|k| larger(k)).count();
    let earlier = &mut c.keys[start..last + more];
    let most = earlier.iter().map(|k| k.value.scale).fold(still, f32::max);
    // Another size is an animation of the user's, which the punch multiplies too.
    if (most / still - PUNCH).abs() < 0.01 {
        for k in earlier {
            let by = still / k.value.scale;
            grow(&mut k.value, by);
        }
    }
    let (closer, back) = (from + PUNCH_RAMP, until - PUNCH_RAMP);
    let steps = |from: Time, to: Time| (from..to).step_by(frame.max(1) as usize).chain([to]);
    let new: Vec<Keyframe> = steps(from, closer)
        .chain(steps(back, until))
        .filter(|&at| at <= c.duration && c.keys.iter().all(|k| k.at != at))
        .map(|at| Keyframe {
            at,
            value: c.transform_at(at),
            ease: Ease::Linear,
        })
        .collect();
    c.keys.extend(new);
    c.keys.sort_by_key(|k| k.at);
    for k in c.keys.iter_mut().filter(|k| (from..=until).contains(&k.at)) {
        let near = (k.at - from).min(until - k.at).min(PUNCH_RAMP);
        let u = near as f32 / PUNCH_RAMP as f32;
        grow(&mut k.value, 1.0 + (PUNCH - 1.0) * u * u * (3.0 - 2.0 * u));
    }
}

/// Takes out whole punches that reach into `from..until`: half of one left behind would zoom on its own.
fn drop_punches(c: &mut Clip, from: Time, until: Time) {
    let is_punch = |k: &[Keyframe]| {
        k[1].at - k[0].at == PUNCH_RAMP
            && k[2].at - k[1].at == PUNCH_HOLD
            && k[3].at - k[2].at == PUNCH_RAMP
            && k[1].value == k[2].value
            && k[1].value.scale > k[0].value.scale
    };
    let mut i = 0;
    while i + 4 <= c.keys.len() {
        let k = &c.keys[i..i + 4];
        if is_punch(k) && k[0].at < until && k[3].at > from {
            // What the clip shows once its last keyframe is gone.
            c.transform = k[0].value;
            c.keys.drain(i..i + 4);
        } else {
            i += 1;
        }
    }
}

#[cfg(test)]
#[path = "tests/zoom.rs"]
mod tests;
