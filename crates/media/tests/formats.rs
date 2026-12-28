//! Every export format, read back with ffprobe. Needs the ffmpeg commands and an NVIDIA GPU.
mod common;

use common::{dir, ffmpeg, project_of};
use one_core::{Edge, SECOND};
use one_media::{Codec, Export, export};
use std::process::Command;

#[test]
fn audio_only_export_ignores_a_missing_picture() {
    one_media::init().unwrap();
    let dir = dir("audio-only-missing-picture");
    let sound = dir.join("tone.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=r=48000:d=1", sound.to_str().unwrap()]);
    let (mut project, ..) = project_of(&sound);
    let video = one_core::VideoInfo {
        width: 320,
        height: 180,
        rate: project.rate,
    };
    let picture = dir.join("missing.mp4");
    let media = project.add_media(picture, SECOND, Some(video), 0);
    project.overlay(media, 0).unwrap();

    let mut nested = project.clone();
    let clips: Vec<_> = nested.clips().map(|clip| clip.id).collect();
    nested.nest(&clips).unwrap();
    for (project, name) in [(&project, "timeline"), (&nested, "nested")] {
        let output = dir.join(format!("{name}.wav"));
        let mut settings = Export::youtube(project, output.clone());
        settings.codec = Codec::Wav;
        export(project, &settings, |_, _| true).unwrap();
        assert_eq!(one_media::probe(&output).unwrap().audio_streams, 1);

        settings.codec = Codec::Gif;
        settings.path = dir.join(format!("{name}.gif"));
        let error = export(project, &settings, |_, _| true).unwrap_err();
        assert!(error.to_string().contains("missing.mp4"), "{error}");
        assert!(!settings.path.exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn gif_export_ignores_missing_sound() {
    one_media::init().unwrap();
    let dir = dir("gif-missing-sound");
    let picture = dir.join("picture.mkv");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=red:s=320x180:r=30:d=1",
        "-c:v",
        "ffv1",
        picture.to_str().unwrap(),
    ]);
    let (mut project, ..) = project_of(&picture);
    let media = project.add_media(dir.join("missing.wav"), SECOND, None, 1);
    project.overlay(media, 0).unwrap();

    let output = dir.join("out.gif");
    let mut settings = Export::youtube(&project, output.clone());
    settings.codec = Codec::Gif;
    export(&project, &settings, |_, _| true).unwrap();
    let info = one_media::probe(&output).unwrap();
    assert!(info.video.is_some());
    assert_eq!(info.audio_streams, 0);

    settings.codec = Codec::Wav;
    settings.path = dir.join("out.wav");
    let error = export(&project, &settings, |_, _| true).unwrap_err();
    assert!(error.to_string().contains("missing.wav"), "{error}");
    assert!(!settings.path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn export_of_a_trimmed_sequence_only_needs_the_sound_it_uses() {
    one_media::init().unwrap();
    let dir = dir("unused-nested-tail");
    let tone = dir.join("tone.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=r=48000:d=1", tone.to_str().unwrap()]);
    let (mut project, _) = project_of(&tone);
    let tail = dir.join("missing-tail.wav");
    let media = project.add_media(tail, SECOND, None, 1);
    project.append(media).unwrap();

    let clips: Vec<_> = project.clips().map(|clip| clip.id).collect();
    let group = project.nest(&clips).unwrap();
    let clip = project.group(group).next().unwrap().id;
    let output = dir.join("out.wav");
    let mut settings = Export::youtube(&project, output.clone());
    settings.codec = Codec::Wav;
    let error = export(&project, &settings, |_, _| true).unwrap_err();
    assert!(error.to_string().contains("missing-tail.wav"), "{error}");
    assert!(!output.exists());

    let kept = SECOND;
    assert!(project.trim(clip, Edge::End, kept));
    export(&project, &settings, |_, _| true).unwrap();
    assert_eq!(one_media::probe(&output).unwrap().duration, kept);
    assert!(one_media::peaks(&output, (0, 1)).unwrap().iter().any(|&peak| peak > 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn each_format_holds_the_streams_it_promises() {
    one_media::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("source.mp4");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=1"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=r=48000:d=1",
            "-c:v",
            "h264_nvenc",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&src)
        .status()
        .unwrap();
    assert!(status.success());
    let p = project_of(&src).0;

    for (codec, name, container, streams) in [
        (Codec::H264, "a.mp4", "mov", &["h264", "aac"][..]),
        (Codec::H264, "b.mkv", "matroska", &["h264", "aac"]),
        (Codec::Hevc, "c.mov", "mov", &["hevc", "aac"]),
        (Codec::Hevc, "i.mp4", "mov", &["hevc", "aac"]),
        (Codec::Hevc, "j.mkv", "matroska", &["hevc", "aac"]),
        (Codec::ProRes, "d.mov", "mov", &["prores", "pcm_s16le"]),
        (Codec::Vp9, "e.webm", "matroska", &["vp9", "opus"]),
        (Codec::Gif, "f.gif", "gif", &["gif"]),
        (Codec::Mp3, "g.mp3", "mp3", &["mp3"]),
        (Codec::Wav, "h.wav", "wav", &["pcm_s16le"]),
    ] {
        let out = dir.join(name);
        let mut settings = Export::youtube(&p, out.clone());
        settings.codec = codec;
        export(&p, &settings, |_, _| true).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let read = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,codec_tag_string,profile:format=format_name,duration",
            ])
            .args(["-of", "default=nw=1"])
            .arg(&out)
            .output()
            .unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        let found: Vec<&str> = read.lines().filter_map(|l| l.strip_prefix("codec_name=")).collect();
        assert_eq!(found, streams, "{name}");
        if codec == Codec::Hevc && container == "mov" {
            assert!(read.contains("codec_tag_string=hvc1"), "{read}");
        }
        if codec == Codec::ProRes {
            assert!(read.contains("profile=HQ"), "{read}");
        }
        assert!(read.contains(&format!("format_name={container}")), "{name}: {read}");
        let seconds: f64 = read
            .lines()
            .find_map(|l| l.strip_prefix("duration="))
            .unwrap()
            .parse()
            .unwrap();
        assert!((seconds - 1.0).abs() < 0.15, "{name}: {seconds}");
        assert_eq!(p.duration(), SECOND);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A GIF is RGB: the project's colours are converted here, not by the player, and by the right matrix.
#[test]
fn a_gif_has_the_colours_of_the_project() {
    one_media::init().unwrap();
    let dir = dir("gif-colours");
    for (size, colour, want) in [("1280x720", "red", [254, 0, 0]), ("320x180", "lime", [0, 255, 0])] {
        let source = dir.join(format!("{colour}.mkv"));
        let matrix = if size == "1280x720" { "bt709" } else { "smpte170m" };
        let video =
            format!("color={colour}:s={size}:r=30:d=0.5,scale=out_color_matrix={matrix}:out_range=tv,format=yuv420p");
        let tags = ["-c:v", "ffv1", "-colorspace", matrix, "-color_range", "tv"];
        ffmpeg(&[&["-f", "lavfi", "-i", &video][..], &tags, &[source.to_str().unwrap()]].concat());
        let (p, _) = project_of(&source);
        let out = dir.join("out.gif");
        let mut settings = Export::youtube(&p, out.clone());
        settings.codec = Codec::Gif;
        export(&p, &settings, |_, _| true).unwrap();
        let shown = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&out)
            .args(["-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
            .output()
            .unwrap()
            .stdout;
        let got = &shown[..3];
        assert!(
            got.iter().zip(want).all(|(&g, w)| i32::from(g).abs_diff(w) <= 8),
            "{colour}: {got:?}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Matroska rounds times to milliseconds: a file without a rate in its header read back as 63 fps.
#[test]
fn a_matroska_export_has_the_frame_rate_of_the_project() {
    one_media::init().unwrap();
    let dir = common::dir("rate");
    let mut p = project_of(&common::grey_clip(&dir, &[])).0;
    for (num, den) in [(24000, 1001), (60000, 1001), (60, 1)] {
        let rate = one_core::Rate { num, den };
        p.set_format((640, 360), rate);
        let out = dir.join("a.mkv");
        export(&p, &Export::youtube(&p, out.clone()), |_, _| true).unwrap();
        assert_eq!(one_media::probe(&out).unwrap().video.unwrap().rate, rate);
        let read = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v", "-show_entries"])
            .args(["stream=avg_frame_rate", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        let (n, d) = read.trim().split_once('/').unwrap();
        let read = n.parse::<f64>().unwrap() / d.parse::<f64>().unwrap();
        let wanted = f64::from(num) / f64::from(den);
        assert!((read - wanted).abs() < 0.01, "other programs read {read}, not {wanted}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// NVENC refuses a group of pictures no longer than its B-frames.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn one_frame_a_second_is_encoded_on_the_card() {
    one_media::init().unwrap();
    let dir = common::dir("slow");
    let mut p = project_of(&common::grey_clip(&dir, &[])).0;
    p.set_format((640, 360), one_core::Rate { num: 1, den: 1 });
    let log = dir.join("log");
    one_media::log_to(Some(log.clone()));
    export(&p, &Export::youtube(&p, dir.join("a.mp4")), |_, _| true).unwrap();
    one_media::log_to(None);
    let log = std::fs::read_to_string(log).unwrap();
    assert!(!log.contains("h264_nvenc did not start"), "{log}");
    std::fs::remove_dir_all(dir).unwrap();
}
