//! What a clip looks like over time: speed, transitions, keyframes, fades and colour.
//! [`Project::layers`] is the one place that turns these into a frame, so preview and export agree.
use crate::compound::offset_of;
use crate::{Clip, Generated, Marker, Project, Rate, Time, Track, TrackKind, Transform, within};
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

/// How a picture appears over the first moment of its clip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Anim {
    #[default]
    None,
    Fade,
    /// Comes up from a little below.
    Rise,
    /// Grows into place.
    Pop,
    /// Uncovered from the left, like writing.
    Reveal,
}

/// How a picture mixes with those below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
}

/// Makes one colour see-through: green screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    pub color: [u8; 3],
    /// How far from the colour is still removed, 0 .. 1.
    pub tolerance: f32,
    /// Width of the half see-through edge, 0 .. 1.
    pub softness: f32,
}

impl Default for Key {
    fn default() -> Self {
        Self {
            color: [0, 177, 64],
            tolerance: 0.3,
            softness: 0.1,
        }
    }
}

/// Shows only a part of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    pub ellipse: bool,
    /// Fraction of the picture outside the shape: left, top, right, bottom.
    pub area: [f32; 4],
    /// Width of the soft edge as a fraction of the shorter side.
    pub feather: f32,
    /// Hides the inside instead.
    pub invert: bool,
}

impl Default for Mask {
    fn default() -> Self {
        Self {
            ellipse: false,
            area: [0.25; 4],
            feather: 0.0,
            invert: false,
        }
    }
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
    /// -1 .. 1: brighten or darken the dark or the bright parts, black and white staying.
    pub shadows: f32,
    pub highlights: f32,
    /// -1 .. 1: saturation that acts most on weak colours.
    pub vibrance: f32,
    /// -1 .. 1, half a turn of every colour either way.
    pub hue: f32,
    /// 0 .. 1: darkened corners.
    pub vignette: f32,
    /// A `.cube` file.
    #[serde(with = "crate::paths::option")]
    pub lut: Option<PathBuf>,
    /// Colour wheels, red green blue, -1 .. 1: shadows, midtones, highlights.
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
    /// All, red, green, blue: how far the curve is moved at 0, 25, 50, 75 and 100 %, -1 .. 1.
    pub curves: [[f32; 5]; 4],
    pub key: Option<Key>,
    pub mask: Option<Mask>,
    /// 0 .. 1, like the other two.
    pub blur: f32,
    pub mosaic: f32,
    pub sharpen: f32,
    /// Fraction of the picture left out of blur and mosaic: left, top, right, bottom.
    pub area: [f32; 4],
    /// Background removed: only the person the analysis found stays, see [`crate::Matte`].
    pub matte: bool,
}

/// Limits each crop side and each pair of opposite sides to 95%.
pub(crate) fn clamp_sides(sides: [f32; 4]) -> [f32; 4] {
    let s = sides.map(|c| if c.is_finite() { c.clamp(0.0, 0.95) } else { 0.0 });
    let pair = |a: f32, b: f32| if a + b > 0.95 { (a, 0.95 - a) } else { (a, b) };
    let ((left, right), (top, bottom)) = (pair(s[0], s[2]), pair(s[1], s[3]));
    [left, top, right, bottom]
}

impl Look {
    /// How far a curve moves `v`: a smooth line through its five offsets (Catmull-Rom).
    pub fn bend(points: &[f32; 5], v: f32) -> f32 {
        let x = v.clamp(0.0, 1.0) * 4.0;
        let i = (x as usize).min(3);
        let t = x - i as f32;
        let at = |i: isize| points[i.clamp(0, 4) as usize];
        let (a, b, c, d) = (
            at(i as isize - 1),
            at(i as isize),
            at(i as isize + 1),
            at(i as isize + 2),
        );
        b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
    }

    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            exposure: within(self.exposure, 0.0, -3.0, 3.0),
            contrast: within(self.contrast, 0.0, -1.0, 1.0),
            saturation: within(self.saturation, 0.0, -1.0, 1.0),
            temperature: within(self.temperature, 0.0, -1.0, 1.0),
            tint: within(self.tint, 0.0, -1.0, 1.0),
            shadows: within(self.shadows, 0.0, -1.0, 1.0),
            highlights: within(self.highlights, 0.0, -1.0, 1.0),
            vibrance: within(self.vibrance, 0.0, -1.0, 1.0),
            hue: within(self.hue, 0.0, -1.0, 1.0),
            vignette: within(self.vignette, 0.0, 0.0, 1.0),
            lut: self.lut,
            lift: self.lift.map(|v| within(v, 0.0, -1.0, 1.0)),
            gamma: self.gamma.map(|v| within(v, 0.0, -1.0, 1.0)),
            gain: self.gain.map(|v| within(v, 0.0, -1.0, 1.0)),
            curves: self.curves.map(|c| c.map(|v| within(v, 0.0, -1.0, 1.0))),
            key: self.key.map(|k| Key {
                tolerance: within(k.tolerance, 0.0, 0.0, 1.0),
                softness: within(k.softness, 0.0, 0.0, 1.0),
                ..k
            }),
            mask: self.mask.map(|m| Mask {
                area: clamp_sides(m.area),
                feather: within(m.feather, 0.0, 0.0, 0.5),
                ..m
            }),
            blur: within(self.blur, 0.0, 0.0, 1.0),
            mosaic: within(self.mosaic, 0.0, 0.0, 1.0),
            sharpen: within(self.sharpen, 0.0, 0.0, 1.0),
            area: clamp_sides(self.area),
            matte: self.matte,
        }
    }
}

/// The speeds of a clip that runs, in percent.
pub const SPEEDS: std::ops::RangeInclusive<i32> = 10..=800;

/// 0 is a freeze frame, negative plays backwards.
pub(crate) fn clamp_speed(percent: i32) -> i32 {
    percent.signum() * percent.saturating_abs().clamp(*SPEEDS.start(), *SPEEDS.end())
}

pub(crate) fn normal_speed() -> i32 {
    100
}

fn scaled(t: Time, numerator: i32, denominator: i32) -> Time {
    (t as i128 * numerator as i128 / denominator as i128).clamp(Time::MIN as i128, Time::MAX as i128) as Time
}

/// The speed that takes the same time over the same source, as a fraction: halving an odd sum would round down and
/// use more source than there is.
fn pace(speed: i32, ramp: Option<i32>) -> (i32, i32) {
    ramp.map_or((100, speed.abs()), |end| (200, speed + end))
}

/// The span and the speeds of `clips` as one clip from source time 0. None when they are not on one line, as when a
/// ramp ends where another begins.
fn speed_line<'a>(clips: impl Iterator<Item = &'a Clip> + Clone, frame: Time) -> Option<Clip> {
    let (first, last) = (
        clips.clone().min_by_key(|c| c.start)?,
        clips.clone().max_by_key(|c| c.end())?,
    );
    let mut line = Clip::new(0, 0, 0, 0, first.start, last.end() - first.start);
    let end = last.ramp.unwrap_or(last.speed);
    (line.speed, line.ramp) = (first.speed, (first.speed != end).then_some(end));
    let off = clips
        .clone()
        .map(|c| off_line(c, frame))
        .max()?
        .max(off_line(&line, frame));
    let near = |t: Time, speed: i32| (line.speed_at(t - line.start) - speed).abs() <= off;
    let mut clips = clips;
    let on = clips.all(|c| near(c.start, c.speed) && near(c.end(), c.ramp.unwrap_or(c.speed)));
    (on && line.speed != 0).then_some(line)
}

/// How far a speed may be from the line of a ramp: speeds are whole percents, and clips begin and end on frames, over
/// which a short steep ramp changes by more than one.
fn off_line(c: &Clip, frame: Time) -> i32 {
    let steep = |end: i32| scaled(frame, (end - c.speed).abs(), 1) / c.duration.max(1);
    c.ramp.map_or(0, |end| 2 + steep(end) as i32)
}

/// How far into `now` that is played which `was` plays at `offset`, both of one source. Turned round or frozen, there is
/// no such moment, and it is as far along.
fn follow(was: &Clip, now: &Clip, offset: Time) -> Time {
    if was.speed.signum() * now.speed.signum() != 1 {
        return (offset as i128 * now.duration as i128 / was.duration.max(1) as i128) as Time;
    }
    offset_of(now, now.source_at(0) + was.source_at(offset) - was.source_at(0))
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
    /// Drops keyframes that take the shake out of the footage this clip shows. They hold one frame of it
    /// still at a time, so they fit nothing once the clip shows other footage, or shows it at another rate
    /// or the other way round.
    pub(crate) fn unsteady(&mut self) {
        if std::mem::take(&mut self.stabilized) {
            self.keys.clear();
        }
    }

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
            ramp: None,
            keep_pitch: false,
            enter: Anim::None,
            blend: Blend::Normal,
            transition: None,
            keys: Vec::new(),
            stabilized: false,
            look: Look::default(),
        }
    }

    /// How much of the source the clip shows, starting at `source_in`. Nothing when frozen.
    pub fn source_len(&self) -> Time {
        match self.ramp {
            Some(end) => scaled(self.duration, self.speed + end, 200),
            None => scaled(self.duration, self.speed.saturating_abs(), 100),
        }
    }

    /// The speed `offset` after the clip's start, rounded down so that a cut never needs more source.
    pub(crate) fn speed_at(&self, offset: Time) -> i32 {
        match self.ramp {
            Some(end) if self.duration > 0 => {
                let along = offset.clamp(0, self.duration) as i128;
                (self.speed as i128 + ((end - self.speed) as i128 * along).div_euclid(self.duration as i128)) as i32
            }
            _ => self.speed,
        }
    }

    /// The source time showing `offset` after the clip's start. Offsets outside the clip use the source
    /// around it, which is what a transition plays.
    pub fn source_at(&self, offset: Time) -> Time {
        if let Some(end) = self.ramp {
            let inside = offset.clamp(0, self.duration);
            // The area under the speed line, then straight on at the speed of the nearer end.
            let gained = (inside as i128 * inside as i128 * (end - self.speed) as i128
                / (200 * self.duration.max(1) as i128)) as Time;
            let beyond = if offset < 0 {
                scaled(offset, self.speed, 100)
            } else {
                scaled(offset - inside, end, 100)
            };
            return (self.source_in + scaled(inside, self.speed, 100) + gained + beyond).max(0);
        }
        let along = scaled(offset, self.speed.saturating_abs(), 100);
        match self.speed.signum() {
            1 => self.source_in.saturating_add(along).max(0),
            -1 => (self.source_in + self.source_len()).saturating_sub(along).max(0),
            _ => self.source_in,
        }
    }

    /// The source time to ask a file for, for the picture `offset` after the clip's start in a project of `rate`:
    /// half an output frame in, so that rounding in file time stamps cannot select the picture before. Preview,
    /// export and analysis must agree on it.
    pub fn picture_at(&self, offset: Time, rate: Rate) -> Time {
        let half = rate.frame_time(1) / 2;
        // After the speed scaling, or a fast clip would sample on the boundary between two source frames.
        match self.speed.signum() {
            1 => self.source_at(offset) + half,
            // Past the end, where a transition plays it, it goes on towards the start of the file.
            -1 => (self.source_at(offset) - half).max(if offset < self.duration { self.source_in } else { 0 }),
            _ => self.source_in + half,
        }
    }

    /// Whether it goes on where `before` ends, in the same recording at the same speed.
    fn continues(&self, before: &Clip) -> bool {
        let plays = |c: &Clip| (c.media, c.stream, c.speed, c.keep_pitch);
        before.end() == self.start
            && plays(before) == plays(self)
            && before.ramp.is_none()
            && self.ramp.is_none()
            && before.source_at(before.duration) == self.source_at(0)
    }

    /// A frozen clip has no sound; a reversed one is heard back to front.
    pub fn audible(&self) -> bool {
        self.speed != 0
    }

    /// Removes `delta` from the start; negative extends it.
    pub(crate) fn cut_start(&mut self, delta: Time) {
        if let Some(end) = self.ramp
            && delta < 0
        {
            let (speed, used) = self.stretched(end, -delta, true);
            (self.source_in, self.speed) = ((self.source_in - used).max(0), speed as i32);
        } else if self.ramp.is_some() {
            (self.source_in, self.speed) = (self.source_at(delta), self.speed_at(delta));
        } else if self.speed > 0 {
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
        if let Some(end) = self.ramp {
            self.ramp = Some(self.line(end, self.duration - delta) as i32);
        }
        self.duration -= delta;
        self.fit_ramps();
    }

    /// Cuts the clip at `t` and returns the right half, which still has its id and group.
    pub(crate) fn cut_at(&mut self, t: Time) -> Self {
        let length = t - self.start;
        let mut right = self.clone();
        right.fade_in = 0;
        right.transition = None;
        right.enter = Default::default();
        right.cut_start(length);
        self.fade_out = 0;
        self.cut_end(self.duration - length);
        right
    }

    /// Plays at another speed for `duration`. The source it starts at is up to the caller.
    fn run_at(&mut self, speed: i32, ramp: Option<i32>, duration: Time) {
        // Frozen, running the other way, or on a ramp, the footage no longer shakes as the keys undo:
        // a ramp spreads the source unevenly, so stretching the keys below no longer lines them up.
        if speed == 0 || (speed < 0) != (self.speed < 0) || ramp.is_some() || self.ramp.is_some() {
            self.unsteady();
        }
        // Keyframes follow the content.
        for k in &mut self.keys {
            k.at = (k.at as i128 * duration as i128 / self.duration as i128) as Time;
        }
        self.keys.dedup_by_key(|k| k.at);
        (self.speed, self.ramp, self.duration) = (speed, ramp, duration);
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

    /// The speed line of a ramped clip at `offset`, continued past both ends.
    fn line(&self, end: i32, offset: Time) -> i128 {
        self.speed as i128 + ((end - self.speed) as i128 * offset as i128).div_euclid(self.duration.max(1) as i128)
    }

    /// The speeds and the source used by a ramped clip lengthened by `by` at its start or its end.
    fn stretched(&self, end: i32, by: Time, at_start: bool) -> (i128, Time) {
        let (far, near) = if at_start {
            (self.line(end, -by), self.speed as i128)
        } else {
            (self.line(end, self.duration + by), end as i128)
        };
        (far, (by as i128 * (far + near) / 200).min(Time::MAX as i128) as Time)
    }

    /// The longest a ramped clip can grow on one side: the speed stays in range and the source lasts.
    fn ramp_room(&self, end: i32, spare: Time, at_start: bool) -> Time {
        let (mut low, mut high) = (0, ENDLESS);
        while low < high {
            let by = low + (high - low + 1) / 2;
            let (speed, used) = self.stretched(end, by, at_start);
            if i32::try_from(speed).is_ok_and(|s| SPEEDS.contains(&s)) && used <= spare {
                low = by;
            } else {
                high = by - 1;
            }
        }
        low
    }

    /// How far the start can move earlier before the source runs out.
    pub(crate) fn head_room(&self, source: Time) -> Time {
        if let Some(end) = self.ramp {
            return self.ramp_room(end, self.source_in, true);
        }
        match self.speed.signum() {
            1 => scaled(self.source_in, 100, self.speed).max(0),
            -1 => scaled(source - self.source_in - self.source_len(), 100, -self.speed).max(0),
            _ => ENDLESS,
        }
    }

    /// How far the end can move later before the source runs out.
    pub(crate) fn tail_room(&self, source: Time) -> Time {
        if let Some(end) = self.ramp {
            return self.ramp_room(end, (source - self.source_in - self.source_len()).max(0), false);
        }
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
    pub blend: Blend,
}

/// How the sound of one clip crosses over into the next.
#[derive(Clone, Copy)]
struct Cross {
    length: Time,
    /// Both play the same recording at the same place, as after a cut in the middle of it.
    same: bool,
}

impl Cross {
    fn between(a: &Clip, b: &Clip) -> Option<Self> {
        let transition = b.transition.filter(|_| a.end() == b.start)?;
        Some(Self {
            length: transition.duration.min(b.duration),
            same: b.continues(a),
        })
    }

    /// The level `along` after silence. Two different sounds add up to an even loudness, one with itself to itself.
    fn level(self, along: Time) -> f32 {
        let part = ramp(along, self.length);
        if self.same { part } else { part.sqrt() }
    }
}

/// A clip as it is heard, with the transitions on both sides of it.
pub struct Heard<'a> {
    pub clip: &'a Clip,
    /// Past the end of the clip where it plays on under the transition into the next one.
    pub end: Time,
    /// The clip whose sound goes on in this one without a break.
    pub follows: Option<&'a Clip>,
    into: Option<Cross>,
    out: Option<Cross>,
}

impl Heard<'_> {
    /// Volume with fades and transitions applied, at timeline time `t`.
    pub fn gain(&self, t: Time) -> f32 {
        let c = self.clip;
        let rise = self.into.map_or(1.0, |cross| cross.level(t - c.start));
        // A transition out of the clip replaces its fade out, as for the picture.
        let fall = match self.out {
            Some(cross) => cross.level(self.end - t),
            None => ramp(c.end() - t, c.fade_out),
        };
        c.volume * ramp(t - c.start, c.fade_in) * rise * fall
    }
}

impl Track {
    /// The clips heard in `from..to`, in order, and maybe one that ended before.
    pub fn heard(&self, from: Time, to: Time) -> impl Iterator<Item = Heard<'_>> {
        let last = self.clips.partition_point(|c| c.start < to);
        // The one before may play on under a transition.
        let first = self.clips.partition_point(|c| c.end() <= from).saturating_sub(1);
        (first..last).map(|i| {
            let clip = &self.clips[i];
            let previous = i.checked_sub(1).map(|j| &self.clips[j]);
            let into = previous.and_then(|p| Cross::between(p, clip));
            let out = self.clips.get(i + 1).and_then(|n| Cross::between(clip, n));
            Heard {
                clip,
                end: clip.end() + out.map_or(0, |cross| cross.length),
                follows: previous.filter(|p| into.is_none() && clip.continues(p)),
                into,
                out,
            }
        })
    }
}

/// How long an entrance takes.
const ENTRANCE: Time = crate::SECOND / 2;

/// The entrance of a clip, `offset` after its start.
fn enter(anim: Anim, offset: Time, mut transform: Transform, mut opacity: f32) -> (Transform, f32) {
    let length = if anim == Anim::Reveal { ENTRANCE * 2 } else { ENTRANCE };
    let u = ramp(offset, length);
    if anim == Anim::None || u >= 1.0 {
        return (transform, opacity);
    }
    // Quick at first, settling at the end.
    let eased = 1.0 - (1.0 - u) * (1.0 - u);
    match anim {
        Anim::None => {}
        Anim::Fade => opacity *= u,
        Anim::Rise => (transform.y, opacity) = (transform.y + 0.08 * (1.0 - eased), opacity * u),
        Anim::Pop => (transform.scale, opacity) = (transform.scale * (0.6 + 0.4 * eased), opacity * u),
        Anim::Reveal => transform = transform.uncovered(u),
    }
    (transform, opacity)
}

impl Transform {
    /// The first `part` of the picture, from the left: a wipe under way.
    fn uncovered(mut self, part: f32) -> Self {
        let [left, _, right, _] = self.crop;
        self.crop[2] = 1.0 - (left + (1.0 - left - right) * part);
        self
    }
}

impl Project {
    /// The moment of a sequence nested in this project that a [`Layer`] of it shows: `source` aims half a frame in,
    /// and so do the layers of the sequence.
    pub fn sequence_time(&self, source: Time) -> Time {
        (source - self.rate.frame_time(1) / 2).max(0)
    }

    /// Every picture at `t`, bottom first.
    pub fn layers(&self, t: Time) -> Vec<Layer<'_>> {
        let layer = |clip: &'_ Clip, opacity| {
            let offset = t - clip.start;
            let source = clip.picture_at(offset, self.rate);
            let (transform, opacity) = enter(clip.enter, offset, clip.transform_at(offset), opacity);
            (source, transform, opacity)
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
                blend: clip.blend,
            });
        };
        for track in self.shown_tracks() {
            let Some(i) = track.index_at(t) else {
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
                TransitionKind::Wipe => transform = transform.uncovered(progress),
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

    pub fn set_blend(&mut self, clip: u32, blend: Blend) {
        if let Some(c) = self.clip_mut(clip) {
            c.blend = blend;
        }
    }

    pub fn set_enter(&mut self, clip: u32, anim: Anim) {
        if let Some(c) = self.clip_mut(clip) {
            c.enter = anim;
        }
    }

    /// The sounds that start with the clip get it too, so that they cross over along with the picture.
    pub fn set_transition(&mut self, clip: u32, transition: Option<Transition>) {
        let Some((group, start)) = self.clip_mut(clip).map(|c| (c.group, c.start)) else {
            return;
        };
        let tracks = self.tracks.iter().filter(|t| t.kind == TrackKind::Audio);
        let sounds = tracks
            .flat_map(|t| &t.clips)
            .filter(|c| c.group == group && c.start == start);
        let ids: Vec<u32> = sounds.map(|c| c.id).chain([clip]).collect();
        for id in ids {
            if let Some(c) = self.clip_mut(id) {
                c.transition = transition.filter(|t| t.duration > 0);
                c.fit_ramps();
            }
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
            c.stabilized = false;
        }
    }

    /// Gives the picture of `clip` the place, movement, entrance and blend mode that `from` has.
    pub fn copy_picture(&mut self, from: u32, clip: u32) {
        let Some((from, to)) = self.clip(from).cloned().zip(self.clip(clip)) else {
            return;
        };
        // An adjustment layer has no picture: its position is that of its blur.
        let adjusts = |m: &crate::Media| matches!(m.generated, Some(Generated::Adjustment));
        if from.id == clip || self.media(to.media).is_some_and(adjusts) {
            return;
        }
        if let Some(c) = self.clip_mut(clip) {
            (c.transform, c.enter, c.blend) = (from.transform, from.enter, from.blend);
            // Keys that undo the shake of one film would shake another.
            c.keys = if from.stabilized { Vec::new() } else { from.keys };
            c.stabilized = false;
        }
    }

    /// Gives `clip` the colour that `from` has. What hides or cuts out a part of its own picture stays: a blur over a
    /// face must not go because another clip has none.
    pub fn copy_look(&mut self, from: u32, clip: u32) {
        let Some(from) = self.clip(from).map(|c| c.look.clone()) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        c.look = Look {
            blur: c.look.blur,
            mosaic: c.look.mosaic,
            area: c.look.area,
            matte: c.look.matte,
            ..from
        };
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
            k.transform = k.transform.clamped();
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

    /// Puts the blur and mosaic area of an adjustment layer around `centre` at `size`, both fractions of the
    /// canvas, as they are to show at `t`. A tracked area keeps its path.
    // shortcut: the size cannot pass the size slider's factor, raise the factor there when it is in the way.
    pub fn place_area(&mut self, clip: u32, t: Time, centre: [f32; 2], size: [f32; 2]) {
        let Some(c) = self.clip_mut(clip) else { return };
        // The area goes to the middle of the canvas and its offset into the position, at every keyframe, so
        // that nothing moves at any other time.
        let [l, top, r, b] = c.look.area;
        let shift = [(l - r) / 2.0, (top - b) / 2.0];
        for t in std::iter::once(&mut c.transform).chain(c.keys.iter_mut().map(|k| &mut k.transform)) {
            (t.x, t.y) = (t.x + shift[0], t.y + shift[1]);
        }
        let mut now = c.transform_at(t - c.start);
        let [x, y] = size.map(|s| ((1.0 - s / now.scale) / 2.0).clamp(0.0, 0.475));
        c.look.area = [x, y, x, y];
        (now.x, now.y) = (centre[0] - 0.5, centre[1] - 0.5);
        self.place_at(clip, t, now);
    }

    /// The size and rotation of the blur and mosaic area of an adjustment layer. They hold at every
    /// keyframe, so that a tracked area keeps its path.
    pub fn set_area_shape(&mut self, clip: u32, scale: f32, rotate: f32) {
        let Some(c) = self.clip_mut(clip) else { return };
        for t in std::iter::once(&mut c.transform).chain(c.keys.iter_mut().map(|k| &mut k.transform)) {
            *t = Transform { scale, rotate, ..*t }.clamped();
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
    /// markers over a picture whose speed changes keep their place in it. Not for a speed that leaves a clip less
    /// than one frame.
    pub fn set_speed(&mut self, group: u32, percent: i32) -> bool {
        self.retime(group, clamp_speed(percent), None)
    }

    /// Freezes a group on the picture it shows at timeline time `at`, or on its first one when `at` is outside
    /// it, as other editors freeze the frame under the playhead.
    pub fn freeze(&mut self, group: u32, at: Time) -> bool {
        let frame = self.rate.frame_time(1);
        let held: Vec<(u32, Time)> = self
            .open_group(group)
            .filter(|c| c.speed != 0 && c.contains(at))
            .map(|c| {
                let last = (self.source_length(c.media) - frame).max(0);
                let shown = c.source_at(at - c.start);
                // Backwards, the frame on the screen is the one that ends there, as in `layers`.
                let shown = if c.speed < 0 {
                    (shown - frame).max(c.source_in)
                } else {
                    shown
                };
                (c.id, shown.min(last))
            })
            .collect();
        if !self.set_speed(group, 0) {
            return false;
        }
        for (id, source) in held {
            if let Some(c) = self.clip_mut(id) {
                c.source_in = source;
            }
        }
        true
    }

    /// Like `set_speed`, with the speed changing evenly from `from` percent to `to` percent.
    pub fn set_ramp(&mut self, group: u32, from: i32, to: i32) -> bool {
        let [from, to] = [from, to].map(|s| s.clamp(*SPEEDS.start(), *SPEEDS.end()));
        self.retime(group, from, (from != to).then_some(to))
    }

    /// Whether the sound of a group keeps its pitch at another speed.
    pub fn set_keep_pitch(&mut self, group: u32, keep: bool) {
        for c in self.open_clips_where(move |c| c.group == group) {
            c.keep_pitch = keep;
        }
    }

    fn retime(&mut self, group: u32, speed: i32, ramp: Option<i32>) -> bool {
        // The slowest speed is ten times as long: a project of years, which no recording makes, could be
        // pushed past the times a file can hold.
        if self.reach() > crate::subtitle::CUE_LIMIT / 16 {
            return false;
        }
        let (num, den) = pace(speed, ramp);
        let moves = |p: &Project, c: &Clip| p.has_speed(c) && (c.speed, c.ramp) != (speed, ramp);
        // A clip is never shorter than a frame: one with less to show would use footage that was cut away.
        let vanishes = |c: &Clip| {
            let span = match c.speed {
                0 => self.source_length(c.media) - c.source_in,
                _ => c.source_len(),
            };
            speed != 0 && moves(self, c) && self.rate.frame_at(scaled(span, num, den)) < 1
        };
        if self.open_group(group).any(vanishes) {
            return false;
        }
        let mut units = self.in_step(group);
        // Latest first, so that moving what follows one does not move those still to go.
        units.sort_by_key(|u| std::cmp::Reverse(u.iter().map(|c| c.start).min()));
        let units: Vec<Vec<u32>> = units.iter().map(|u| u.iter().map(|c| c.id).collect()).collect();
        let mut changed = false;
        for ids in units {
            let unit: Vec<Clip> = ids.iter().filter_map(|&id| self.clip(id).cloned()).collect();
            // A member may have only a part of the ramp asked for, and then there is nothing to do.
            let there =
                speed_line(unit.iter(), self.rate.frame_time(1)).is_some_and(|l| (l.speed, l.ramp) == (speed, ramp));
            if there || !unit.iter().any(|c| moves(self, c)) {
                continue;
            }
            changed = true;
            let sized: Vec<(Clip, Time)> = unit.iter().map(|c| (c.clone(), c.source_len())).collect();
            match self.retimed_together(&sized, speed, ramp) {
                Some(together) => *self = together,
                None => self.retime_apart(group, &ids, speed, ramp),
            }
        }
        changed
    }

    /// Retimes each of the members `ids` where it is, those that start together as one.
    fn retime_apart(&mut self, group: u32, ids: &[u32], speed: i32, ramp: Option<i32>) {
        let (num, den) = pace(speed, ramp);
        let rate = self.rate;
        let frame = rate.frame_time(1);
        let moves = |c: &Clip| ids.contains(&c.id) && (c.speed, c.ramp) != (speed, ramp);
        let mut starts: Vec<Time> = self.open_group(group).filter(|c| moves(c)).map(|c| c.start).collect();
        starts.sort_unstable_by_key(|&s| std::cmp::Reverse(s));
        starts.dedup();
        for &start in &starts {
            // A sound on its own, such as music, does not carry the words.
            let lowest = self.lowest_picture(|c| c.group == group && c.start == start);
            let sources: Vec<(u32, Time)> = self
                .open_group(group)
                .filter(|c| c.start == start && moves(c))
                .map(|c| (c.id, self.source_length(c.media)))
                .collect();
            let (mut first_end, mut last_end, mut grow) = (Time::MAX, 0, Time::MIN);
            let mut retimed: Vec<(Clip, Clip)> = Vec::new();
            for (id, source) in sources {
                let c = self.clip_mut(id).unwrap();
                let was = c.clone();
                // A fast clip may end a frame past its file, which a slow one would show for long.
                let (old, span) = (c.duration, c.source_len().min(source - c.source_in));
                (first_end, last_end) = (first_end.min(c.end()), last_end.max(c.end()));
                let duration = if speed == 0 {
                    // The picture at the start of the clip is the one that stays.
                    if c.speed < 0 {
                        c.source_in += (span - frame).max(0);
                    }
                    old
                } else if c.speed == 0 {
                    old.min(rate.whole_frames(scaled(source - c.source_in, num, den)))
                } else {
                    rate.whole_frames(scaled(span, num, den))
                };
                c.run_at(speed, ramp, duration);
                grow = grow.max(duration - old);
                retimed.push((was, c.clone()));
            }
            let longest = retimed.iter().max_by_key(|(was, _)| was.duration);
            // The one that grows most makes the room. When all shrink, what follows comes up to the last end.
            if grow < 0 {
                grow = retimed.iter().map(|(_, c)| c.end()).max().unwrap_or(last_end) - last_end;
            }
            let of_picture = |r: &&(Clip, Clip)| lowest.is_some() && self.track_index(r.0.id) == lowest;
            let picture = retimed.iter().find(of_picture).or(longest);
            let inside = |t: Time| match (picture, longest) {
                (Some((was, c)), _) if t <= was.end() => start + follow(was, c, t - start),
                // Past the picture, over the rest of a longer sound.
                (Some((_, picture)), Some((was, c))) => (start + follow(was, c, t - start)).max(picture.end()),
                _ => t,
            };
            self.make_room(ids, (start, first_end, last_end), grow, lowest, inside, |_| ());
        }
    }

    /// Whether a clip has a speed and a source to scale: a title or an adjustment linked to one is a still.
    fn has_speed(&self, c: &Clip) -> bool {
        self.media(c.media)
            .is_none_or(|m| !m.is_still() && !matches!(m.generated, Some(Generated::Title(_) | Generated::Adjustment)))
    }

    /// Moves what follows the clips `ids`, which were at `from .. to` and end `grow` later: when that is later,
    /// everything from `first_end` on, where the first of them ended. `put` lays them where they go. Subtitles and
    /// markers over them go where `inside` says.
    fn make_room(
        &mut self,
        ids: &[u32],
        (from, first_end, to): (Time, Time, Time),
        grow: Time,
        lowest: Option<usize>,
        inside: impl Fn(Time) -> Time,
        put: impl FnOnce(&mut Self),
    ) {
        // Only the clips move here; subtitles and markers are placed below.
        let (cues, markers) = (
            std::mem::take(&mut self.subtitles).into_inner(),
            std::mem::take(&mut self.markers).into_inner(),
        );
        let edge = if grow > 0 { first_end } else { to };
        let along = self.carried(edge, ids);
        let (until, next) = self.staying(lowest, from, edge, &along);
        let mut moved = grow;
        if grow > 0 {
            self.open_gap(first_end, grow, &along);
        }
        put(self);
        if grow < 0 {
            moved = -self.close_gap(to + grow, to, lowest, &along);
        }
        let place = |t: Time| {
            if t >= to {
                t + moved
            } else if lowest.is_some() && t > from {
                inside(t)
            } else {
                t.min(to + moved)
            }
        };
        // Those over a picture that stays under the retimed one stay with it, and so do later ones when no
        // other picture follows.
        let place = |t: Time| {
            if t < until || next.is_none() && until >= to {
                t
            } else {
                place(t).max(until)
            }
        };
        self.markers = markers.into_iter().map(|m| Marker { at: place(m.at), ..m }).collect();
        self.markers.dedup_by_key(|m| m.at);
        self.subtitles = cues
            .into_iter()
            .map(|mut c| {
                c.remap(place);
                c
            })
            .filter(|c| c.duration > 0)
            .collect();
    }

    /// The open members of a group that have a speed, in sets that play in step: those that start together, for
    /// what follows makes room for them once, or touch and have the same speed wherever both play.
    fn in_step(&self, group: u32) -> Vec<Vec<&Clip>> {
        let frame = self.rate.frame_time(1);
        let mut units: Vec<Vec<&Clip>> = Vec::new();
        for c in self.open_group(group).filter(|c| self.has_speed(c)) {
            let with = |o: &&Clip| {
                let (from, to) = (c.start.max(o.start), c.end().min(o.end()));
                let off = off_line(c, frame).max(off_line(o, frame));
                let even = |t: Time| (c.speed_at(t - c.start) - o.speed_at(t - o.start)).abs() <= off;
                c.start == o.start && (c.speed == 0) == (o.speed == 0) || from <= to && even(from) && even(to)
            };
            let (joined, apart): (Vec<_>, Vec<_>) = units.into_iter().partition(|u| u.iter().any(with));
            units = apart;
            units.push(joined.into_iter().flatten().chain([c]).collect());
        }
        units
    }

    /// The speed at the start of `clip` and what plays in step with it, and the one at the end if that is another. A
    /// member that starts late or ends early on a ramp has only a part of it.
    pub fn group_speed(&self, clip: &Clip) -> (i32, Option<i32>) {
        let units = self.in_step(clip.group);
        let unit = units.iter().find(|u| u.iter().any(|c| c.id == clip.id));
        let line = unit.and_then(|u| speed_line(u.iter().copied(), self.rate.frame_time(1)));
        line.map_or((clip.speed, clip.ramp), |l| (l.speed, l.ramp))
    }

    /// The project with `members` cut at each of `times`, and what they are then, each with how much source it had there.
    fn cut_members(&self, members: &[Clip], times: &[Time]) -> (Self, Vec<(Clip, Time)>) {
        let mut cut = self.clone();
        let mut pieces = Vec::new();
        for c in members {
            let mut left = c.clone();
            let mut mine = Vec::new();
            for &t in times.iter().filter(|&&t| c.start < t && t < c.end()) {
                let mut right = left.cut_at(t);
                right.id = cut.id();
                mine.push(std::mem::replace(&mut left, right));
            }
            mine.push(left);
            if c.speed > 0 {
                // Each cut of a ramp rounds its speeds, and the next one would start from there.
                for m in &mut mine {
                    m.source_in = c.source_at(m.start - c.start);
                }
            }
            if let Some(n) = self.track_index(c.id) {
                let clips = &mut cut.tracks[n].clips;
                clips.retain(|o| o.id != c.id);
                clips.extend(mine.iter().cloned());
                clips.sort_by_key(|c| c.start);
            }
            pieces.extend(mine.into_iter().map(|m| {
                let [from, to] = [m.start, m.end()].map(|t| c.source_at(t - c.start));
                (m, (to - from).abs())
            }));
        }
        (cut, pieces)
    }

    /// `retime` as a result for `members` in step whose spans differ: how much later one starts than the first scales
    /// with them, and each has its part of one ramp. The first one stays, unless another would run into the clip
    /// before it: then all are as much later. A clip between two of them moves with the later one. Speeds are whole
    /// percents, so where a ramp over a longer one would be a frame out, it is cut where the others start or end.
    /// None, and each is retimed where it is, when that keeps them in sync too, when they are not in sync now, or
    /// when a clip between them has no room. Each member comes with how much source it has, which the whole percents of
    /// a piece of a ramp cannot say.
    fn retimed_together(&self, members: &[(Clip, Time)], speed: i32, ramp: Option<i32>) -> Option<Self> {
        let (members, source_lens): (Vec<Clip>, Vec<Time>) = members.iter().cloned().unzip();
        let (from, to) = (
            members.iter().map(|c| c.start).min()?,
            members.iter().map(Clip::end).max()?,
        );
        let backwards = members.first()?.speed < 0;
        if speed == 0 || members.iter().any(|c| c.speed == 0 || (c.speed < 0) != backwards) {
            return None;
        }
        // Turned round, those that end apart start apart. On a ramp, they are at different speeds at one moment.
        let turned = backwards != (speed < 0);
        let whole = |c: &Clip| c.start == from && (!turned && ramp.is_none() || c.end() == to);
        if members.iter().all(whole) {
            return None;
        }
        let (rate, frame) = (self.rate, self.rate.frame_time(1));
        let mut times: Vec<Time> = members.iter().flat_map(|c| [c.start, c.end()]).collect();
        times.sort_unstable();
        times.dedup();
        // The stretches between them in the order they will play, each with a clip that plays there and how much.
        let mut stretches = Vec::new();
        for &[a, b] in times.array_windows() {
            let played = |c: &Clip| match members.iter().zip(&source_lens).find(|(m, _)| m.id == c.id) {
                Some((m, &length)) if (m.start, m.end()) == (a, b) => length,
                _ => (c.source_at(b - c.start) - c.source_at(a - c.start)).abs(),
            };
            let mut there = members.iter().filter(|c| c.start <= a && b <= c.end());
            let c = there.next()?;
            let length = played(c);
            // Whole percents and frames put those on one ramp a little apart.
            let near = length / 100 + scaled(frame, c.speed_at(a - c.start).abs(), 100);
            if there.any(|o| (played(o) - length).abs() > near) {
                return None;
            }
            stretches.push((a, c, length));
        }
        // The other way round, what was heard last comes first.
        if turned {
            stretches.reverse();
        }
        let total = stretches.iter().map(|s| s.2).sum();
        let (num, den) = pace(speed, ramp);
        let mut line = Clip::new(0, 0, 0, 0, 0, scaled(total, num, den).max(1));
        (line.speed, line.ramp) = (speed.abs(), ramp);
        let nearest = |source: Time| {
            let (at, length) = (offset_of(&line, source) as i128, line.duration as i128);
            let gain = (ramp.unwrap_or(line.speed) - line.speed) as i128;
            line.speed + (gain * at * 2 + length).div_euclid(length * 2) as i32
        };
        // The same stretches as they will be, from source time 0 of the whole, and the nearest frames to where they
        // meet: what plays at a moment stays, and what is cut away is still not seen.
        let (mut new, mut frames): (Vec<Clip>, Vec<Time>) = (Vec::new(), vec![0]);
        let (mut start, mut played, mut a) = (0, 0, line.speed);
        for &(_, _, length) in &stretches {
            let b = nearest(played + length);
            let mut c = Clip::new(0, 0, 0, 0, start, scaled(length, 200, a + b));
            (c.source_in, c.speed, c.ramp) = (played, a, (a != b).then_some(b));
            (start, played, a) = (c.end(), played + length, b);
            frames.push(rate.snap(start).max(frames.last()? + frame));
            new.push(c);
        }
        let mut placed = Vec::new();
        for (old, &length) in members.iter().zip(&source_lens) {
            let within = |s: &(Time, &Clip, Time)| old.start <= s.0 && s.0 < old.end();
            let (i, n) = (stretches.iter().position(within)?, stretches.iter().rposition(within)?);
            let (first, last, at) = (&new[i], &new[n], frames[i]);
            let late = first.source_at(at - first.start) - first.source_in;
            let end = last.ramp.unwrap_or(last.speed);
            let mut c = old.clone();
            let ramp = (first.speed != end).then_some(end);
            c.run_at(first.speed * speed.signum(), ramp, frames[n + 1] - at);
            // Half way through a stretch and at its end, where one line may be furthest from the others.
            let ahead = |s: &Clip| {
                [s.start + s.duration / 2, s.end()].into_iter().any(|t| {
                    let gone = c.source_at(t - at) - c.source_at(0);
                    let wanted = s.source_at(t - s.start) - first.source_in - late;
                    (gone - wanted).abs() > scaled(frame, s.speed_at(t - s.start), 100)
                })
            };
            if i < n && ramp.is_some() && new[i..=n].iter().any(ahead) {
                let (cut, pieces) = self.cut_members(&members, &times);
                return cut.retimed_together(&pieces, speed, line.ramp);
            }
            c.start = from + at;
            c.source_in = if speed > 0 {
                (old.source_in + late).max(0)
            } else {
                old.source_in + length - late - c.source_len()
            };
            let high = (old.source_in + length).min(self.source_length(old.media));
            placed.push((c, (old.source_in, high)));
        }
        // Where the source of `c` is when it begins and ends. Not `source_at`, which stops at the start of the file.
        let begin = |c: &mut Clip, at: Time| c.source_in = if speed > 0 { at } else { at - c.source_len() };
        let ending = |c: &Clip| {
            if speed > 0 {
                c.source_at(c.duration)
            } else {
                c.source_in
            }
        };
        // Pieces of one sound that played on without a break still do: each rounded its own source, and a few
        // milliseconds skipped or played twice at the cut are a click.
        placed.sort_by_key(|(c, _)| c.start);
        let was = |id| members.iter().find(|m| m.id == id);
        let mut before: Vec<Option<usize>> = vec![None; placed.len()];
        for n in 0..placed.len() {
            let (c, (low, high)) = &placed[n];
            let track = self.track_index(c.id);
            before[n] = placed[..n].iter().position(|(b, (from, to))| {
                let touched = was(b.id)
                    .zip(was(c.id))
                    .is_some_and(|(x, y)| x.end() == y.start || y.end() == x.start);
                let apart = if speed > 0 { low - to } else { from - high };
                touched
                    && b.media == c.media
                    && b.end() == c.start
                    && self.track_index(b.id) == track
                    && apart.abs() <= frame
            });
            if let Some(b) = before[n] {
                let goes_on = ending(&placed[b].0);
                begin(&mut placed[n].0, goes_on);
            }
        }
        // Rounded up, the last of them may play what was cut away or is not in the file: it ends earlier, and where
        // nothing of it would be left, so does the one it goes on from.
        for n in (0..placed.len()).filter(|&n| !before.contains(&Some(n))) {
            loop {
                let (c, (low, high)) = &mut placed[n];
                let begins = c.source_at(0);
                let left = if speed > 0 { *high - begins } else { begins - *low };
                let spare = scaled(frame, c.ramp.unwrap_or(c.speed).abs(), 100);
                if c.source_len() <= left + spare {
                    break;
                }
                let (num, den) = pace(c.speed, c.ramp);
                c.duration = rate.whole_frames(scaled(left, num, den));
                c.fit_ramps();
                begin(c, begins);
                let late = c.source_len() > left + spare;
                let Some(b) = before[n].filter(|&b| late && placed[b].0.duration > frame) else {
                    break;
                };
                let b = &mut placed[b].0;
                let begins = b.source_at(0);
                b.duration -= frame;
                b.fit_ramps();
                begin(b, begins);
                let (end, goes_on) = (b.end(), ending(b));
                let c = &mut placed[n].0;
                c.start = end;
                begin(c, goes_on);
            }
            // Backwards, one that would go on before the file moves in it, with all it goes on from.
            let short = (-placed[n].0.source_in).max(0);
            let mut piece = Some(n);
            while let Some(i) = piece.filter(|_| short > 0) {
                placed[i].0.source_in += short;
                piece = before[i];
            }
        }
        let mut placed: Vec<Clip> = placed.into_iter().map(|(c, _)| c).collect();
        let own = |c: &Clip| members.iter().any(|m| m.id == c.id);
        let (mut late, mut push, mut riders) = (0, Time::MIN, Vec::new());
        for clips in self.tracks.iter().filter(|t| !t.locked).map(|t| &t.clips) {
            let new = |c: &Clip| placed.iter().find(|p| p.id == c.id);
            let (Some(first), Some(last)) = (clips.iter().position(own), clips.iter().rposition(own)) else {
                continue;
            };
            let begins = clips.iter().filter_map(new).map(|c| c.start).min()?;
            let ends = clips.iter().filter_map(new).map(Clip::end).max()?;
            late = late.max(first.checked_sub(1).map_or(0, |n| clips[n].end()) - begins);
            push = push.max(clips.get(last + 1).map_or(Time::MIN, |c| ends - c.start));
            let mut by = 0;
            for c in clips[first..=last].iter().rev() {
                match new(c) {
                    Some(new) => by = new.start - c.start,
                    None => riders.push((c.group, by)),
                }
            }
        }
        let mut grow = placed.iter().map(Clip::end).max()? - to + late;
        if push.saturating_add(late) > 0 {
            grow = grow.max(push + late);
        }
        // What is linked to a clip between two of them moves with it too, unless it is one of those that follow.
        // Turned round, there is no saying where between them such a clip belongs.
        let rides = |c: &Clip| riders.iter().find(|r| r.0 == c.group && !own(c));
        let stuck = |c: &Clip| rides(c).is_some_and(|r| turned || c.start >= to || c.start + r.1 < 0);
        if self.clips().any(stuck) {
            return None;
        }
        placed.extend(self.clips().filter_map(|c| {
            let by = rides(c)?.1;
            Some(Clip {
                start: c.start + by,
                ..c.clone()
            })
        }));
        for c in &mut placed {
            c.start += late;
        }
        let first_end = members.iter().map(|c| c.end()).min()?;
        let lowest = self.lowest_picture(own);
        let inside = |t: Time| {
            let at = if turned {
                ((t - from) as i128 * start as i128 / (to - from) as i128) as Time
            } else {
                let n = stretches.partition_point(|s| s.0 <= t).saturating_sub(1);
                let ((a, c, _), new) = (stretches[n], &new[n]);
                let gone = (c.source_at(t - c.start) - c.source_at(a - c.start)).abs();
                new.start + offset_of(new, new.source_in + gone)
            };
            from + late + at
        };
        let ids: Vec<u32> = members.iter().map(|c| c.id).collect();
        let mut p = self.clone();
        p.make_room(&ids, (from, first_end, to), grow, lowest, inside, |p| {
            for c in placed {
                let id = c.id;
                if let Some(old) = p.clip_mut(id) {
                    *old = c;
                }
                if let Some(n) = p.track_index(id) {
                    p.tracks[n].clips.sort_by_key(|c| c.start);
                }
            }
        });
        let apart = |t: &Track| t.clips.array_windows().all(|[a, b]| a.end() <= b.start);
        p.tracks.iter().all(apart).then_some(p)
    }
}
