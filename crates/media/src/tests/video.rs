use super::*;

/// The pictures kept for stepping back take up to 256 MB.
#[test]
fn pictures_kept_for_stepping_back_are_let_go_when_it_plays_on() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-video-behind-{}.mp4", std::process::id()));
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=4"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    let at = |n: i64| n * SECOND / 30 + SECOND / 60;
    let mut cursor = Cursor::open(&path).unwrap();
    for n in [60, 59, 58, 59, 60, 61] {
        cursor.frame_at(at(n)).unwrap();
    }
    assert!(
        !cursor.behind.is_empty(),
        "a step on and a step back again must be cheap"
    );
    for n in 62..100 {
        cursor.frame_at(at(n)).unwrap();
    }
    assert!(cursor.behind.len() <= 1 && cursor.backwards.is_none());
    // Playback is a picture ahead of what is heard, and goes back to that when it stops.
    let seeks = cursor.seeks;
    let stopped = cursor.frame_at(at(98)).unwrap();
    assert!((stopped.pts - 98 * SECOND / 30).abs() < SECOND / 100);
    assert_eq!((cursor.seeks, cursor.backwards.is_none()), (seeks, true));
    drop(cursor);
    std::fs::remove_file(path).unwrap();
}

/// The angles of a multicam are stepped through together, each from a file of its own.
#[test]
fn files_stepped_back_through_together_share_the_memory() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-video-share-{}.mp4", std::process::id()));
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=3840x2160:r=30:d=1",
        ])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    let at = |n: i64| n * SECOND / 30 + SECOND / 60;
    let mut cursors = [(); 4].map(|()| Cursor::open(&path).unwrap());
    let mut most = 0;
    for n in (16..29).rev() {
        for cursor in &mut cursors {
            let pts = cursor.frame_at(at(n)).unwrap().pts;
            assert!((pts - n * SECOND / 30).abs() < SECOND / 100, "picture {n} is at {pts}");
        }
        // The first to turn back has all of it until its next step.
        if n < 27 {
            most = most.max(cursors.iter().map(|c| c.behind.len()).sum());
        }
    }
    let seeks: Vec<u32> = cursors.iter().map(|c| c.seeks).collect();
    drop(cursors);
    std::fs::remove_file(path).unwrap();
    let picture = 3840 * 2160 * 3 / 2;
    assert!(most > 4 && most * picture <= BEHIND, "{most} pictures");
    assert!(seeks.iter().all(|&s| s <= 6), "a seek for some steps only: {seeks:?}");
}

/// FFmpeg lists AV1 decoders for the processor first, and those take no notice of the card.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn av1_is_decoded_on_the_gpu() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-video-av1-{}.mp4", std::process::id()));
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=1"])
        .args(["-c:v", "libsvtav1", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    let mut cursor = Cursor::open(&path).unwrap();
    assert!(cursor.hardware);
    let pts = cursor.frame_at(SECOND / 2 + SECOND / 60).unwrap().pts;
    assert!((pts - SECOND / 2).abs() < SECOND / 100, "{pts}");
    drop(cursor);
    std::fs::remove_file(path).unwrap();
}

/// FFmpeg offers CUDA arrays once CUDA failed: 24 pictures of them, before it asks whether the GPU decodes the format.
#[test]
fn a_format_the_gpu_lacks_is_refused_before_memory_is_taken_for_it() {
    use ff::ffi::AVPixelFormat::*;
    let mut context = codec::context::Context::new();
    let mut choose = |formats: &[ff::ffi::AVPixelFormat]| {
        // SAFETY: a context of our own, and the lists end as FFmpeg's do.
        unsafe {
            let context = context.as_mut_ptr();
            (gpu::only_cuda(context, formats.as_ptr()), (*context).opaque.is_null())
        }
    };
    let all = [
        AV_PIX_FMT_CUARRAY,
        AV_PIX_FMT_CUDA,
        AV_PIX_FMT_YUV420P10LE,
        AV_PIX_FMT_NONE,
    ];
    assert_eq!(choose(&all), (AV_PIX_FMT_CUDA, true));
    let left = [AV_PIX_FMT_CUARRAY, AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_NONE];
    assert_eq!(choose(&left), (AV_PIX_FMT_NONE, false));
}
