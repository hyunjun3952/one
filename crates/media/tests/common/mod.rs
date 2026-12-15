//! What the test programs of this folder share. Each takes what it needs.
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs the ffmpeg command, which overwrites and says only what goes wrong.
pub fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .expect("ffmpeg command");
    assert!(status.success(), "ffmpeg {args:?}");
}

/// An empty folder for one test.
pub fn dir(name: &str) -> PathBuf {
    let suite = env!("CARGO_CRATE_NAME");
    let d = std::env::temp_dir().join(format!("one-{suite}-{name}-{}", std::process::id()));
    // A process id comes round again, with what that run left.
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The luma of frame `n` in footage made with `lum='mod(N*37,200)+28'`: a decoded picture says which it is.
pub fn level(n: i64) -> i64 {
    (n * 37).rem_euclid(200) + 28
}

/// A 2 s 30 fps 640x360 grey clip with a 440 Hz tone. Frame n has luma 28 + n * 3.
pub fn grey_clip(dir: &Path, more: &[&str]) -> PathBuf {
    let out = dir.join("source.mp4");
    let video = "color=black:s=640x360:r=30:d=2,format=yuv420p,geq=lum='28+N*3':cb=128:cr=128";
    let tone = "sine=f=440:r=48000:d=2,volume=4";
    let inputs = ["-f", "lavfi", "-i", video, "-f", "lavfi", "-i", tone];
    let codecs = ["-c:v", "h264_nvenc", "-qp", "8", "-c:a", "aac", "-shortest"];
    ffmpeg(&[&inputs[..], &codecs, more, &[out.to_str().unwrap()]].concat());
    out
}
