//! Needs the ffmpeg command and an NVIDIA GPU.
mod common;

use common::{dir, exported, ffmpeg, grey_clip};
use one_core::{Project, SECOND, Transform};
use one_media::{Cursor, Export, Mixer, export, make_proxy, probe, still};
use std::path::Path;

fn add(p: &mut Project, path: &Path) -> u32 {
    let info = probe(path).unwrap();
    p.add_media(path.into(), info.duration, info.video, info.audio_streams)
}

fn luma(path: &Path, t: i64, x: usize, y: usize) -> u8 {
    let f = Cursor::open(path).unwrap().frame_at(t).unwrap();
    f.nv12.data(0)[y * f.nv12.stride(0) + x]
}

#[test]
fn a_missing_file_silences_only_its_own_clips() {
    one_media::init().unwrap();
    let dir = dir("missing");
    let src = grey_clip(&dir, &[]);
    let mut p = Project::default();
    let ok = add(&mut p, &src);
    p.append(ok);
    let gone = p.add_media(dir.join("gone.wav"), 2 * SECOND, None, 1);
    p.overlay(gone, 0);

    let mut nested = p.clone();
    let clips: Vec<u32> = nested.clips().map(|c| c.id).collect();
    nested.nest(&clips).unwrap();
    for (p, name) in [(&p, "timeline"), (&nested, "nested")] {
        let mut mixer = Mixer::new(48_000);
        let sound = mixer.mix(p, 0, 4800).unwrap();
        assert!(sound.iter().any(|s| s.abs() > 0.1), "{name}: the tone still plays");
        let failure = mixer.take_failure().expect("the missing file is reported");
        assert!(failure.contains("gone.wav"), "{name}: {failure}");
        mixer.mix(p, 4800, 4800).unwrap();
        // A jump reads a sequence anew.
        mixer.mix(p, 0, 4800).unwrap();
        assert_eq!(mixer.take_failure(), None, "{name}: reported once");
        drop(mixer);

        // An export must not silently leave it out.
        let out = dir.join("out.mp4");
        let error = export(p, &Export::youtube(p, out.clone()), |_, _| true).unwrap_err();
        assert!(format!("{error:#}").contains("gone.wav"), "{name}: {error:#}");
        assert!(!out.exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_rotated_recording_is_upright_in_probe_export_and_proxy() {
    one_media::init().unwrap();
    let dir = dir("rotate");
    let flat = grey_clip(&dir, &[]);
    let phone = dir.join("phone.mp4");
    ffmpeg(&[
        "-display_rotation",
        "90",
        "-i",
        flat.to_str().unwrap(),
        "-c",
        "copy",
        phone.to_str().unwrap(),
    ]);
    let info = probe(&phone).unwrap().video.unwrap();
    assert_eq!((info.width, info.height), (360, 640));
    let mut p = Project::default();
    let id = add(&mut p, &phone);
    p.append(id);
    assert_eq!(p.size, (360, 640));
    let out = exported(&p, &dir);
    let info = probe(&out).unwrap().video.unwrap();
    assert_eq!((info.width, info.height), (360, 640));
    assert!(
        luma(&out, SECOND, 8, 8).abs_diff(118) <= 5,
        "the picture fills the frame"
    );
    let proxy = dir.join("proxy.mp4");
    make_proxy(&phone, &proxy, |_| true).unwrap();
    let info = probe(&proxy).unwrap().video.unwrap();
    assert_eq!((info.width, info.height), (360, 640));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn export_and_still_show_the_picture_in_picture() {
    one_media::init().unwrap();
    let dir = dir("pip");
    let src = grey_clip(&dir, &[]);
    let mut p = Project::default();
    let id = add(&mut p, &src);
    p.append(id);
    // A copy of the first second, one second later in the source, small in the corner.
    p.overlay(id, 0);
    let top = p.layers(0)[1].clip.id;
    let group = p.layers(0)[1].clip.group;
    p.slip(top, 0);
    p.trim(top, one_core::Edge::Start, SECOND);
    p.move_group(group, -SECOND);
    p.set_transform(
        top,
        Transform {
            x: 0.25,
            y: 0.25,
            scale: 0.4,
            ..Default::default()
        },
    );
    let out = exported(&p, &dir);
    let half = SECOND / 2 + SECOND / 60;
    let (below, above) = (luma(&out, half, 40, 40), luma(&out, half, 480, 270));
    assert!(below.abs_diff(73) <= 5 && above.abs_diff(163) <= 5, "{below} {above}");

    let png = dir.join("still.png");
    still(&p, half, &png).unwrap();
    assert_eq!(&std::fs::read(&png).unwrap()[..4], b"\x89PNG");
    let info = probe(&png).unwrap().video.unwrap();
    assert_eq!((info.width, info.height), (640, 360));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_proxy_shows_the_same_picture_at_the_same_time() {
    one_media::init().unwrap();
    let dir = dir("proxy");
    let big = dir.join("big.mkv");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=black:s=1920x1080:r=30:d=2,format=yuv420p,geq=lum='28+N*3':cb=128:cr=128",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-qp",
        "8",
        "-g",
        "250",
        big.to_str().unwrap(),
    ]);
    let proxy = dir.join("proxy.mp4");
    make_proxy(&big, &proxy, |_| true).unwrap();
    let mut a = Cursor::open(&big).unwrap();
    let mut b = Cursor::open_proxy(&proxy).unwrap();
    for n in [0, 1, 29, 45, 59] {
        let t = n * SECOND / 30 + SECOND / 90;
        let (a, b) = (a.frame_at(t).unwrap(), b.frame_at(t).unwrap());
        assert_eq!((b.nv12.width(), b.nv12.height()), (1280, 720));
        assert!(a.nv12.data(0)[0].abs_diff(b.nv12.data(0)[0]) <= 3, "frame {n}");
    }
    let cancelled = dir.join("cancelled.mp4");
    assert!(make_proxy(&big, &cancelled, |_| false).is_err());
    assert!(!cancelled.exists());
    drop((a, b));
    std::fs::remove_dir_all(dir).unwrap();
}
