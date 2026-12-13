//! Needs the ffmpeg command and an NVIDIA GPU.
use one_core::{Blend, Look, Project, SECOND, Title};
use one_media::{Canvas, Cursor, Export, Frame, Mixer, Renderer, export, probe};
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
    let d = std::env::temp_dir().join(format!("one-m5-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 4 s of grey at 30 fps with a tone that is 440 Hz in the first half and 880 Hz after.
fn source(dir: &Path) -> PathBuf {
    let out = dir.join("source.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=gray:s=640x360:r=30:d=4",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc='0.5*sin(2*PI*t*if(lt(t,2),440,880))':s=48000:d=4",
        "-c:v",
        "h264_nvenc",
        "-qp",
        "8",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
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

/// Rising zero crossings per second of the left channel.
fn pitch(p: &Project, from: f64, seconds: f64) -> f64 {
    let mix = Mixer::new(48_000)
        .mix(p, (from * 48_000.0) as i64, (seconds * 48_000.0) as usize)
        .unwrap();
    let left: Vec<f32> = mix.iter().step_by(2).copied().collect();
    left.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64 / seconds
}

/// Mixing in small blocks, as playback does, must give what one block gives.
fn assert_blocks_join(p: &Project) {
    let whole = Mixer::new(48_000).mix(p, 4800, 9600).unwrap();
    let mut mixer = Mixer::new(48_000);
    let pieces: Vec<f32> = (0..10)
        .flat_map(|i| mixer.mix(p, 4800 + i * 960, 960).unwrap())
        .collect();
    let apart = whole
        .iter()
        .zip(&pieces)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(apart < 0.02, "{apart}");
}

#[test]
fn a_ramped_clip_is_heard_with_a_rising_pitch() {
    one_media::init().unwrap();
    let dir = dir("ramp");
    let (mut p, group) = project(&source(&dir));
    p.set_ramp(group, 100, 300);
    assert_eq!(p.duration(), 2 * SECOND);
    // 440 Hz at about 112 % speed at the start, and 880 Hz at about 280 % near the end.
    let (early, late) = (pitch(&p, 0.05, 0.2), pitch(&p, 1.7, 0.2));
    assert!((early - 505.0).abs() < 40.0, "{early}");
    assert!((late - 2420.0).abs() < 150.0, "{late}");
    assert_blocks_join(&p);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_nested_sequence_sounds_and_looks_like_what_is_in_it() {
    one_media::init().unwrap();
    let dir = dir("nest");
    let (mut p, group) = project(&source(&dir));
    let direct = Mixer::new(48_000).mix(&p, 0, 48_000).unwrap();
    let clips: Vec<u32> = p.group(group).map(|c| c.id).collect();
    let nest = p.nest(&clips).unwrap();
    let nested = Mixer::new(48_000).mix(&p, 0, 48_000).unwrap();
    let apart = direct
        .iter()
        .zip(&nested)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(apart < 0.02, "{apart}");
    assert_blocks_join(&p);
    p.set_speed(nest, 200);
    assert!((pitch(&p, 0.1, 0.5) - 880.0).abs() < 20.0);
    p.set_speed(nest, 100);

    // A title and a blended copy on top, all of it exported.
    p.add_title(SECOND, SECOND, Title::default()).unwrap();
    let media = p.media[0].id;
    let over = p.overlay(media, 3 * SECOND).unwrap();
    let top = p.group(over).next().unwrap().id;
    p.set_blend(top, Blend::Add);
    let adjust = p.add_adjustment(2 * SECOND, SECOND).unwrap();
    p.set_look(
        adjust,
        Look {
            exposure: -2.0,
            ..Look::default()
        },
    );
    let out = dir.join("out.mp4");
    export(&p, &Export::youtube(&p, out.clone()), |_, _| true).unwrap();
    let mut cursor = Cursor::open(&out).unwrap();
    // The largest code value of the middle rows, where the title is.
    let mut look = |seconds: f64| {
        let f = cursor.frame_at((seconds * SECOND as f64) as i64).unwrap();
        let stride = f.nv12.stride(0);
        let rows = (150..250).flat_map(|y| f.nv12.data(0)[y * stride..y * stride + 640].to_vec());
        let max = rows.max().unwrap();
        (max, f.nv12.data(0)[20 * stride + 20])
    };
    let (plain, title, dark, added) = (look(0.5), look(1.5), look(2.5), look(3.5));
    assert!(title.0 > plain.0 + 60, "title {title:?} {plain:?}");
    assert!(dark.1 + 40 < plain.1, "adjusted {dark:?} {plain:?}");
    assert!(added.1 > plain.1 + 60, "added {added:?} {plain:?}");
    drop(cursor);
    std::fs::remove_dir_all(dir).unwrap();
}

/// What the preview pays per frame once a layer needs the CPU. Timing only:
/// cargo test --release -p one-media --test m5 -- --ignored --nocapture
#[test]
#[ignore = "timing; needs the ffmpeg command"]
fn the_cost_of_composing_1080p_on_the_cpu() {
    one_media::init().unwrap();
    let dir = dir("cost");
    let src = dir.join("hd.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=1920x1080:r=60:d=2",
        "-c:v",
        "h264_nvenc",
        "-pix_fmt",
        "yuv420p",
        src.to_str().unwrap(),
    ]);
    let (base, _) = project(&src);
    let frame = Cursor::open(&src).unwrap().frame_at(SECOND).unwrap();
    let run = |name: &str, p: &Project| {
        let mut renderer = Renderer::default();
        let mut canvas = Canvas::new((1920, 1080), true, false);
        let start = std::time::Instant::now();
        for _ in 0..60 {
            // A new picture each time, as in playback, so that no look is remembered.
            let copy = Arc::new(Frame {
                pts: frame.pts,
                nv12: frame.nv12.clone(),
                bt709: frame.bt709,
                full_range: frame.full_range,
                turn: 0,
                alpha: None,
            });
            let items = renderer
                .items(p, SECOND, &mut |_, _, _| Ok(Some(copy.clone())))
                .unwrap();
            renderer.compose(&mut canvas, &items).unwrap();
        }
        println!(
            "{name}: {:.1} ms a frame",
            start.elapsed().as_secs_f64() * 1000.0 / 60.0
        );
    };
    let mut p = base.clone();
    p.add_title(0, 2 * SECOND, Title::default()).unwrap();
    run("title", &p);
    let mut p = base.clone();
    let id = p.tracks[0].clips[0].id;
    p.set_blend(id, Blend::Screen);
    run("blend", &p);
    // What the preview does while playing.
    let mut canvas = Canvas::new((960, 540), true, false);
    let mut renderer = Renderer::default();
    let start = std::time::Instant::now();
    for _ in 0..60 {
        let items = renderer
            .items(&p, SECOND, &mut |_, _, _| Ok(Some(frame.clone())))
            .unwrap();
        renderer.compose(&mut canvas, &items).unwrap();
    }
    println!(
        "blend while playing: {:.1} ms a frame",
        start.elapsed().as_secs_f64() * 1000.0 / 60.0
    );
    let mut p = base.clone();
    let adjust = p.add_adjustment(0, 2 * SECOND).unwrap();
    p.set_look(
        adjust,
        Look {
            exposure: 0.5,
            ..Look::default()
        },
    );
    run("adjustment", &p);
    let mut p = base;
    p.set_look(
        id,
        Look {
            key: Some(Default::default()),
            ..Look::default()
        },
    );
    run("chroma key", &p);
    std::fs::remove_dir_all(dir).unwrap();
}
