use super::*;
use one_core::SECOND;
use std::path::PathBuf;
use std::time::Duration;

/// A 2 s test pattern at `rate` frames a second, its frames told apart by the clock drawn on them.
fn clip(name: &str, rate: u32) -> PathBuf {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-ahead-{name}-{}.mp4", std::process::id()));
    let video = format!("testsrc2=s=640x360:r={rate}:d=2");
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &video])
        .args(["-c:v", "h264_nvenc", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    path
}

/// What a picture is: its time and its pixels.
fn fingerprint(frame: &Frame) -> (Time, u64) {
    let luma = frame.nv12.data(0);
    let sum = luma
        .iter()
        .enumerate()
        .fold(0u64, |s, (i, &b)| s.wrapping_add((i as u64 + 1) * u64::from(b)));
    (frame.pts, sum)
}

/// Whatever the times asked for, in whatever order, it answers as a decoder on its own does.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn it_answers_as_a_plain_decoder_does() {
    let path = clip("same", 30);
    let tick = SECOND / 60;
    let mut times: Vec<Time> = (0..60).map(|n| n * tick).collect();
    // A jump forward, a jump back, a step back, the same time twice and a time past the end.
    times.extend([
        SECOND * 3 / 2,
        SECOND / 5,
        SECOND / 5 - tick,
        SECOND / 5 - tick,
        5 * SECOND,
    ]);
    // And forward again from there at the pace of the first.
    times.extend((0..20).map(|n| SECOND / 2 + n * tick));
    let mut plain = Cursor::open(&path).unwrap();
    let mut ahead = Ahead::new(Cursor::open(&path).unwrap());
    for &t in &times {
        let wanted = fingerprint(&plain.frame_at(t).unwrap());
        let got = fingerprint(&ahead.frame_at(t).unwrap());
        assert_eq!(got, wanted, "at {t}");
    }
    drop((plain, ahead));
    std::fs::remove_file(path).unwrap();
}

/// While the caller works on one picture the next is being decoded: asked for after some work, it is there.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn the_next_picture_is_ready_when_it_is_asked_for() {
    let path = clip("ready", 60);
    let mut ahead = Ahead::new(Cursor::open(&path).unwrap());
    let tick = SECOND / 60;
    for n in 0..60 {
        ahead.frame_at(n * tick).unwrap();
        // The work on the picture.
        std::thread::sleep(Duration::from_millis(30));
    }
    // The first two make the pace known; every other one after is decoded before it is asked for.
    assert!(ahead.hits >= 55, "{} of 60 were ready", ahead.hits);
    drop(ahead);
    std::fs::remove_file(path).unwrap();
}

/// A picture of a 30 fps file stands for two frames of a 60 fps timeline: the second needs no asking.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn a_picture_answers_for_all_of_the_time_it_is_shown() {
    let path = clip("span", 30);
    let mut ahead = Ahead::new(Cursor::open(&path).unwrap());
    let tick = SECOND / 60;
    let mut plain = Cursor::open(&path).unwrap();
    for n in 0..60 {
        let got = fingerprint(&ahead.frame_at(n * tick).unwrap());
        assert_eq!(got, fingerprint(&plain.frame_at(n * tick).unwrap()), "frame {n}");
    }
    assert!(
        ahead.kept >= 28,
        "{} of 60 answered from the picture in hand",
        ahead.kept
    );
    drop((plain, ahead));
    std::fs::remove_file(path).unwrap();
}

/// A decoder holds the file and video memory: when the answerer goes, they go.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn dropping_it_lets_go_of_the_file() {
    let path = clip("drop", 30);
    let mut ahead = Ahead::new(Cursor::open(&path).unwrap());
    ahead.frame_at(0).unwrap();
    ahead.frame_at(SECOND / 30).unwrap();
    drop(ahead);
    // Windows does not delete a file that is still open.
    std::fs::remove_file(path).unwrap();
}

/// Jumping about leaves it answering as before.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn it_goes_on_answering_after_jumps() {
    let path = clip("after", 30);
    let mut ahead = Ahead::new(Cursor::open(&path).unwrap());
    assert!(ahead.frame_at(0).is_ok());
    assert!(ahead.frame_at(SECOND / 2).is_ok());
    assert!(ahead.frame_at(SECOND / 3).is_ok());
    drop(ahead);
    std::fs::remove_file(path).unwrap();
}
