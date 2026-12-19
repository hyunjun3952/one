use super::*;
use one_core::SECOND;
use one_core::{Transition, TransitionKind, VideoInfo};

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

#[test]
fn a_gpu_encoder_that_will_not_start_is_reported_with_its_reason() {
    use anyhow::anyhow;
    // Wanted and working: nothing to say.
    let (on_gpu, note) = open_encoder(true, Ok).unwrap();
    assert!(on_gpu && note.is_none());
    // Not wanted: the processor, nothing to say.
    let (on_gpu, note) = open_encoder(false, Ok).unwrap();
    assert!(!on_gpu && note.is_none());
    // Wanted and failing: the processor takes over, and the reason reaches the window.
    let (on_gpu, note) = open_encoder(true, |gpu| if gpu { Err(anyhow!("no memory")) } else { Ok(gpu) }).unwrap();
    assert!(!on_gpu);
    assert!(note.unwrap().contains("no memory"));
    // The processor failing too is an error, not a note.
    assert!(open_encoder(true, |_| Err::<bool, _>(anyhow!("broken"))).is_err());
}

/// A quiet fall back to the processor's encoder hides a GPU one that does not work: this opens each by itself.
#[test]
fn both_prores_encoders_open_and_write_a_picture() {
    crate::init().unwrap();
    let p = Project::default();
    for on_gpu in [true, false] {
        let path = std::env::temp_dir().join(format!("one-prores-{on_gpu}-{}.mov", std::process::id()));
        let mut settings = Export::youtube(&p, path.clone());
        settings.codec = Codec::ProRes;
        let mut octx = format::output_as(&path, "mov").unwrap();
        let mut video = open_video(&p, &settings, &mut octx, (1280, 720), Colour::usual(720), on_gpu)
            .unwrap_or_else(|e| panic!("on_gpu {on_gpu}: {e:#}"));
        let mut prep = video.prep.take().unwrap();
        assert_eq!(prep.upload.is_some(), on_gpu);
        octx.write_header().unwrap();
        let mut picture = frame::Video::new(Pixel::NV12, 1280, 720);
        picture.data_mut(0).fill(100);
        picture.data_mut(1).fill(128);
        let ready = prep
            .apply(picture, 0)
            .unwrap_or_else(|e| panic!("on_gpu {on_gpu}: {e:#}"));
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

/// A track that another track's solo silences is not read, so its file need not be there.
#[test]
fn a_sound_left_out_by_solo_is_not_needed() {
    let mut p = Project::default();
    let id = p.add_media("gone.wav".into(), 2 * SECOND, None, 1);
    p.append(id);
    let other = p.add_track(one_core::TrackKind::Audio);
    p.tracks[other].solo = true;
    assert!(needed(&p, 0, SECOND).is_empty());
}
