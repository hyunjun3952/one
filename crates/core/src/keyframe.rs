//! Keyframes: what makes a value of a clip change while it plays. The picture's place, its opacity, its colour and the
//! volume each have their own.
use crate::{Clip, Look, MAX_CLIP_VOLUME, Project, Shared, TIMELINE_LIMIT, Time, Transform, within};
use serde::{Deserialize, Serialize};

/// How the value moves from a keyframe to the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Ease {
    #[default]
    Linear,
    Smooth,
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe<V = Transform> {
    /// Relative to the clip's start. Negative after the start was cut away.
    pub at: Time,
    /// Before version 13 only the transform had keyframes.
    #[serde(alias = "transform")]
    pub value: V,
    #[serde(default)]
    pub ease: Ease,
}

/// What of a clip the keyframes are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Keyed {
    Transform,
    Opacity,
    /// See [`Look::colour`].
    Colour,
    Volume,
}

trait Mix: Clone {
    /// `u` of the way to `to`.
    fn mix(&self, to: &Self, u: f32) -> Self;
}

impl Mix for f32 {
    fn mix(&self, to: &Self, u: f32) -> Self {
        self + (to - self) * u
    }
}

impl<const N: usize> Mix for [f32; N] {
    fn mix(&self, to: &Self, u: f32) -> Self {
        std::array::from_fn(|i| self[i].mix(&to[i], u))
    }
}

impl Mix for Transform {
    fn mix(&self, to: &Self, u: f32) -> Self {
        Self {
            x: self.x.mix(&to.x, u),
            y: self.y.mix(&to.y, u),
            scale: self.scale.mix(&to.scale, u),
            rotate: self.rotate.mix(&to.rotate, u),
            crop: self.crop.mix(&to.crop, u),
        }
    }
}

impl Mix for Shared<Look> {
    fn mix(&self, to: &Self, u: f32) -> Self {
        Look {
            exposure: self.exposure.mix(&to.exposure, u),
            contrast: self.contrast.mix(&to.contrast, u),
            saturation: self.saturation.mix(&to.saturation, u),
            temperature: self.temperature.mix(&to.temperature, u),
            tint: self.tint.mix(&to.tint, u),
            shadows: self.shadows.mix(&to.shadows, u),
            highlights: self.highlights.mix(&to.highlights, u),
            vibrance: self.vibrance.mix(&to.vibrance, u),
            hue: self.hue.mix(&to.hue, u),
            vignette: self.vignette.mix(&to.vignette, u),
            sharpen: self.sharpen.mix(&to.sharpen, u),
            lift: self.lift.mix(&to.lift, u),
            gamma: self.gamma.mix(&to.gamma, u),
            gain: self.gain.mix(&to.gain, u),
            curves: std::array::from_fn(|i| self.curves[i].mix(&to.curves[i], u)),
            // Not of the colour: a keyframe has none.
            lut: None,
            key: None,
            mask: None,
            blur: 0.0,
            mosaic: 0.0,
            area: [0.0; 4],
            matte: false,
        }
        .into()
    }
}

/// The value `offset` after the clip's start. None without keyframes.
fn value_at<V: Mix>(keys: &[Keyframe<V>], offset: Time) -> Option<V> {
    let (before, after) = keys.split_at(keys.partition_point(|k| k.at <= offset));
    let (Some(a), Some(b)) = (before.last(), after.first()) else {
        return before.last().or(after.first()).map(|k| k.value.clone());
    };
    let u = ((offset - a.at) as f64 / (b.at - a.at) as f64) as f32;
    let u = match a.ease {
        Ease::Linear => u,
        Ease::Smooth => u * u * (3.0 - 2.0 * u),
        Ease::Hold => 0.0,
    };
    Some(a.value.mix(&b.value, u))
}

fn position<V>(keys: &[Keyframe<V>], at: Time, half: Time) -> Option<usize> {
    keys.iter().position(|k| (k.at - at).abs() <= half)
}

/// Sets the value of the keyframe within `half` of `at`, a new one if there is none.
fn put<V>(keys: &mut Vec<Keyframe<V>>, at: Time, half: Time, value: V) {
    if let Some(k) = position(keys, at, half).and_then(|i| keys.get_mut(i)) {
        k.value = value;
        return;
    }
    let i = keys.partition_point(|k| k.at < at);
    let ease = keys[..i].last().map_or(Ease::Linear, |k| k.ease);
    keys.insert(i, Keyframe { at, value, ease });
}

/// Removes the keyframe within `half` of `at`. The last one gives back its value, which stays behind.
fn take<V>(keys: &mut Vec<Keyframe<V>>, at: Time, half: Time) -> Option<V> {
    let key = keys.remove(position(keys, at, half)?);
    keys.is_empty().then_some(key.value)
}

/// Never past what a file may hold. Of two that come to one time the first stays.
fn move_all<V>(keys: &mut Vec<Keyframe<V>>, place: &impl Fn(i128) -> i128) {
    const LAST: i128 = TIMELINE_LIMIT as i128 - 1;
    for k in &mut *keys {
        k.at = place(k.at.into()).clamp(-LAST, LAST) as Time;
    }
    keys.dedup_by_key(|k| k.at);
}

/// Whether a file may hold these keyframes.
pub(crate) fn sound<V>(keys: &[Keyframe<V>], good: impl Fn(&V) -> bool) -> bool {
    keys.iter()
        .all(|k| (-TIMELINE_LIMIT..TIMELINE_LIMIT).contains(&k.at) && good(&k.value))
        && keys.is_sorted_by(|a, b| a.at < b.at)
}

impl Clip {
    /// The transform `offset` after the clip's start.
    pub fn transform_at(&self, offset: Time) -> Transform {
        value_at(&self.keys, offset).unwrap_or(self.transform)
    }

    pub fn opacity_at(&self, offset: Time) -> f32 {
        // Between keyframes the mix of two can land a rounding past them.
        value_at(&self.opacity_keys, offset).map_or(self.opacity, |v| v.clamp(0.0, 1.0))
    }

    pub fn volume_at(&self, offset: Time) -> f32 {
        value_at(&self.volume_keys, offset).map_or(self.volume, |v| v.clamp(0.0, MAX_CLIP_VOLUME))
    }

    pub fn look_at(&self, offset: Time) -> Shared<Look> {
        match value_at(&self.look_keys, offset) {
            Some(colour) => self.look.coloured(&colour).clamped().into(),
            None => self.look.clone(),
        }
    }

    /// The time after the clip's start and the ease of every keyframe.
    pub fn keyframes(&self, of: Keyed) -> Vec<(Time, Ease)> {
        fn listed<V>(keys: &[Keyframe<V>]) -> Vec<(Time, Ease)> {
            keys.iter().map(|k| (k.at, k.ease)).collect()
        }
        match of {
            Keyed::Transform => listed(&self.keys),
            Keyed::Opacity => listed(&self.opacity_keys),
            Keyed::Colour => listed(&self.look_keys),
            Keyed::Volume => listed(&self.volume_keys),
        }
    }

    /// Moves every keyframe to where `place` says.
    pub(crate) fn move_keys(&mut self, place: impl Fn(i128) -> i128) {
        move_all(&mut self.keys, &place);
        move_all(&mut self.opacity_keys, &place);
        move_all(&mut self.look_keys, &place);
        move_all(&mut self.volume_keys, &place);
    }

    /// The memory its keyframes take, in bytes.
    pub(crate) fn keys_size(&self) -> usize {
        size_of_val(self.keys.as_slice())
            + size_of_val(self.opacity_keys.as_slice())
            + size_of_val(self.volume_keys.as_slice())
            + self.look_keys.len() * (size_of::<Keyframe<Shared<Look>>>() + size_of::<Look>())
    }
}

impl Project {
    /// `at` on the timeline as time after the start of `clip`, and how near a keyframe is there: half a frame.
    fn key_time(&self, clip: u32, t: Time) -> Option<(Time, Time)> {
        Some((t - self.clip(clip)?.start, self.rate.frame_time(1) / 2))
    }

    /// Whether there is a keyframe at timeline time `t`, within half a frame.
    pub fn key_at(&self, clip: u32, t: Time, of: Keyed) -> bool {
        let Some((c, (at, half))) = self.clip(clip).zip(self.key_time(clip, t)) else {
            return false;
        };
        c.keyframes(of).iter().any(|k| (k.0 - at).abs() <= half)
    }

    /// Adds a keyframe at timeline time `t` with the value there.
    pub fn add_key(&mut self, clip: u32, t: Time, of: Keyed) {
        let Some((at, half)) = self.key_time(clip, t) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        match of {
            Keyed::Transform => {
                let value = c.transform_at(at).clamped();
                put(&mut c.keys, at, half, value);
            }
            Keyed::Opacity => {
                let value = c.opacity_at(at);
                put(&mut c.opacity_keys, at, half, value);
            }
            Keyed::Colour => {
                let value = c.look_at(at).colour().into();
                put(&mut c.look_keys, at, half, value);
            }
            Keyed::Volume => {
                let value = c.volume_at(at);
                put(&mut c.volume_keys, at, half, value);
            }
        }
    }

    /// Sets the transform at timeline time `t`, adding a keyframe there if there is none.
    pub fn set_key(&mut self, clip: u32, t: Time, transform: Transform) {
        let Some((at, half)) = self.key_time(clip, t) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        put(&mut c.keys, at, half, transform.clamped());
    }

    /// Moves the picture as seen at `t`: an animated one gets a keyframe there, a still one is just moved.
    pub fn place_at(&mut self, clip: u32, t: Time, transform: Transform) {
        match self.clip(clip) {
            Some(c) if !c.keys.is_empty() => self.set_key(clip, t, transform),
            _ => self.set_transform(clip, transform),
        }
    }

    /// The opacity as seen at `t`, like [`Self::place_at`].
    pub fn set_opacity(&mut self, clip: u32, t: Time, opacity: f32) {
        let Some((at, half)) = self.key_time(clip, t) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        let opacity = within(opacity, 1.0, 0.0, 1.0);
        if c.opacity_keys.is_empty() {
            c.opacity = opacity;
        } else {
            put(&mut c.opacity_keys, at, half, opacity);
        }
    }

    /// The volume as heard at `t`, like [`Self::place_at`].
    pub fn set_volume(&mut self, clip: u32, t: Time, volume: f32) {
        let Some((at, half)) = self.key_time(clip, t) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        let volume = within(volume, 1.0, 0.0, MAX_CLIP_VOLUME);
        if c.volume_keys.is_empty() {
            c.volume = volume;
        } else {
            put(&mut c.volume_keys, at, half, volume);
        }
    }

    /// The look as seen at `t`, like [`Self::place_at`]. What is not of the colour holds for the whole clip, and a
    /// change of that alone makes no keyframe.
    pub fn set_look_at(&mut self, clip: u32, t: Time, look: Look) {
        let Some((at, half)) = self.key_time(clip, t) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        let look = look.clamped();
        let colour = look.colour();
        if !c.look_keys.is_empty() && c.look_at(at).colour() != colour {
            put(&mut c.look_keys, at, half, colour.into());
        }
        c.look = look.into();
    }

    /// The keyframe the value is leaving at `t`: the last one at or before it, else the first.
    fn leaving(&self, clip: u32, t: Time, of: Keyed) -> Option<(usize, Ease)> {
        let (at, half) = self.key_time(clip, t)?;
        let keys = self.clip(clip)?.keyframes(of);
        let i = keys.partition_point(|k| k.0 <= at + half).saturating_sub(1);
        Some((i, keys.get(i)?.1))
    }

    pub fn ease_at(&self, clip: u32, t: Time, of: Keyed) -> Option<Ease> {
        self.leaving(clip, t, of).map(|k| k.1)
    }

    /// Sets how the value leaves the keyframe at `t`.
    pub fn set_ease(&mut self, clip: u32, t: Time, of: Keyed, ease: Ease) {
        let Some((i, _)) = self.leaving(clip, t, of) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        let there = match of {
            Keyed::Transform => c.keys.get_mut(i).map(|k| &mut k.ease),
            Keyed::Opacity => c.opacity_keys.get_mut(i).map(|k| &mut k.ease),
            Keyed::Colour => c.look_keys.get_mut(i).map(|k| &mut k.ease),
            Keyed::Volume => c.volume_keys.get_mut(i).map(|k| &mut k.ease),
        };
        if let Some(there) = there {
            *there = ease;
        }
    }

    /// Removes the keyframe at `t`. The last one leaves its value behind.
    pub fn remove_key(&mut self, clip: u32, t: Time, of: Keyed) {
        let Some((at, half)) = self.key_time(clip, t) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        match of {
            Keyed::Transform => {
                if let Some(last) = take(&mut c.keys, at, half) {
                    (c.transform, c.stabilized) = (last, false);
                }
            }
            Keyed::Opacity => {
                if let Some(last) = take(&mut c.opacity_keys, at, half) {
                    c.opacity = last;
                }
            }
            Keyed::Colour => {
                if let Some(last) = take(&mut c.look_keys, at, half) {
                    c.look = c.look.coloured(&last).into();
                }
            }
            Keyed::Volume => {
                if let Some(last) = take(&mut c.volume_keys, at, half) {
                    c.volume = last;
                }
            }
        }
    }

    /// Without keyframes, as the clip was before the first.
    pub fn clear_keys(&mut self, clip: u32, of: Keyed) {
        let Some(c) = self.clip_mut(clip) else { return };
        match of {
            Keyed::Transform => (c.keys, c.stabilized) = (Vec::new(), false),
            Keyed::Opacity => c.opacity_keys = Vec::new(),
            Keyed::Colour => c.look_keys = Vec::new(),
            Keyed::Volume => c.volume_keys = Vec::new(),
        }
    }

    /// Replaces the animation with `keys`, whose times are after the clip's start. Nothing replaces none.
    pub fn set_keys(&mut self, clip: u32, mut keys: Vec<Keyframe>) {
        let Some(c) = self.clip_mut(clip) else { return };
        if keys.is_empty() {
            return;
        }
        keys.sort_by_key(|k| k.at);
        keys.dedup_by_key(|k| k.at);
        for k in &mut keys {
            k.value = k.value.clamped();
        }
        (c.keys, c.stabilized) = (keys, false);
    }

    /// `set_keys` with keys that steady the footage of the clip.
    pub fn set_stabilized(&mut self, clip: u32, keys: Vec<Keyframe>) {
        let empty = keys.is_empty();
        self.set_keys(clip, keys);
        if let Some(c) = self.clip_mut(clip).filter(|_| !empty) {
            c.stabilized = true;
        }
    }
}

#[cfg(test)]
#[path = "tests/keyframe.rs"]
mod tests;
