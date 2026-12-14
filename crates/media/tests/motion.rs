//! Needs the ffmpeg command and an NVIDIA GPU.
use one_core::{Look, Project, TrackKind, Transform};
use one_media::{place, probe, stabilize, track};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .expect("ffmpeg command");
    assert!(status.success(), "ffmpeg {args:?}");
}

const FRAMES: usize = 150;
/// Enough for the cases that only differ in how the clip is shown: debug builds analyse slowly.
const SHORT: usize = 60;

/// Where the 1080p window is cut from the larger texture in frame `n`: a slow pan with a shake on it.
fn window(n: usize) -> [f64; 2] {
    let n = n as f64;
    [160.0 + 2.0 * n + 24.0 * (1.7 * n).sin(), 160.0 + 18.0 * (2.3 * n).cos()]
}

/// `frames` at 30 fps of a 1080p window moving over a still noise texture as `window` says.
fn shaking(dir: &Path, frames: usize) -> PathBuf {
    let texture = dir.join("texture.png");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=2600x1500,geq=lum='random(1)*255':cb=128:cr=128,gblur=sigma=1.5",
        "-frames:v",
        "1",
        texture.to_str().unwrap(),
    ]);
    let out = dir.join("shake.mp4");
    let crop = "crop=1920:1080:exact=1:x='160+2*n+24*sin(1.7*n)':y='160+18*cos(2.3*n)'";
    ffmpeg(&[
        "-loop",
        "1",
        "-framerate",
        "30",
        "-i",
        texture.to_str().unwrap(),
        "-frames:v",
        &frames.to_string(),
        "-vf",
        crop,
        "-c:v",
        "h264_nvenc",
        "-qp",
        "16",
        "-pix_fmt",
        "yuv420p",
        out.to_str().unwrap(),
    ]);
    out
}

fn project(dir: &str, frames: usize) -> (Project, u32, PathBuf) {
    let d = std::env::temp_dir().join(format!("one-motion-{dir}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let src = shaking(&d, frames);
    let info = probe(&src).unwrap();
    let mut p = Project::default();
    p.size = (1920, 1080);
    p.rate = one_core::Rate { num: 30, den: 1 };
    let media = p.add_media(src, info.duration, info.video, info.audio_streams);
    let group = p.append(media).unwrap();
    let clip = p.clips().find(|c| c.group == group).unwrap().id;
    (p, clip, d)
}

fn frame_count(p: &Project, clip: u32) -> usize {
    let c = p.clip(clip).unwrap();
    (c.duration / p.rate.frame_time(1)) as usize
}

#[test]
fn stabilizing_keeps_the_pan_and_removes_the_shake() {
    let (mut p, clip, dir) = project("steady", FRAMES);
    let started = Instant::now();
    let keys = stabilize(&p, clip, &mut |_| true).unwrap().unwrap();
    let seconds = started.elapsed().as_secs_f64();
    let n = frame_count(&p, clip);
    eprintln!(
        "stabilize: {n} frames of 1080p in {seconds:.2} s, {:.0} fps, {} keyframes",
        n as f64 / seconds,
        keys.len()
    );
    p.set_keys(clip, keys);
    // Where the texture point at the middle of the first frame ends up on the canvas.
    let c = p.clip(clip).unwrap();
    let seen: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let t = c.transform_at(p.rate.frame_time(i as i64));
            let at = place((1920, 1080), 0, (1920, 1080), &t);
            let scale = at.size[0] as f64 / 1920.0;
            let w = window(i);
            let first = window(0);
            [
                at.centre[0] as f64 + (first[0] - w[0]) * scale,
                at.centre[1] as f64 + (first[1] - w[1]) * scale,
            ]
        })
        .collect();
    let shaken: Vec<[f64; 2]> = (0..n).map(|i| window(i).map(|v| -v)).collect();
    // The second difference is the shake: a steady pan has none.
    let jitter = |path: &[[f64; 2]]| {
        let sum: f64 = path
            .windows(3)
            .map(|w| (0..2).map(|a| (w[0][a] - 2.0 * w[1][a] + w[2][a]).abs()).sum::<f64>())
            .sum();
        sum / (path.len() - 2) as f64
    };
    let (before, after) = (jitter(&shaken), jitter(&seen));
    eprintln!("stabilize: shake {before:.2} px a frame before, {after:.2} after");
    assert!(after < before * 0.05, "{before} {after}");
    // The pan is kept: the picture still moves about 2 px a frame to the left.
    let drift = (seen[n - 1][0] - seen[0][0]) / (n - 1) as f64;
    assert!((drift + 2.0).abs() < 0.5, "{drift}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_tracked_blur_follows_the_picture() {
    let (mut p, clip, dir) = project("track", FRAMES);
    let length = p.clip(clip).unwrap().duration;
    let adjust = p.add_adjustment(0, length).unwrap();
    assert!(p.tracks.iter().filter(|t| t.kind == TrackKind::Video).count() >= 2);
    // A 300 x 300 box in the middle.
    let (side_x, side_y) = ((1920.0 - 300.0) / 2.0 / 1920.0, (1080.0 - 300.0) / 2.0 / 1080.0);
    p.set_look(
        adjust,
        Look {
            mosaic: 0.5,
            area: [side_x, side_y, side_x, side_y],
            ..Look::default()
        },
    );
    let started = Instant::now();
    let keys = track(&p, adjust, &mut |_| true).unwrap().unwrap();
    let seconds = started.elapsed().as_secs_f64();
    let n = frame_count(&p, clip);
    eprintln!(
        "track: {n} frames of 1080p in {seconds:.2} s, {:.0} fps, {} keyframes",
        n as f64 / seconds,
        keys.len()
    );
    p.set_keys(adjust, keys);
    let c = p.clip(adjust).unwrap();
    let mut worst: f64 = 0.0;
    let mut total = 0.0;
    for i in 0..n {
        let t = c.transform_at(p.rate.frame_time(i as i64));
        let want = [window(0)[0] - window(i)[0], window(0)[1] - window(i)[1]];
        let error = (t.x as f64 * 1920.0 - want[0]).hypot(t.y as f64 * 1080.0 - want[1]);
        worst = worst.max(error);
        total += error;
    }
    eprintln!(
        "track: error {:.3} px on average, {worst:.3} px at worst",
        total / n as f64
    );
    assert!(worst < 1.0, "{worst}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_cancelled_analysis_gives_nothing() {
    let (p, clip, dir) = project("cancel", FRAMES);
    assert!(stabilize(&p, clip, &mut |_| false).unwrap().is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

/// The frame of the source that timeline frame `i` of `SHORT` shows.
fn source_frame(speed: i32, i: usize) -> usize {
    if speed < 0 { SHORT - 1 - i } else { i }
}

/// `v` turned clockwise by `degrees`.
fn rotated(v: [f64; 2], degrees: f32) -> [f64; 2] {
    let (sin, cos) = (degrees as f64).to_radians().sin_cos();
    [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos]
}

/// The shake left in the stabilized picture, in canvas pixels a frame.
fn left_over(p: &Project, clip: u32, speed: i32, degrees: f32) -> f64 {
    let c = p.clip(clip).unwrap();
    let n = frame_count(p, clip);
    let seen: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let t = c.transform_at(p.rate.frame_time(i as i64));
            let at = place((1920, 1080), 0, (1920, 1080), &t);
            let scale = at.size[0] as f64 / 1920.0;
            let (w, first) = (window(source_frame(speed, i)), window(source_frame(speed, 0)));
            let moved = rotated([(first[0] - w[0]) * scale, (first[1] - w[1]) * scale], degrees);
            [at.centre[0] as f64 + moved[0], at.centre[1] as f64 + moved[1]]
        })
        .collect();
    let sum: f64 = seen
        .windows(3)
        .map(|w| (0..2).map(|a| (w[0][a] - 2.0 * w[1][a] + w[2][a]).abs()).sum::<f64>())
        .sum();
    sum / (n - 2) as f64
}

fn set_up(p: &mut Project, clip: u32, speed: i32, degrees: f32) {
    let group = p.clip(clip).unwrap().group;
    if speed != 100 {
        assert!(p.set_speed(group, speed));
    }
    let transform = Transform {
        rotate: degrees,
        ..Transform::default()
    };
    p.set_transform(clip, transform);
}

#[test]
fn a_reversed_or_turned_clip_is_stabilized() {
    let (p, clip, dir) = project("steady-turned", SHORT);
    for (speed, degrees) in [(-100, 0.0), (100, 30.0)] {
        let mut p = p.clone();
        set_up(&mut p, clip, speed, degrees);
        let before = left_over(&p, clip, speed, degrees);
        let keys = stabilize(&p, clip, &mut |_| true).unwrap().unwrap();
        p.set_keys(clip, keys);
        let after = left_over(&p, clip, speed, degrees);
        eprintln!("stabilize at {speed} %, {degrees} degrees: {before:.2} px a frame before, {after:.2} after");
        assert!(after < before * 0.05, "{speed} {degrees}: {before} {after}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_blur_follows_a_reversed_or_turned_picture() {
    let (p, clip, dir) = project("track-turned", SHORT);
    for (speed, degrees) in [(-100, 0.0), (100, -30.0)] {
        let mut p = p.clone();
        set_up(&mut p, clip, speed, degrees);
        let length = p.clip(clip).unwrap().duration;
        let adjust = p.add_adjustment(0, length).unwrap();
        let (side_x, side_y) = ((1920.0 - 300.0) / 2.0 / 1920.0, (1080.0 - 300.0) / 2.0 / 1080.0);
        p.set_look(
            adjust,
            Look {
                mosaic: 0.5,
                area: [side_x, side_y, side_x, side_y],
                ..Look::default()
            },
        );
        let keys = track(&p, adjust, &mut |_| true).unwrap().unwrap();
        p.set_keys(adjust, keys);
        let c = p.clip(adjust).unwrap();
        let mut worst: f64 = 0.0;
        for i in 0..frame_count(&p, clip) {
            let t = c.transform_at(p.rate.frame_time(i as i64));
            let (w, first) = (window(source_frame(speed, i)), window(source_frame(speed, 0)));
            let want = rotated([first[0] - w[0], first[1] - w[1]], degrees);
            worst = worst.max((t.x as f64 * 1920.0 - want[0]).hypot(t.y as f64 * 1080.0 - want[1]));
        }
        eprintln!("track at {speed} %, {degrees} degrees: {worst:.3} px at worst");
        assert!(worst < 2.0, "{speed} {degrees}: {worst}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_tracked_blur_follows_on_into_the_next_clip() {
    let (mut p, _, dir) = project("track-cut", SHORT);
    // Half a second is cut out after the first second: a jump cut in one recording.
    let half = one_core::SECOND / 2;
    p.split(2 * half, None);
    p.split(3 * half, None);
    let middle = p.tracks[0].clips[1].group;
    p.delete(middle, true);
    let length = p.duration();
    let adjust = p.add_adjustment(0, length).unwrap();
    let (side_x, side_y) = ((1920.0 - 300.0) / 2.0 / 1920.0, (1080.0 - 300.0) / 2.0 / 1080.0);
    p.set_look(
        adjust,
        Look {
            mosaic: 0.5,
            area: [side_x, side_y, side_x, side_y],
            ..Look::default()
        },
    );
    let keys = track(&p, adjust, &mut |_| true).unwrap().unwrap();
    p.set_keys(adjust, keys);
    let c = p.clip(adjust).unwrap();
    let mut worst: f64 = 0.0;
    for i in 0..(length / p.rate.frame_time(1)) as usize {
        let t = c.transform_at(p.rate.frame_time(i as i64));
        let source = if i < 30 { i } else { i + 15 };
        let want = [window(0)[0] - window(source)[0], window(0)[1] - window(source)[1]];
        worst = worst.max((t.x as f64 * 1920.0 - want[0]).hypot(t.y as f64 * 1080.0 - want[1]));
    }
    eprintln!("track across a cut: {worst:.3} px at worst");
    assert!(worst < 2.0, "{worst}");
    std::fs::remove_dir_all(dir).unwrap();
}
