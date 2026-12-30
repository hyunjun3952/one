//! Needs the ffmpeg command and an NVIDIA GPU.
#![allow(clippy::disallowed_methods, reason = "files in a scratch folder")]
mod common;

use common::{dir, ffmpeg};
use one_core::{Look, Project, SECOND};
use one_media::{Item, Renderer, find_person, plain, probe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// One clip of `source`, with its background removed.
fn project(source: &Path) -> (Project, u32) {
    let info = probe(source).unwrap();
    let mut p = Project::default();
    p.size = (640, 360);
    p.rate = one_core::Rate { num: 30, den: 1 };
    let media = p.add_media(source.to_owned(), info.duration, info.video, info.audio_streams);
    p.append(media).unwrap();
    let clip = p.clips().next().unwrap().id;
    p.set_look(
        clip,
        Look {
            matte: true,
            ..Look::default()
        },
    );
    (p, clip)
}

/// 1 s at 30 fps.
fn video(d: &Path) -> PathBuf {
    let out = d.join("in.mp4");
    let to = out.to_str().unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=30:d=1",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        to,
    ]);
    out
}

/// A pretend model: the left half of the picture is the person.
fn left_half(calls: &AtomicUsize) -> impl Fn(&[f32], (usize, usize)) -> anyhow::Result<Vec<f32>> + Sync + '_ {
    move |input, (w, h)| {
        assert_eq!(input.len(), 3 * w * h);
        calls.fetch_add(1, Relaxed);
        Ok((0..w * h).map(|i| if i % w < w / 2 { 1.0 } else { 0.0 }).collect())
    }
}

#[test]
fn every_frame_is_analysed_once_and_the_render_cuts_the_background_out() {
    let d = dir("cut");
    let (mut p, clip) = project(&video(&d));
    let media = p.clip(clip).unwrap().media;
    assert!(!p.matte_analysed(clip));
    // Only the first half of the file at first.
    p.split(SECOND / 2, None);
    let second = p.clips().find(|c| c.id != clip).unwrap().id;
    let calls = AtomicUsize::new(0);
    let matte = find_person(&p, clip, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    assert_eq!(calls.load(Relaxed), 15);
    let first_file = matte.path.clone();
    p.set_matte(media, matte);
    assert!(p.matte_analysed(clip));
    assert!(!p.matte_analysed(second));
    // A renderer that has read the file already, as the preview has.
    let mut renderer = Renderer::default();
    let mut fetch = |_: usize, m: &one_core::Media, at| one_media::Cursor::open(&m.path)?.frame_at(at).map(Some);
    renderer.items(&p, SECOND / 4, &mut fetch).unwrap();

    // The rest: the frames done before are kept, not worked out again.
    let matte = find_person(&p, second, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    assert_eq!(calls.load(Relaxed), 30);
    // One file for one recording: what was there is in the new one, so undo still finds it.
    assert_eq!(matte.path, first_file);
    p.set_matte(media, matte);
    assert!(p.matte_analysed(second));
    let zips = std::fs::read_dir(&d)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "zip"));
    assert_eq!(zips.count(), 1);
    for t in [SECOND / 4, 3 * SECOND / 4] {
        let mut fetch = |_: usize, m: &one_core::Media, at| {
            let mut cursor = one_media::Cursor::open(&m.path)?;
            cursor.frame_at(at).map(Some)
        };
        let items = renderer.items(&p, t, &mut fetch).unwrap();
        assert!(renderer.problems.is_empty(), "{:?}", renderer.problems);
        let Item::Picture { frame, .. } = &items[0] else {
            panic!()
        };
        let alpha = frame.alpha.as_ref().expect("a matte");
        let w = frame.nv12.width() as usize;
        let row = &alpha[180 * w..][..w];
        assert_eq!((row[10], row[w - 10]), (255, 0), "at {t}");
        // The preview composes it on the CPU, with the export's code.
        assert!(plain(&items).is_none());
    }

    // Without background removal the picture stays whole.
    p.set_look(clip, Look::default());
    let mut fetch = |_: usize, m: &one_core::Media, at| one_media::Cursor::open(&m.path)?.frame_at(at).map(Some);
    let items = renderer.items(&p, SECOND / 4, &mut fetch).unwrap();
    let Item::Picture { frame, .. } = &items[0] else {
        panic!()
    };
    assert!(frame.alpha.is_none());
    let _ = std::fs::remove_dir_all(d);
}

/// An analysis whose result is not taken (cancelled after its last check, or the project left) changes nothing:
/// the earlier file is as it was and the new one is gone. A retry that is taken then goes into the earlier file.
#[test]
fn a_result_not_taken_leaves_the_earlier_file_as_it_was() {
    let d = dir("untaken");
    let (mut p, clip) = project(&video(&d));
    let media = p.clip(clip).unwrap().media;
    p.split(SECOND / 2, None);
    let second = p.clips().find(|c| c.id != clip).unwrap().id;
    let calls = AtomicUsize::new(0);
    let first = find_person(&p, clip, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    let earlier = first.path.clone();
    p.set_matte(media, first);
    let before = std::fs::read(&earlier).unwrap();
    let zips = || {
        let mut names: Vec<PathBuf> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_none_or(|x| x != "mp4"))
            .collect();
        names.sort();
        names
    };
    let untaken = find_person(&p, second, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap();
    assert_eq!(
        std::fs::read(&earlier).unwrap(),
        before,
        "not written over before it is taken"
    );
    drop(untaken);
    assert_eq!(zips(), std::slice::from_ref(&earlier));
    let retry = find_person(&p, second, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    assert_eq!(retry.path, earlier);
    assert_ne!(std::fs::read(&earlier).unwrap(), before);
    assert_eq!(zips(), [earlier]);
    let _ = std::fs::remove_dir_all(d);
}

/// An earlier file that will not open is started over, so the new one holds nothing of it. It must not
/// claim the ranges of that analysis either, or the parts it never did would count as done and keep their
/// background with nothing to say so.
#[test]
fn ranges_of_an_earlier_file_that_will_not_open_are_not_claimed() {
    let d = dir("unopenable");
    let (mut p, clip) = project(&video(&d));
    let media = p.clip(clip).unwrap().media;
    p.split(SECOND / 2, None);
    let second = p.clips().find(|c| c.id != clip).unwrap().id;
    let calls = AtomicUsize::new(0);
    let first = find_person(&p, clip, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    p.set_matte(media, first.clone());
    assert!(p.matte_analysed(clip));
    // The zip is damaged, by a drive fault or an editor: nothing of it can be read back.
    std::fs::write(&first.path, b"not a zip at all").unwrap();
    let again = find_person(&p, second, &d, &left_half(&calls), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    p.set_matte(media, again);
    assert!(p.matte_analysed(second));
    assert!(
        !p.matte_analysed(clip),
        "the first half is claimed as done, but its mattes were never written again"
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_cancelled_analysis_leaves_no_file() {
    let d = dir("cancel");
    let (p, clip) = project(&video(&d));
    let calls = AtomicUsize::new(0);
    let mut asked = 0;
    let outcome = find_person(&p, clip, &d, &left_half(&calls), &mut |_| {
        asked += 1;
        asked < 2
    });
    assert!(outcome.unwrap().is_none());
    let left: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x != "mp4"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(d);
}

/// The real model on a photo of a person: `ONE_MATTE_MODEL=modnet.onnx ONE_MATTE_PHOTO=person.png`.
/// Writes the matte of the first frame to `matte.pgm` in the temporary folder and prints the time per frame.
#[test]
#[ignore]
#[cfg(feature = "matting")]
fn the_model_finds_a_person() {
    let (Ok(model), Ok(photo)) = (std::env::var("ONE_MATTE_MODEL"), std::env::var("ONE_MATTE_PHOTO")) else {
        panic!("set ONE_MATTE_MODEL and ONE_MATTE_PHOTO");
    };
    let d = dir("model");
    let source = d.join("person.mp4");
    let to = source.to_str().unwrap();
    let scale = "scale=1920:1080:force_original_aspect_ratio=increase,crop=1920:1080";
    ffmpeg(&[
        "-loop",
        "1",
        "-i",
        &photo,
        "-t",
        "1",
        "-r",
        "30",
        "-vf",
        scale,
        "-c:v",
        "h264_nvenc",
        "-pix_fmt",
        "yuv420p",
        to,
    ]);
    let (p, clip) = project(&source);
    let net = one_media::Modnet::load(Path::new(&model)).unwrap();
    let began = std::time::Instant::now();
    let matte = find_person(&p, clip, &d, &|i, s| net.run(i, s), &mut |_| true)
        .unwrap()
        .unwrap()
        .settle();
    println!("{:?} per frame", began.elapsed() / 30);
    let mut p = p;
    p.set_matte(p.clip(clip).unwrap().media, matte);
    let mut fetch = |_: usize, m: &one_core::Media, at| one_media::Cursor::open(&m.path)?.frame_at(at).map(Some);
    let items = Renderer::default().items(&p, SECOND / 2, &mut fetch).unwrap();
    let Item::Picture { frame, .. } = &items[0] else {
        panic!()
    };
    let alpha = frame.alpha.as_ref().unwrap();
    let (w, h) = (frame.nv12.width(), frame.nv12.height());
    let mut pgm = format!("P5 {w} {h} 255\n").into_bytes();
    pgm.extend_from_slice(alpha);
    std::fs::write(std::env::temp_dir().join("matte.pgm"), pgm).unwrap();
    let seen = alpha.iter().filter(|&&a| a > 128).count() as f64 / alpha.len() as f64;
    println!("{:.0} % kept", seen * 100.0);
    assert!(seen > 0.05 && seen < 0.95);
}

/// Matroska keeps whole milliseconds, so pictures closer than that have one time.
#[test]
fn pictures_of_the_same_time_are_analysed_once() {
    let d = dir("same-time");
    let source = d.join("in.mkv");
    let to = source.to_str().unwrap();
    let from = "testsrc2=s=320x180:r=2000:d=0.05";
    ffmpeg(&["-f", "lavfi", "-i", from, "-c:v", "ffv1", to]);
    let (p, clip) = project(&source);
    let calls = AtomicUsize::new(0);
    let found = find_person(&p, clip, &d, &left_half(&calls), &mut |_| true).unwrap();
    assert!(found.is_some() && calls.load(Relaxed) > 10);
    drop(found);
    let _ = std::fs::remove_dir_all(d);
}
