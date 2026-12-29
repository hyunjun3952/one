//! What a project or a file made by someone else must not get FFmpeg to do.
mod common;

use common::{dir, ffmpeg};
use one_media::{Cursor, peaks, probe};
use std::net::TcpListener;
use std::path::Path;

/// Lists of other files are not opened, under any name: Windows signs in to a server they name, and FFmpeg crashes when
/// threads open DASH at once.
#[test]
fn a_file_that_only_points_at_others_is_refused() {
    one_media::init().unwrap();
    let d = dir("lists");
    let film = d.join("v.mp4");
    let size = "testsrc=s=320x240:d=1";
    ffmpeg(&["-f", "lavfi", "-i", size, "-c:v", "libx264", film.to_str().unwrap()]);
    probe(&film).unwrap();
    let dash = r#"<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"
        mediaPresentationDuration="PT1S" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011"><Period>
        <AdaptationSet mimeType="video/mp4"><Representation id="1" bandwidth="1000"><BaseURL>v.mp4</BaseURL>
        </Representation></AdaptationSet></Period></MPD>"#;
    let hls = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nv.mp4\n#EXT-X-ENDLIST\n";
    for (name, text) in [
        ("dash.mp4", dash),
        ("hls.m3u8", hls),
        ("concat.mp4", "ffconcat version 1.0\nfile v.mp4\n"),
    ] {
        let list = d.join(name);
        one_core::write_whole(&list, text).unwrap();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| assert!(probe(&list).is_err() && Cursor::open(&list).is_err(), "{name}"));
            }
        });
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_address_in_a_project_is_not_connected_to() {
    one_media::init().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let at = server.local_addr().unwrap();
    for address in [
        format!("http://{at}/v.ts"),
        format!("http://{at}/%03d.png"),
        format!("tcp://{at}"),
        format!("rtsp://{at}/v"),
        r"file:\\127.0.0.1\none\a.mp4".to_owned(),
        format!("concat:http://{at}/v.ts"),
        format!("subfile,,start,0,end,9,,:http://{at}/v.ts"),
    ] {
        let path = Path::new(&address);
        assert!(probe(path).is_err(), "{address}");
        assert!(Cursor::open(path).is_err(), "{address}");
        assert!(peaks(path, (0, 1)).is_err(), "{address}");
        assert!(server.accept().is_err(), "connected to {address}");
    }
}

/// Raw video may say that its lines are stored from the bottom up, which FFmpeg gives as negative distances between
/// them: read as a length, one reached all of memory.
#[test]
fn raw_video_stored_bottom_up_is_shown_the_right_way() {
    one_media::init().unwrap();
    const SIZE: (u32, u32) = (64, 32);
    let chunk = |name: &[u8], data: &[u8]| [name, &(data.len() as u32).to_le_bytes(), data].concat();
    let words = |values: &[u32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let (w, h) = SIZE;
    let bytes = w * h * 3 / 2;
    // The first line stored is white and the rest is black.
    let mut picture = vec![16; bytes as usize];
    picture[..w as usize].fill(235);
    picture[(w * h) as usize..].fill(128);
    let main = words(&[100_000, 0, 0, 0x10, 3, 0, 1, 0, w, h, 0, 0, 0, 0]);
    let stream = [
        &b"vidsNV12"[..],
        &words(&[0, 0, 0, 1, 10, 0, 3, bytes, u32::MAX, 0, 0, w | h << 16]),
    ]
    .concat();
    let format = [
        &words(&[50, w, h, 1 | 12 << 16])[..],
        b"NV12",
        &words(&[bytes, 0, 0, 0, 0]),
        b"\0BottomUp\0",
    ];
    let track = [
        &b"strl"[..],
        &chunk(b"strh", &stream),
        &chunk(b"strf", &format.concat()),
    ]
    .concat();
    let header = [&b"hdrl"[..], &chunk(b"avih", &main), &chunk(b"LIST", &track)].concat();
    let movie = [&b"movi"[..], &chunk(b"00dc", &picture).repeat(3)].concat();
    let film = [&b"AVI "[..], &chunk(b"LIST", &header), &chunk(b"LIST", &movie)].concat();
    let d = dir("bottom-up");
    let path = d.join("v.avi");
    one_core::write_whole(&path, chunk(b"RIFF", &film)).unwrap();
    let frame = Cursor::open(&path).unwrap().advance().unwrap().unwrap();
    let light = |y: usize| frame.nv12.data(0)[y * frame.nv12.stride(0)];
    assert_eq!((light(0), light(h as usize - 1)), (16, 235));
    std::fs::remove_dir_all(d).unwrap();
}

/// A block of sound is resampled at once: of 65,535 samples at one a second it took gigabytes, from a file of 8 KB.
#[test]
fn sound_of_a_few_samples_a_second_is_refused() {
    one_media::init().unwrap();
    let d = dir("slow-sound");
    let raw = d.join("raw");
    one_core::write_whole(&raw, vec![0; 40_000]).unwrap();
    let slow = d.join("slow.flac");
    let input = ["-f", "s16le", "-ar", "10", "-i", raw.to_str().unwrap()];
    ffmpeg(
        &[
            &input[..],
            &[
                "-c:a",
                "flac",
                "-frame_size",
                "4608",
                "-strict",
                "-2",
                slow.to_str().unwrap(),
            ],
        ]
        .concat(),
    );
    assert!(peaks(&slow, (0, 1)).is_err());
    std::fs::remove_dir_all(d).unwrap();
}
