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
pub const NOTE_LIMIT: usize = 100;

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
    pub fn set_marker(&mut self, t: Time, color: MarkerColor, note: &str) {
        let Some(i) = self.marker_at(t) else { return };
        let one_line = note.split_whitespace().collect::<Vec<_>>().join(" ");
        self.markers[i].color = color;
        self.markers[i].note = one_line.chars().take(NOTE_LIMIT).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SECOND;

    #[test]
    fn a_marker_takes_a_colour_and_a_one_line_note() {
        let mut p = Project::default();
        p.toggle_marker(5 * SECOND);
        p.set_marker(5 * SECOND, MarkerColor::Red, "  인트로\n끝  ");
        assert_eq!(p.markers[0].note, "인트로 끝");
        assert_eq!(p.markers[0].color, MarkerColor::Red);
        // Nothing there: nothing is made.
        p.set_marker(9 * SECOND, MarkerColor::Blue, "x");
        assert_eq!(p.markers.len(), 1);
        p.set_marker(5 * SECOND, MarkerColor::Red, &"가".repeat(500));
        assert_eq!(p.markers[0].note.chars().count(), NOTE_LIMIT);
    }

    #[test]
    fn a_plain_marker_is_still_a_number_in_the_file_and_old_files_open() {
        let mut p = Project::default();
        p.toggle_marker(SECOND);
        p.toggle_marker(2 * SECOND);
        p.set_marker(2 * SECOND, MarkerColor::Green, "a");
        let json = serde_json::to_value(&p.markers).unwrap();
        assert_eq!(json[0], serde_json::json!(SECOND));
        assert_eq!(json[1]["note"], "a");
        let back: Vec<Marker> = serde_json::from_value(json).unwrap();
        assert_eq!(back, p.markers);
        let old: Vec<Marker> = serde_json::from_str("[705600000, 1411200000]").unwrap();
        assert_eq!(old, [SECOND, 2 * SECOND]);
    }
}
