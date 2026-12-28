//! Recordings that are odd in one way: broadcast streams, open GOPs, HDR, turned photos, sound with a gap
//! in its time stamps, files that do not say how long they are. Needs the ffmpeg command and an NVIDIA GPU.
#![allow(clippy::disallowed_methods, reason = "files in a scratch folder")]
mod common;

use common::{dir, ffmpeg, level, project_of};
use one_core::{Project, Rate, SECOND, Time};
use one_media::{Cursor, Mixer, probe};
use std::path::Path;
use std::process::Command;

const COUNTING: &str = "color=black:s=320x180:r=30:d=10,format=yuv420p,geq=lum='mod(N*37,200)+28':cb=128:cr=128";

fn center(cursor: &mut Cursor, t: Time) -> (u8, u8, u8) {
    let f = cursor.frame_at(t).unwrap();
    let (w, h) = (f.nv12.width() as usize, f.nv12.height() as usize);
    let (y, uv) = (f.nv12.data(0), f.nv12.data(1));
    let c = (h / 4) * f.nv12.stride(1) + (w / 4) * 2;
    (y[(h / 2) * f.nv12.stride(0) + w / 2], uv[c], uv[c + 1])
}

/// The frames among `frames` that a cursor shows wrongly when it jumps from one to the next.
fn wrong_frames(path: &Path, frames: &[i64]) -> Vec<(i64, i64)> {
    let mut cursor = Cursor::open(path).unwrap();
    frames
        .iter()
        .map(|&n| (n, center(&mut cursor, n * SECOND / 30 + SECOND / 60).0 as i64))
        .filter(|&(n, got)| (got - level(n)).abs() > 3)
        .collect()
}

fn jumps() -> Vec<i64> {
    let mut seed = 12345u64;
    (0..60)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as i64 % 300
        })
        .chain([299, 0, 150, 59, 60, 61])
        .collect()
}

#[test]
fn a_broadcast_stream_jumps_to_the_right_frame() {
    one_media::init().unwrap();
    let d = dir("ts");
    for name in ["a.ts", "a.m2ts"] {
        let out = d.join(name);
        let codec = ["-c:v", "libx264", "-bf", "3", "-g", "60", "-qp", "5"];
        ffmpeg(&[&["-f", "lavfi", "-i", COUNTING][..], &codec, &[out.to_str().unwrap()]].concat());
        assert_eq!(wrong_frames(&out, &jumps()), vec![], "{name}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// In an open GOP the pictures just before a keyframe are stored after it and built from the GOP before.
#[test]
fn a_jump_to_just_before_an_open_gop_keyframe_shows_that_frame() {
    one_media::init().unwrap();
    let d = dir("gop");
    let out = d.join("open.mp4");
    let x265 = [
        "-c:v",
        "libx265",
        "-x265-params",
        "log-level=error:bframes=4:keyint=60:open-gop=1",
        "-qp",
        "5",
    ];
    ffmpeg(&[&["-f", "lavfi", "-i", COUNTING][..], &x265, &[out.to_str().unwrap()]].concat());
    let before_keys: Vec<i64> = (1..5).flat_map(|k| [k * 60 - 1, k * 60 - 2]).collect();
    // A fresh cursor for each, so every one is a jump from far away.
    for n in before_keys {
        for from in [200, 299] {
            assert_eq!(wrong_frames(&out, &[from, n]), vec![], "frame {n} from {from}");
        }
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// PQ signal of `nits`.
fn pq(nits: f64) -> f64 {
    let (m1, m2, c1, c2, c3) = (0.1593017578125, 78.84375, 0.8359375, 18.8515625, 18.6875);
    let l = (nits / 10_000.0).powf(m1);
    ((c1 + c2 * l) / (1.0 + c3 * l)).powf(m2)
}

/// 10-bit limited range BT.2020 Y'CbCr of PQ R'G'B'.
fn bt2020_10bit([r, g, b]: [f64; 3]) -> [u32; 3] {
    let y = 0.2627 * r + 0.6780 * g + 0.0593 * b;
    let (cb, cr) = ((b - y) / 1.8814, (r - y) / 1.4746);
    [64.0 + 876.0 * y, 512.0 + 896.0 * cb, 512.0 + 896.0 * cr].map(|v| v.round() as u32)
}

/// Encodes 10-bit HEVC that NVDEC reads back.
const NVDEC_10BIT: &[&str] = &[
    "-vf",
    "format=p010le",
    "-c:v",
    "hevc_nvenc",
    "-profile:v",
    "main10",
    "-qp",
    "2",
];

/// A one second HDR clip of one colour, in 10 bits.
fn hdr(path: &Path, trc: &str, yuv: [u32; 3], codec: &[&str]) {
    let fill = format!(
        "color=black:s=256x256:r=30:d=1,format=yuv420p10le,geq=lum={}:cb={}:cr={},\
         setparams=color_primaries=bt2020:color_trc={trc}:colorspace=bt2020nc:range=tv",
        yuv[0], yuv[1], yuv[2]
    );
    ffmpeg(&[&["-f", "lavfi", "-i", &fill][..], codec, &[path.to_str().unwrap()]].concat());
}

/// HDR recordings (an iPhone films HLG) are shown as SDR: the reference white of the HDR signal is
/// white, and a BT.709 colour carried in BT.2020 is that colour, not a faded one.
#[test]
fn an_hdr_recording_is_shown_in_sdr_colours() {
    one_media::init().unwrap();
    let d = dir("hdr");
    // 203 nits is the reference white of both PQ and HLG (BT.2408); HLG puts it at 75 % signal.
    let white_pq = bt2020_10bit([pq(203.0); 3]);
    let white_hlg = [64 + 657, 512, 512];
    // BT.709 red at reference white, in BT.2020 primaries.
    let red_pq = bt2020_10bit([0.6274, 0.0691, 0.0164].map(|c| pq(c * 203.0)));
    let software = ["-c:v", "ffv1"];
    for (name, codec, hardware) in [("gpu.mp4", NVDEC_10BIT, true), ("cpu.mkv", &software[..], false)] {
        if hardware && !cfg!(feature = "gpu-tests") {
            continue;
        }
        for (what, trc, yuv, want) in [
            ("pq white", "smpte2084", white_pq, (235, 128, 128)),
            ("hlg white", "arib-std-b67", white_hlg, (235, 128, 128)),
            ("pq red", "smpte2084", red_pq, (63, 102, 240)),
        ] {
            let path = d.join(format!("{}-{name}", what.replace(' ', "-")));
            hdr(&path, trc, yuv, codec);
            let mut cursor = Cursor::open(&path).unwrap();
            assert_eq!(cursor.hardware, hardware, "{name}");
            let got = center(&mut cursor, 0);
            let frame = cursor.frame_at(0).unwrap();
            assert!(frame.colour.bt709 && !frame.colour.full_range, "{what} {name}");
            // swscale moves a saturated colour a little (red comes out 74, 97, 231). Read as BT.709, the
            // HDR signal is far off: white is 143.
            let near = |a: u8, b: u8| a.abs_diff(b) <= 12;
            assert!(
                near(got.0, want.0) && near(got.1, want.1) && near(got.2, want.2),
                "{what} {name}: {got:?}, want {want:?}"
            );
        }
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A sky brighter than paper white keeps its gradation instead of turning flat white.
#[test]
fn hdr_highlights_brighter_than_white_stay_apart() {
    one_media::init().unwrap();
    let d = dir("hdr-highlights");
    for (name, codec) in [("gpu.mp4", NVDEC_10BIT), ("cpu.mkv", &["-c:v", "ffv1"][..])] {
        if name == "gpu.mp4" && !cfg!(feature = "gpu-tests") {
            continue;
        }
        let [paper, sky] = [203.0, 500.0].map(|nits| {
            let path = d.join(format!("{nits}-{name}"));
            hdr(&path, "smpte2084", bt2020_10bit([pq(nits); 3]), codec);
            center(&mut Cursor::open(&path).unwrap(), 0).0
        });
        assert!(sky >= paper + 6, "{name}: paper {paper}, sky {sky}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A JPEG with this EXIF orientation (1 to 8) in an APP1 segment.
fn oriented_jpeg(plain: &[u8], orientation: u8) -> Vec<u8> {
    let tiff: &[u8] = &[
        b'M',
        b'M',
        0,
        42,
        0,
        0,
        0,
        8, // big endian, first directory at 8
        0,
        1, // one entry
        0x01,
        0x12,
        0,
        3,
        0,
        0,
        0,
        1,
        0,
        orientation,
        0,
        0, // Orientation, SHORT, 1
        0,
        0,
        0,
        0, // no next directory
    ];
    let body = [&b"Exif\0\0"[..], tiff].concat();
    let length = (body.len() + 2) as u16;
    [&plain[..2], &[0xff, 0xe1], &length.to_be_bytes(), &body, &plain[2..]].concat()
}

/// A camera stores a photo as the sensor saw it and says in EXIF how to turn or mirror it.
#[test]
fn a_photo_is_shown_the_way_its_exif_says() {
    one_media::init().unwrap();
    let d = dir("exif");
    // 64x32, white in the top left quarter.
    let plain = d.join("plain.jpg");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=black:s=64x32,geq=lum='if(lt(X,32)*lt(Y,16),235,16)':cb=128:cr=128",
        "-frames:v",
        "1",
        "-q:v",
        "2",
        plain.to_str().unwrap(),
    ]);
    let plain = std::fs::read(plain).unwrap();
    // 6 turns it a quarter clockwise, 8 counterclockwise, 2 mirrors it and 5 mirrors it across the diagonal.
    for (orientation, size, white, black) in [
        (6, (32, 64), (24, 16), (8, 16)),
        (8, (32, 64), (8, 48), (8, 16)),
        (2, (64, 32), (48, 8), (16, 8)),
        (5, (32, 64), (8, 16), (24, 16)),
    ] {
        let path = d.join(format!("o{orientation}.jpg"));
        std::fs::write(&path, oriented_jpeg(&plain, orientation)).unwrap();
        let v = probe(&path).unwrap().video.unwrap();
        assert_eq!((v.width, v.height), size, "orientation {orientation}");
        let f = Cursor::open(&path).unwrap().frame_at(0).unwrap();
        assert_eq!(
            (f.nv12.width(), f.nv12.height(), f.turn),
            (size.0, size.1, 0),
            "orientation {orientation}"
        );
        let luma = |(x, y): (usize, usize)| f.nv12.data(0)[y * f.nv12.stride(0) + x];
        assert!(
            luma(white) > 200 && luma(black) < 40,
            "orientation {orientation}: {} {}",
            luma(white),
            luma(black)
        );
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A recording that lost half a second or a minute and a half of sound after one second: what follows plays when the
/// file says.
#[test]
fn sound_after_a_gap_in_its_time_stamps_stays_in_time() {
    one_media::init().unwrap();
    let d = dir("gap");
    // A click at 1.5 s of sound, which the shifted time stamps put later.
    for (gap, want) in [(0.5, 2.0), (90.0, 91.5)] {
        let src = d.join(format!("gap-{gap}.mkv"));
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x240:r=30:d=4",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc='if(between(t,1.5,1.52),0.9,0)':s=48000:d=3.5",
            "-af",
            &format!("asetpts='if(gte(T,1),PTS+{gap}/TB,PTS)'"),
            "-c:v",
            "libx264",
            "-c:a",
            "pcm_s16le",
            src.to_str().unwrap(),
        ]);
        let mut p = project_of(&src).0;
        let frames = (want as usize + 1) * 48_000;
        for denoise in [false, true] {
            let audio = p
                .tracks
                .iter()
                .position(|t| t.kind == one_core::TrackKind::Audio)
                .unwrap();
            p.tracks[audio].mix.denoise = denoise;
            let mix = Mixer::new(48_000).mix(&p, 0, frames).unwrap();
            let loudest = (0..frames)
                .max_by(|&a, &b| mix[a * 2].abs().total_cmp(&mix[b * 2].abs()))
                .unwrap();
            let at = loudest as f64 / 48_000.0;
            assert!(
                (want..want + 0.03).contains(&at),
                "denoise {denoise}: click at {at:.3} s, not {want}"
            );
        }
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A broadcast that goes from a mono programme to a stereo one at another rate.
#[test]
fn sound_that_changes_its_rate_and_channels_goes_on() {
    one_media::init().unwrap();
    let d = dir("sound-changes");
    let mut whole = Vec::new();
    for (name, rate, channels, from) in [("a.ts", "44100", "1", "0"), ("b.ts", "48000", "2", "1")] {
        let part = d.join(name);
        let tone = ["-f", "lavfi", "-i", "sine=f=440:r=48000:d=1,volume=4", "-c:a", "aac"];
        let kind = ["-ar", rate, "-ac", channels, "-output_ts_offset", from];
        ffmpeg(&[&tone[..], &kind, &[part.to_str().unwrap()]].concat());
        whole.extend(std::fs::read(part).unwrap());
    }
    let src = d.join("whole.ts");
    std::fs::write(&src, whole).unwrap();
    let mut p = Project::default();
    let media = p.add_media(src, 2 * SECOND, None, 1);
    p.append(media).unwrap();
    let mut mixer = Mixer::new(48_000);
    let mix = mixer.mix(&p, 0, 2 * 48_000).unwrap();
    assert_eq!(mixer.take_failure(), None);
    for (part, from) in [("first", 0.3), ("second", 1.3)] {
        let half: Vec<f32> = mix[(from * 48_000.0) as usize * 2..][..48_000]
            .iter()
            .step_by(2)
            .copied()
            .collect();
        let rises = half.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!(
            (215..=225).contains(&rises),
            "{part}: {rises} waves in half a second, not 220"
        );
    }
    drop(mixer);
    std::fs::remove_dir_all(d).unwrap();
}

/// A stream no decoder here reads (Apple's spatial sound of an iPhone recording) is left out, and the others keep
/// their places: also in a project saved when it was still counted.
#[test]
fn a_sound_stream_without_a_decoder_is_left_out() {
    one_media::init().unwrap();
    let d = dir("no-decoder");
    let src = d.join("two.mkv");
    let tone = ["-f", "lavfi", "-i", "sine=f=440:r=48000:d=1"];
    let two = ["-map", "0", "-map", "0", "-c:a", "pcm_s16le", src.to_str().unwrap()];
    ffmpeg(&[&tone[..], &two].concat());
    let mut bytes = std::fs::read(&src).unwrap();
    let name = b"A_PCM/INT/LIT";
    let first = bytes.windows(name.len()).position(|w| w == name).unwrap();
    bytes[first..first + name.len()].copy_from_slice(b"A_XYZ/INT/LIT");
    std::fs::write(&src, bytes).unwrap();

    let (new, _) = project_of(&src);
    assert_eq!(new.media[0].audio_streams, 1);
    let mut old = Project::default();
    let id = old.add_media(src.clone(), SECOND, None, 2);
    old.append(id).unwrap();
    for track in &mut old.tracks {
        track.clips.retain(|c| c.stream == 1);
    }
    for (p, name) in [(&new, "new"), (&old, "old")] {
        let mut mixer = Mixer::new(48_000);
        let mix = mixer.mix(p, 0, 4800).unwrap();
        assert_eq!(mixer.take_failure(), None, "{name}");
        assert!(mix.iter().any(|s| s.abs() > 0.05), "{name}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A recording written as a stream (a crashed or live recorder) has no length in its header.
#[test]
fn a_matroska_file_without_a_length_is_measured() {
    one_media::init().unwrap();
    let d = dir("live");
    let src = d.join("live.mkv");
    let out = std::fs::File::create(&src).unwrap();
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=30:d=3"])
        .args([
            "-f", "lavfi", "-i", "sine=d=3", "-c:v", "libx264", "-c:a", "aac", "-f", "matroska", "-",
        ])
        .stdout(out)
        .status()
        .unwrap();
    assert!(status.success());
    let length = probe(&src).unwrap().duration as f64 / SECOND as f64;
    assert!((length - 3.0).abs() < 0.1, "{length}");
    std::fs::remove_dir_all(d).unwrap();
}

/// A broadcast that goes from one programme to the next may change its picture size on the way.
#[test]
fn a_stream_that_changes_its_size_shows_each_part_in_its_own() {
    one_media::init().unwrap();
    let d = dir("size-change");
    let mut stream = Vec::new();
    // The middle part has pixels wider than high: 360 stored for 480 shown.
    let parts = [("640x360", "1"), ("360x360", "4/3"), ("320x180", "1")];
    for (n, (size, sar)) in parts.into_iter().enumerate() {
        let part = d.join(format!("part{n}.ts"));
        let video = format!("color=black:s={size}:r=30:d=2,format=yuv420p,geq=lum=80:cb=128:cr=128,setsar={sar}");
        let offset = (n * 2).to_string();
        let codec = ["-c:v", "libx264", "-g", "30", "-output_ts_offset", &offset];
        ffmpeg(&[&["-f", "lavfi", "-i", &video][..], &codec, &[part.to_str().unwrap()]].concat());
        stream.extend(std::fs::read(part).unwrap());
    }
    let src = d.join("programmes.ts");
    std::fs::write(&src, stream).unwrap();
    let mut cursor = Cursor::open(&src).unwrap();
    // Through both changes, then back over them.
    for (t, size) in [
        (1, (640, 360)),
        (3, (480, 360)),
        (5, (320, 180)),
        (3, (480, 360)),
        (1, (640, 360)),
    ] {
        let f = cursor
            .frame_at(t * SECOND)
            .unwrap_or_else(|e| panic!("at {t} s: {e:#}"));
        assert_eq!((f.nv12.width(), f.nv12.height()), size, "at {t} s");
        let last = (size.1 as usize - 1) * f.nv12.stride(0) + size.0 as usize - 1;
        assert!(f.nv12.data(0)[last].abs_diff(80) <= 2, "at {t} s");
    }
    drop(cursor);
    let p = project_of(&src).0;
    let out = common::exported(&p, &d);
    assert_eq!(
        center(&mut Cursor::open(&out).unwrap(), 5 * SECOND).0.abs_diff(80) / 4,
        0
    );
    std::fs::remove_dir_all(d).unwrap();
}

/// Without an index and with a keyframe only every 30 s, the way back to one is longer than any guess.
#[test]
fn a_broadcast_stream_with_keyframes_far_apart_jumps_to_the_right_frame() {
    one_media::init().unwrap();
    let d = dir("ts-far-keys");
    let out = d.join("far.ts");
    let video = COUNTING.replace("d=10", "d=40");
    let codec = [
        "-c:v",
        "libx264",
        "-g",
        "900",
        "-keyint_min",
        "900",
        "-sc_threshold",
        "0",
        "-qp",
        "5",
    ];
    ffmpeg(&[&["-f", "lavfi", "-i", &video][..], &codec, &[out.to_str().unwrap()]].concat());
    assert_eq!(wrong_frames(&out, &[600, 890, 10, 1190, 899, 900]), vec![]);
    std::fs::remove_dir_all(d).unwrap();
}

/// An AAC file on its own says only its bit rate, which a stretch of silence makes a bad guess at the length.
#[test]
fn a_sound_file_without_a_length_is_measured() {
    one_media::init().unwrap();
    let d = dir("adts");
    let src = d.join("silence-then-noise.aac");
    let sound = "anoisesrc=r=48000:d=10,volume='gte(t,5)':eval=frame";
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        sound,
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        src.to_str().unwrap(),
    ]);
    let length = probe(&src).unwrap().duration as f64 / SECOND as f64;
    assert!((length - 10.0).abs() < 0.1, "{length}");
    std::fs::remove_dir_all(d).unwrap();
}

/// Some phones mark what the front camera films as mirrored: a flip, not a turn.
#[test]
fn a_mirrored_recording_is_shown_mirrored_and_upright() {
    one_media::init().unwrap();
    let d = dir("mirrored");
    let flat = d.join("flat.mp4");
    // White in the top left quarter, blue in the bottom right one.
    let quarters = "color=black:s=64x32:r=30:d=1,format=yuv420p,geq=lum='if(lt(X,32)*lt(Y,16),235,16)':\
                    cb='if(gte(X,16)*gte(Y,8),240,128)':cr=128";
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        quarters,
        "-c:v",
        "libx264",
        "-qp",
        "5",
        flat.to_str().unwrap(),
    ]);
    for (flags, size, white, blue) in [
        (&["-display_hflip"][..], (64, 32), (48, 8), (16, 24)),
        (&["-display_vflip"], (64, 32), (16, 24), (48, 8)),
        // Turned a quarter counterclockwise (the top left goes to the bottom left), then mirrored.
        (
            &["-display_rotation", "90", "-display_hflip"],
            (32, 64),
            (24, 48),
            (8, 16),
        ),
    ] {
        let out = d.join("turned.mp4");
        let copy = ["-i", flat.to_str().unwrap(), "-c", "copy", out.to_str().unwrap()];
        ffmpeg(&[flags, &copy].concat());
        let v = probe(&out).unwrap().video.unwrap();
        assert_eq!((v.width, v.height), size, "{flags:?}");
        let mut p = project_of(&out).0;
        p.size = size;
        let png = d.join("shown.png");
        one_media::still(&p, 0, &png).unwrap();
        let shown = Cursor::open(&png).unwrap().frame_at(0).unwrap();
        let luma = |(x, y): (usize, usize)| shown.nv12.data(0)[y * shown.nv12.stride(0) + x];
        let cb = |(x, y): (usize, usize)| shown.nv12.data(1)[y / 2 * shown.nv12.stride(1) + x / 2 * 2];
        assert!(luma(white) > 200, "{flags:?}: white {}", luma(white));
        assert!(cb(blue) > 180 && cb(white) < 140, "{flags:?}: blue {}", cb(blue));
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A thumbnail strip keeps its places: what the app shows for a moment is found by its position.
#[test]
fn a_damaged_middle_leaves_the_thumbnails_after_it() {
    one_media::init().unwrap();
    let d = dir("thumbnails");
    let (whole, broken) = (d.join("whole.mkv"), d.join("broken.mkv"));
    let codec = ["-c:v", "libx264", "-g", "30", "-bf", "0", "-qp", "5"];
    ffmpeg(&[&["-f", "lavfi", "-i", COUNTING][..], &codec, &[whole.to_str().unwrap()]].concat());
    // More pictures in a row than are passed over.
    let noise = "noise=amount='between(n,90,179)'";
    let copy = ["-c", "copy", "-bsf:v", noise, broken.to_str().unwrap()];
    ffmpeg(&[&["-i", whole.to_str().unwrap()][..], &copy].concat());
    let times: Vec<Time> = [1, 4, 8].iter().map(|s| s * SECOND + SECOND / 60).collect();
    let mut seen = Vec::new();
    one_media::thumbnails(&broken, &times, |w, h, rgb| {
        assert_eq!(rgb.len(), (w * h * 3) as usize);
        seen.push(rgb[rgb.len() / 2]);
        true
    })
    .unwrap();
    assert_eq!(seen.len(), 3);
    let want = |n: i64| ((level(n) - 16) * 255 / 219) as u8;
    assert!(
        seen[0].abs_diff(want(30)) <= 6 && seen[2].abs_diff(want(240)) <= 6,
        "{seen:?}"
    );
    std::fs::remove_dir_all(d).unwrap();
}

/// Matroska rounds 1/60 s to whole milliseconds: at every second picture some of the times are a little late.
#[test]
fn every_second_picture_of_a_matroska_file_is_taken_evenly() {
    one_media::init().unwrap();
    let d = dir("halves");
    let src = d.join("a.mkv");
    let sixty = COUNTING.replace("r=30:d=10", "r=60:d=2");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &sixty,
        "-c:v",
        "libx264",
        "-qp",
        "5",
        src.to_str().unwrap(),
    ]);
    let mut p = project_of(&src).0;
    p.set_format((320, 180), Rate { num: 30, den: 1 });
    let mut cursor = Cursor::open(&src).unwrap();
    let clip = &p.tracks[0].clips[0];
    for n in 0..60 {
        let luma = center(&mut cursor, clip.picture_at(p.rate.frame_time(n), p.rate)).0 as i64;
        assert!((luma - level(2 * n + 1)).abs() <= 3, "picture {n}: {luma}");
    }
    drop(cursor);
    std::fs::remove_dir_all(d).unwrap();
}

/// AVI has no times for the last pictures of a stream with B-frames.
#[test]
fn an_avi_with_b_frames_plays_to_its_end() {
    one_media::init().unwrap();
    let d = dir("avi");
    for codec in ["mpeg4", "libx264"] {
        let src = d.join(format!("{codec}.avi"));
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            COUNTING,
            "-c:v",
            codec,
            "-bf",
            "2",
            "-b:v",
            "4M",
            src.to_str().unwrap(),
        ]);
        let mut cursor = Cursor::open(&src).unwrap();
        let shown: Vec<i64> = (0..300)
            .chain([299, 150, 298])
            .map(|n| center(&mut cursor, n * SECOND / 30 + SECOND / 60).0 as i64)
            .collect();
        let wrong: Vec<_> = (0..300)
            .chain([299, 150, 298])
            .zip(shown)
            .filter(|&(n, luma)| (luma - level(n)).abs() > 6)
            .collect();
        assert_eq!(wrong, [], "{codec}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A recording cut without encoding it again: the sound begins at the cut, the picture at the next keyframe.
#[test]
fn sound_before_the_first_keyframe_is_heard() {
    one_media::init().unwrap();
    let d = dir("sound-first");
    let whole = d.join("whole.mp4");
    let video = COUNTING.replace("d=10", "d=8");
    let tone = "sine=f=440:r=48000:d=8,volume=4";
    let made = ["-c:v", "libx264", "-g", "120", "-c:a", "aac", whole.to_str().unwrap()];
    ffmpeg(&[&["-f", "lavfi", "-i", &video, "-f", "lavfi", "-i", tone][..], &made].concat());
    for name in ["a.mkv", "a.mp4", "a.ts"] {
        let src = d.join(name);
        ffmpeg(&[
            "-i",
            whole.to_str().unwrap(),
            "-ss",
            "1.5",
            "-c",
            "copy",
            src.to_str().unwrap(),
        ]);
        let p = project_of(&src).0;
        for from in [0, 48_000, 4 * 48_000] {
            let mix = Mixer::new(48_000).mix(&p, from, 9_600).unwrap();
            let peak = mix[4_800..].iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!(peak > 0.2, "{name} from {} s: {peak}", from / 48_000);
        }
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A piece of a longer recording may keep the times it had there.
#[test]
fn a_matroska_file_that_starts_late_is_as_long_as_what_it_holds() {
    one_media::init().unwrap();
    let d = dir("late");
    let src = d.join("a.mkv");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x180:r=30:d=3",
        "-c:v",
        "libx264",
        "-output_ts_offset",
        "5",
        src.to_str().unwrap(),
    ]);
    let length = probe(&src).unwrap().duration as f64 / SECOND as f64;
    assert!((length - 3.0).abs() < 0.1, "{length}");
    std::fs::remove_dir_all(d).unwrap();
}
