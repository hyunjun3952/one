use super::*;
use crate::{Colour, Cursor};
use ff::util::format::Pixel;
use one_core::{SECOND, Transition, TransitionKind, VideoInfo};

#[test]
fn a_dissolve_below_does_not_reopen_the_layer_above() {
    crate::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-pool-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut p = Project::default();
    let info = VideoInfo {
        width: 320,
        height: 180,
        rate: p.rate,
    };
    let files = ["below.mkv", "above.mkv"].map(|name| {
        let path = dir.join(name);
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:r=30:d=2"])
            .args(["-pix_fmt", "yuv420p"])
            .arg(&path)
            .status()
            .expect("ffmpeg command");
        assert!(status.success());
        p.add_media(path, 2 * SECOND, Some(info.clone()), 0)
    });
    p.append(files[0]);
    p.split(SECOND, None);
    let second = p.tracks[0].clips[1].id;
    let transition = Transition {
        kind: TransitionKind::Dissolve,
        duration: SECOND / 2,
    };
    p.set_transition(second, Some(transition));
    p.overlay(files[1], 0);
    let mut picture = Picture::default();
    for n in 0..p.rate.frame_at(2 * SECOND) {
        picture.items(&p, n).unwrap();
    }
    // One for each file, and a second one for the file below while its two clips mix.
    assert_eq!(picture.opened, 3);
    drop(picture);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A cue with a style of its own is burned in as all would be with that style.
#[test]
fn a_cue_is_burned_in_with_its_own_style() {
    crate::init().unwrap();
    let mut p = Project::default();
    p.size = (640, 360);
    p.add_cue(0, SECOND, "자막").unwrap();
    let drawn = |p: &Project| {
        let mut canvas = crate::Canvas::new(p.size, Colour::usual(360));
        let out = Picture::default().at(p, 0, &mut canvas).unwrap();
        [out.data(0).to_vec(), out.data(1).to_vec()]
    };
    let usual = drawn(&p);
    let mut all = p.clone();
    (all.style.color, all.style.size, all.style.bottom) = ([255, 0, 0], 0.12, 0.4);
    p.subtitles[0].style = one_core::CueStyle {
        color: Some([255, 0, 0]),
        size: Some(0.12),
        bottom: Some(0.4),
    };
    assert!(drawn(&p) != usual && drawn(&p) == drawn(&all));
}

/// A quiet fall back to the processor's encoder hides a GPU one that does not work: this opens each by itself.
/// A GPU with no memory to give at the time (`GpuShort`: another program took the shared memory) is the PC's
/// state, not a broken encoder, and the export falls back for it: that half is then skipped and said so.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn both_prores_encoders_open_and_write_a_picture() {
    crate::init().unwrap();
    let p = Project::default();
    for name in [PRORES_ON_GPU, PRORES_ON_CPU] {
        let on_gpu = name == PRORES_ON_GPU;
        let path = std::env::temp_dir().join(format!("one-prores-{on_gpu}-{}.mov", std::process::id()));
        let mut settings = Export::youtube(&p, path.clone());
        settings.codec = Codec::ProRes;
        let mut octx = format::output_as(&path, "mov").unwrap();
        let mut video = match open_video(&p, &settings, &mut octx, (1280, 720), Colour::usual(720), name) {
            Ok(video) => video,
            Err(e) if on_gpu && e.downcast_ref::<super::GpuShort>().is_some() => {
                eprintln!("GPU_SKIP: {name}: {e:#}");
                drop(octx);
                let _ = std::fs::remove_file(&path);
                continue;
            }
            Err(e) => panic!("on_gpu {on_gpu}: {e:#}"),
        };
        let mut prep = video.prep.take().unwrap();
        assert_eq!(prep.upload.is_some(), on_gpu);
        octx.write_header().unwrap();
        let mut picture = frame::Video::new(Pixel::NV12, 1280, 720);
        picture.data_mut(0).fill(100);
        picture.data_mut(1).fill(128);
        let ready = match prep.apply(picture, 0) {
            Ok(ready) => ready,
            Err(e) if on_gpu && e.downcast_ref::<super::GpuShort>().is_some() => {
                eprintln!("GPU_SKIP: {name}: {e:#}");
                drop((video, prep, octx));
                let _ = std::fs::remove_file(&path);
                continue;
            }
            Err(e) => panic!("on_gpu {on_gpu}: {e:#}"),
        };
        video
            .send(&ready, &mut octx)
            .unwrap_or_else(|e| panic!("on_gpu {on_gpu}: {e:#}"));
        video.finish(&mut octx).unwrap();
        octx.write_trailer().unwrap();
        // Windows does not delete a file that is still open.
        drop((video, prep, ready, octx));
        std::fs::remove_file(path).unwrap();
    }
}

/// Without Resizable BAR the memory the processor and the GPU share is about 214 MB for the whole PC, and a browser
/// can take all of it; the GPU's ProRes encoder then cannot start for want of 32 KB there. Said so, not "Not
/// enough space". Out of memory is what is known, the BAR the usual cause and not the only one: it is said as
/// likely. And the export still goes on with the processor's encoder.
#[test]
fn a_gpu_encoder_short_of_memory_says_why_and_what_helps() {
    let short = || {
        gpu_start_failure(ff::Error::Other {
            errno: ff::util::error::ENOMEM,
        })
    };
    let said = format!("{:#}", short());
    for words in [
        "GPU 메모리를 할당하지 못했습니다",
        "흔한 원인",
        "BAR",
        "브라우저",
        "Resizable BAR",
    ] {
        assert!(said.contains(words), "{said}");
    }
    assert!(!said.contains("모두 쓰였습니다"), "not said as certain: {said}");
    let opened = crate::encoders::first_that_opens(&[PRORES_ON_GPU, PRORES_ON_CPU], |name| {
        if name == PRORES_ON_GPU { Err(short()) } else { Ok(()) }
    })
    .unwrap();
    assert_eq!(opened.name, PRORES_ON_CPU);
    let note = crate::encoders::processor_note(opened.name, opened.earlier_failures).unwrap();
    assert!(note.contains("할당하지 못했습니다"), "{note}");
    let said = format!("{:#}", gpu_start_failure(ff::Error::InvalidData));
    assert!(
        said.contains(PRORES_ON_GPU) && !said.contains("Resizable BAR"),
        "{said}"
    );
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn each_h26x_encoder_that_starts_writes_the_picture_it_was_given() {
    use crate::encoders::{encoders, on_processor};
    crate::init().unwrap();
    let p = Project::default();
    let mut wrote = vec![];
    for codec in [Codec::H264, Codec::Hevc] {
        for &name in encoders(codec) {
            let path = std::env::temp_dir().join(format!("one-{name}-{}.mp4", std::process::id()));
            let mut settings = Export::youtube(&p, path.clone());
            settings.codec = codec;
            let mut octx = format::output_as(&path, "mp4").unwrap();
            let mut video = match open_video(&p, &settings, &mut octx, (1280, 720), Colour::usual(720), name) {
                Ok(video) => video,
                Err(e) => {
                    // Only another maker's GPU may be missing: these tests run on an NVIDIA one.
                    assert!(name.ends_with("_amf") || name.ends_with("_qsv"), "{name}: {e:#}");
                    eprintln!("ENCODER_UNAVAILABLE: {name}: {e:#}");
                    drop(octx);
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
            };
            let mut prep = video.prep.take().unwrap();
            octx.write_header().unwrap();
            for k in 0..30 {
                let mut picture = frame::Video::new(Pixel::NV12, 1280, 720);
                picture.data_mut(0).fill(100);
                // U then V, one pair a sample: blue-ish and red-ish apart, so a swap shows.
                for uv in picture.data_mut(1).as_chunks_mut::<2>().0 {
                    *uv = [90, 160];
                }
                let ready = prep.apply(picture, k).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                video
                    .send(&ready, &mut octx)
                    .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            }
            video.finish(&mut octx).unwrap();
            octx.write_trailer().unwrap();
            drop((video, prep, octx));
            let mut cursor = Cursor::open(&path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let got = cursor.frame_at(SECOND / 2).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let (y, uv) = (got.nv12.data(0)[0], &got.nv12.data(1)[..2]);
            assert!(y.abs_diff(100) <= 4, "{name}: luma {y}");
            assert!(
                uv[0].abs_diff(90) <= 4 && uv[1].abs_diff(160) <= 4,
                "{name}: chroma {uv:?}"
            );
            drop((got, cursor));
            std::fs::remove_file(path).unwrap();
            wrote.push(name);
        }
    }
    for prefix in ["h264_", "hevc_"] {
        assert!(
            wrote.iter().any(|n| n.starts_with(prefix) && !on_processor(n)),
            "no hardware {prefix}: {wrote:?}"
        );
    }
}

/// A track that another track's solo silences is not read, so its file need not be there.
#[test]
fn a_sound_left_out_by_solo_is_not_needed() {
    let mut p = Project::default();
    let id = p.add_media("gone.wav".into(), 2 * SECOND, None, 1);
    p.append(id);
    let other = p.add_track(one_core::TrackKind::Audio);
    p.tracks[other].solo = true;
    check_sources(&p, 0, SECOND, TrackKind::Audio).unwrap();
}

/// Only a GPU short of memory is said to be that; whatever else stops the copy is another failure.
#[test]
fn a_failed_copy_to_the_gpu_says_short_of_memory_only_when_it_was() {
    let failed = |e: ff::Error| gpu_copy_failure(anyhow::Error::new(e).context("the copy to the GPU failed"));
    let short = failed(ff::Error::Other {
        errno: ff::util::error::ENOMEM,
    });
    assert!(short.is::<GpuShort>() && !short.is::<GpuLost>());
    let lost = failed(ff::Error::External);
    assert!(lost.is::<GpuLost>() && !lost.is::<GpuShort>());
    assert!(!format!("{lost:#}").contains("메모리"), "{lost:#}");
}

/// An encoder that dies after it started, at a picture or at the flush: the export goes on without the GPU only if
/// it was the GPU's.
#[test]
fn a_gpu_encoder_that_dies_midway_is_marked_for_the_processor() {
    crate::init().unwrap();
    let p = Project::default();
    let path = std::env::temp_dir().join(format!("one-dies-{}.mov", std::process::id()));
    let mut settings = Export::youtube(&p, path.clone());
    settings.codec = Codec::ProRes;
    for on_card in [true, false] {
        let mut octx = format::output_as(&path, "mov").unwrap();
        let colour = Colour::usual(720);
        let mut video = open_video(&p, &settings, &mut octx, (1280, 720), colour, PRORES_ON_CPU).unwrap();
        octx.write_header().unwrap();
        video.finish(&mut octx).unwrap();
        // An encoder that was told of the end refuses both, as a dead one does; it stands in for the GPU's.
        video.on_card = on_card;
        let picture = frame::Video::new(Pixel::YUV422P10LE, 1280, 720);
        let sent = video.send(&picture, &mut octx).unwrap_err();
        let flushed = video.finish(&mut octx).unwrap_err();
        for e in [sent, flushed] {
            assert_eq!(e.is::<GpuLost>(), on_card, "{e:#}");
        }
        drop((video, octx));
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn sixteen_bit_sound_is_rounded_to_the_nearest_step() {
    let format = ff::format::Sample::I16(ff::format::sample::Type::Packed);
    let steps = [0.6, -0.6, 0.4, -0.4, 1.0e6, -1.0e6].map(|s: f32| s / 32767.0);
    let made = audio::sound(format, &steps);
    let got: Vec<i16> = made.data(0)[..12]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_ne_bytes(*b))
        .collect();
    assert_eq!(got, [1, -1, 0, 0, 32767, -32767]);
}
