//! The targets of PLAN.md section 3 that can be measured without a window. Run with `scripts/bench.sh`.
//! Needs the ffmpeg command and an NVIDIA GPU. The sources are synthetic, which decodes more easily than a
//! real recording: compare runs of this with each other, not with other editors.
use one_core::{Project, SECOND, Time};
use one_media::{Cursor, Export, Mixer, export, probe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const SECONDS: i64 = 20;
const FPS: i64 = 60;

/// 1080p60 with a keyframe every 250 frames, as OBS writes it, and a tone.
fn source(dir: &Path) -> PathBuf {
    encoded(dir, "source.mp4", "h264_nvenc", "yuv420p")
}

/// The same picture in another pixel format, which the decoder hands over in a form that needs converting.
fn encoded(dir: &Path, name: &str, encoder: &str, pix_fmt: &str) -> PathBuf {
    let out = dir.join(name);
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=s=1920x1080:r={FPS}:d={SECONDS}"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("sine=r=48000:d={SECONDS}"))
        .args(["-c:v", encoder, "-g", "250", "-b:v", "12M", "-pix_fmt", pix_fmt])
        .args(["-c:a", "aac", "-shortest"])
        .arg(&out)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    out
}

fn time(frame: i64) -> Time {
    frame * SECOND / FPS + SECOND / FPS / 2
}

/// Pictures a second when `frames` are read in the order given.
fn reading(src: &Path, frames: impl Iterator<Item = i64>) -> f64 {
    let mut cursor = Cursor::open(src).unwrap();
    let (start, mut count) = (Instant::now(), 0);
    for n in frames {
        cursor.frame_at(time(n)).unwrap();
        count += 1;
    }
    count as f64 / start.elapsed().as_secs_f64()
}

#[test]
#[ignore = "timing; run scripts/bench.sh"]
fn targets() {
    one_media::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = source(&dir);
    let frames = SECONDS * FPS;

    println!("decode forwards: {:.0} fps (needs {FPS})", reading(&src, 0..frames));
    for (name, encoder, pix_fmt) in [
        ("10 bit", "hevc_nvenc", "yuv420p10le"),
        ("4:4:4", "h264_nvenc", "yuv444p"),
    ] {
        let other = encoded(&dir, "other.mp4", encoder, pix_fmt);
        println!(
            "decode forwards, {name}: {:.0} fps (needs {FPS})",
            reading(&other, 0..frames)
        );
    }
    println!(
        "decode backwards: {:.0} fps (needs {FPS})",
        reading(&src, (0..frames).rev())
    );

    // Jumps all over the file, the same ones every run.
    let mut cursor = Cursor::open(&src).unwrap();
    let mut took: Vec<f64> = (1..=50)
        .map(|i| {
            let start = Instant::now();
            cursor.frame_at(time(i * 487 % frames)).unwrap();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    println!(
        "seek: median {:.0} ms, worst {:.0} ms (target 100)",
        took[took.len() / 2],
        took[took.len() - 1]
    );

    let info = probe(&src).unwrap();
    let mut p = Project::default();
    let id = p.add_media(src.clone(), info.duration, info.video, info.audio_streams);
    p.append(id);
    let start = Instant::now();
    export(&p, &Export::youtube(&p, dir.join("out.mp4")), |_, _| true).unwrap();
    println!(
        "export 1080p60 H.264: {:.1}x real time (target 2)",
        SECONDS as f64 / start.elapsed().as_secs_f64()
    );

    let mut mixer = Mixer::new(48_000);
    let start = Instant::now();
    for block in 0..SECONDS * 100 {
        mixer.mix(&p, block * 480, 480).unwrap();
    }
    println!(
        "sound mix: {:.0}x real time",
        SECONDS as f64 / start.elapsed().as_secs_f64()
    );
    assert_eq!(mixer.take_failure(), None);
    std::fs::remove_dir_all(dir).unwrap();
}
