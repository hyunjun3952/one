//! Timeline model, edit operations, undo and project files. No UI, no FFmpeg.
//!
//! Invariants, kept by every edit and checked on load:
//! clips on a track are sorted by start, never overlap, and last longer than zero.

mod edit;
mod file;
#[cfg(test)]
mod tests;
mod timing;

pub use edit::Edge;
pub use file::{History, load, save};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Flicks. One second holds a whole number of 24, 25, 30, 60, 1001-rate frames and 44.1/48 kHz samples.
pub type Time = i64;
pub const SECOND: Time = 705_600_000;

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
        self.frame_time(self.frame_at(t + self.frame_time(1) / 2))
    }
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
    pub path: PathBuf,
    pub duration: Time,
    pub video: Option<VideoInfo>,
    /// OBS writes one stream per source (game, microphone, ...).
    pub audio_streams: u32,
    /// Folder in the media list. Empty means none.
    #[serde(default)]
    pub bin: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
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
    pub volume: f32,
    pub fade_in: Time,
    pub fade_out: Time,
    #[serde(default)]
    pub transform: Transform,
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

    /// Volume with fades applied, at timeline time `t`.
    pub fn gain(&self, t: Time) -> f32 {
        let ramp = |distance: Time, length: Time| {
            if length > 0 {
                (distance as f64 / length as f64).clamp(0.0, 1.0) as f32
            } else {
                1.0
            }
        };
        self.volume * ramp(t - self.start, self.fade_in) * ramp(self.end() - t, self.fade_out)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub kind: TrackKind,
    pub muted: bool,
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn clip_at(&self, t: Time) -> Option<&Clip> {
        self.clips.iter().find(|c| c.contains(t))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub media: Vec<Media>,
    pub tracks: Vec<Track>,
    pub rate: Rate,
    pub size: (u32, u32),
    /// Marked times, sorted.
    #[serde(default)]
    pub markers: Vec<Time>,
    next_id: u32,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            media: Vec::new(),
            tracks: vec![Track {
                kind: TrackKind::Video,
                muted: false,
                clips: Vec::new(),
            }],
            rate: Rate { num: 60, den: 1 },
            size: (1920, 1080),
            markers: Vec::new(),
            next_id: 1,
        }
    }
}

impl Project {
    pub fn media(&self, id: u32) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id)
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

    /// Every picture at `t`, bottom first.
    pub fn layers(&self, t: Time) -> Vec<&Clip> {
        self.tracks
            .iter()
            .filter(|tr| tr.kind == TrackKind::Video && !tr.muted)
            .filter_map(|tr| tr.clip_at(t))
            .collect()
    }

    /// The picture at `t`: the highest unmuted video track that has a clip there.
    pub fn visible(&self, t: Time) -> Option<&Clip> {
        self.tracks
            .iter()
            .rev()
            .filter(|tr| tr.kind == TrackKind::Video && !tr.muted)
            .find_map(|tr| tr.clip_at(t))
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }
}
