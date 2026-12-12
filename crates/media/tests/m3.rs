//! Needs the ffmpeg command and an NVIDIA GPU.
use one_core::{Project, SECOND, TrackMix};
use one_media::{Cursor, Export, Loudness, Mixer, Whisper, export, probe};
use std::path::{Path, PathBuf};
use std::process::Command;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("one-m3-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn source(dir: &Path, name: &str, sound: &str, picture: bool) -> Project {
    let out = dir.join(name);
    let mut args = vec!["-v", "error", "-y"];
    if picture {
        args.extend(["-f", "lavfi", "-i", "color=black:s=640x360:r=30:d=4"]);
    }
    args.extend(["-f", "lavfi", "-i", sound, "-c:a", "pcm_f32le", "-pix_fmt", "yuv420p"]);
    let ok = Command::new("ffmpeg").args(args).arg(&out).status().unwrap();
    assert!(ok.success());
    let info = probe(&out).unwrap();
    let mut p = Project::default();
    let id = p.add_media(out, info.duration, info.video, info.audio_streams);
    p.append(id);
    p
}

fn mix(project: &Project, from: f32, to: f32) -> Vec<f32> {
    let mut mixer = Mixer::new(48_000);
    let (from, to) = ((from * 48000.0) as i64, (to * 48000.0) as i64);
    let mut out = Vec::new();
    let mut at = from;
    while at < to {
        let count = (to - at).min(1024);
        out.extend(mixer.mix(project, at, count as usize).unwrap());
        at += count;
    }
    assert_eq!(mixer.take_failure(), None);
    out
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[test]
fn noise_reduction_quiets_hiss_and_keeps_the_timing() {
    let d = dir("noise");
    // Hiss all the way, with a tone from 2 s to 3 s.
    let sound = "aevalsrc='0.02*(random(0)*2-1)+if(between(t,2,3),0.5*sin(2*PI*440*t),0)':s=48000:d=4";
    let mut p = source(&d, "noisy.wav", sound, false);
    let before = rms(&mix(&p, 1.0, 1.9));
    p.set_mix(
        1,
        TrackMix {
            denoise: true,
            ..Default::default()
        },
    );
    let after = rms(&mix(&p, 1.0, 1.9));
    assert!(after < before * 0.5, "{before} -> {after}");
    assert!(rms(&mix(&p, 2.01, 2.05)) > 0.2, "the tone starts on time");
    assert!(rms(&mix(&p, 1.93, 1.97)) < 0.05, "and not early");
    assert!(rms(&mix(&p, 3.03, 3.07)) < 0.05, "and ends on time");
    // Sound still reaches the very end of the file.
    assert!(rms(&mix(&p, 3.9, 3.99)) > 0.0);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_export_reaches_the_youtube_level_and_carries_the_subtitle() {
    let d = dir("export");
    let mut p = source(&d, "quiet.mkv", "sine=f=997:r=48000:d=4,volume=0.4", true);
    p.add_cue(SECOND, SECOND, "자막 시험");
    p.style.size = 0.15;
    let out = d.join("out.mp4");
    let settings = Export::youtube(&p, out.clone());
    let mut steps = Vec::new();
    export(&p, &settings, |done, all| {
        steps.push((done, all));
        true
    })
    .unwrap();
    assert!(
        steps.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].1 == w[1].1),
        "one bar for both passes: {steps:?}"
    );
    // The level is measured first, and that shows.
    let all = steps[0].1;
    assert!(
        all > 120 && steps.iter().any(|s| s.0 > 0 && s.0 < all - 120),
        "{steps:?}"
    );
    assert_eq!(steps.last(), Some(&(all, all)));

    let info = probe(&out).unwrap();
    let mut result = Project::default();
    let id = result.add_media(out.clone(), info.duration, info.video, info.audio_streams);
    result.append(id);
    let mut meter = Loudness::new(48_000);
    meter.add(&mix(&result, 0.0, 3.9));
    let lufs = meter.integrated().unwrap();
    assert!((lufs + 14.0).abs() < 1.0, "{lufs} LUFS");

    let mut cursor = Cursor::open(&out).unwrap();
    let mut brightest = |t: i64| {
        let f = cursor.frame_at(t).unwrap();
        let stride = f.nv12.stride(0);
        f.nv12.data(0)[stride * 270..stride * 340]
            .iter()
            .copied()
            .max()
            .unwrap()
    };
    assert!(brightest(SECOND / 2) < 30, "no subtitle yet");
    assert!(brightest(SECOND * 3 / 2) > 200, "white letters near the bottom");
    std::fs::remove_dir_all(d).unwrap();
}

/// A stand-in for whisper-cli that checks the sound it is given and writes fixed subtitles.
#[cfg(unix)]
#[test]
fn speech_is_handed_to_whisper_and_its_subtitles_come_back() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("whisper");
    let p = source(&d, "talk.wav", "sine=f=440:r=48000:d=2", false);
    let tools = d.join("tools/whisper");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("ggml-test.bin"), b"model").unwrap();
    let script = "#!/bin/sh\nwhile [ $# -gt 0 ]; do case $1 in -f) wav=$2;; -of) out=$2;; -l) lang=$2;; esac; shift; done\n\
        [ $(wc -c < \"$wav\") -eq 64044 ] || exit 1\n\
        printf '1\\n00:00:00,500 --> 00:00:01,500\\n%s\\n' \"$lang\" > \"$out.srt\"\n";
    let program = tools.join("whisper-cli");
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut whisper = Whisper::find(&[d.join("nowhere"), d.join("tools")]).unwrap();
    let cues = whisper.transcribe(&p, &d.join("work"), || false).unwrap();
    assert_eq!(cues.len(), 1);
    assert_eq!((cues[0].start, cues[0].text.as_str()), (SECOND / 2, "ko"));
    whisper.language = "en".to_owned();
    let cues = whisper.transcribe(&p, &d.join("work"), || false).unwrap();
    assert_eq!(cues[0].text, "en");
    assert!(whisper.transcribe(&p, &d.join("work"), || true).is_err());
    std::fs::remove_dir_all(d).unwrap();
}
