//! Large made-up projects, for measuring how edits, playback and drawing scale with the number of clips.

use crate::{Clip, Project, Rate, SECOND, Time, Track, TrackKind, VideoInfo};
use std::path::Path;

/// `clips` one-second clips of one long file, spread evenly over `tracks` picture tracks (each from the start,
/// so that `tracks` pictures show at once), and under the first of them its sound, linked to it as an import
/// links it. Each clip is the next second of the file.
pub fn cut_up(path: &Path, clips: usize, tracks: usize) -> Project {
    let tracks = tracks.clamp(1, crate::MAX_TRACKS);
    let per_track = clips.div_ceil(tracks);
    let mut p = Project::default();
    let info = VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    };
    let media = p.add_media(path.to_owned(), per_track.max(1) as Time * SECOND, Some(info), 1);
    p.tracks = (0..tracks).map(|_| Track::new(TrackKind::Video)).collect();
    p.tracks.push(Track::new(TrackKind::Audio));
    let audio = tracks;
    for n in 0..clips {
        let (track, at) = (n % tracks, (n / tracks) as Time * SECOND);
        let group = p.id();
        let clip = |id| Clip {
            id,
            media,
            stream: 0,
            group,
            start: at,
            source_in: at,
            duration: SECOND,
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transform: Default::default(),
            speed: 100,
            ramp: None,
            enter: Default::default(),
            blend: Default::default(),
            transition: None,
            keys: Vec::new(),
            stabilized: false,
            look: Default::default(),
        };
        let picture = clip(group);
        p.tracks[track].clips.push(picture);
        if track == 0 {
            let id = p.id();
            p.tracks[audio].clips.push(clip(id));
        }
    }
    p
}
