//! Background removal: which source frames of a file have their person matte worked out.
use crate::{Project, Time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The mattes of one file: the opacity of every analysed source frame, kept in `path`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Matte {
    #[serde(with = "crate::paths")]
    pub path: PathBuf,
    /// Source times analysed, sorted and apart.
    pub done: Vec<(Time, Time)>,
}

impl Matte {
    /// The same with `range` analysed too.
    pub fn with(mut self, range: (Time, Time)) -> Self {
        self.done.push(range);
        self.done.sort();
        let mut merged: Vec<(Time, Time)> = Vec::new();
        for (from, to) in self.done {
            match merged.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => merged.push((from, to)),
            }
        }
        self.done = merged;
        self
    }

    pub fn covers(&self, (from, to): (Time, Time)) -> bool {
        self.done.iter().any(|&(a, b)| a <= from && to <= b)
    }
}

impl Project {
    /// Whether the person has been found in every part of the source that `clip` shows.
    pub fn matte_analysed(&self, clip: u32) -> bool {
        let Some(c) = self.clip(clip) else { return false };
        let range = (c.source_in, c.source_in + c.source_len());
        self.media(c.media)
            .and_then(|m| m.matte.as_ref())
            .is_some_and(|m| m.covers(range))
    }

    pub fn set_matte(&mut self, media: u32, matte: Matte) {
        if let Some(m) = self.media.iter_mut().find(|m| m.id == media) {
            m.matte = Some(matte);
        }
    }
}

#[cfg(test)]
#[path = "tests/matte.rs"]
mod tests;
