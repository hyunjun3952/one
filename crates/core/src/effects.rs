//! What a clip looks like over time: speed, transitions, keyframes, fades and colour.
//! [`Project::layers`] is the one place that turns these into a frame, so preview and export agree.
use crate::{Clip, Project, Time, TrackKind, Transform};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TransitionKind {
    Dissolve,
    /// The new picture is uncovered from the left.
    Wipe,
}

/// Sits at the start of a clip, over the clip before it if that one touches.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration: Time,
}

/// How the value moves from a keyframe to the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Ease {
    #[default]
    Linear,
    Smooth,
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// Relative to the clip's start. Negative after the start was cut away.
    pub at: Time,
    pub transform: Transform,
    #[serde(default)]
    pub ease: Ease,
}

/// Colour and filters. The default leaves the picture untouched.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// Stops.
    pub exposure: f32,
    /// -1 .. 1, like the other three.
    pub contrast: f32,
    pub saturation: f32,
    /// Warmer when positive.
    pub temperature: f32,
    /// Towards magenta when positive.
    pub tint: f32,
    /// A `.cube` file.
    pub lut: Option<PathBuf>,
    /// 0 .. 1, like the other two.
    pub blur: f32,
    pub mosaic: f32,
    pub sharpen: f32,
    /// Fraction of the picture left out of blur and mosaic: left, top, right, bottom.
    pub area: [f32; 4],
}

/// Each side in range, and opposite sides together leaving something of the picture.
pub(crate) fn clamp_sides(sides: [f32; 4]) -> [f32; 4] {
    let s = sides.map(|c| if c.is_finite() { c.clamp(0.0, 0.95) } else { 0.0 });
    let pair = |a: f32, b: f32| if a + b > 0.95 { (a, 0.95 - a) } else { (a, b) };
    let ((left, right), (top, bottom)) = (pair(s[0], s[2]), pair(s[1], s[3]));
    [left, top, right, bottom]
}

impl Look {
    pub fn clamped(self) -> Self {
        let or = |v: f32, low: f32, high: f32| if v.is_finite() { v.clamp(low, high) } else { 0.0 };
        Self {
            exposure: or(self.exposure, -3.0, 3.0),
            contrast: or(self.contrast, -1.0, 1.0),
            saturation: or(self.saturation, -1.0, 1.0),
            temperature: or(self.temperature, -1.0, 1.0),
            tint: or(self.tint, -1.0, 1.0),
            lut: self.lut,
            blur: or(self.blur, 0.0, 1.0),
            mosaic: or(self.mosaic, 0.0, 1.0),
            sharpen: or(self.sharpen, 0.0, 1.0),
            area: clamp_sides(self.area),
        }
    }
}

/// 0 is a freeze frame, negative plays backwards.
pub fn clamp_speed(percent: i32) -> i32 {
    percent.signum() * percent.saturating_abs().clamp(10, 800)
}

pub(crate) fn normal_speed() -> i32 {
    100
}

fn scaled(t: Time, numerator: i32, denominator: i32) -> Time {
    (t as i128 * numerator as i128 / denominator as i128).clamp(Time::MIN as i128, Time::MAX as i128) as Time
}

/// Room without a limit: a frozen frame can be stretched as far as wanted.
const ENDLESS: Time = Time::MAX / 4;

fn ramp(distance: Time, length: Time) -> f32 {
    if length > 0 {
        (distance as f64 / length as f64).clamp(0.0, 1.0) as f32
    } else {
        1.0
    }
}

impl Clip {
    pub(crate) fn new(id: u32, media: u32, stream: u32, group: u32, start: Time, duration: Time) -> Self {
        Self {
            id,
            media,
            stream,
            group,
            start,
            source_in: 0,
            duration,
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transform: Transform::default(),
            speed: normal_speed(),
            transition: None,
            keys: Vec::new(),
            look: Look::default(),
        }
    }

    /// How much of the source the clip shows, starting at `source_in`. Nothing when frozen.
    pub fn source_len(&self) -> Time {
        scaled(self.duration, self.speed.saturating_abs(), 100)
    }

    /// The source time showing `offset` after the clip's start. Offsets outside the clip use the source
    /// around it, which is what a transition plays.
    pub fn source_at(&self, offset: Time) -> Time {
        let along = scaled(offset, self.speed.saturating_abs(), 100);
        match self.speed.signum() {
            1 => self.source_in.saturating_add(along).max(0),
            -1 => (self.source_in + self.source_len()).saturating_sub(along).max(0),
            _ => self.source_in,
        }
    }

    /// Only a clip playing forwards is heard.
    // shortcut: reverse and freeze are silent; reading sound backwards needs a block cache in the mixer.
    pub fn audible(&self) -> bool {
        self.speed > 0
    }

    /// Removes `delta` from the start; negative extends it.
    pub(crate) fn cut_start(&mut self, delta: Time) {
        if self.speed > 0 {
            self.source_in = (self.source_in + scaled(delta, self.speed, 100)).max(0);
        }
        self.start += delta;
        self.duration -= delta;
        for k in &mut self.keys {
            k.at -= delta;
        }
        self.fit_ramps();
    }

    /// Removes `delta` from the end; negative extends it.
    pub(crate) fn cut_end(&mut self, delta: Time) {
        if self.speed < 0 {
            self.source_in = (self.source_in + scaled(delta, -self.speed, 100)).max(0);
        }
        self.duration -= delta;
        self.fit_ramps();
    }

    /// Fades and the transition are never longer than the clip.
    pub(crate) fn fit_ramps(&mut self) {
        self.fade_in = self.fade_in.min(self.duration);
        self.fade_out = self.fade_out.min(self.duration);
        if let Some(t) = &mut self.transition {
            t.duration = t.duration.min(self.duration);
        }
    }

    /// How far the start can move earlier before the source runs out.
    pub(crate) fn head_room(&self, source: Time) -> Time {
        match self.speed.signum() {
            1 => scaled(self.source_in, 100, self.speed).max(0),
            -1 => scaled(source - self.source_in - self.source_len(), 100, -self.speed).max(0),
            _ => ENDLESS,
        }
    }

    /// How far the end can move later before the source runs out.
    pub(crate) fn tail_room(&self, source: Time) -> Time {
        match self.speed.signum() {
            1 => scaled(source - self.source_in - self.source_len(), 100, self.speed).max(0),
            -1 => scaled(self.source_in, 100, -self.speed).max(0),
            _ => ENDLESS,
        }
    }

    /// The fade ramps at timeline time `t`, 0..1.
    pub(crate) fn fade(&self, t: Time) -> f32 {
        ramp(t - self.start, self.fade_in) * ramp(self.end() - t, self.fade_out)
    }

    /// The transform `offset` after the clip's start.
    pub fn transform_at(&self, offset: Time) -> Transform {
        let after = self.keys.partition_point(|k| k.at <= offset);
        let (Some(a), Some(b)) = (after.checked_sub(1).map(|i| &self.keys[i]), self.keys.get(after)) else {
            let nearest = self.keys.get(after).or(self.keys.last());
            return nearest.map_or(self.transform, |k| k.transform);
        };
        let u = ((offset - a.at) as f64 / (b.at - a.at) as f64) as f32;
        let u = match a.ease {
            Ease::Linear => u,
            Ease::Smooth => u * u * (3.0 - 2.0 * u),
            Ease::Hold => 0.0,
        };
        let (a, b) = (a.transform, b.transform);
        let mix = |a: f32, b: f32| a + (b - a) * u;
        Transform {
            x: mix(a.x, b.x),
            y: mix(a.y, b.y),
            scale: mix(a.scale, b.scale),
            rotate: mix(a.rotate, b.rotate),
            crop: std::array::from_fn(|i| mix(a.crop[i], b.crop[i])),
        }
    }
}

/// One picture of a frame, with everything about how to draw it already decided.
#[derive(Clone, Copy, Debug)]
pub struct Layer<'a> {
    pub clip: &'a Clip,
    /// The source time to show: the frame due then.
    pub source: Time,
    pub transform: Transform,
    pub opacity: f32,
    pub look: &'a Look,
}

impl Project {
    /// Every picture at `t`, bottom first.
    pub fn layers(&self, t: Time) -> Vec<Layer<'_>> {
        // Half an output frame in, so rounding in file time stamps cannot select the previous picture.
        let half = self.rate.frame_time(1) / 2;
        let layer = |clip: &'_ Clip, opacity| {
            let offset = t - clip.start;
            // After the speed scaling, or a fast clip would sample on the boundary between two source frames.
            let source = match clip.speed.signum() {
                1 => clip.source_at(offset) + half,
                -1 => (clip.source_at(offset) - half).max(clip.source_in),
                _ => clip.source_in + half,
            };
            (source, clip.transform_at(offset), opacity)
        };
        let mut layers = Vec::new();
        let mut push = |clip, (source, transform, opacity)| {
            let clip: &Clip = clip;
            layers.push(Layer {
                clip,
                source,
                transform,
                opacity,
                look: &clip.look,
            });
        };
        for track in self.tracks.iter().filter(|tr| tr.kind == TrackKind::Video && !tr.muted) {
            let Some(i) = track.clips.iter().position(|c| c.contains(t)) else {
                continue;
            };
            let clip = &track.clips[i];
            let previous = i
                .checked_sub(1)
                .map(|j| &track.clips[j])
                .filter(|p| p.end() == clip.start);
            // A transition out of this clip replaces its fade out.
            let handed_over = track
                .clips
                .get(i + 1)
                .is_some_and(|n| n.start == clip.end() && n.transition.is_some());
            let mut opacity = ramp(t - clip.start, clip.fade_in);
            if !handed_over {
                opacity *= ramp(clip.end() - t, clip.fade_out);
            }
            let running = clip.transition.and_then(|tr| {
                let progress = ramp(t - clip.start, tr.duration.min(clip.duration));
                (progress < 1.0).then_some((tr.kind, progress))
            });
            let Some((kind, progress)) = running else {
                push(clip, layer(clip, opacity));
                continue;
            };
            if let Some(p) = previous {
                push(p, layer(p, 1.0));
            }
            let (source, mut transform, mut opacity) = layer(clip, opacity);
            match kind {
                TransitionKind::Dissolve => opacity *= progress,
                TransitionKind::Wipe => {
                    let [left, _, right, _] = transform.crop;
                    transform.crop[2] = 1.0 - (left + (1.0 - left - right) * progress);
                }
            }
            push(clip, (source, transform, opacity));
        }
        layers
    }

    pub fn set_look(&mut self, clip: u32, look: Look) {
        if let Some(c) = self.clip_mut(clip) {
            c.look = look.clamped();
        }
    }

    pub fn set_transition(&mut self, clip: u32, transition: Option<Transition>) {
        if let Some(c) = self.clip_mut(clip) {
            c.transition = transition.filter(|t| t.duration > 0);
            c.fit_ramps();
        }
    }

    /// Moves the picture as seen at `t`: an animated one gets a keyframe there, a still one is just moved.
    pub fn place_at(&mut self, clip: u32, t: Time, transform: Transform) {
        match self.clip(clip) {
            Some(c) if !c.keys.is_empty() => self.set_key(clip, t, transform),
            _ => self.set_transform(clip, transform),
        }
    }

    /// Back to filling the canvas, without animation.
    pub fn reset_transform(&mut self, clip: u32) {
        if let Some(c) = self.clip_mut(clip) {
            (c.transform, c.keys) = (Transform::default(), Vec::new());
        }
    }

    /// The keyframe at timeline time `t`, within half a frame.
    pub fn key_at(&self, clip: u32, t: Time) -> Option<usize> {
        let (c, half) = (self.clip(clip)?, self.rate.frame_time(1) / 2);
        c.keys.iter().position(|k| (c.start + k.at - t).abs() <= half)
    }

    /// Sets the transform at timeline time `t`, adding a keyframe there if there is none.
    pub fn set_key(&mut self, clip: u32, t: Time, transform: Transform) {
        let at = self.key_at(clip, t);
        let Some(c) = self.clip_mut(clip) else { return };
        let transform = transform.clamped();
        match at {
            Some(i) => c.keys[i].transform = transform,
            None => {
                let at = t - c.start;
                let i = c.keys.partition_point(|k| k.at < at);
                let ease = i.checked_sub(1).map_or(Ease::Linear, |i| c.keys[i].ease);
                c.keys.insert(i, Keyframe { at, transform, ease });
            }
        }
    }

    /// The keyframe the picture is leaving at `t`: the last one at or before it, else the first.
    fn leaving(&self, clip: u32, t: Time) -> Option<usize> {
        let c = self.clip(clip)?;
        let at = t - c.start + self.rate.frame_time(1) / 2;
        Some(c.keys.partition_point(|k| k.at <= at).saturating_sub(1))
    }

    pub fn ease_at(&self, clip: u32, t: Time) -> Option<Ease> {
        let i = self.leaving(clip, t)?;
        self.clip(clip)?.keys.get(i).map(|k| k.ease)
    }

    /// Sets how the picture leaves the keyframe at `t`.
    pub fn set_ease(&mut self, clip: u32, t: Time, ease: Ease) {
        let Some(i) = self.leaving(clip, t) else { return };
        if let Some(k) = self.clip_mut(clip).and_then(|c| c.keys.get_mut(i)) {
            k.ease = ease;
        }
    }

    /// Removes the keyframe at `t`. The last one leaves its transform behind.
    pub fn remove_key(&mut self, clip: u32, t: Time) {
        let Some(i) = self.key_at(clip, t) else { return };
        let Some(c) = self.clip_mut(clip) else { return };
        let key = c.keys.remove(i);
        if c.keys.is_empty() {
            c.transform = key.transform;
        }
    }

    /// Changes the speed of a group, keeping the source range: a clip that grows pushes what comes after
    /// it on every track, one that shrinks pulls it up as far as is safe, like a ripple delete. Subtitles and
    /// markers over a picture whose speed changes keep their place in it.
    pub fn set_speed(&mut self, group: u32, percent: i32) -> bool {
        let speed = clamp_speed(percent);
        let mut starts: Vec<Time> = self
            .group(group)
            .filter(|c| c.speed != speed)
            .map(|c| c.start)
            .collect();
        // Latest first, so that moving what follows one member does not move the members still to go.
        starts.sort_unstable_by_key(|&s| std::cmp::Reverse(s));
        starts.dedup();
        let rate = self.rate;
        let frame = rate.frame_time(1);
        let whole = |t: Time| rate.frame_time(rate.frame_at(t)).max(frame);
        for &start in &starts {
            let sources: Vec<(u32, Time)> = self
                .group(group)
                .filter(|c| c.start == start && c.speed != speed)
                .map(|c| (c.id, self.source_length(c.media)))
                .collect();
            let (mut first_end, mut last_end, mut grow) = (Time::MAX, 0, Time::MIN);
            for (id, source) in sources {
                let c = self.clip_mut(id).unwrap();
                let (old, span) = (c.duration, c.source_len());
                (first_end, last_end) = (first_end.min(c.end()), last_end.max(c.end()));
                if speed == 0 {
                    // The picture at the start of the clip is the one that stays.
                    if c.speed < 0 {
                        c.source_in += (span - frame).max(0);
                    }
                } else if c.speed == 0 {
                    c.duration = old.min(whole(scaled(source - c.source_in, 100, speed.abs())));
                } else {
                    c.duration = whole(scaled(span, 100, speed.abs()));
                }
                c.speed = speed;
                // Keyframes follow the content.
                for k in &mut c.keys {
                    k.at = (k.at as i128 * c.duration as i128 / old as i128) as Time;
                }
                c.keys.dedup_by_key(|k| k.at);
                c.fit_ramps();
                grow = grow.max(c.duration - old);
            }
            // Only the clips move here; subtitles and markers are placed below.
            let (cues, markers) = (std::mem::take(&mut self.subtitles), std::mem::take(&mut self.markers));
            let mut moved = grow;
            if grow > 0 {
                self.open_gap(first_end, grow);
            } else if grow < 0 {
                moved = -self.close_gap(last_end + grow, last_end);
            }
            // A sound on its own, such as music, does not carry the words.
            let pictured = self
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Video)
                .any(|t| t.clips.iter().any(|c| c.group == group && c.start == start));
            let (end, new_end) = (last_end, last_end + grow);
            let place = |t: Time| {
                if t >= end {
                    t + moved
                } else if pictured && t > start {
                    start + ((t - start) as i128 * (new_end - start) as i128 / (end - start) as i128) as Time
                } else {
                    t.min(new_end + (moved - grow))
                }
            };
            self.markers = markers.into_iter().map(place).collect();
            self.markers.dedup();
            self.subtitles = cues
                .into_iter()
                .map(|mut c| {
                    let (from, to) = (place(c.start), place(c.end()));
                    (c.start, c.duration) = (from, to - from);
                    c
                })
                .filter(|c| c.duration > 0)
                .collect();
        }
        !starts.is_empty()
    }
}
