use super::warp::BLOCK;
use super::*;
use crate::Wav;
use ff::{frame, util::channel_layout::ChannelLayout, util::format::sample};
use ffmpeg_next as ff;
use one_core::SECOND;

/// A mono 48 kHz file of these samples, and a project that plays it once.
fn project(name: &str, samples: &[f32]) -> (Project, u32, std::path::PathBuf) {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-audio-{name}-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut wav = Wav::create(&path, 48_000, 1).unwrap();
    wav.push(samples).unwrap();
    wav.finish().unwrap();
    let info = crate::probe(&path).unwrap();
    let mut p = Project::default();
    let id = p.add_media(path.clone(), info.duration, None, 1);
    let group = p.append(id).unwrap();
    (p, group, path)
}

#[test]
fn each_sound_track_reports_its_peak_after_the_mix() {
    let (mut p, _, path) = project("levels", &vec![0.5; 48_000]);
    p.tracks[1].mix.volume = 0.5;
    let other = p.add_track(one_core::TrackKind::Audio);
    let mut mixer = Mixer::new(48_000);
    mixer.mix(&p, 0, 4800).unwrap();
    let levels = mixer.levels();
    let level = |track| levels.iter().find(|l| l.0 == track).map(|l| l.1);
    // 0.5 at half volume, and a mono source is spread over two channels at -3 dB.
    assert!(
        (level(1).unwrap() - 0.25 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01,
        "{levels:?}"
    );
    assert_eq!(level(other), Some(0.0), "an empty track is silent, not missing");
    assert!(
        level(MASTER).unwrap() >= level(1).unwrap(),
        "the whole mix is at least as loud"
    );
    drop(mixer);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_nested_sequence_is_not_limited_before_the_mix_outside() {
    // Two loud sounds at once go over full scale, and the clip outside turns them down again.
    let (mut flat, _, path) = project("nest", &vec![0.9; 48_000]);
    flat.overlay(flat.media[0].id, 0).unwrap();
    let mut nested = flat.clone();
    let all: Vec<u32> = nested.clips().map(|c| c.id).collect();
    nested.nest(&all).unwrap();
    let loudest = |p: &mut Project| {
        for clip in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            clip.volume = 0.25;
        }
        let mix = Mixer::new(48_000).mix(p, 0, 24_000).unwrap();
        mix[24_000]
    };
    let (flat, nested) = (loudest(&mut flat), loudest(&mut nested));
    assert!((flat - nested).abs() < 0.01, "{flat} {nested}");
    std::fs::remove_file(path).unwrap();
}

/// A recording with a damaged spot, as a crash or a bad sector leaves it.
#[test]
fn a_damaged_packet_does_not_silence_the_rest_of_the_file() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-audio-damaged-{}.m4a", std::process::id()));
    let made = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=f=440:r=48000:d=4",
            "-c:a",
            "aac",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(made.success());
    // The packets come before the index in this file, so the middle is sound.
    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..middle + 600].fill(0xff);
    std::fs::write(&path, bytes).unwrap();
    let info = crate::probe(&path).unwrap();
    let mut p = Project::default();
    let id = p.add_media(path.clone(), info.duration, None, 1);
    p.append(id);
    let mut mixer = Mixer::new(48_000);
    let mix = mixer.mix(&p, 0, 4 * 48_000).unwrap();
    assert_eq!(mixer.take_failure(), None);
    let last_second = &mix[3 * 48_000 * 2..];
    assert!(last_second.iter().any(|s| s.abs() > 0.02), "silent after the damage");
    drop(mixer);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_solo_track_silences_the_others() {
    let (mut p, _, path) = project("solo", &vec![0.5; 48_000]);
    let loudest = |p: &Project| {
        let mix = Mixer::new(48_000).mix(p, 0, 24_000).unwrap();
        mix.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    };
    assert!(loudest(&p) > 0.1);
    let other = p.add_track(one_core::TrackKind::Audio);
    p.tracks[other].solo = true;
    assert_eq!(loudest(&p), 0.0, "A1 is not solo");
    p.tracks[1].solo = true;
    assert!(loudest(&p) > 0.1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_reversed_clip_is_heard_back_to_front() {
    // One level for each second.
    let samples: Vec<f32> = (0..3 * 48_000).map(|i| (i / 48_000 + 1) as f32 * 0.2).collect();
    let (mut p, group, path) = project("reverse", &samples);
    p.set_speed(group, -100);
    let mut mixer = Mixer::new(48_000);
    let mix = mixer.mix(&p, 0, 3 * 48_000).unwrap();
    assert_eq!(mixer.take_failure(), None);
    // A mono file plays at 0.707 on each side.
    for (second, level) in [(0, 0.6), (1, 0.4), (2, 0.2)].map(|(s, l)| (s, l * 0.707)) {
        let heard = mix[(second * 48_000 + 24_000) * 2];
        assert!((heard - level).abs() < 0.02, "second {second}: {heard}");
    }
    // No click where one block of reading meets the next.
    let jumps = mix.chunks(2).map(|f| f[0]).collect::<Vec<_>>();
    let rough = jumps[100..jumps.len() - 100]
        .windows(2)
        .filter(|w| (w[1] - w[0]).abs() > 0.05)
        .count();
    assert!(rough < 100, "{rough}");
    std::fs::remove_file(path).unwrap();
}

/// 700 % of 48 kHz is not a whole rate: rounding it would drift over a long clip.
#[test]
fn a_fast_clip_stays_in_time_over_minutes() {
    let mut samples = vec![0.0; 301 * 48_000];
    samples[300 * 48_000..][..48].fill(0.9);
    let (mut p, group, path) = project("drift", &samples);
    assert!(p.set_speed(group, 700));
    let frames = (p.duration() as i128 * 48_000 / SECOND as i128) as usize;
    let mut mixer = Mixer::new(48_000);
    let mix = mixer.mix(&p, 0, frames).unwrap();
    assert_eq!(mixer.take_failure(), None);
    let loudest = (0..frames).max_by(|&a, &b| mix[a * 2].total_cmp(&mix[b * 2])).unwrap();
    let want = (300 * 48_000 + 24) / 7;
    assert!(loudest.abs_diff(want) <= 6, "{loudest} not {want}");
    drop(mixer);
    std::fs::remove_file(path).unwrap();
}

/// Reading backwards, the inside of a nest is mixed a block at a time and kept until it is used up.
#[test]
fn a_reversed_nest_is_mixed_once_for_each_block_not_once_for_each_sample() {
    let samples: Vec<f32> = (0..3 * 48_000).map(|i| (i / 48_000 + 1) as f32 * 0.2).collect();
    let (mut p, _, path) = project("reverse-nest", &samples);
    let all: Vec<u32> = p.clips().map(|c| c.id).collect();
    let group = p.nest(&all).unwrap();
    p.set_speed(group, -100);
    let mut mixer = Mixer::new(48_000);
    let mix = mixer.mix(&p, 0, 256).unwrap();
    // The third second comes first.
    assert!((mix[200] - 0.6 * 0.707).abs() < 0.02, "{}", mix[200]);
    // After an odd and an even number of samples.
    for n in [256, 257] {
        mixer.mix(&p, n, 1).unwrap();
        let (warp, _) = mixer
            .warps
            .values()
            .next()
            .expect("a nest at another speed is read by position");
        let held = warp.held.len() / CHANNELS;
        assert!(
            held > BLOCK as usize / 2,
            "only {held} samples kept: the next one is mixed all over again"
        );
    }
    drop(mixer);
    std::fs::remove_file(path).unwrap();
}

/// A recording whose clock starts over leaves stamps far behind: what follows is still sound.
#[test]
fn a_clock_that_jumps_back_does_not_silence_what_follows() {
    let (_, _, path) = project("jump-back", &vec![0.5; 4800]);
    let mut source = Source::open(&path, (0, 1), (48_000, 100), 0, false).unwrap();
    let block = || {
        let mut b = frame::Audio::new(sample::Sample::F32(sample::Type::Packed), 1024, ChannelLayout::STEREO);
        b.set_rate(48_000);
        b
    };
    source.clock = None;
    source.realign(block(), Some(1000 * SECOND));
    let (next, pts) = source.realign(block(), Some(0));
    assert_eq!(next.samples(), 1024);
    assert!(
        pts > 1000 * SECOND,
        "placed after what came before, not at the broken time: {pts}"
    );
    drop(source);
    std::fs::remove_file(path).unwrap();
}
