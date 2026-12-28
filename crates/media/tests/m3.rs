//! Needs the ffmpeg command and an NVIDIA GPU.
#![allow(clippy::disallowed_methods, reason = "files in a scratch folder")]
mod common;

use common::{dir, ffmpeg, project_of};
use one_core::{Project, SECOND, TrackMix};
use one_media::{Cursor, Export, Loudness, Mixer, Whisper, export, probe};
use std::path::Path;
use std::process::Command;

fn source(dir: &Path, name: &str, sound: &str, picture: bool) -> Project {
    let out = dir.join(name);
    let mut args = Vec::new();
    if picture {
        args.extend(["-f", "lavfi", "-i", "color=black:s=640x360:r=30:d=4"]);
    }
    args.extend(["-f", "lavfi", "-i", sound, "-c:a", "pcm_f32le", "-pix_fmt", "yuv420p"]);
    args.push(out.to_str().unwrap());
    ffmpeg(&args);
    project_of(&out).0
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
fn a_straight_cut_preserves_resampled_audio_but_a_repeat_restarts_it() {
    let d = dir("cut");
    let mut p = source(
        &d,
        "cut.wav",
        "aevalsrc='if(lt(t,1),0.5*sin(2*PI*440*t),0)':s=44100:d=2",
        false,
    );
    let whole = mix(&p, 0.0, 1.5);
    assert!(p.split(SECOND, None));
    assert!(mix(&p, 0.0, 1.5) == whole);
    p.tracks[1].clips[1].source_in = 0;
    assert!(rms(&mix(&p, 0.0, 1.5)[100_000..]) > 0.1);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn noise_reduction_quiets_hiss_and_keeps_the_timing() {
    let d = dir("noise");
    // Hiss all the way, with a tone from 2 s to 3 s.
    let sound = "aevalsrc='0.02*(random(0)*2-1)+if(between(t,2,3),0.5*sin(2*PI*440*t),0)':s=48000:d=4";
    let mut p = source(&d, "noisy.wav", sound, false);
    let before = rms(&mix(&p, 1.0, 1.9));
    let [least, half, strong, after] = [0.0001, 0.5, 2.0, 1.0].map(|denoise| {
        let set = TrackMix {
            denoise,
            ..Default::default()
        };
        p.set_mix(1, set);
        rms(&mix(&p, 1.0, 1.9))
    });
    assert!(after < before * 0.5, "{before} -> {after}");
    assert!(
        least > half && half > after && after > strong,
        "{least} {half} {after} {strong}"
    );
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
    // The progress bar includes the level measurement pass.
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
    drop(cursor);
    std::fs::remove_dir_all(d).unwrap();
}

/// A stand-in for whisper-cli that checks the sound it is given and writes fixed subtitles.
#[test]
fn speech_is_handed_to_whisper_and_its_subtitles_come_back() {
    let d = dir("whisper");
    let p = source(&d, "talk.wav", "sine=f=440:r=48000:d=2", false);
    // Under a Korean user name: whisper-cli crashes on Windows when the model path holds one.
    let tools = d.join("홍길동/tools/whisper");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("ggml-test.bin"), b"model").unwrap();
    // Compiled rather than a script: Windows only runs a real executable as whisper-cli.exe.
    let program = tools.join(format!("whisper-cli{}", std::env::consts::EXE_SUFFIX));
    let code = r#"
        fn main() {
            let mut args: Vec<String> = std::env::args().skip(1).collect();
            let list = args[0].strip_prefix('@').map(|list| std::fs::read_to_string(list).unwrap());
            let listed = list.is_some();
            if let Some(list) = list {
                assert_eq!(args.len(), 1);
                args = list.lines().map(String::from).collect();
            }
            let value = |flag| &args[args.iter().position(|a| a == flag).unwrap() + 1];
            assert_eq!(std::fs::metadata(value("-f")).unwrap().len(), 64044);
            // Windows hands whisper-cli its command line in the PC's code page, which spoils a Korean prompt.
            assert_eq!(listed, cfg!(windows) && value("-l") != "far");
            assert!(value("-m").is_ascii());
            assert!(!listed || value("-f").is_ascii() && value("-of").is_ascii());
            assert_eq!(std::fs::read(value("-m")).unwrap(), b"model");
            if value("-l") == "fail" {
                eprintln!("could not load the speech model");
                std::process::exit(1);
            }
            // Like large-v3-turbo on some speech: the hesitation prompt leaves it with nothing to write.
            let prompted = args.iter().any(|arg| arg == "--prompt");
            assert!(!prompted || value("--prompt").starts_with("음... 어"));
            let said = if prompted { String::new() } else { value("-l").clone() };
            let srt = format!("1\n00:00:00,500 --> 00:00:01,500\n{said}\n");
            assert!(args.iter().any(|arg| arg == "-pp"));
            eprintln!("whisper_print_progress_callback: progress =  50%");
            // Two of the three bytes of a letter, as whisper writes one that it cut in two between cues.
            let cut = b"\n2\n00:00:01,500 --> 00:00:01,800\n\xec\x9d\n";
            let more: &[u8] = if value("-l") == "cut" { cut } else { b"" };
            std::fs::write(format!("{}.srt", value("-of")), [srt.as_bytes(), more].concat()).unwrap();
        }
    "#;
    let source = d.join("whisper-stand-in.rs");
    std::fs::write(&source, code).unwrap();
    let built = Command::new("rustc")
        .args(["--edition", "2024", "-o"])
        .arg(&program)
        .arg(&source)
        .status()
        .unwrap();
    assert!(built.success(), "rustc built the stand-in");
    let mut whisper = Whisper::find(&[d.join("nowhere"), d.join("홍길동/tools")]).unwrap();
    let work = d.join("홍길동/work");
    let mut progress = Vec::new();
    let cues = whisper
        .recognise(&p, &work, false, || false, |value| progress.push(value))
        .unwrap();
    assert_eq!(progress, [50]);
    assert_eq!(cues.len(), 1);
    assert_eq!((cues[0].start, cues[0].text.as_str()), (SECOND / 2, "ko"));
    // Words with the prompt came back empty: asked again without it.
    let words = whisper.recognise(&p, &work, true, || false, |_| {}).unwrap();
    assert_eq!(words.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["ko"]);
    // From elsewhere the model's path has Korean letters in it: named alone, from its own folder.
    whisper.language = "far".to_owned();
    let cues = whisper.recognise(&p, &d.join("work"), false, || false, |_| {}).unwrap();
    assert_eq!(cues[0].text, "far");
    whisper.language = "en".to_owned();
    let cues = whisper.recognise(&p, &work, false, || false, |_| {}).unwrap();
    assert_eq!(cues[0].text, "en");
    whisper.language = "cut".to_owned();
    let cues = whisper.recognise(&p, &work, false, || false, |_| {}).unwrap();
    assert_eq!((cues.len(), cues[0].text.as_str()), (2, "cut"));
    whisper.language = "fail".to_owned();
    let error = whisper.recognise(&p, &work, false, || false, |_| {}).unwrap_err();
    assert!(error.to_string().contains("could not load the speech model"), "{error}");
    assert!(whisper.recognise(&p, &work, false, || true, |_| {}).is_err());
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0, "nothing is left behind");
    std::fs::remove_dir_all(d).unwrap();
}

/// Loud clips on top of each other go far over full scale: what the limiter would take off is part of the level.
#[test]
fn a_mix_over_full_scale_is_brought_to_the_level_too() {
    one_media::init().unwrap();
    let d = dir("over");
    let tone = d.join("loud.wav");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=f=997:r=48000:d=4,volume=8",
        "-ac",
        "2",
        tone.to_str().unwrap(),
    ]);
    let (mut p, _) = common::project_of(&tone);
    for clip in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        clip.volume = 4.0;
    }
    let out = d.join("out.wav");
    let mut settings = Export::youtube(&p, out.clone());
    settings.codec = one_media::Codec::Wav;
    export(&p, &settings, |_, _| true).unwrap();
    let (result, _) = common::project_of(&out);
    let mut meter = Loudness::new(48_000);
    meter.add(&mix(&result, 0.0, 3.9));
    let lufs = meter.integrated().unwrap();
    assert!((lufs + 14.0).abs() < 1.0, "{lufs} LUFS");
    std::fs::remove_dir_all(d).unwrap();
}
