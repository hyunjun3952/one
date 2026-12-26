//! Copies of clips, to put somewhere else on the timeline.
use crate::{Clip, Generated, Media, Project, Time, TrackKind};

/// Clips taken off a timeline, each with the place of its track among those of its kind, and their media,
/// for a timeline that lacks them (a nested sequence and the one around it).
#[derive(Clone, Debug, Default)]
pub struct Copied(Vec<(TrackKind, usize, Clip)>, Vec<Media>);

impl Copied {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Project {
    /// The whole groups of these clips.
    pub fn copy_clips(&self, clips: &[u32]) -> Copied {
        let groups: Vec<u32> = clips.iter().filter_map(|&id| Some(self.clip(id)?.group)).collect();
        let mut copied = Vec::new();
        for kind in [TrackKind::Video, TrackKind::Audio] {
            for (n, track) in self.tracks_of(kind).into_iter().enumerate() {
                let mut before = None;
                for c in self.tracks[track].clips.iter().filter(|c| groups.contains(&c.group)) {
                    let mut c = c.clone();
                    // It dissolved from a neighbour that is not copied.
                    if before.replace(c.end()) != Some(c.start) {
                        c.transition = None;
                    }
                    copied.push((kind, n, c));
                }
            }
        }
        let media = self
            .media
            .iter()
            .filter(|m| copied.iter().any(|c| c.2.media == m.id))
            .cloned()
            .collect();
        Copied(copied, media)
    }

    /// The media a copied clip uses here: its own, the file at the same path, or one added.
    fn paste_media(&mut self, copied: &Copied, id: u32, added: &mut Vec<(u32, u32)>) -> Option<u32> {
        let m = copied.1.iter().find(|m| m.id == id)?;
        // A sequence is taken as it is now. A title or an adjustment layer as it was copied.
        let same = |o: &Media| {
            o.path == m.path
                && match (&o.generated, &m.generated) {
                    (Some(Generated::Sequence(_)), Some(Generated::Sequence(_))) => true,
                    (here, there) => here == there,
                }
        };
        if self.media(id).is_some_and(same) {
            return Some(id);
        }
        if let Some(&(_, here)) = added.iter().find(|a| a.0 == id) {
            return Some(here);
        }
        let here = self.adopt(m);
        added.push((id, here));
        Some(here)
    }

    /// Puts the copies down, the earliest at `at`: each on its own track, or on one above where that is
    /// taken. Returns the new clips.
    pub fn paste(&mut self, copied: &Copied, at: Time) -> Vec<u32> {
        let Some(first) = copied.0.iter().map(|c| c.2.start).min() else {
            return Vec::new();
        };
        let shift = self.on_timeline(at) - first;
        if copied.0.iter().any(|c| c.2.end() + shift >= crate::TIMELINE_LIMIT) {
            return Vec::new();
        }
        let mut groups: Vec<(u32, u32)> = Vec::new();
        let mut new = Vec::new();
        let mut medias: Vec<(u32, u32)> = Vec::new();
        for (kind, n, clip) in &copied.0 {
            let Some(media) = self.paste_media(copied, clip.media, &mut medias) else {
                continue;
            };
            let mut clip = Clip { media, ..clip.clone() };
            // The sequence may have got shorter since the copy.
            if clip.speed != 0 && !clip.fit_source(self.source_length(media), self.rate) {
                continue;
            }
            let group = match groups.iter().find(|g| g.0 == clip.group) {
                Some(g) => g.1,
                None => {
                    let group = self.id();
                    groups.push((clip.group, group));
                    group
                }
            };
            let mut clip = Clip {
                id: self.id(),
                group,
                start: clip.start + shift,
                ..clip
            };
            let tracks = self.tracks_of(*kind);
            // Its own track, then those above, which show over it, never one below.
            let own = tracks
                .get(*n)
                .copied()
                .filter(|&i| !self.tracks[i].locked && self.free(i, clip.start, clip.end(), 0));
            let track = own
                .or_else(|| {
                    let above = tracks.iter().skip(n + 1).copied();
                    above
                        .filter(|&i| {
                            let t = &self.tracks[i];
                            !t.muted && !t.locked && !t.mix.duck
                        })
                        .find(|&i| self.free(i, clip.start, clip.end(), 0))
                })
                .unwrap_or_else(|| self.add_track(*kind));
            // The neighbour it dissolves from came just before it, but maybe onto another track.
            let mut there = self.tracks[track].clips.iter();
            if !there.any(|c| new.last() == Some(&c.id) && c.end() == clip.start) {
                clip.transition = None;
            }
            new.push(clip.id);
            self.insert(track, clip);
        }
        self.separate_titles();
        new
    }
}

#[cfg(test)]
#[path = "tests/clipboard.rs"]
mod tests;
