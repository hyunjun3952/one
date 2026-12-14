//! Background removal: which source frames of a file have their person matte worked out.
use crate::{Project, Time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The mattes of one file: the opacity of every analysed source frame, kept in `path`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Matte {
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
    /// The source times a clip with background removal still needs analysed. None when there is nothing to do.
    pub fn matte_missing(&self, clip: u32) -> Option<(Time, Time)> {
        let c = self.clip(clip)?;
        let media = self.media(c.media)?;
        if !c.look.matte || media.generated.is_some() || media.is_still() {
            return None;
        }
        let range = (c.source_in, c.source_in + c.source_len());
        (!media.matte.as_ref().is_some_and(|m| m.covers(range))).then_some(range)
    }

    pub fn set_matte(&mut self, media: u32, matte: Matte) {
        if let Some(m) = self.media.iter_mut().find(|m| m.id == media) {
            m.matte = Some(matte);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Look, SECOND};

    #[test]
    fn ranges_merge_and_cover() {
        let m = Matte::default().with((10, 20)).with((30, 40)).with((15, 32));
        assert_eq!(m.done, vec![(10, 40)]);
        assert!(m.covers((12, 40)) && !m.covers((5, 12)));
        let apart = Matte::default().with((30, 40)).with((0, 5));
        assert_eq!(apart.done, vec![(0, 5), (30, 40)]);
        assert!(!apart.covers((4, 31)));
    }

    #[test]
    fn mattes_stay_with_a_moved_file_and_go_with_a_changed_one() {
        let mut p = Project::default();
        let video = |width| {
            Some(crate::VideoInfo {
                width,
                height: 1080,
                rate: crate::Rate { num: 30, den: 1 },
            })
        };
        let media = p.add_media("a.mp4".into(), 10 * SECOND, video(1920), 0);
        p.set_matte(media, Matte::default().with((0, 10 * SECOND)));
        p.relink(media, "moved/a.mp4".into(), 10 * SECOND, video(1920), 0)
            .unwrap();
        assert!(p.media(media).unwrap().matte.is_some());
        for (duration, width) in [(12 * SECOND, 1920), (12 * SECOND, 1280)] {
            p.set_matte(media, Matte::default().with((0, SECOND)));
            p.relink(media, "moved/a.mp4".into(), duration, video(width), 0)
                .unwrap();
            assert!(p.media(media).unwrap().matte.is_none(), "{duration} {width}");
        }
    }

    #[test]
    fn a_clip_needs_analysis_until_its_source_range_is_covered() {
        let mut p = Project::default();
        let video = crate::VideoInfo {
            width: 1920,
            height: 1080,
            rate: crate::Rate { num: 30, den: 1 },
        };
        let media = p.add_media("a.mp4".into(), 10 * SECOND, Some(video), 0);
        p.append(media);
        let clip = p.clips().next().unwrap().id;
        assert_eq!(p.matte_missing(clip), None);
        p.set_look(
            clip,
            Look {
                matte: true,
                ..Look::default()
            },
        );
        assert_eq!(p.matte_missing(clip), Some((0, 10 * SECOND)));
        p.set_matte(media, Matte::default().with((0, 4 * SECOND)));
        assert_eq!(p.matte_missing(clip), Some((0, 10 * SECOND)));
        p.set_matte(
            media,
            p.media(media)
                .unwrap()
                .matte
                .clone()
                .unwrap()
                .with((4 * SECOND, 10 * SECOND)),
        );
        assert_eq!(p.matte_missing(clip), None);
        // Saved and read back.
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.media(media).unwrap().matte, p.media(media).unwrap().matte);
        assert!(back.clip(clip).unwrap().look.matte);
    }
}
