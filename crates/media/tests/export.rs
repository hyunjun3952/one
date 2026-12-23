//! Needs the ffmpeg command (to make sources) and an NVIDIA GPU (to export).
#![allow(clippy::disallowed_methods)]
mod common;

use common::{dir, ffmpeg, level};
use one_core::{Project, SECOND};
use one_media::{Cursor, Export, export, peaks, probe};
use std::path::{Path, PathBuf};

fn luma(cursor: &mut Cursor, t: i64) -> i64 {
    let f = cursor.frame_at(t).unwrap();
    let (w, h, stride) = (f.nv12.width() as usize, f.nv12.height() as usize, f.nv12.stride(0));
    let sum: usize = (h / 2 - 8..h / 2 + 8)
        .flat_map(|y| &f.nv12.data(0)[y * stride + w / 2 - 8..y * stride + w / 2 + 8])
        .map(|&v| v as usize)
        .sum();
    (sum / 256) as i64
}

fn source(dir: &Path, seconds: u32) -> PathBuf {
    let out = dir.join("source.mkv");
    let video =
        format!("color=black:s=640x360:r=30:d={seconds},format=yuv420p,geq=lum='mod(N*37,200)+28':cb=128:cr=128");
    let tone = format!("sine=f=440:r=48000:d={seconds},volume=4");
    let silence = format!("anullsrc=r=44100:cl=mono:d={seconds}");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &video,
        "-f",
        "lavfi",
        "-i",
        &tone,
        "-f",
        "lavfi",
        "-i",
        &silence,
        "-map",
        "0",
        "-map",
        "1",
        "-map",
        "2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-qp",
        "10",
        "-g",
        "75",
        "-bf",
        "2",
        "-c:a",
        "aac",
        "-shortest",
        out.to_str().unwrap(),
    ]);
    out
}

#[test]
fn cut_and_export_keeps_the_right_frames_and_sound() {
    one_media::init().unwrap();
    let dir = dir("export");
    let src = source(&dir, 8);

    let info = probe(&src).unwrap();
    assert_eq!(info.audio_streams, 2);
    let mut p = Project::default();
    let id = p.add_media(src.clone(), info.duration, info.video, info.audio_streams);
    p.append(id).unwrap();
    assert_eq!((p.rate.num, p.rate.den, p.size), (30, 1, (640, 360)));

    // Cut 2s..5s out of the middle.
    assert!(p.split(2 * SECOND, None));
    assert!(p.split(5 * SECOND, None));
    let middle = p.tracks[0].clips[1].group;
    assert!(p.delete(middle, true));
    let frames = p.rate.frame_at(p.duration());
    assert!((148..=151).contains(&frames), "{frames} frames");

    let out = dir.join("out.mp4");
    let settings = Export {
        loudness: None,
        ..Export::youtube(&p, out.clone())
    };
    let mut calls = 0;
    export(&p, &settings, |_, _| {
        calls += 1;
        true
    })
    .unwrap();
    assert!(calls > 100);

    let result = probe(&out).unwrap();
    assert!(
        (result.duration - p.duration()).abs() < SECOND / 10,
        "length {}",
        result.duration as f64 / SECOND as f64
    );
    assert_eq!(result.audio_streams, 1);
    let mut cursor = Cursor::open(&out).unwrap();
    let wrong: Vec<_> = (0..frames)
        .filter_map(|n| {
            // Output frame n comes from source frame n before the cut and n + 90 after it.
            let want = level(if n < 60 { n } else { n + 90 });
            let got = luma(&mut cursor, p.rate.frame_time(n) + p.rate.frame_time(1) / 2);
            ((got - want).abs() > 4).then_some((n, want, got))
        })
        .collect();
    assert!(wrong.is_empty(), "frames (n, want, got): {wrong:?}");

    // Random access gives the same pictures as playing through.
    for n in [140, 3, 61, 59, 100, 0] {
        assert!(
            (luma(&mut cursor, p.rate.frame_time(n) + 100) - level(if n < 60 { n } else { n + 90 })).abs() <= 4,
            "seek {n}"
        );
    }

    let loud = peaks(&out, 0).unwrap();
    assert!(loud[50..400].iter().all(|&v| v > 60), "tone present");

    // Never write over a source.
    let before = std::fs::read(&src).unwrap();
    assert!(export(&p, &Export::youtube(&p, src.clone()), |_, _| true).is_err());
    assert_eq!(std::fs::read(&src).unwrap(), before);

    // Cancelling leaves neither the file nor the partial one.
    let cancelled = dir.join("cancelled.mp4");
    assert!(export(&p, &Export::youtube(&p, cancelled.clone()), |n, _| n < 10).is_err());
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("cancelled.mp4"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    drop(cursor);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn variable_frame_rate_shows_the_frame_that_is_due() {
    one_media::init().unwrap();
    let dir = dir("vfr");
    let src = source(&dir, 3);
    let vfr = dir.join("vfr.mkv");
    // Keep frames 0..10 and then every third one, with their original times.
    ffmpeg(&[
        "-i",
        src.to_str().unwrap(),
        "-map",
        "0:v",
        "-vf",
        "select='lt(n,10)+not(mod(n,3))'",
        "-fps_mode",
        "passthrough",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-qp",
        "10",
        "-g",
        "30",
        vfr.to_str().unwrap(),
    ]);
    let mut cursor = Cursor::open(&vfr).unwrap();
    let at = |n: i64| n * SECOND / 30 + SECOND / 90;
    for (asked, shown) in [(5, 5), (12, 12), (13, 12), (14, 12), (15, 15), (61, 60), (2, 2)] {
        assert!(
            (luma(&mut cursor, at(asked)) - level(shown)).abs() <= 4,
            "at frame {asked} expected {shown}"
        );
    }
    drop(cursor);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_file_on_a_muted_track_does_not_stop_an_export() {
    let dir = std::env::temp_dir().join(format!("one-muted-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut p = one_core::Project::default();
    p.size = (320, 180);
    let video = one_core::VideoInfo {
        width: 320,
        height: 180,
        rate: p.rate,
    };
    let gone = p.add_media(dir.join("gone.mp4"), one_core::SECOND, Some(video), 1);
    p.append(gone).unwrap();
    for track in &mut p.tracks {
        track.muted = true;
    }
    let out = dir.join("out.mp4");
    one_media::export(&p, &one_media::Export::youtube(&p, out), |_, _| true).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_does_not_write_over_a_font_or_a_lut() {
    let dir = std::env::temp_dir().join(format!("one-over-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("picked.ttf");
    std::fs::write(&file, b"font").unwrap();
    let mut p = one_core::Project::default();
    p.style.font = file.to_string_lossy().into_owned();
    let title = one_core::Title::templates()[0].1.clone();
    p.add_title(0, one_core::SECOND, title);
    let settings = one_media::Export::youtube(&p, file.clone());
    let error = one_media::export(&p, &settings, |_, _| true).unwrap_err();
    assert!(error.to_string().contains("원본 파일"), "{error}");
    assert_eq!(std::fs::read(file).unwrap(), b"font");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Without the space for it a file past 4 GB (some 6 hours) could not say how long it is.
#[test]
fn a_wav_file_leaves_room_for_a_length_past_4_gb() {
    one_media::init().unwrap();
    let dir = dir("long-wav");
    let tone = dir.join("tone.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=r=48000:d=1", tone.to_str().unwrap()]);
    let (p, _) = common::project_of(&tone);
    let out = dir.join("out.wav");
    let mut settings = Export::youtube(&p, out.clone());
    settings.codec = one_media::Codec::Wav;
    export(&p, &settings, |_, _| true).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"RIFF") && bytes[..100].windows(4).any(|w| w == b"JUNK"));
    assert_eq!(probe(&out).unwrap().duration, SECOND);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The end of an export takes a while on a big file, and can still be called off.
#[test]
fn an_export_cancelled_after_its_last_frame_leaves_nothing() {
    one_media::init().unwrap();
    let dir = dir("cancel-at-the-end");
    let (p, _) = common::project_of(&common::grey_clip(&dir, &[]));
    let out = dir.join("out.mp4");
    let cancelled = export(&p, &Export::youtube(&p, out.clone()), |done, total| done < total);
    assert!(cancelled.is_err() && !out.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// `faststart` reads and writes the whole file again after the last packet.
#[test]
fn an_export_is_cancelled_while_the_file_is_rewritten() {
    one_media::init().unwrap();
    let dir = dir("cancel-in-the-rewrite");
    let (p, _) = common::project_of(&source(&dir, 4));
    let out = dir.join("out.mp4");
    // Asked at the end by the export itself, and then by the rewrite as it goes along.
    let mut asked = 0;
    let mut run = |until: usize| {
        asked = 0;
        let result = export(&p, &Export::youtube(&p, out.clone()), |done, total| {
            asked += (done == total) as usize;
            asked < until
        });
        (result, asked)
    };
    let (whole, asked) = run(usize::MAX);
    whole.unwrap();
    assert!(asked > 10, "asked {asked} times");
    std::fs::remove_file(&out).unwrap();
    let half = asked / 2;
    let (cancelled, asked) = run(half);
    assert_eq!(format!("{:#}", cancelled.unwrap_err()), "취소됨");
    assert_eq!(asked, half, "nothing is asked, or done, after the answer");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the source is left");
    std::fs::remove_dir_all(dir).unwrap();
}
