//! Every export format, read back with ffprobe. Needs the ffmpeg commands and an NVIDIA GPU.
use one_core::{Project, SECOND};
use one_media::{Codec, Export, export, probe};
use std::process::Command;

#[test]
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
    let info = probe(&src).unwrap();
    let mut p = Project::default();
    let id = p.add_media(src, info.duration, info.video, info.audio_streams);
    p.append(id);

    for (codec, name, container, streams) in [
        (Codec::H264, "a.mp4", "mov", &["h264", "aac"][..]),
        (Codec::H264, "b.mkv", "matroska", &["h264", "aac"]),
        (Codec::Hevc, "c.mov", "mov", &["hevc", "aac"]),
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
                "stream=codec_name,profile:format=format_name,duration",
            ])
            .args(["-of", "default=nw=1"])
            .arg(&out)
            .output()
            .unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        let found: Vec<&str> = read.lines().filter_map(|l| l.strip_prefix("codec_name=")).collect();
        assert_eq!(found, streams, "{name}");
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
