//! Jumps through a file with keyframes far apart, as a recorder writes it: what is read again and what is shown.
mod common;

use common::{dir, ffmpeg};
use one_core::{SECOND, Time};
use one_media::Cursor;
use std::cell::Cell;
use std::path::{Path, PathBuf};

const FPS: i64 = 30;
/// A keyframe every 4 s: frames 0, 120, 240.
const GOP: i64 = 120;

/// The middle of frame `n`.
fn at(n: i64) -> Time {
    n * SECOND / FPS + SECOND / FPS / 2
}

/// The frame a picture time is, to the nearest: MPEG-TS times are off by the rounding of the container start.
fn frame(t: Time) -> i64 {
    (t * FPS + SECOND / 2).div_euclid(SECOND)
}

/// 12 s of 640x360 with B-frames and a keyframe every `GOP` frames, in the container `extension` names.
fn recording(dir: &Path, extension: &str) -> PathBuf {
    let out = dir.join(format!("recording.{extension}"));
    let video = format!("testsrc2=s=640x360:r={FPS}:d=12");
    let gop = GOP.to_string();
    let codec = ["-c:v", "h264_nvenc", "-g", &gop, "-bf", "2", "-pix_fmt", "yuv420p"];
    ffmpeg(&[&["-f", "lavfi", "-i", &video][..], &codec, &[out.to_str().unwrap()]].concat());
    out
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn a_jump_ahead_inside_one_group_of_pictures_reads_on_instead_of_seeking() {
    one_media::init().unwrap();
    let d = dir("inside");
    for extension in ["mp4", "mkv"] {
        let src = recording(&d, extension);
        let mut cursor = Cursor::open(&src).unwrap();
        assert_eq!(frame(cursor.frame_at(at(15)).unwrap().pts), 15);
        let seeks = cursor.seeks;
        // 3 s on, past what the next picture is near, but the keyframe a seek lands on is behind it.
        assert!(cursor.is_near(at(105)), "{extension}");
        assert_eq!(frame(cursor.frame_at(at(105)).unwrap().pts), 105, "{extension}");
        assert_eq!(
            cursor.seeks, seeks,
            "{extension}: seeked back to the keyframe it had read"
        );
        // Past the next keyframe a seek is the shorter way.
        assert!(!cursor.is_near(at(200)), "{extension}");
        assert_eq!(frame(cursor.frame_at(at(200)).unwrap().pts), 200, "{extension}");
        assert_eq!(cursor.seeks, seeks + 1, "{extension}");
        // Within two seconds of the current frame, an indexed keyframe still makes a seek cheaper.
        assert_eq!(frame(cursor.frame_at(at(250)).unwrap().pts), 250, "{extension}");
        assert_eq!(cursor.seeks, seeks + 2, "{extension}");
        // Going back still seeks.
        assert!(!cursor.is_near(at(10)), "{extension}");
        drop(cursor);
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn a_glimpse_far_away_shows_the_keyframe_before_it_and_the_exact_picture_reads_on() {
    one_media::init().unwrap();
    let d = dir("glimpse");
    // MPEG-TS has no index: the glimpse needs none.
    for extension in ["mp4", "mkv", "ts"] {
        let src = recording(&d, extension);
        let mut cursor = Cursor::open(&src).unwrap();
        let glimpse = cursor.glimpse(at(200)).unwrap();
        assert_eq!(
            frame(glimpse.pts),
            GOP,
            "{extension}: the keyframe at or before frame 200"
        );
        let seeks = cursor.seeks;
        assert_eq!(frame(cursor.frame_at(at(200)).unwrap().pts), 200, "{extension}");
        assert_eq!(
            cursor.seeks, seeks,
            "{extension}: the exact picture goes on from the glimpse"
        );
        // At or near what was just shown it is exact.
        assert_eq!(frame(cursor.glimpse(at(200)).unwrap().pts), 200, "{extension}");
        assert_eq!(frame(cursor.glimpse(at(201)).unwrap().pts), 201, "{extension}");
        drop(cursor);
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn glimpses_ahead_inside_one_group_never_go_back_and_get_there() {
    one_media::init().unwrap();
    let d = dir("ahead");
    let src = recording(&d, "mp4");
    let mut cursor = Cursor::open(&src).unwrap();
    cursor.frame_at(at(10)).unwrap();
    let seeks = cursor.seeks;
    // Dragged on to frame 115: each glimpse decodes for a moment, at least one picture, and shows how far it got.
    let mut shown = 10;
    for _ in 0..200 {
        let now = frame(cursor.glimpse(at(115)).unwrap().pts);
        assert!((shown..=115).contains(&now), "went from {shown} to {now}");
        shown = now;
        if shown == 115 {
            break;
        }
    }
    assert_eq!(shown, 115);
    assert_eq!(cursor.seeks, seeks, "went back to the keyframe");
    drop(cursor);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn a_read_given_up_leaves_the_cursor_where_it_got_to() {
    one_media::init().unwrap();
    let d = dir("give-up");
    let src = recording(&d, "mp4");
    let mut cursor = Cursor::open(&src).unwrap();
    let asked = Cell::new(0);
    let give_up = || {
        asked.set(asked.get() + 1);
        asked.get() > 5
    };
    assert!(cursor.frame_until(at(110), &give_up).unwrap().is_none());
    let seeks = cursor.seeks;
    assert!(frame(cursor.position()) < 110);
    // What it read is not read again.
    assert_eq!(frame(cursor.frame_at(at(110)).unwrap().pts), 110);
    assert_eq!(cursor.seeks, seeks);
    // Not given up, it answers as `frame_at` does.
    let got = cursor.frame_until(at(230), &|| false).unwrap().unwrap();
    assert_eq!(frame(got.pts), 230);
    drop(cursor);
    std::fs::remove_dir_all(d).unwrap();
}
