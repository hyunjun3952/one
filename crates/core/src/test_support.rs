//! What the tests of this crate share.
use crate::{Project, Rate, SECOND, VideoInfo};

/// The picture of a 60 fps recording.
pub(crate) fn video_info(width: u32, height: u32) -> Option<VideoInfo> {
    Some(VideoInfo {
        width,
        height,
        rate: Rate { num: 60, den: 1 },
    })
}

/// One 10 s 1080p recording with picture and one sound stream: the project, its group and picture clip.
pub(crate) fn one_recording() -> (Project, u32, u32) {
    let mut p = Project::default();
    let m = p.add_media("a.mkv".into(), 10 * SECOND, video_info(1920, 1080), 1);
    let group = p.append(m).unwrap();
    let video = p.tracks[0].clips[0].id;
    (p, group, video)
}

/// Loudness with no rhythm to it, one value per 10 ms, so that only one shift fits.
pub(crate) fn noise(mut x: u32, length: usize) -> Vec<u8> {
    (0..length)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect()
}
