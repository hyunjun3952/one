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
    #[must_use]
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

    pub(crate) fn covers(&self, (from, to): (Time, Time)) -> bool {
        self.done.iter().any(|&(a, b)| a <= from && to <= b)
    }
}

impl Project {
    /// The part of the source that `clip` shows, with what it plays past its end under the transition of the clip
    /// after it.
    pub fn matte_range(&self, clip: u32) -> Option<(Time, Time)> {
        let track = self.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == clip))?;
        let c = track.clips.iter().find(|c| c.id == clip)?;
        let next = track.clip_at(c.end()).filter(|n| n.start == c.end());
        let past = next.and_then(|n| Some(n.transition?.duration.min(n.duration)));
        let beyond = c.source_at(c.duration + past.unwrap_or(0));
        let (from, to) = (c.source_in, c.source_in + c.source_len());
        let end = self.source_length(c.media).max(to);
        Some((from.min(beyond), to.max(beyond).min(end)))
    }

    /// Whether the person has been found in every part of the source that `clip` shows.
    pub fn matte_analysed(&self, clip: u32) -> bool {
        let Some((c, range)) = self.clip(clip).zip(self.matte_range(clip)) else {
            return false;
        };
        self.media(c.media)
            .and_then(|m| m.matte.as_ref())
            .is_some_and(|m| m.covers(range))
    }

    /// Nesting copies a media entry into the sequence under the same id, so every copy of it gets the
    /// mattes: one left behind would still show its background.
    pub fn set_matte(&mut self, media: u32, matte: Matte) {
        for m in &mut self.media {
            if m.id == media {
                m.matte = Some(matte.clone());
            } else if let Some(crate::Generated::Sequence(inner)) = &mut m.generated {
                inner.set_matte(media, matte.clone());
            }
        }
    }

    /// The media entry wherever it is, inside nested sequences too: nesting a clip moves its file in there.
    pub fn media_nested(&self, media: u32) -> Option<&crate::Media> {
        self.media.iter().find_map(|m| match &m.generated {
            _ if m.id == media => Some(m),
            Some(crate::Generated::Sequence(inner)) => inner.media_nested(media),
            _ => None,
        })
    }
}

#[cfg(test)]
#[path = "tests/matte.rs"]
mod tests;
