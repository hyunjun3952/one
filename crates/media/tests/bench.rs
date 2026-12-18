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

/// How long fifty jumps take, to the places `at` gives for 1 to 50.
fn seeks(what: &str, mut cursor: Cursor, at: impl Fn(i64) -> i64) {
    let mut took: Vec<f64> = (1..=50)
        .map(|i| {
            let start = Instant::now();
            cursor.frame_at(at(i)).unwrap();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    println!(
        "{what}: median {:.0} ms, worst {:.0} ms (target 100)",
        took[took.len() / 2],
        took[took.len() - 1]
    );
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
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
    seeks("seek", Cursor::open(&src).unwrap(), |i| time(i * 487 % frames));

    // What a proxy is for: the same jumps in a copy with a keyframe every quarter of a second.
    let proxy = dir.join("proxy.mp4");
    one_media::make_proxy(&src, &proxy, |_| true).unwrap();
    seeks("seek in the proxy", Cursor::open_proxy(&proxy).unwrap(), |i| {
        time(i * 487 % frames)
    });

    let p = project_of(&src).0;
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
    // Windows does not delete a file that is still open.
    drop(mixer);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The exports that the plain one above says nothing about.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn slow_exports() {
    one_media::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-bench-exports-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let made = |name: &str, size: &str, seconds: u32| {
        let out = dir.join(name);
        let status = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=s={size}:r={FPS}:d={seconds}"))
            // Grain, so that the encoders have something to do.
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
    };
    let project = |src: &Path| project_of(src).0;
    let run = |name: &str, p: &Project, codec: Codec| {
        let mut settings = Export::youtube(p, dir.join("out"));
        settings.codec = codec;
        settings.path.set_extension(codec.extensions()[0]);
        let start = Instant::now();
        export(p, &settings, |_, _| true).unwrap();
        let took = start.elapsed().as_secs_f64();
        println!(
            "export {name}: {:.2}x real time",
            p.duration() as f64 / SECOND as f64 / took
        );
    };

    let short = project(&made("short.mp4", "1920x1080", 3));
    run("1080p60 ProRes", &short, Codec::ProRes);
    run("1080p60 VP9", &short, Codec::Vp9);
    let mut blended = project(&made("hd.mp4", "1920x1080", 10));
    let id = blended.tracks[0].clips[0].id;
    blended.set_blend(id, Blend::Screen);
    run("1080p60 blended H.264", &blended, Codec::H264);
    // The colour grade and a vignette, which were most of the time of such an export.
    let mut graded = project(&made("graded.mp4", "1920x1080", 10));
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
    run("1080p60 graded H.264", &graded, Codec::H264);
    let mut down = project(&made("uhd.mp4", "3840x2160", 10));
    down.size = (1920, 1080);
    run("4K to 1080p60 H.264", &down, Codec::H264);
    std::fs::remove_dir_all(dir).unwrap();
}
