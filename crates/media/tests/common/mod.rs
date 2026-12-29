//! Shared helpers for media integration tests.
#![allow(dead_code, reason = "no test target uses all of it")]
use one_core::Project;
use one_media::{Export, export};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs FFmpeg with output overwriting and error-only logging.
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
    // Remove files left by a previous run with the same process ID.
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
    let codecs = [
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-qp",
        "8",
        "-c:a",
        "aac",
        "-shortest",
    ];
    ffmpeg(&[&inputs[..], &codecs, more, &[out.to_str().unwrap()]].concat());
    out
}

/// A project with the whole of `source` on the timeline, and the group of its clips.
pub fn project_of(source: &Path) -> (Project, u32) {
    let info = one_media::probe(source).unwrap();
    let mut p = Project::default();
    let media = p.add_media(source.into(), info.duration, info.video, info.audio_streams);
    let group = p.append(media).unwrap();
    (p, group)
}

/// A 1080p H.264 test pattern of `seconds` at `rate` frames a second, in `dir`.
pub fn hd_pattern(dir: &Path, rate: u32, seconds: u32) -> PathBuf {
    let out = dir.join("hd.mp4");
    let video = format!("testsrc2=s=1920x1080:r={rate}:d={seconds}");
    let encode = ["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"];
    ffmpeg(&[&["-f", "lavfi", "-i", &video][..], &encode, &[out.to_str().unwrap()]].concat());
    out
}

/// Prints a measurement that `scripts/bench-report.sh` saves and compares. More is better if `name` ends in " fps",
/// less if not. The report keeps two decimals.
pub fn metric(name: &str, value: f64) {
    println!("ONE_METRIC|{name}|{value}");
}

/// Saves the usual and prints the worst of 100 runs of `once`, which gives the milliseconds of the part measured. The
/// middle one, since another program can hold up a few.
pub fn cost(name: &str, once: impl FnMut() -> f64) {
    let mut took: Vec<f64> = std::iter::repeat_with(once).take(100).collect();
    took.sort_by(f64::total_cmp);
    metric(&format!("{name} ms"), took[50]);
    println!("{name}: {:.1} ms a frame, worst {:.1} ms", took[50], took[99]);
}

/// Writes `p` as for YouTube to out.mp4 in `dir`.
pub fn exported(p: &Project, dir: &Path) -> PathBuf {
    let out = dir.join("out.mp4");
    export(p, &Export::youtube(p, out.clone()), |_, _| true).unwrap();
    out
}
