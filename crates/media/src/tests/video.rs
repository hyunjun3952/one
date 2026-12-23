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
