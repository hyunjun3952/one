//! Files that are broken somewhere: what can be read is shown, and what cannot is an error, never the last good
//! picture held to the end.
mod common;

use common::{dir, ffmpeg, level, project_of};
use one_core::{SECOND, Time};
use one_media::{Cursor, Export, export, probe};
use std::path::{Path, PathBuf};

const FPS: i64 = 30;

/// The middle of frame `n`.
fn at(n: i64) -> Time {
    n * SECOND / FPS + SECOND / FPS / 2
}

/// `frames` pictures whose luma says which they are (`level`), a keyframe every `gop`.
fn counting(out: &Path, frames: i64, gop: i64) {
    let video = format!("color=black:s=320x180:r={FPS},format=yuv420p,geq=lum='mod(N*37,200)+28':cb=128:cr=128");
    let (frames, gop) = (frames.to_string(), gop.to_string());
    let codec = [
        "-c:v",
        "libx264",
        "-qp",
        "5",
        "-bf",
        "0",
        "-g",
        &gop,
        "-frames:v",
        &frames,
    ];
    ffmpeg(&[&["-f", "lavfi", "-i", &video][..], &codec, &[out.to_str().unwrap()]].concat());
}

/// `source` copied with every byte of the packets for which `which` (of their number `n`) is 1 overwritten.
fn damaged(source: &Path, which: &str) -> PathBuf {
    let out = source.with_file_name("damaged.mkv");
    let noise = format!("noise=amount='{which}'");
    let copy = ["-c", "copy", "-bsf:v", &noise];
    ffmpeg(&[&["-i", source.to_str().unwrap()][..], &copy, &[out.to_str().unwrap()]].concat());
    out
}

/// The luma of the picture shown at frame `n`, or None when there is none to show.
fn shown(cursor: &mut Cursor, n: i64) -> Option<i64> {
    let f = cursor.frame_at(at(n)).ok()?;
    Some(f.nv12.data(0)[90 * f.nv12.stride(0) + 160] as i64)
}

fn assert_shows(cursor: &mut Cursor, n: i64) {
    let got = shown(cursor, n).unwrap_or_else(|| panic!("frame {n} could not be read"));
    assert!((got - level(n)).abs() <= 4, "frame {n}: {got}, not {}", level(n));
}

#[test]
fn a_file_that_stops_decoding_is_an_error_and_not_a_frozen_picture() {
    one_media::init().unwrap();
    let d = dir("stops");
    let whole = d.join("whole.mkv");
    counting(&whole, 150, 30);
    let broken = damaged(&whole, "gte(n,30)");
    let mut cursor = Cursor::open(&broken).unwrap();
    assert_shows(&mut cursor, 10);
    // Played on through the damage: every picture after it is asked for, none is made up.
    for n in 30..150 {
        assert_eq!(shown(&mut cursor, n), None, "frame {n}");
    }
    // What can be read still can.
    assert_shows(&mut cursor, 0);
    assert_shows(&mut cursor, 20);
    drop(cursor);

    let (p, _) = project_of(&broken);
    let out = d.join("out.mp4");
    assert!(export(&p, &Export::youtube(&p, out.clone()), |_, _| true).is_err());
    assert!(!out.exists());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_damaged_picture_near_the_end_costs_only_itself() {
    one_media::init().unwrap();
    let d = dir("near-end");
    let whole = d.join("whole.mkv");
    // Every picture stands alone.
    counting(&whole, 60, 1);
    // Still in the decoder when the file ends.
    for broken in [55, 57, 58] {
        let mut cursor = Cursor::open(&damaged(&whole, &format!("eq(n,{broken})"))).unwrap();
        for n in (50..60).filter(|&n| n != broken) {
            assert_shows(&mut cursor, n);
        }
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_file_whose_first_picture_is_damaged_opens() {
    one_media::init().unwrap();
    let d = dir("first");
    let whole = d.join("whole.mkv");
    counting(&whole, 60, 1);
    let mut cursor = Cursor::open(&damaged(&whole, "eq(n,0)")).unwrap();
    for n in [1, 30, 59] {
        assert_shows(&mut cursor, n);
    }
    drop(cursor);
    std::fs::remove_dir_all(d).unwrap();
}

/// A recording whose end was never written: it opens, plays up to there and exports.
#[test]
fn a_recording_cut_off_in_the_middle_reads_up_to_there() {
    one_media::init().unwrap();
    let d = dir("cut");
    for (name, more) in [
        ("a.mkv", &[][..]),
        ("a.ts", &[]),
        ("fast.mp4", &["-movflags", "faststart"]),
        ("fragments.mp4", &["-movflags", "frag_keyframe+empty_moov"]),
    ] {
        let (whole, cut) = (d.join("whole.mkv"), d.join(name));
        counting(&whole, 120, 30);
        ffmpeg(
            &[
                &["-i", whole.to_str().unwrap(), "-c", "copy"],
                more,
                &[cut.to_str().unwrap()],
            ]
            .concat(),
        );
        let file = std::fs::OpenOptions::new().write(true).open(&cut).unwrap();
        file.set_len(file.metadata().unwrap().len() * 7 / 10 + 1).unwrap();
        drop(file);
        let mut cursor = Cursor::open(&cut).unwrap();
        for n in [0, 45] {
            assert_shows(&mut cursor, n);
        }
        cursor.frame_at(at(119)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        drop(cursor);
        assert!(probe(&cut).unwrap().duration > 2 * SECOND, "{name}");
        let (p, _) = project_of(&cut);
        let out = d.join("out.mp4");
        export(&p, &Export::youtube(&p, out), |_, _| true).unwrap_or_else(|e| panic!("{name}: {e:#}"));
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A drive that stops answering, here a file someone else locked (Windows enforces a lock on every reader).
#[test]
#[cfg(windows)]
fn a_file_that_cannot_be_read_any_more_is_an_error_and_not_its_end() {
    one_media::init().unwrap();
    let d = dir("lost");
    for name in ["a.mkv", "a.ts", "a.mp4"] {
        let path = d.join(name);
        // Noise, so that the file is much longer than what is read ahead of the pictures.
        let video = "color=gray:s=640x360:r=30:d=8,noise=alls=60:allf=t";
        let codec = ["-c:v", "libx264", "-preset", "ultrafast", "-g", "30", "-qp", "20"];
        ffmpeg(&[&["-f", "lavfi", "-i", video][..], &codec, &[path.to_str().unwrap()]].concat());
        let (p, _) = project_of(&path);
        let drive = std::fs::File::open(&path).unwrap();
        let mut cursor = Cursor::open(&path).unwrap();
        cursor.frame_at(at(5)).unwrap();
        drive.lock().unwrap();
        let read = (6..240).take_while(|&n| cursor.frame_at(at(n)).is_ok()).count();
        assert!(read < 100, "{name}: {read} pictures out of a file that cannot be read");
        assert!(cursor.frame_at(at(200)).is_err(), "{name}");
        drive.unlock().unwrap();
        // It answers again: so does the decoder, to the end.
        assert_eq!(cursor.frame_at(at(200)).unwrap().pts / (SECOND / 100), 666, "{name}");
        cursor.frame_at(at(239)).unwrap();
        while cursor.advance().unwrap().is_some() {}
        drop(cursor);

        let out = d.join("out.mp4");
        let lost = export(&p, &Export::youtube(&p, out.clone()), |done, total| {
            if done == total / 2 {
                drive.lock().unwrap();
            }
            true
        });
        drive.unlock().unwrap();
        assert!(lost.is_err(), "{name}: the export of a lost file finished");
        assert!(!out.exists());
        drop(drive);
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// Old Linux archives hold names in EUC-KR; Windows allows half a surrogate pair.
#[test]
fn a_name_that_is_not_unicode_is_an_error_and_not_a_crash() {
    one_media::init().unwrap();
    #[cfg(unix)]
    let name = <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"\xc7\xd1.mp4".to_vec());
    #[cfg(windows)]
    let name = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0xd800, 0x2e, 0x6d, 0x70, 0x34]);
    let path = Path::new(&name);
    assert!(probe(path).is_err());
    assert!(Cursor::open(path).is_err());
    let d = dir("name");
    let whole = d.join("whole.mkv");
    counting(&whole, 30, 30);
    let (p, _) = project_of(&whole);
    let out = d.join(path);
    assert!(export(&p, &Export::youtube(&p, out.clone()), |_, _| true).is_err());
    assert!(one_media::make_proxy(&whole, &out, |_| true).is_err());
    std::fs::remove_dir_all(d).unwrap();
}
