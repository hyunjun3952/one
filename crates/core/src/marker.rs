//! Markers: a point on the timeline with a colour and a note, which also name the chapters.
use crate::{Project, Time};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum MarkerColor {
    #[default]
    Yellow,
    Red,
    Green,
    Blue,
    Purple,
}

impl MarkerColor {
    pub const ALL: [MarkerColor; 5] = [Self::Yellow, Self::Red, Self::Green, Self::Blue, Self::Purple];
}

/// A note is one line and at most this many characters: it ends up in a chapter list.
pub(crate) const NOTE_LIMIT: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct Marker {
    pub at: Time,
    pub color: MarkerColor,
    pub note: String,
}

impl Marker {
    pub fn new(at: Time) -> Self {
        Self {
            at,
            color: MarkerColor::default(),
            note: String::new(),
        }
    }
}

impl PartialEq<Time> for Marker {
    fn eq(&self, other: &Time) -> bool {
        self.at == *other
    }
}

/// A plain marker is written as its time alone, as before markers had notes, so older versions still open the file.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Plain(Time),
    Full { at: Time, color: MarkerColor, note: String },
}

impl From<Stored> for Marker {
    fn from(stored: Stored) -> Self {
        match stored {
            Stored::Plain(at) => Marker::new(at),
            Stored::Full { at, color, note } => Marker { at, color, note },
        }
    }
}

impl From<Marker> for Stored {
    fn from(m: Marker) -> Self {
        if m.color == MarkerColor::default() && m.note.is_empty() {
            Stored::Plain(m.at)
        } else {
            Stored::Full {
                at: m.at,
                color: m.color,
                note: m.note,
            }
        }
    }
}

impl Project {
    /// The marker at `t`, within half a frame.
    pub fn marker_at(&self, t: Time) -> Option<usize> {
        let half = self.rate.frame_time(1) / 2;
        self.markers.iter().position(|m| (m.at - t).abs() <= half)
    }

    /// Gives the marker at `t` a colour and a note. There is none to give it to: nothing happens.
    /// Spaces are kept as typed, so that a space can be typed at all; the caller trims when the field is
    /// left. A line break becomes a space: the note is one line.
    pub fn set_marker(&mut self, t: Time, color: MarkerColor, note: &str) {
        let Some(i) = self.marker_at(t) else { return };
        self.markers[i].color = color;
        self.markers[i].note = note
            .chars()
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .take(NOTE_LIMIT)
            .collect();
    }
}

#[cfg(test)]
#[path = "tests/marker.rs"]
mod tests;
