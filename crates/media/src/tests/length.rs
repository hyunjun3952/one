use super::*;

#[test]
fn a_long_streamed_file_gives_its_length_from_its_end() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-length-{}.mkv", std::process::id()));
    // Raw pictures, so that a short recording is larger than what is read of its end.
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=30"])
        .args([
            "-c:v", "rawvideo", "-pix_fmt", "yuv420p", "-f", "matroska", "-live", "1",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    let url = header_and_tail(&path).expect("header and tail");
    let mut shortened = open_by("concat,subfile,file", url.as_ref()).unwrap();
    assert!(shortened.packets().count() < 600, "the middle was read too");
    drop(shortened);
    assert_eq!(probe(&path).unwrap().duration, 30 * one_core::SECOND);
    std::fs::remove_file(path).unwrap();
}
