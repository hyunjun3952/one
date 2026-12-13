//! Needs the ffmpeg command and an NVIDIA GPU.
use one_core::{Look, Project, SECOND, Transition, TransitionKind};
use one_media::{Cursor, Export, Grader, Mixer, export, probe, still};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .expect("ffmpeg command");
    assert!(status.success(), "ffmpeg {args:?}");
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("one-m4-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A 2 s 30 fps grey clip with a 440 Hz tone. Frame n has luma 28 + n * 3.
fn source(dir: &Path) -> PathBuf {
    let out = dir.join("source.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=black:s=640x360:r=30:d=2,format=yuv420p,geq=lum='28+N*3':cb=128:cr=128",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:r=48000:d=2,volume=4",
        "-c:v",
        "h264_nvenc",
        "-qp",
        "8",
        "-g",
        "20",
        "-c:a",
        "aac",
        "-shortest",
        out.to_str().unwrap(),
    ]);
    out
}

fn project(src: &Path) -> (Project, u32) {
    let info = probe(src).unwrap();
    let mut p = Project::default();
    let id = p.add_media(src.into(), info.duration, info.video, info.audio_streams);
    let group = p.append(id).unwrap();
    (p, group)
}

fn luma(cursor: &mut Cursor, p: &Project, n: i64) -> i64 {
    let f = cursor
        .frame_at(p.rate.frame_time(n) + p.rate.frame_time(1) / 2)
        .unwrap();
    f.nv12.data(0)[180 * f.nv12.stride(0) + 320] as i64
}

/// Rising zero crossings per second of the left channel.
fn pitch(mix: &[f32], rate: u32) -> f32 {
    let left: Vec<f32> = mix.iter().step_by(2).copied().collect();
    let crossings = left.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
    crossings as f32 * rate as f32 / left.len() as f32
}

fn assert_frames(path: &Path, p: &Project, want: &[(i64, i64)]) {
    let mut cursor = Cursor::open(path).unwrap();
    let wrong: Vec<_> = want
        .iter()
        .filter_map(|&(n, want)| {
            let got = luma(&mut cursor, p, n);
            ((got - want).abs() > 5).then_some((n, want, got))
        })
        .collect();
    assert!(wrong.is_empty(), "frames (n, want, got): {wrong:?}");
}

#[test]
fn speed_changes_the_pitch_reverse_keeps_it_and_freeze_is_silent() {
    one_media::init().unwrap();
    let dir = dir("speed");
    let (mut p, group) = project(&source(&dir));
    for (speed, hz) in [(100, 440.0), (200, 880.0), (50, 220.0), (-100, 440.0), (0, 0.0)] {
        p.set_speed(group, speed);
        let mix = Mixer::new(48_000).mix(&p, 4800, 24_000).unwrap();
        let got = pitch(&mix, 48_000);
        assert!((got - hz).abs() < 8.0, "speed {speed}: {got} Hz");
        p.set_speed(group, 100);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn speed_reverse_and_freeze_export_the_right_frames() {
    one_media::init().unwrap();
    let dir = dir("frames");
    let src = source(&dir);
    for (speed, want) in [
        // Output frame -> source frame * 3 + 28.
        (200, vec![(0, 28), (10, 88), (29, 202)]),
        (-100, vec![(0, 205), (30, 115), (59, 28)]),
    ] {
        let (mut p, group) = project(&src);
        p.set_speed(group, speed);
        let out = dir.join(format!("speed{speed}.mp4"));
        export(&p, &Export::youtube(&p, out.clone()), |_, _| true).unwrap();
        assert_frames(&out, &p, &want);
    }
    let (mut p, group) = project(&src);
    p.split(SECOND, None);
    let right = p.tracks[0].clips[1].group;
    assert_ne!(right, group);
    p.set_speed(right, 0);
    let out = dir.join("freeze.mp4");
    export(&p, &Export::youtube(&p, out.clone()), |_, _| true).unwrap();
    assert_frames(&out, &p, &[(29, 115), (30, 118), (59, 118)]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_dissolve_holds_the_last_frame_and_the_export_matches_the_saved_frame() {
    one_media::init().unwrap();
    let dir = dir("dissolve");
    let src = source(&dir);
    let (mut p, _) = project(&src);
    let media = p.media[0].id;
    p.append(media);
    // The second recording dissolves in over the first, which has no source left: its last frame holds.
    let second = p.tracks[0].clips[1].id;
    p.set_transition(
        second,
        Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: SECOND,
        }),
    );
    p.set_look(
        second,
        Look {
            exposure: 0.5,
            blur: 0.2,
            ..Default::default()
        },
    );
    let out = dir.join("out.mp4");
    export(&p, &Export::youtube(&p, out.clone()), |_, _| true).unwrap();

    // Halfway through: half of the held 205 and half of the graded frame 15 of the new clip.
    let mut cursor = Cursor::open(&src).unwrap();
    let at = cursor.frame_at(SECOND / 2 + SECOND / 60).unwrap();
    let graded = Grader::default().apply(0, &at, &p.tracks[0].clips[1].look).unwrap();
    let graded = graded.nv12.data(0)[180 * graded.nv12.stride(0) + 320] as i64;
    assert!(graded > 80, "{graded}");
    assert_frames(&out, &p, &[(59, 205), (60, 205), (75, (205 + graded) / 2)]);

    let png = dir.join("still.png");
    still(&p, p.rate.frame_time(75), &png).unwrap();
    let psnr = |a: &Path| {
        let output = Command::new("ffmpeg")
            .args(["-v", "info", "-i", a.to_str().unwrap(), "-i", png.to_str().unwrap()])
            .args([
                "-filter_complex",
                "[0:v]select='eq(n,75)'[a];[a][1:v]psnr",
                "-frames:v",
                "1",
            ])
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        let average = log.split("average:").nth(1).expect("psnr").split(' ').next().unwrap();
        average.parse::<f32>().unwrap_or(f32::INFINITY)
    };
    let match_ = psnr(&out);
    assert!(match_ > 35.0, "psnr {match_}");

    // Exporting a stretch that starts inside the dissolve shows the same frames as the whole.
    let part = dir.join("part.mp4");
    let settings = Export {
        range: Some((p.rate.frame_time(75), p.rate.frame_time(90))),
        ..Export::youtube(&p, part.clone())
    };
    export(&p, &settings, |_, _| true).unwrap();
    assert_frames(&part, &p, &[(0, (205 + graded) / 2)]);
    assert!((probe(&part).unwrap().duration - SECOND / 2).abs() < SECOND / 10);

    // A look that cannot be applied must not be left out of a finished video.
    let first = p.tracks[0].clips[0].id;
    p.set_look(
        first,
        Look {
            lut: Some(dir.join("gone.cube")),
            ..Default::default()
        },
    );
    let failed = dir.join("failed.mp4");
    assert!(export(&p, &Export::youtube(&p, failed.clone()), |_, _| true).is_err());
    assert!(!failed.exists());
    drop(cursor);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A timing measurement: cargo test --release -p one-media --test m4 -- --ignored --nocapture
#[test]
#[ignore = "timing; needs the ffmpeg command"]
fn the_cost_of_a_full_grade_at_1080p() {
    one_media::init().unwrap();
    let dir = dir("cost");
    let src = dir.join("hd.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=1920x1080:r=30:d=1",
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "h264_nvenc",
        src.to_str().unwrap(),
    ]);
    let lut = dir.join("id.cube");
    let mut text = "LUT_3D_SIZE 33\n".to_owned();
    for i in 0..33 * 33 * 33 {
        let v = |n: usize| n as f32 / 32.0;
        text += &format!("{} {} {}\n", v(i % 33), v(i / 33 % 33), v(i / 1089));
    }
    std::fs::write(&lut, text).unwrap();
    let frame = Cursor::open(&src).unwrap().frame_at(0).unwrap();
    let colour = Look {
        exposure: 0.3,
        contrast: 0.2,
        saturation: 0.2,
        temperature: 0.1,
        tint: 0.1,
        lut: Some(lut),
        ..Default::default()
    };
    let filters = |l: Look| Look {
        blur: 0.5,
        mosaic: 0.5,
        sharpen: 0.5,
        ..l
    };
    for (name, look) in [
        ("colour + LUT", colour.clone()),
        ("blur + mosaic + sharpen", filters(Look::default())),
        ("everything", filters(colour)),
    ] {
        let mut grader = Grader::default();
        let first = std::time::Instant::now();
        grader.apply(0, &frame, &look).unwrap();
        println!(
            "{name}: first frame (bakes the colour table) {:.1} ms",
            first.elapsed().as_secs_f64() * 1000.0
        );
        const RUNS: u32 = 100;
        let start = std::time::Instant::now();
        let mut worst = std::time::Duration::ZERO;
        for _ in 0..RUNS {
            // A new frame every time, as in playback.
            let copy = Arc::new(one_media::Frame {
                alpha: None,
                pts: 0,
                nv12: frame.nv12.clone(),
                bt709: frame.bt709,
                full_range: frame.full_range,
                turn: 0,
            });
            let one = std::time::Instant::now();
            std::hint::black_box(grader.apply(0, &copy, &look).unwrap());
            worst = worst.max(one.elapsed());
        }
        println!(
            "{name}: {:.1} ms a frame, worst {:.1} ms",
            start.elapsed().as_secs_f64() * 1000.0 / RUNS as f64,
            worst.as_secs_f64() * 1000.0
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reading_backwards_does_not_seek_for_every_frame() {
    one_media::init().unwrap();
    let dir = dir("backwards");
    let src = source(&dir);
    let (p, _) = project(&src);
    let mut cursor = Cursor::open(&src).unwrap();
    for n in (0..60).rev() {
        let got = luma(&mut cursor, &p, n);
        assert!((got - (28 + n * 3)).abs() <= 2, "frame {n}: {got}");
    }
    assert!(cursor.seeks <= 4, "{} seeks", cursor.seeks);
    // Forwards again, from what was kept and past it.
    for n in [3, 30, 59] {
        assert!((luma(&mut cursor, &p, n) - (28 + n * 3)).abs() <= 2, "frame {n}");
    }
    drop(cursor);
    std::fs::remove_dir_all(dir).unwrap();
}

fn jumps_skip_unreferenced_pictures(tag: &str, codec_args: &[&str]) {
    let d = dir(tag);
    // Fixed and variable frame rate: the second has gaps of half a second after bursts of five.
    for (name, filter) in [("fixed", "null"), ("variable", "select='lt(mod(n,20),5)'")] {
        let src = d.join(format!("{name}.mp4"));
        let video =
            format!("color=black:s=640x360:r=30:d=6,format=yuv420p,geq=lum='28+mod(N,60)*3':cb=128:cr=128,{filter}");
        let mut args = vec!["-f", "lavfi", "-i", &video, "-fps_mode", "vfr"];
        args.extend_from_slice(codec_args);
        args.push(src.to_str().unwrap());
        ffmpeg(&args);
        let mut cursor = Cursor::open(&src).unwrap();
        let mut all = vec![cursor.frame_at(0).unwrap()];
        while let Some(f) = cursor.advance().unwrap() {
            all.push(f);
        }
        let mut cursor = Cursor::open(&src).unwrap();
        // Jumps both ways, then single steps back, which read the pictures kept behind.
        let jumps = (1..40).map(|i| i * 37 % 180).chain((100..130).rev());
        let wrong: Vec<_> = jumps
            .filter_map(|n| {
                let t = n * SECOND / 30 + SECOND / 60;
                let want = all.iter().rfind(|f| f.pts <= t).unwrap();
                let got = cursor.frame_at(t).unwrap();
                (got.pts != want.pts || got.nv12.data(0) != want.nv12.data(0)).then_some((n, want.pts, got.pts))
            })
            .collect();
        assert!(wrong.is_empty(), "{name} (frame, want, got): {wrong:?}");
        assert!(cursor.skipped() > 0, "{name}: nothing was skipped");
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_jump_leaves_unreferenced_pictures_undecoded_and_still_lands_on_the_right_one() {
    let args = [
        "-c:v",
        "h264_nvenc",
        "-qp",
        "8",
        "-g",
        "250",
        "-bf",
        "2",
        "-b_ref_mode",
        "disabled",
    ];
    jumps_skip_unreferenced_pictures("skip", &args);
}

#[test]
fn a_jump_in_hevc_skips_pictures_too() {
    let args = [
        "-c:v",
        "libx265",
        "-crf",
        "8",
        "-g",
        "250",
        "-bf",
        "2",
        "-x265-params",
        "log-level=none",
    ];
    jumps_skip_unreferenced_pictures("skip-hevc", &args);
}
