//! What the integration tests of this crate share.
#![allow(dead_code, reason = "no test target uses all of it")]
use one_core::{Cue, Project, Rate, SECOND, Time, VideoInfo, load, save};

pub const S: Time = SECOND;

pub fn video(width: u32, height: u32) -> VideoInfo {
    VideoInfo {
        width,
        height,
        rate: Rate { num: 60, den: 1 },
    }
}

/// A project with one film of `seconds` and one sound stream on V1 and A1, and its group.
pub fn film(seconds: i64) -> (Project, u32) {
    let mut p = Project::default();
    let media = p.add_media("film.mkv".into(), seconds * S, Some(video(1920, 1080)), 1);
    let group = p.append(media).unwrap();
    (p, group)
}

/// Puts a silent film of `seconds` over the others at `at` seconds. Returns its group.
pub fn cover(p: &mut Project, at: i64, seconds: i64) -> u32 {
    let media = p.add_media(
        format!("cover{seconds}.mkv").into(),
        seconds * S,
        Some(video(1920, 1080)),
        0,
    );
    p.overlay(media, at * S).unwrap()
}

/// A title of `seconds` over everything at `at` seconds. Returns its group.
pub fn title(p: &mut Project, at: i64, seconds: i64) -> u32 {
    let clip = p.add_title(at * S, seconds * S, Default::default());
    p.clip(clip).unwrap().group
}

/// Subtitles of one second at each of `starts` seconds, and a marker with each.
pub fn say(p: &mut Project, starts: &[i64]) {
    for &start in starts {
        p.subtitles.push(Cue {
            start: start * S,
            duration: S,
            text: start.to_string(),
            words: Vec::new(),
            style: Default::default(),
        });
        p.toggle_marker(start * S);
    }
}

/// The starts of the subtitles, in milliseconds.
pub fn said(p: &Project) -> Vec<i64> {
    p.subtitles.iter().map(|c| c.start / (S / 1000)).collect()
}

/// The markers, in milliseconds.
pub fn marked(p: &Project) -> Vec<i64> {
    p.markers.iter().map(|m| m.at / (S / 1000)).collect()
}

/// An empty folder of this test alone, taken away when dropped.
pub struct Folder(pub std::path::PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("one-core-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// `p` saved and read back.
    pub fn round_trip(&self, p: &Project) -> anyhow::Result<Project> {
        let path = self.0.join("p.one");
        save(p, &path)?;
        load(&path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
