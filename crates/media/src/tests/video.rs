use super::*;

/// The pictures kept for stepping back take up to 256 MB of each file.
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
    assert!(cursor.behind.is_empty() && !cursor.backwards);
    drop(cursor);
    std::fs::remove_file(path).unwrap();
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
