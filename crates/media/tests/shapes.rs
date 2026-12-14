//! Pixels that are not square, and pictures made of two fields. Needs the ffmpeg command.
use one_media::{Cursor, probe};
use std::path::{Path, PathBuf};
use std::process::Command;

fn video(name: &str, filter: &str, options: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("one-shapes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(name);
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", filter])
        .args(["-frames:v", "5", "-pix_fmt", "yuv420p"])
        .args(options)
        .arg(&out)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    out
}

fn size(path: &Path) -> (u32, u32) {
    let v = probe(path).unwrap().video.unwrap();
    (v.width, v.height)
}

#[test]
fn a_picture_with_wide_pixels_is_as_wide_as_it_is_shown() {
    one_media::init().unwrap();
    let path = video(
        "wide.mp4",
        "testsrc2=s=720x480:r=30,setsar=32/27",
        &["-c:v", "mpeg2video"],
    );
    assert_eq!(size(&path), (854, 480));
    let frame = Cursor::open(&path).unwrap().frame_at(0).unwrap();
    assert_eq!((frame.nv12.width(), frame.nv12.height()), (854, 480));
}

#[test]
fn the_two_fields_of_an_interlaced_picture_do_not_comb() {
    one_media::init().unwrap();
    // White top field, black bottom field: what moved between the two halves of a frame.
    let filter = "nullsrc=s=64x64:r=30,geq=lum='if(mod(Y,2),16,235)':cb=128:cr=128,setfield=tff";
    let path = video(
        "fields.mpg",
        filter,
        &["-c:v", "mpeg2video", "-q:v", "1", "-flags", "+ildct+ilme"],
    );
    let frame = Cursor::open(&path).unwrap().frame_at(0).unwrap();
    let rows: Vec<u8> = (0..64)
        .map(|y| frame.nv12.data(0)[y * frame.nv12.stride(0) + 32])
        .collect();
    assert!(rows.iter().all(|&y| y > 200), "{rows:?}");
}

#[test]
fn detail_that_stood_still_between_the_fields_keeps_every_line() {
    one_media::init().unwrap();
    // Stripes two lines tall, the same in both fields: nothing moved, so nothing combs.
    let filter = "nullsrc=s=64x64:r=30,geq=lum='if(mod(floor(Y/2),2),16,235)':cb=128:cr=128,setfield=tff";
    let path = video(
        "still-fields.mpg",
        filter,
        &["-c:v", "mpeg2video", "-q:v", "1", "-flags", "+ildct+ilme"],
    );
    let frame = Cursor::open(&path).unwrap().frame_at(0).unwrap();
    let rows: Vec<u8> = (0..64)
        .map(|y| frame.nv12.data(0)[y * frame.nv12.stride(0) + 32])
        .collect();
    let sharp = rows
        .iter()
        .enumerate()
        .all(|(y, &l)| if y / 2 % 2 == 1 { l < 50 } else { l > 200 });
    assert!(sharp, "{rows:?}");
}

#[test]
fn a_still_hairline_in_the_second_field_stays() {
    one_media::init().unwrap();
    // One white line on an odd row, as the edge of a caption may be: nothing combs around it.
    let filter = "nullsrc=s=64x64:r=30,geq=lum='if(eq(Y,31),235,16)':cb=128:cr=128,setfield=tff";
    let path = video(
        "hairline.mpg",
        filter,
        &["-c:v", "mpeg2video", "-q:v", "1", "-flags", "+ildct+ilme"],
    );
    let frame = Cursor::open(&path).unwrap().frame_at(0).unwrap();
    let line = frame.nv12.data(0)[31 * frame.nv12.stride(0) + 32];
    assert!(line > 200, "{line}");
}
