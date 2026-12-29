//! What a clip looks like over time: speed, transitions, keyframes, fades and colour.
//! [`Project::layers`] is the one place that turns these into a frame, so preview and export agree.
use crate::compound::offset_of;
use crate::ripple::Ripple;
use crate::{Clip, Cue, Generated, Marker, Project, Rate, Shared, Time, Track, TrackKind, Transform, within};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::LazyLock;

/// Where something moves to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Direction {
    #[default]
    Right,
    Left,
    Down,
    Up,
}

/// Sounds cross over in the same way under all of them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TransitionKind {
    Dissolve,
    /// The new picture is uncovered by an edge that moves this way.
    Wipe(Direction),
    /// The new picture moves in this way and takes the one before along.
    Push(Direction),
    /// The picture before turns black, and the new one comes out of it.
    Black,
    White,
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

/// The speeds a clip that runs can be given, in percent.
pub const SPEEDS: std::ops::RangeInclusive<i32> = 10..=800;

/// One percent as [`Clip::speed`] has it. A cut in a ramp falls between two whole percents, and rounded to one the
/// next piece would begin at another place in the source.
pub(crate) const PERCENT: i32 = 1_000_000;

/// The [`Clip::speed`] of what plays as it was recorded.
pub const NORMAL: i32 = 100 * PERCENT;

/// `SPEEDS` as [`Clip::speed`] has them.
pub(crate) const FINE: std::ops::RangeInclusive<i32> = *SPEEDS.start() * PERCENT..=*SPEEDS.end() * PERCENT;

/// The nearest whole percent of a [`Clip::speed`].
pub fn percent(speed: i32) -> i32 {
    (speed + speed.signum() * PERCENT / 2) / PERCENT
}

/// The look of a clip without one, the same for all.
pub(crate) fn plain_look() -> Shared<Look> {
    static PLAIN: LazyLock<Shared<Look>> = LazyLock::new(Shared::default);
    PLAIN.clone()
}

pub(crate) fn normal_speed() -> i32 {
    NORMAL
}

/// How much source `t` of the timeline shows at `speed`.
pub fn sped(t: Time, speed: i32) -> Time {
    scaled(t, speed, NORMAL)
}

/// How long `source` takes at `speed`.
fn slowed(source: Time, speed: i32) -> Time {
    scaled(source, NORMAL, speed)
}

pub(crate) fn scaled(t: Time, numerator: i32, denominator: i32) -> Time {
    (t as i128 * numerator as i128 / denominator as i128).clamp(Time::MIN as i128, Time::MAX as i128) as Time
}

/// The speed that takes the same time over the same source, as a fraction: halving an odd sum would round down and
/// use more source than there is.
fn pace(speed: i32, ramp: Option<i32>) -> (i32, i32) {
    ramp.map_or((NORMAL, speed.abs()), |end| (2 * NORMAL, speed + end))
}

/// How far a speed may be from the line of a ramp: older projects have whole percents.
const OFF_LINE: i32 = 2 * PERCENT;

/// The span and the speeds of `clips` as one clip from source time 0. None when they are not on one line, as when a
/// ramp ends where another begins.
fn speed_line<'a>(clips: impl Iterator<Item = &'a Clip> + Clone) -> Option<Clip> {
    let (first, last) = (
        clips.clone().min_by_key(|c| c.start)?,
        clips.clone().max_by_key(|c| c.end())?,
    );
    let mut line = Clip::new(0, 0, 0, 0, first.start, last.end() - first.start);
    let end = last.ramp.unwrap_or(last.speed);
    (line.speed, line.ramp) = (first.speed, (first.speed != end).then_some(end));
    let near = |t: Time, speed: i32| (line.speed_at(t - line.start) - speed).abs() <= OFF_LINE;
    let mut clips = clips;
    let on = clips.all(|c| near(c.start, c.speed) && near(c.end(), c.ramp.unwrap_or(c.speed)));
    (on && line.speed != 0).then_some(line)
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
            look: plain_look(),
        }
    }

    /// How much of the source the clip shows, starting at `source_in`. Nothing when frozen.
    pub fn source_len(&self) -> Time {
        match self.ramp {
            Some(end) => scaled(self.duration, self.speed + end, 2 * NORMAL),
            None => sped(self.duration, self.speed.saturating_abs()),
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
            // Divided twice, or a long clip would not fit; `FINER` keeps what the first division drops.
            const FINER: i128 = 64;
            let along = inside as i128 * inside as i128 * FINER / self.duration.max(1) as i128;
            let gained = (along * (end - self.speed) as i128 / (2 * NORMAL as i128 * FINER)) as Time;
            let beyond = if offset < 0 {
                sped(offset, self.speed)
            } else {
                sped(offset - inside, end)
            };
            return (self.source_in + sped(inside, self.speed) + gained + beyond).max(0);
        }
        let along = sped(offset, self.speed.saturating_abs());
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

    /// How far from where `before` ends it goes on, when it plays the same recording the same way right after.
    fn skips(&self, before: &Clip) -> Option<Time> {
        let plays = |c: &Clip| (c.media, c.stream, c.keep_pitch, c.speed.signum());
        (before.end() == self.start && plays(before) == plays(self))
            .then(|| (before.source_at(before.duration) - self.source_at(0)).abs())
    }

    /// Whether it goes on where `before` ends, in the same recording at the same speed.
    fn continues(&self, before: &Clip) -> bool {
        // Less than a sample: each piece of a cut rounds where it begins and ends.
        const ROUNDING: Time = 1000;
        self.skips(before).is_some_and(|by| by < ROUNDING)
            && before.ramp.is_some() == self.ramp.is_some()
            && before.ramp.unwrap_or(before.speed) == self.speed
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
            self.source_in = (self.source_in + sped(delta, self.speed)).max(0);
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
            self.source_in = (self.source_in + sped(delta, -self.speed)).max(0);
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

    /// A line made longer may leave the speeds there are.
    pub(crate) fn fit_speeds(&mut self) {
        if let Some(end) = &mut self.ramp {
            *end = (*end).clamp(*FINE.start(), *FINE.end());
            self.speed = self.speed.clamp(*FINE.start(), *FINE.end());
        }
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
        (
            far,
            (far + near)
                .saturating_mul(by as i128)
                .div_euclid(2 * NORMAL as i128)
                .min(Time::MAX as i128) as Time,
        )
    }

    /// The longest a ramped clip can grow on one side: the speed stays in range and the source lasts.
    fn ramp_room(&self, end: i32, spare: Time, at_start: bool) -> Time {
        let (mut low, mut high) = (0, ENDLESS);
        while low < high {
            let by = low + (high - low + 1) / 2;
            let (speed, used) = self.stretched(end, by, at_start);
            if i32::try_from(speed).is_ok_and(|s| FINE.contains(&s)) && used <= spare {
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
            1 => slowed(self.source_in, self.speed).max(0),
            -1 => slowed(source - self.source_in - self.source_len(), -self.speed).max(0),
            _ => ENDLESS,
        }
    }

    /// How far the end can move later before the source runs out.
    pub(crate) fn tail_room(&self, source: Time) -> Time {
        if let Some(end) = self.ramp {
            return self.ramp_room(end, (source - self.source_in - self.source_len()).max(0), false);
        }
        match self.speed.signum() {
            1 => slowed(source - self.source_in - self.source_len(), self.speed).max(0),
            -1 => slowed(self.source_in, -self.speed).max(0),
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
    /// How far its colours have gone to black (-1) or white (1).
    pub veil: f32,
    pub look: &'a Look,
    pub blend: Blend,
}

/// How the sound of one clip crosses over into the next.
#[derive(Clone, Copy)]
struct Cross {
    length: Time,
    /// Both play the same recording at about the same place, as after a cut in the middle of it.
    same: bool,
}

impl Cross {
    fn between(a: &Clip, b: &Clip, rate: Rate) -> Option<Self> {
        if let Some(transition) = b.transition {
            return (a.end() == b.start).then(|| Self {
                length: transition.duration.min(b.duration),
                same: b.continues(a),
            });
        }
        // At another speed, whole frames leave out a little of the recording at a cut: up to one at the highest speed.
        // Heard as it is, that is a click.
        let short = |by: Time| by <= sped(rate.frame_time(1), *FINE.end());
        (b.skips(a).is_some_and(short) && !b.continues(a) && a.fade_out == 0 && b.fade_in == 0).then(|| Self {
            length: (crate::SECOND / 100).min(b.duration),
            same: true,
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
    /// The clips heard in `from..to` in a project of `rate`, in order, and maybe one that ended before.
    pub fn heard(&self, rate: Rate, from: Time, to: Time) -> impl Iterator<Item = Heard<'_>> {
        let last = self.clips.partition_point(|c| c.start < to);
        // The one before may play on under a transition.
        let first = self.clips.partition_point(|c| c.end() <= from).saturating_sub(1);
        (first..last).map(move |i| {
            let clip = &self.clips[i];
            let previous = i.checked_sub(1).map(|j| &self.clips[j]);
            let into = previous.and_then(|p| Cross::between(p, clip, rate));
            let out = self.clips.get(i + 1).and_then(|n| Cross::between(clip, n, rate));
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
        Anim::Reveal => transform = transform.uncovered(u, Direction::Right),
    }
    (transform, opacity)
}

impl Transform {
    /// The first `part` of the picture that an edge moving `toward` uncovers.
    fn uncovered(mut self, part: f32, toward: Direction) -> Self {
        let (from, to) = match toward {
            Direction::Right => (0, 2),
            Direction::Left => (2, 0),
            Direction::Down => (1, 3),
            Direction::Up => (3, 1),
        };
        let (near, far) = (self.crop[from], self.crop[to]);
        self.crop[to] = 1.0 - (near + (1.0 - near - far) * part);
        self
    }

    /// The picture moved along `step`, one of the four directions, `part` of the way to where a canvas of this size
    /// shows nothing of it: a canvas length, or more for a picture that reaches further.
    fn aside(mut self, step: [f32; 2], part: f32, (w, h): (u32, u32)) -> Self {
        let (sin, cos) = self.rotate.to_radians().sin_cos();
        let (sin, cos, shape) = (sin.abs(), cos.abs(), w as f32 / h as f32);
        // Half of what a picture as large as the canvas takes when turned: no picture is larger.
        let half = [cos + sin / shape, cos + sin * shape].map(|side| side * self.scale / 2.0);
        self.x += step[0] * part * (0.5 + half[0] - step[0] * self.x).max(1.0);
        self.y += step[1] * part * (0.5 + half[1] - step[1] * self.y).max(1.0);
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
        let mut push = |clip, (source, transform, opacity), veil| {
            let clip: &Clip = clip;
            layers.push(Layer {
                clip,
                source,
                transform,
                opacity,
                veil,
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
                push(clip, layer(clip, opacity), 0.0);
                continue;
            };
            let mut before = previous.map(|p| layer(p, 1.0));
            let (source, mut transform, mut opacity) = layer(clip, opacity);
            // Of the picture before and of this one.
            let mut veils = [0.0; 2];
            match kind {
                TransitionKind::Dissolve => opacity *= progress,
                TransitionKind::Wipe(toward) => transform = transform.uncovered(progress, toward),
                TransitionKind::Push(toward) => {
                    let [x, y] = match toward {
                        Direction::Right => [1.0, 0.0],
                        Direction::Left => [-1.0, 0.0],
                        Direction::Down => [0.0, 1.0],
                        Direction::Up => [0.0, -1.0],
                    };
                    if let Some((_, transform, _)) = &mut before {
                        *transform = transform.aside([x, y], progress, self.size);
                    }
                    transform = transform.aside([-x, -y], 1.0 - progress, self.size);
                }
                TransitionKind::Black | TransitionKind::White => {
                    let full = if kind == TransitionKind::White { 1.0 } else { -1.0 };
                    veils = match &mut before {
                        // One at a time, but both are there, so that the decoder of the new one is ready in the middle.
                        Some((_, _, shown)) => {
                            *(if progress < 0.5 { &mut opacity } else { shown }) = 0.0;
                            [2.0 * progress, 2.0 - 2.0 * progress]
                        }
                        None => [0.0, 1.0 - progress],
                    }
                    .map(|veil: f32| full * veil.min(1.0));
                }
            }
            if let Some((p, before)) = previous.zip(before) {
                push(p, before, veils[0]);
            }
            push(clip, (source, transform, opacity), veils[1]);
        }
        layers
    }

    pub fn set_look(&mut self, clip: u32, look: Look) {
        if let Some(c) = self.clip_mut(clip) {
            c.look = look.clamped().into();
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
        let Some(from) = self.clip(from).map(|c| Look::clone(&c.look)) else {
            return;
        };
        let Some(c) = self.clip_mut(clip) else { return };
        c.look = Look {
            blur: c.look.blur,
            mosaic: c.look.mosaic,
            area: c.look.area,
            matte: c.look.matte,
            ..from
        }
        .into();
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
            *t = t.clamped();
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
            (c.transform, c.stabilized) = (key.transform, false);
        }
    }

    /// Changes the speed of a group, keeping the source range: a clip that grows pushes what comes after
    /// it on every track, one that shrinks pulls it up as far as is safe, like a ripple delete. Subtitles and
    /// markers over a picture whose speed changes keep their place in it. Not for a speed that leaves a clip less
    /// than one frame.
    pub fn set_speed(&mut self, group: u32, percent: i32) -> bool {
        let within = percent.saturating_abs().clamp(*SPEEDS.start(), *SPEEDS.end());
        self.retime(group, percent.signum() * within, None)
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

    /// `set_speed` and `set_ramp`, in percent within `SPEEDS`.
    fn retime(&mut self, group: u32, from: i32, to: Option<i32>) -> bool {
        // The slowest speed is ten times as long: a project of years, which no recording makes, could be
        // pushed past the times a file can hold.
        if self.reach() > crate::subtitle::CUE_LIMIT / 16 {
            return false;
        }
        let (speed, ramp) = (from * PERCENT, to.map(|to| to * PERCENT));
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
            let there = speed_line(unit.iter()).is_some_and(|l| (percent(l.speed), l.ramp.map(percent)) == (from, to));
            if there || !unit.iter().any(|c| moves(self, c)) {
                continue;
            }
            changed = true;
            match self.retimed_together(&unit, speed, ramp) {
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
                if speed < 0 && was.speed != 0 {
                    // What whole frames leave out is at the end, the lowest source, so that it begins as before.
                    c.source_in += (span - c.source_len()).max(0);
                }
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
        let mut ripple = Ripple::new(self);
        ripple.part_at(edge);
        let along = ripple.carried(edge, grow.max(0), ids);
        let (until, next) = ripple.staying(lowest, from, &along);
        let along = ripple.ids(&along);
        // Nothing else is there that the words could be about: they go with a sound too.
        let alone = lowest.is_none()
            && !self
                .clips()
                .any(|c| c.start < to && c.end() > from && !ids.contains(&c.id));
        let mut moved = grow;
        if grow > 0 {
            for c in self.open_clips_where(|c| c.start >= edge || along.contains(&c.id)) {
                c.start += grow;
            }
        }
        put(self);
        if grow < 0 {
            // Again, for the clips have been laid anew.
            let mut ripple = Ripple::new(self);
            ripple.part_at(to);
            moved = -ripple.close((to + grow, to), lowest, &ripple.numbers(&along)).0;
            ripple.write(self);
        }
        let place = |t: Time| {
            if t >= to {
                t + moved
            } else if (alone || lowest.is_some()) && t > from {
                inside(t)
            } else {
                t.min(to + moved)
            }
        };
        // Those over a picture that stays under the retimed one stay with it, and so do later ones when no
        // other picture follows.
        let stays = |t: Time| t < until || next.is_none() && until >= to;
        let place = |t: Time| match t {
            t if stays(t) => t,
            t if t < to => place(t),
            t => place(t).max(until),
        };
        // An overlay that gets shorter takes its words back over what stays, where there may be others: none is lost.
        let frame = self.rate.frame_time(1);
        let mut markers: Vec<Marker> = markers.into_iter().map(|m| Marker { at: place(m.at), ..m }).collect();
        markers.sort_by_key(|m| m.at);
        let mut last = -1;
        for m in &mut markers {
            m.at = if m.at > last { m.at } else { last + frame };
            last = m.at;
        }
        self.markers = markers.into();
        let (mut placed, moved): (Vec<Cue>, Vec<Cue>) = cues.into_iter().partition(|c| stays(c.start));
        for c in &mut placed {
            c.remap(|t| if stays(t) { t } else { place(t).max(until) });
        }
        let mut free = 0;
        for mut c in moved {
            c.remap(place);
            let (end, least) = (c.end(), if c.duration > 0 { c.duration.min(frame) } else { frame });
            let mut start = c.start.max(free);
            let mut n = placed.partition_point(|p| p.end() <= start);
            while let Some(p) = placed.get(n).filter(|p| p.start < start + least) {
                start = p.end();
                n += 1;
            }
            let room = placed.get(n).map_or(Time::MAX, |p| p.start - start);
            for w in &mut c.words {
                *w -= start - c.start;
            }
            (c.start, c.duration) = (start, (end - start).max(least).min(room));
            free = c.end();
            placed.insert(n, c);
        }
        self.subtitles = placed.into();
    }

    /// The open members of a group that have a speed, in sets that play in step: those that start together, for
    /// what follows makes room for them once, or touch and have the same speed wherever both play.
    fn in_step(&self, group: u32) -> Vec<Vec<&Clip>> {
        let mut units: Vec<Vec<&Clip>> = Vec::new();
        for c in self.open_group(group).filter(|c| self.has_speed(c)) {
            let with = |o: &&Clip| {
                let (from, to) = (c.start.max(o.start), c.end().min(o.end()));
                let off = if c.ramp.or(o.ramp).is_some() { OFF_LINE } else { 0 };
                let even = |t: Time| (c.speed_at(t - c.start) - o.speed_at(t - o.start)).abs() <= off;
                c.start == o.start && (c.speed == 0) == (o.speed == 0) || from <= to && even(from) && even(to)
            };
            let (joined, apart): (Vec<_>, Vec<_>) = units.into_iter().partition(|u| u.iter().any(with));
            units = apart;
            units.push(joined.into_iter().flatten().chain([c]).collect());
        }
        units
    }

    /// The percent at the start of `clip` and what plays in step with it, and at the end if that is another. A
    /// member that starts late or ends early on a ramp has only a part of it.
    pub fn group_speed(&self, clip: &Clip) -> (i32, Option<i32>) {
        let units = self.in_step(clip.group);
        let unit = units.iter().find(|u| u.iter().any(|c| c.id == clip.id));
        let line = unit.and_then(|u| speed_line(u.iter().copied()));
        let (speed, ramp) = line.map_or((clip.speed, clip.ramp), |l| (l.speed, l.ramp));
        (percent(speed), ramp.map(percent))
    }

    /// `retime` as a result for `members` in step whose spans differ: how much later one starts than the first scales
    /// with them, and each has its part of one ramp. The first one stays, unless another would run into the clip
    /// before it: then all are as much later. A clip between two of them moves with the later one.
    /// None, and each is retimed where it is, when that keeps them in sync too, when they are not in sync now, or
    /// when a clip between them has no room.
    fn retimed_together(&self, members: &[Clip], speed: i32, ramp: Option<i32>) -> Option<Self> {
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
        let lowest_source = |c: &Clip, a: Time, b: Time| c.source_at(a - c.start).min(c.source_at(b - c.start));
        // The stretches between them in the order they will play, each with a clip that plays there and how much.
        let mut stretches = Vec::new();
        for &[a, b] in times.array_windows() {
            // A fast clip may end a frame past its file, which a slow one would show for long.
            let played = |c: &Clip| {
                let high = c.source_at(a - c.start).max(c.source_at(b - c.start));
                high.min(self.source_length(c.media)) - lowest_source(c, a, b)
            };
            let mut there = members.iter().filter(|c| c.start <= a && b <= c.end());
            let c = there.next()?;
            let mut length = played(c);
            // Whole frames, and in older projects whole percents, put those on one ramp a little apart.
            let near = length / 100 + sped(frame, c.speed_at(a - c.start).abs());
            for o in there {
                if (played(o) - length).abs() > near {
                    return None;
                }
                length = length.min(played(o));
            }
            stretches.push((a, c, length));
        }
        // The other way round, what was heard last comes first.
        if turned {
            stretches.reverse();
        }
        let total = stretches.iter().map(|s| s.2).sum();
        let (num, den) = pace(speed, ramp);
        let mut line = Clip::new(0, 0, 0, 0, 0, rate.snap(scaled(total, num, den)));
        (line.speed, line.ramp) = (speed.abs(), ramp);
        // Where the stretches meet, as source from 0 of the whole and as the nearest frame. Each lasts a frame at least,
        // at the cost of those before it when the end leaves no room.
        if rate.frame_at(line.duration) < stretches.len() as i64 {
            return None;
        }
        let (mut played, mut frames): (Vec<Time>, Vec<Time>) = (vec![0], vec![0]);
        for &(_, _, length) in &stretches {
            played.push(played.last()? + length);
            frames.push(rate.snap(offset_of(&line, *played.last()?)).max(frames.last()? + frame));
        }
        *frames.last_mut()? = line.duration;
        let mut latest = line.duration;
        for at in frames.iter_mut().rev() {
            *at = latest.min(*at);
            latest = *at - frame;
        }
        let mut placed = Vec::new();
        for old in members {
            let within = |s: &(Time, &Clip, Time)| old.start <= s.0 && s.0 < old.end();
            let (i, n) = (stretches.iter().position(within)?, stretches.iter().rposition(within)?);
            let mut part = line.clone();
            part.cut_end(line.duration - frames[n + 1]);
            part.cut_start(frames[i]);
            let mut c = old.clone();
            let ramp = part.ramp.filter(|&end| end != part.speed);
            c.run_at(part.speed * speed.signum(), ramp, part.duration);
            c.start = from + part.start;
            // How much later than before it begins in the source.
            let late = part.source_in - played[i];
            let (a, _, length) = stretches[i];
            let low = lowest_source(old, a, times[times.partition_point(|&t| t <= a)]);
            c.source_in = if speed > 0 {
                low + late
            } else {
                low + length - late - c.source_len()
            };
            // Its frame may begin before the file: a frame less keeps it in sync, a shift would not.
            while c.source_in < 0 && c.duration > frame {
                if speed > 0 {
                    c.cut_start(frame);
                } else {
                    c.cut_end(frame);
                }
            }
            c.source_in = c.source_in.max(0);
            // A ramp that ends slowly shows the part of a frame it was rounded up by for long.
            let past = c.source_in + c.source_len() - self.source_length(c.media);
            if speed > 0 && past > 0 {
                let past = rate.floor(slowed(past, c.ramp.unwrap_or(c.speed)));
                c.cut_end(past.min(c.duration - frame));
            }
            placed.push(c);
        }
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
                ((t - from) as i128 * line.duration as i128 / (to - from) as i128) as Time
            } else {
                let n = stretches.partition_point(|s| s.0 <= t).saturating_sub(1);
                let (a, c, _) = stretches[n];
                let gone = (c.source_at(t - c.start) - c.source_at(a - c.start)).abs();
                offset_of(&line, played[n] + gone)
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
