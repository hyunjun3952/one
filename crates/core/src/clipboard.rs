//! Copies of clips, to put somewhere else on the timeline.
use crate::{Clip, Media, Project, Time, TrackKind};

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
                let picked = self.tracks[track].clips.iter().filter(|c| groups.contains(&c.group));
                copied.extend(picked.map(|c| (kind, n, c.clone())));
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
        let same = |o: &Media| o.path == m.path && o.generated.is_some() == m.generated.is_some();
        if self.media(id).is_some_and(same) {
            return Some(id);
        }
        if let Some(&(_, here)) = added.iter().find(|a| a.0 == id) {
            return Some(here);
        }
        let here = match self.media.iter().find(|o| m.generated.is_none() && o.path == m.path) {
            Some(file) => file.id,
            None => {
                let here = self.id();
                self.media.push(Media { id: here, ..m.clone() });
                here
            }
        };
        added.push((id, here));
        Some(here)
    }

    /// Puts the copies down, the earliest at `at`: each on its own track, or on one above where that is
    /// taken. Returns the new clips.
    pub fn paste(&mut self, copied: &Copied, at: Time) -> Vec<u32> {
        let Some(first) = copied.0.iter().map(|c| c.2.start).min() else {
            return Vec::new();
        };
        let shift = self.rate.snap(at.max(0)) - first;
        let mut groups: Vec<(u32, u32)> = Vec::new();
        let mut new = Vec::new();
        let mut medias: Vec<(u32, u32)> = Vec::new();
        for (kind, n, clip) in &copied.0 {
            let Some(media) = self.paste_media(copied, clip.media, &mut medias) else {
                continue;
            };
            let mut clip = Clip { media, ..clip.clone() };
            // The sequence may have got shorter since the copy.
            if clip.speed != 0 && !clip.fit_source(self.source_length(media)) {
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
            let clip = Clip {
                id: self.id(),
                group,
                start: clip.start + shift,
                // It dissolved from a neighbour it does not have here.
                transition: None,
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
            new.push(clip.id);
            self.insert(track, clip);
        }
        self.separate_titles();
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SECOND, Title, VideoInfo};

    /// One filmed clip of two seconds: picture on V1, sound on A1.
    fn project() -> Project {
        let mut p = Project::default();
        let rate = crate::Rate { num: 30, den: 1 };
        let video = Some(VideoInfo {
            width: 64,
            height: 48,
            rate,
        });
        let id = p.add_media("a.mp4".into(), 2 * SECOND, video, 1);
        p.append(id);
        p
    }

    fn all(p: &Project) -> Vec<u32> {
        p.clips().map(|c| c.id).collect()
    }

    #[test]
    fn a_copy_keeps_its_tracks_its_group_and_its_settings() {
        let mut p = project();
        p.tracks[0].clips[0].volume = 0.5;
        // One clip of a group stands for all of it.
        let copied = p.copy_clips(&all(&p)[..1]);
        let new = p.paste(&copied, 3 * SECOND);
        assert_eq!(new.len(), 2);
        assert_eq!(p.tracks.len(), 2);
        let [picture, sound] = [0, 1].map(|t| &p.tracks[t].clips[1]);
        assert_eq!(
            (picture.start, picture.duration, picture.volume),
            (3 * SECOND, 2 * SECOND, 0.5)
        );
        assert_eq!(picture.group, sound.group);
        assert_ne!(picture.group, p.tracks[0].clips[0].group);
    }

    #[test]
    fn pasting_over_clips_goes_to_tracks_above() {
        let mut p = project();
        let copied = p.copy_clips(&all(&p));
        p.paste(&copied, SECOND);
        assert_eq!(p.tracks_of(TrackKind::Video).len(), 2);
        assert_eq!(p.tracks_of(TrackKind::Audio).len(), 2);
        let above = p.tracks_of(TrackKind::Video)[1];
        assert_eq!(p.tracks[above].clips[0].start, SECOND);
    }

    #[test]
    fn a_pasted_title_has_its_own_text() {
        let mut p = Project::default();
        let id = p.add_title(0, SECOND, Title::templates()[0].1.clone()).unwrap();
        let copied = p.copy_clips(&[id]);
        let new = p.paste(&copied, 2 * SECOND);
        assert_ne!(p.clip(new[0]).unwrap().media, p.clip(id).unwrap().media);
    }

    #[test]
    fn a_clip_pasted_elsewhere_brings_its_media() {
        let p = project();
        let copied = p.copy_clips(&all(&p));
        let mut other = Project::default();
        assert_eq!(other.paste(&copied, 0).len(), 2);
        assert_eq!(other.files(), p.files());
        assert!(p.copy_clips(&[9999]).is_empty());
    }
}
