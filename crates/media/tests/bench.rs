//! The timing targets that can be measured without a window: decoding, seeking, export speed and mixing. Run with `scripts/dev.sh bench`.
//! Needs the ffmpeg command and an NVIDIA GPU. The sources are synthetic, which decodes more easily than a
//! real recording: compare runs of this with each other, not with other editors.
mod common;

use common::project_of;
use one_core::{Blend, Look, Project, SECOND, Time};
use one_media::{Codec, Cursor, Export, Mixer, export};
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

fn exact(cursor: &mut Cursor, t: Time) {
    cursor.frame_at(t).unwrap();
}

fn glimpse(cursor: &mut Cursor, t: Time) {
    cursor.glimpse(t).unwrap();
}

fn seek_metrics(name: &str, sorted_ms: &[f64]) {
    for percentile in [50, 95, 99] {
        let index = (sorted_ms.len() * percentile).div_ceil(100) - 1;
        println!("ONE_METRIC|{name} p{percentile} ms|{}", sorted_ms[index]);
    }
}

/// How long fifty jumps take, to the places `at` gives for 1 to 50, read with `read`.
fn seeks(what: &str, mut cursor: Cursor, read: fn(&mut Cursor, Time), at: impl Fn(i64) -> i64) {
    let mut took: Vec<f64> = (1..=50)
        .map(|i| {
            let start = Instant::now();
            read(&mut cursor, at(i));
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    seek_metrics(what, &took);
    println!(
        "{what}: median {:.0} ms, worst {:.0} ms (target 100)",
        took[took.len() / 2],
        took[took.len() - 1]
    );
}

/// A folder and the 1080p60 source in it that the measurements below use.
fn set_up(tag: &str) -> (PathBuf, PathBuf) {
    one_media::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-bench-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = source(&dir);
    (dir, src)
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn decoding() {
    let (dir, src) = set_up("decode");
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
    std::fs::remove_dir_all(dir).unwrap();
}

/// How long each step of a drag takes to show a picture: 120 steps of `step` frames from frame 10, read with
/// `read` (exact or a glimpse), as the preview asks while the playhead is dragged.
fn scrub(what: &str, src: &Path, step: i64, read: fn(&mut Cursor, Time)) {
    let mut cursor = Cursor::open(src).unwrap();
    let frames = SECONDS * FPS;
    let mut took: Vec<f64> = (0..120)
        .map(|i| {
            let start = Instant::now();
            read(&mut cursor, time((10 + i * step) % frames));
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    seek_metrics(what, &took);
    println!(
        "{what}: median {:.1} ms, 90% {:.1} ms, worst {:.1} ms, {} seeks",
        took[took.len() / 2],
        took[took.len() * 9 / 10],
        took[took.len() - 1],
        cursor.seeks
    );
}

/// The scrubs below at a speed: slow is 10 frames a step (a third of a second at the preview's 30 steps a
/// second), fast 100 (more than a keyframe apart).
fn scrubs(name: &str, src: &Path) {
    for (speed, step) in [("slow", 10), ("fast", 100)] {
        scrub(&format!("{name} {speed} scrub, exact"), src, step, exact);
        scrub(&format!("{name} {speed} scrub, glimpse"), src, step, glimpse);
    }
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn seeking() {
    let (dir, src) = set_up("seek");
    let frames = SECONDS * FPS;

    // Jumps all over the file, the same ones every run.
    let jumps = |i| time(i * 487 % frames);
    seeks("seek", Cursor::open(&src).unwrap(), exact, jumps);
    seeks("glimpse", Cursor::open(&src).unwrap(), glimpse, jumps);
    scrubs("1080p", &src);

    // Repeat the same seeks in a proxy with keyframes every quarter second.
    let proxy = dir.join("proxy.mp4");
    one_media::make_proxy(&src, &proxy, |_| true).unwrap();
    seeks("seek in the proxy", Cursor::open_proxy(&proxy).unwrap(), exact, jumps);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The seeks and scrubs above in 4K HEVC, as a phone or a newer card records it.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn seeking_4k() {
    one_media::init().unwrap();
    let dir = exports_dir("seek-4k");
    let frames = SECONDS * FPS;
    let jumps = |i| time(i * 487 % frames);
    let uhd = dir.join("uhd.mp4");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=s=3840x2160:r={FPS}:d={SECONDS}"))
        .args(["-c:v", "hevc_nvenc", "-g", "250", "-b:v", "40M", "-pix_fmt", "yuv420p"])
        .arg(&uhd)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    seeks("4K HEVC seek", Cursor::open(&uhd).unwrap(), exact, jumps);
    seeks("4K HEVC glimpse", Cursor::open(&uhd).unwrap(), glimpse, jumps);
    scrubs("4K HEVC", &uhd);
    let proxy = dir.join("proxy.mp4");
    one_media::make_proxy(&uhd, &proxy, |_| true).unwrap();
    seeks("4K HEVC proxy", Cursor::open_proxy(&proxy).unwrap(), exact, jumps);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn export_and_sound() {
    let (dir, src) = set_up("export");
    let p = project_of(&src).0;
    let start = Instant::now();
    export(&p, &Export::youtube(&p, dir.join("out.mp4")), |_, _| true).unwrap();
    let took = start.elapsed().as_secs_f64();
    println!("ONE_METRIC|export 1080p60 H.264 fps|{}", (SECONDS * FPS) as f64 / took);
    println!(
        "export 1080p60 H.264: {:.1}x real time (target 2)",
        SECONDS as f64 / took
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
    // Windows does not delete a file that is still open.
    drop(mixer);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A fresh folder for one of the exports below: each is a test of its own, so that none runs for long.
fn exports_dir(tag: &str) -> PathBuf {
    one_media::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-bench-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Generates a grainy test clip at `size` and the benchmark frame rate for `seconds`.
fn made(dir: &Path, name: &str, size: &str, seconds: u32) -> PathBuf {
    let out = dir.join(name);
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=s={size}:r={FPS}:d={seconds}"))
        .args([
            "-vf",
            "noise=alls=12:allf=t",
            "-c:v",
            "h264_nvenc",
            "-b:v",
            "40M",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&out)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    out
}

/// Exports `p` as `codec` and says how many times faster than real time that went.
fn run(dir: &Path, name: &str, p: &Project, codec: Codec) {
    let mut settings = Export::youtube(p, dir.join("out"));
    settings.codec = codec;
    settings.path.set_extension(codec.extensions()[0]);
    let start = Instant::now();
    export(p, &settings, |_, _| true).unwrap();
    let took = start.elapsed().as_secs_f64();
    println!(
        "ONE_METRIC|export {name} fps|{}",
        p.rate.frame_at(p.duration()) as f64 / took
    );
    println!(
        "export {name}: {:.2}x real time",
        p.duration() as f64 / SECOND as f64 / took
    );
}

/// The exports that the plain one above says nothing about, one test each.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn slow_export_prores() {
    let dir = exports_dir("prores");
    let short = project_of(&made(&dir, "short.mp4", "1920x1080", 3)).0;
    run(&dir, "1080p60 ProRes", &short, Codec::ProRes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn slow_export_vp9() {
    let dir = exports_dir("vp9");
    let short = project_of(&made(&dir, "short.mp4", "1920x1080", 3)).0;
    run(&dir, "1080p60 VP9", &short, Codec::Vp9);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn slow_export_blended() {
    let dir = exports_dir("blended");
    let mut blended = project_of(&made(&dir, "hd.mp4", "1920x1080", 10)).0;
    let id = blended.tracks[0].clips[0].id;
    blended.set_blend(id, Blend::Screen);
    run(&dir, "1080p60 blended H.264", &blended, Codec::H264);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The colour grade and a vignette, which were most of the time of such an export.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn slow_export_graded() {
    let dir = exports_dir("graded");
    let mut graded = project_of(&made(&dir, "graded.mp4", "1920x1080", 10)).0;
    let id = graded.tracks[0].clips[0].id;
    graded.set_look(
        id,
        Look {
            exposure: 0.3,
            contrast: 0.2,
            saturation: 0.2,
            shadows: 0.2,
            vibrance: 0.2,
            vignette: 0.3,
            ..Look::default()
        },
    );
    run(&dir, "1080p60 graded H.264", &graded, Codec::H264);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn slow_export_4k_to_1080p() {
    let dir = exports_dir("uhd");
    let mut down = project_of(&made(&dir, "uhd.mp4", "3840x2160", 10)).0;
    down.size = (1920, 1080);
    run(&dir, "4K to 1080p60 H.264", &down, Codec::H264);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Time per 10 ms block of the mix with many one-second clips on a sound track, as playback asks for it.
/// Only the first seconds are played, so the file is short; the clips past it are passed over all the same.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn mixing_many_clips() {
    let dir = exports_dir("mix-many");
    let sound = dir.join("tone.wav");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=12"])
        .arg(&sound)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    for clips in [1_000, 10_000, 100_000] {
        let p = one_core::sample::cut_up(&sound, clips, 1);
        let mut mixer = Mixer::new(48_000);
        let mut took: Vec<f64> = (0..1000)
            .map(|block| {
                let start = Instant::now();
                mixer.mix(&p, block * 480, 480).unwrap();
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        took.sort_by(f64::total_cmp);
        let at = |q: f64| took[((took.len() - 1) as f64 * q) as usize];
        println!(
            "mix, {clips} clips: median {:.3} ms, p95 {:.3} ms, p99 {:.3} ms a 10 ms block",
            at(0.5),
            at(0.95),
            at(0.99)
        );
        assert_eq!(mixer.take_failure(), None);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
