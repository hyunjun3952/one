//! Timeline model, edit operations, undo and project files. No UI, no FFmpeg.
//!
//! Invariants, kept by every edit and checked on load:
//! clips on a track are sorted by start, never overlap, and last longer than zero.
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "files in a scratch folder"))]
#![forbid(unsafe_code)]

mod bundle;
pub mod child;
mod clipboard;
mod compound;
mod edit;
mod effects;
mod file;
mod keyframe;
mod marker;
mod matte;
mod multicam;
mod otio;
mod paths;
mod ranges;
mod ripple;
pub mod sample;
mod shared;
mod subtitle;
mod sync;
#[cfg(test)]
mod tests;
mod timing;
mod zoom;

pub use clipboard::Copied;
pub use compound::{FileLayer, Generated, Title};
pub use edit::Edge;
pub use effects::{
    Anim, Blend, Direction, Heard, Key, Layer, Look, Mask, NORMAL, SPEEDS, Transition, TransitionKind, percent, sped,
};
pub use file::{History, beside, is_project, load, save};
pub use keyframe::{Ease, Keyed, Keyframe};
pub use marker::{Marker, MarkerColor};
pub use matte::Matte;
pub use multicam::{Angle, AngleView, Style};
pub use paths::plain_name;
pub use ranges::{after_cut, is_filler};
pub use shared::Shared;
pub use subtitle::{Cue, CueStyle, SubtitleFormat, SubtitleStyle, read_cues, srt, whisper};
pub use zoom::Zoom;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How many tracks of a kind can be added by hand: more rows would not fit the timeline. An edit that needs a free
/// track, such as a paste, still gets one, for the clip has to go somewhere.
pub const MAX_TRACKS: usize = 16;

/// Flicks. One second holds a whole number of 24, 25, 30, 60, 1001-rate frames and 44.1/48 kHz samples.
pub type Time = i64;
pub const SECOND: Time = 705_600_000;
/// No clip, cue or marker of a project reaches this far: a file that has one is refused, and an edit that would
/// put one there is not made, so that adding two times can never overflow.
pub(crate) const TIMELINE_LIMIT: Time = Time::MAX / 8;
/// How long one value of a waveform is. Everything that takes `peaks` gets the loudest sample of every such piece.
pub const PEAK: Time = SECOND / 100;
/// The loudest a clip can be made: +20 dB.
pub const MAX_CLIP_VOLUME: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub num: u32,
    pub den: u32,
}

impl Rate {
    /// Start time of frame `n`.
    pub fn frame_time(self, n: i64) -> Time {
        (n as i128 * SECOND as i128 * self.den as i128 / self.num as i128) as Time
    }

    /// The frame showing at `t`.
    pub fn frame_at(self, t: Time) -> i64 {
        let unit = SECOND as i128 * self.den as i128;
        // The half-up keeps frame_at(frame_time(n)) == n when frame_time truncated.
        ((t as i128 * self.num as i128 + self.num as i128 - 1).div_euclid(unit)) as i64
    }

    /// Nearest frame boundary.
    pub fn snap(self, t: Time) -> Time {
        self.floor(t + self.frame_time(1) / 2)
    }

    /// The last frame boundary at or before `t`.
    pub fn floor(self, t: Time) -> Time {
        self.frame_time(self.frame_at(t))
    }

    /// The first frame boundary at or after `t`.
    pub fn ceil(self, t: Time) -> Time {
        self.frame_time(self.frame_at(t - 1) + 1)
    }

    /// The whole frames in `length`, and never none: how long a clip of that much is.
    pub(crate) fn whole_frames(self, length: Time) -> Time {
        self.floor(length).max(self.frame_time(1))
    }
}

/// `v` inside `low..=high`, or `default` when it is not a number.
pub(crate) fn within(v: f32, default: f32, low: f32, high: f32) -> f32 {
    if v.is_finite() { v.clamp(low, high) } else { default }
}

/// `t` in seconds, for what shows or measures it: positions stay in `Time`.
pub fn to_seconds(t: Time) -> f64 {
    t as f64 / SECOND as f64
}

pub fn from_seconds(seconds: f64) -> Time {
    (seconds * SECOND as f64) as Time
}

/// How many ticks of a clock of `rate` a second, such as audio samples, fit in `t`.
pub fn ticks_in(t: Time, rate: impl Into<i64>) -> i64 {
    (t as i128 * rate.into() as i128 / SECOND as i128) as i64
}

/// When tick `n` of a clock of `rate` a second is.
pub fn tick_time(n: i64, rate: impl Into<i64>) -> Time {
    (n as i128 * SECOND as i128 / rate.into() as i128) as Time
}

/// Whether two paths name one file as far as their spelling tells: Windows ignores case.
pub fn same_path(a: &Path, b: &Path) -> bool {
    // Either slash parts a Windows path. Asked for every file of the list against every other on every
    // frame: most differ in length, and the rest are read letter by letter, with no copy of either.
    let part = |c: char| if c == '\\' { '/' } else { c };
    a == b
        || cfg!(windows)
            && a.as_os_str().len() == b.as_os_str().len()
            && a.to_string_lossy()
                .chars()
                .flat_map(|c| part(c).to_lowercase())
                .eq(b.to_string_lossy().chars().flat_map(|c| part(c).to_lowercase()))
}

/// The one name a download is written under until it is whole, so that the next try goes on from where it broke
/// off. Anything else goes through [`write_aside`].
pub fn part_path(target: &Path) -> PathBuf {
    let mut part = target.as_os_str().to_owned();
    part.push(".part");
    part.into()
}

/// Has `write` make the file beside `target` and moves it there when whole and on the disk, so that no half file
/// is left under the name, not even by a power cut: a failure leaves what was there. The file beside is a name of
/// this call's own: a second writer of the same target, or a file someone left under the usual part name, is not
/// touched. It is gone when this returns, and when `write` panics.
pub fn write_aside<E: From<std::io::Error>>(
    target: &Path,
    write: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    let part = Part(unique_part_path(target));
    write(&part.0)?;
    // The data first: a file moved into place before it is on the disk is empty after a power cut.
    std::fs::OpenOptions::new().write(true).open(&part.0)?.sync_all()?;
    std::fs::rename(&part.0, target)
        .map_err(|e| std::io::Error::new(e.kind(), format!("완성한 파일을 옮기지 못했습니다: {e}")).into())
}

/// A file taken away when dropped, if it is still there.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A name beside `target` that no other call gets, for work that may run twice at once on the same target:
/// two writers in one file would break it.
fn unique_part_path(target: &Path) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut part = target.as_os_str().to_owned();
    part.push(format!(".{}-{n}.part", std::process::id()));
    part.into()
}

/// Writes `bytes` to a file that is either all there or as it was.
pub fn write_whole(target: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    write_aside(target, |part| {
        #[expect(clippy::disallowed_methods, reason = "the part file nobody else has")]
        std::fs::write(part, bytes)
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub rate: Rate,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub id: u32,
    #[serde(with = "paths")]
    pub path: PathBuf,
    pub duration: Time,
    pub video: Option<VideoInfo>,
    /// OBS writes one stream per source (game, microphone, ...).
    pub audio_streams: u32,
    /// Folder in the media list. Empty means none.
    #[serde(default)]
    pub bin: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Set for media that is not a file: its `path` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<Generated>,
    /// Background removal worked out for this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
}

/// How long a still picture is when it is put on the timeline.
pub(crate) const STILL: Time = 5 * SECOND;

impl Media {
    /// A picture file: it has no length of its own, so its clips are frozen and can be any length.
    pub fn is_still(&self) -> bool {
        self.generated.is_none() && self.duration == 0
    }

    /// A film or a sound recording: not a picture, and not made here.
    pub fn is_footage(&self) -> bool {
        self.generated.is_none() && !self.is_still()
    }

    /// Length and speed of the clip that is made of it.
    pub(crate) fn new_clip(&self) -> (Time, i32) {
        if self.is_still() {
            (STILL, 0)
        } else {
            (self.duration, NORMAL)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// Whether `v` is what a project file has when it leaves it out. Most clips have no effects, and written out those
/// were nine tenths of a file.
fn usual<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn plain(look: &Shared<Look>) -> bool {
    *look == effects::plain_look()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub media: u32,
    /// Which audio stream of the media. Unused on video tracks.
    pub stream: u32,
    /// Clips with the same group were imported together and are edited together.
    pub group: u32,
    pub start: Time,
    pub source_in: Time,
    pub duration: Time,
    /// 1 as recorded. Without keyframes, like `transform`.
    pub volume: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volume_keys: Vec<Keyframe<f32>>,
    pub fade_in: Time,
    pub fade_out: Time,
    /// The picture without keyframes.
    #[serde(default, skip_serializing_if = "usual")]
    pub transform: Transform,
    /// `NORMAL` as recorded, 0 freeze frame, negative backwards, see `percent`. `source_in` stays the lowest source time used.
    #[serde(default = "effects::normal_speed")]
    pub speed: i32,
    /// The speed at the end, when it changes evenly from `speed`. Only between forward speeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<i32>,
    /// The sound keeps its pitch at another `speed`. A `ramp` still bends it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_pitch: bool,
    /// How the picture comes in.
    #[serde(default, skip_serializing_if = "usual")]
    pub enter: Anim,
    #[serde(default, skip_serializing_if = "usual")]
    pub blend: Blend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    /// Sorted by `at`. Empty means `transform`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Keyframe>,
    /// The keys undo the shake of the footage shown, so they do not go with the clip to another camera.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stabilized: bool,
    /// 0 .. 1, without keyframes.
    #[serde(default = "effects::opaque", skip_serializing_if = "effects::is_opaque")]
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opacity_keys: Vec<Keyframe<f32>>,
    /// Shared, for it is most of a clip and few have one of their own: a drag copies every clip of a track.
    #[serde(default = "effects::plain_look", skip_serializing_if = "plain")]
    pub look: Shared<Look>,
    /// These have only the [`Look::colour`], and replace that of `look`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub look_keys: Vec<Keyframe<Shared<Look>>>,
}

/// How a picture sits on the canvas. The default fills it, keeping the shape.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Offset of the centre, as a fraction of the canvas.
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Degrees, clockwise.
    pub rotate: f32,
    /// Fraction of the picture cut away: left, top, right, bottom.
    pub crop: [f32; 4],
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            rotate: 0.0,
            crop: [0.0; 4],
        }
    }
}

impl Clip {
    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }

    /// Volume with fades applied, at timeline time `t`. The mix also has the transitions: [`Heard::gain`].
    pub fn gain(&self, t: Time) -> f32 {
        self.volume_at(t - self.start) * self.fade(t)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub kind: TrackKind,
    pub muted: bool,
    /// Sound tracks only: while any track is solo, only solo tracks are heard.
    #[serde(default)]
    pub solo: bool,
    /// No edit moves, trims, cuts or deletes its clips, or puts any on it. Playback and export ignore it.
    #[serde(default)]
    pub locked: bool,
    pub clips: Shared<Vec<Clip>>,
    /// How an audio track sounds. Unused on video tracks.
    #[serde(default)]
    pub mix: TrackMix,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackMix {
    pub volume: f32,
    /// -1 left .. 1 right.
    pub pan: f32,
    /// Equalizer gains in dB: below 200 Hz, around 1.5 kHz, above 5 kHz.
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    /// How strong these three are: 0 is off, 1 as usual, at most `STRONGEST`.
    pub compress: f32,
    pub denoise: f32,
    /// Gets quieter while the other tracks (the voice) are loud.
    pub duck: f32,
}

impl Default for TrackMix {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            compress: 0.0,
            denoise: 0.0,
            duck: 0.0,
        }
    }
}

impl TrackMix {
    pub const STRONGEST: f32 = 2.0;

    /// One setting for a track heard with this one and then with `after`.
    pub(crate) fn through(self, after: Self) -> Self {
        Self {
            volume: self.volume * after.volume,
            pan: self.pan + after.pan,
            low: self.low + after.low,
            mid: self.mid + after.mid,
            high: self.high + after.high,
            compress: self.compress.max(after.compress),
            denoise: self.denoise.max(after.denoise),
            duck: self.duck.max(after.duck),
        }
        .clamped()
    }

    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            volume: within(self.volume, 1.0, 0.0, 4.0),
            pan: within(self.pan, 0.0, -1.0, 1.0),
            low: within(self.low, 0.0, -12.0, 12.0),
            mid: within(self.mid, 0.0, -12.0, 12.0),
            high: within(self.high, 0.0, -12.0, 12.0),
            compress: within(self.compress, 0.0, 0.0, Self::STRONGEST),
            denoise: within(self.denoise, 0.0, 0.0, Self::STRONGEST),
            duck: within(self.duck, 0.0, 0.0, Self::STRONGEST),
        }
    }
}

impl Track {
    /// An empty track, heard and seen, with no mix of its own.
    pub fn new(kind: TrackKind) -> Self {
        Self {
            kind,
            muted: false,
            solo: false,
            locked: false,
            clips: Shared::default(),
            mix: TrackMix::default(),
        }
    }

    pub fn clip_at(&self, t: Time) -> Option<&Clip> {
        self.index_at(t).map(|i| &self.clips[i])
    }

    /// Where the clip at `t` is in `clips`. A binary search: clips are sorted and do not overlap, so their ends
    /// are in order too.
    pub(crate) fn index_at(&self, t: Time) -> Option<usize> {
        let i = self.clips.partition_point(|c| c.end() <= t);
        self.clips.get(i).filter(|c| c.contains(t)).map(|_| i)
    }

    /// The clips that overlap `from..to`, in order.
    pub fn between(&self, from: Time, to: Time) -> &[Clip] {
        let first = self.clips.partition_point(|c| c.end() <= from);
        let last = self.clips.partition_point(|c| c.start < to).max(first);
        &self.clips[first..last]
    }
}

/// New states of single clips: the track it goes on, its index on the track it is on, the clip.
pub type ClipEdits = Vec<(usize, usize, Clip)>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub media: Shared<Vec<Media>>,
    pub tracks: Vec<Track>,
    pub rate: Rate,
    pub size: (u32, u32),
    /// `rate` and `size` were picked by hand, so the first film does not replace them.
    #[serde(default)]
    pub format_chosen: bool,
    /// Sorted by time.
    #[serde(default)]
    pub markers: Shared<Vec<Marker>>,
    /// Sorted by start, never overlapping.
    #[serde(default)]
    pub subtitles: Shared<Vec<Cue>>,
    #[serde(default)]
    pub style: SubtitleStyle,
    /// Cameras filming one moment, by angle number. A file is an angle of one multicam at most.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub multicams: Vec<Vec<Angle>>,
    next_id: u32,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            media: Shared::default(),
            tracks: vec![Track::new(TrackKind::Video)],
            rate: Rate { num: 60, den: 1 },
            size: (1920, 1080),
            format_chosen: false,
            markers: Shared::default(),
            subtitles: Shared::default(),
            style: SubtitleStyle::default(),
            multicams: Vec::new(),
            next_id: 1,
        }
    }
}

impl Project {
    /// Takes over the id counter of `other`, another state of this project, where it is further on. Copies and
    /// selections name things by id, so going back to an earlier state must not hand an id out again.
    pub fn keep_ids(&mut self, other: &Project) {
        self.next_id = self.next_id.max(other.next_id);
    }

    pub fn media(&self, id: u32) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id)
    }

    pub fn media_mut(&mut self, id: u32) -> Option<&mut Media> {
        // Asked first: taking the list for writing copies it.
        let i = self.media.iter().position(|m| m.id == id)?;
        Some(&mut self.media[i])
    }

    /// Every picture clip.
    pub(crate) fn pictures(&self) -> impl Iterator<Item = &Clip> {
        let video = self.tracks.iter().filter(|t| t.kind == TrackKind::Video);
        video.flat_map(|t| &t.clips)
    }

    /// The video tracks that are seen, bottom first.
    pub fn shown_tracks(&self) -> impl DoubleEndedIterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.muted)
    }

    /// The sound tracks that are heard, with their indices: a solo one silences those that are not.
    pub fn heard_tracks(&self) -> impl Iterator<Item = (usize, &Track)> {
        let audio = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == TrackKind::Audio);
        let solo = audio.clone().any(|(_, t)| t.solo);
        audio.filter(move |(_, t)| !t.muted && (t.solo || !solo))
    }

    pub fn duration(&self) -> Time {
        self.tracks
            .iter()
            .filter_map(|t| t.clips.last())
            .map(Clip::end)
            .max()
            .unwrap_or(0)
    }

    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|t| &t.clips)
    }

    pub fn clip(&self, id: u32) -> Option<&Clip> {
        self.clips().find(|c| c.id == id)
    }

    /// Whether the clip is on a locked track.
    pub fn locked(&self, clip: u32) -> bool {
        self.tracks
            .iter()
            .any(|t| t.locked && t.clips.iter().any(|c| c.id == clip))
    }

    /// The members of a group that edits may change: those not on a locked track.
    pub fn open_group(&self, group: u32) -> impl Iterator<Item = &Clip> {
        let open = self.tracks.iter().filter(|t| !t.locked);
        open.flat_map(|t| &t.clips).filter(move |c| c.group == group)
    }

    /// The clips edits may change for which `keep` holds. Only a track that has one is taken for writing, so
    /// the others stay shared with the copies kept for undo and handed to other threads.
    pub(crate) fn open_clips_where<'a>(
        &'a mut self,
        keep: impl Fn(&Clip) -> bool + Copy + 'a,
    ) -> impl Iterator<Item = &'a mut Clip> + 'a {
        let tracks = self
            .tracks
            .iter_mut()
            .filter(move |t| !t.locked && t.clips.iter().any(keep));
        tracks.flat_map(move |t| {
            std::ops::DerefMut::deref_mut(&mut t.clips)
                .iter_mut()
                .filter(move |c| keep(c))
        })
    }

    /// Takes out the clips edits may change for which `gone` holds. Like [`Self::open_clips_where`], it leaves the
    /// tracks without one shared.
    pub(crate) fn remove_open(&mut self, gone: impl Fn(&Clip) -> bool) {
        for track in &mut self.tracks {
            if !track.locked && track.clips.iter().any(&gone) {
                track.clips.retain(|c| !gone(c));
            }
        }
    }

    /// The picture at `t`: the highest unmuted video track that has a clip there.
    pub fn visible(&self, t: Time) -> Option<&Clip> {
        self.shown_tracks().rev().find_map(|tr| tr.clip_at(t))
    }

    pub fn set_mix(&mut self, track: usize, mix: TrackMix) {
        if let Some(t) = self.tracks.get_mut(track) {
            t.mix = mix.clamped();
        }
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }
}
