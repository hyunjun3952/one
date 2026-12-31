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
        let (warp, ..) = mixer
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
    let mut source = Source::open(&path, (0, 1), (48_000, 100), 0, 0.0).unwrap();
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

/// A few bytes make a stamp jump by most of a day: 4 KB of them became months of silence, and a waveform of 265 MB.
#[test]
fn jumps_of_the_clock_are_not_filled_without_end() {
    let (_, _, path) = project("jumps", &vec![0.5; 4800]);
    let mut source = Source::open(&path, (0, 1), (8000, 100), 0, 0.0).unwrap();
    const DAY: i64 = 86_400;
    let mut fill = |filled: i64| {
        (source.clock, source.filled) = (None, filled * 8000);
        // The recorder pauses for 23 hours: two blocks in a row say so.
        for at in [0, 23 * 3600, 23 * 3600 + 1] {
            let mut b = frame::Audio::new(sample::Sample::F32(sample::Type::Packed), 8000, ChannelLayout::STEREO);
            b.set_rate(8000);
            source.realign(b, Some(at * SECOND));
        }
        source.filled > filled * 8000
    };
    assert!(fill(0), "a pause is filled");
    assert!(!fill(7 * DAY - 3600), "but not for more than a week in all");
    drop(source);
    std::fs::remove_file(path).unwrap();
}

/// The left channel in blocks as playback asks for them, from sample `from`.
fn left(p: &Project, from: i64, frames: usize) -> Vec<f32> {
    let mut mixer = Mixer::new(48_000);
    let blocks = (0..frames).step_by(1024).flat_map(|at| {
        let mix = mixer.mix(p, from + at as i64, 1024.min(frames - at)).unwrap();
        mix.into_iter().step_by(CHANNELS)
    });
    let heard = blocks.collect();
    assert_eq!(mixer.take_failure(), None);
    heard
}

/// A dissolve of a second into the second clip of the sound track.
fn crossed(p: &mut Project) {
    let kind = one_core::TransitionKind::Dissolve;
    let duration = SECOND;
    let second = p.tracks[1].clips[1].id;
    p.set_transition(second, Some(one_core::Transition { kind, duration }));
}

/// The clip before the cut plays on past its end and fades out while the next one fades in.
#[test]
fn the_sounds_of_two_clips_cross_over_under_a_transition() {
    // One level for each second. Mono plays at 0.707 on each side.
    let level = |second: usize| (second + 1) as f32 * 0.1;
    let samples: Vec<f32> = (0..6 * 48_000).map(|i| level(i / 48_000)).collect();
    let (mut p, _, path) = project("cross", &samples);
    let media = p.media[0].id;
    p.tracks[1].clips.clear();
    p.append_range(media, 0, 2 * SECOND).unwrap();
    p.append_range(media, 4 * SECOND, 6 * SECOND).unwrap();
    // A transition out of a clip replaces its fade out.
    let first = p.tracks[1].clips[0].id;
    p.set_sound(first, 1.0, 0, SECOND);
    crossed(&mut p);
    // The same with both parts inside sequences, whose clips end where the parts do.
    let mut nested = p.clone();
    for i in [0, 1] {
        let clip = nested.tracks[1].clips[i].id;
        nested.nest(&[clip]).unwrap();
    }
    let half = 0.5f32.sqrt();
    for (at, before, after) in [
        (1.9, level(1), 0.0),
        (2.5, level(2) * half, level(4) * half),
        (3.5, 0.0, level(5)),
    ] {
        let want = (before + after) * 0.707;
        let sample = (at * 48_000.0) as usize;
        let heard = left(&p, 0, 4 * 48_000)[sample];
        assert!((heard - want).abs() < 0.01, "{at} s: {heard} not {want}");
        // Playing from the middle of the transition is no different.
        let jumped = left(&p, sample as i64, 1024)[0];
        assert!((jumped - want).abs() < 0.01, "from {at} s: {jumped} not {want}");
    }
    // Nested, there is no more of the first part than its sequence holds.
    let heard = left(&nested, 0, 4 * 48_000)[(2.5 * 48_000.0) as usize];
    let want = level(4) * half * 0.707;
    assert!((heard - want).abs() < 0.01, "nested: {heard} not {want}");
    std::fs::remove_file(path).unwrap();
}

/// A nested sequence trimmed at its end has more to play under the transition.
#[test]
fn a_trimmed_sequence_plays_on_under_a_transition() {
    let samples: Vec<f32> = (0..4 * 48_000).map(|i| (i / 48_000 + 1) as f32 * 0.1).collect();
    let (mut p, _, path) = project("cross-nest", &samples);
    let all: Vec<u32> = p.clips().map(|c| c.id).collect();
    p.nest(&all).unwrap();
    let nest = p.tracks[1].clips[0].id;
    p.trim(nest, one_core::Edge::End, 2 * SECOND);
    let file = p.media.iter().find(|m| m.generated.is_none()).unwrap().id;
    p.append_range(file, 0, 2 * SECOND).unwrap();
    crossed(&mut p);
    let heard = left(&p, 0, 3 * 48_000)[(2.5 * 48_000.0) as usize];
    let want = (0.3 + 0.1) * 0.5f32.sqrt() * 0.707;
    assert!((heard - want).abs() < 0.01, "{heard} not {want}");
    std::fs::remove_file(path).unwrap();
}

/// As when a dissolve joins two cameras of one moment: crossing over must not be heard at all.
#[test]
fn a_recording_cut_in_two_sounds_unchanged_under_a_transition() {
    let samples: Vec<f32> = (0..4 * 48_000).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
    let (mut p, _, path) = project("cross-same", &samples);
    let whole = left(&p, 0, 4 * 48_000);
    p.split(2 * SECOND, None);
    crossed(&mut p);
    let cut = left(&p, 0, 4 * 48_000);
    let apart = whole.iter().zip(&cut).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(apart < 0.001, "{apart}");
    std::fs::remove_file(path).unwrap();
}

/// The sound of a clip that keeps its pitch is heard as high as recorded and in time with the picture: here it
/// gets louder two thirds into the clip.
#[test]
fn a_clip_that_keeps_its_pitch_is_heard_as_recorded_and_in_time() {
    let tone = |i: i32| (i as f32 * std::f32::consts::TAU * 440.0 / 48_000.0).sin();
    let samples: Vec<f32> = (0..12 * 48_000)
        .map(|i| tone(i) * if i < 8 * 48_000 { 0.1 } else { 0.6 })
        .collect();
    let (mut p, mut group, path) = project("pitch", &samples);
    let every: &[i32] = &[10, 50, 75, 130, 200, 333, 800, -50, -200];
    for (nested, speeds) in [(false, every), (true, &[50, -200])] {
        if nested {
            let all: Vec<u32> = p.clips().map(|c| c.id).collect();
            group = p.nest(&all).unwrap();
        }
        p.set_keep_pitch(group, true);
        for &speed in speeds {
            let mut p = p.clone();
            assert!(p.set_speed(group, speed));
            let frames = ticks_in(p.duration(), 48_000) as usize;
            let heard = left(&p, 0, frames);
            // Backwards the loud part comes first and ends at a third.
            let loud = |s: &f32| s.abs() > 0.35 * 0.707;
            let (edge, want) = if speed > 0 {
                (heard.iter().position(loud), frames * 2 / 3)
            } else {
                (heard.iter().rposition(loud), frames / 3)
            };
            let late = (edge.unwrap() as f32 - want as f32) / 48.0;
            // About half of what atempo moves at a time, which is as long in the recording when it runs slower.
            let allowed = 25.0 * (100.0 / speed.abs() as f32).max(1.0);
            assert!(late.abs() < allowed, "{speed} %, nested {nested}: {late} ms late");
            let crossings = heard.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
            let pitch = crossings as f32 * 48_000.0 / frames as f32;
            assert!((pitch - 440.0).abs() < 4.0, "{speed} %: {pitch} Hz");
        }
    }
    std::fs::remove_file(path).unwrap();
}

/// Cutting a clip that keeps its pitch, to change the volume of a part of it say, is not heard.
#[test]
fn a_cut_in_a_clip_that_keeps_its_pitch_is_not_heard() {
    let samples: Vec<f32> = (0..4 * 48_000).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
    let (mut p, group, path) = project("pitch-cut", &samples);
    p.set_speed(group, 130);
    p.set_keep_pitch(group, true);
    let frames = ticks_in(p.duration(), 48_000) as usize;
    let whole = left(&p, 0, frames);
    assert!(p.split(SECOND, None));
    assert!(left(&p, 0, frames) == whole);
    std::fs::remove_file(path).unwrap();
}

/// A cut in a ramp falls between two whole percents: each piece still plays on where the one before it ended.
#[test]
fn a_cut_in_a_ramp_is_not_heard() {
    let samples: Vec<f32> = (0..4 * 48_000).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
    let (mut p, group, path) = project("ramp-cut", &samples);
    p.set_ramp(group, 100, 233);
    let frames = ticks_in(p.duration(), 48_000) as usize;
    let whole = left(&p, 0, frames);
    for n in [17, 40, 41, 90] {
        assert!(p.split(p.rate.frame_time(n), None));
    }
    let cut = left(&p, 0, frames);
    let apart = whole.iter().zip(&cut).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(apart < 0.001, "{apart}");
    std::fs::remove_file(path).unwrap();
}

/// Each piece of a cut recording is made faster by itself and ends on a frame, which leaves out a little at each cut.
#[test]
fn cuts_made_before_a_new_speed_do_not_click() {
    let samples: Vec<f32> = (0..8 * 48_000).map(|i| (i as f32 * 0.03).sin() * 0.5).collect();
    let (p, group, path) = project("cut-speed", &samples);
    for speed in [170_i32, 300, 700, -300] {
        let mut p = p.clone();
        p.set_speed(group, speed.signum() * 100);
        let mut at = 0;
        for n in 0..8 {
            at += p.rate.frame_time(40 + n);
            assert!(p.split(at, None));
        }
        let groups: Vec<u32> = p.clips().map(|c| c.group).collect();
        for group in groups {
            assert!(p.set_speed(group, speed));
        }
        // Without the first and last few samples, where the file ends.
        let heard = left(&p, 0, ticks_in(p.duration(), 48_000) as usize - 100);
        let step = heard[100..].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // The steepest the tone itself is at this speed.
        let tone = 0.5 * 0.03 * speed.abs() as f32 / 100.0;
        assert!(step < tone * 1.1 + 0.002, "{speed} %: {step}, {tone}");
    }
    std::fs::remove_file(path).unwrap();
}

/// Each block read backwards is resampled on its own, up to half a sample from the one before.
#[test]
fn a_reversed_clip_of_another_rate_does_not_click_between_blocks() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-audio-blocks-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let turn = std::f32::consts::TAU * 3000.0;
    let samples: Vec<f32> = (0..8 * 44_100)
        .map(|i| (turn * (i % 44_100) as f32 / 44_100.0).sin() * 0.5)
        .collect();
    let mut wav = Wav::create(&path, 44_100, 1).unwrap();
    wav.push(&samples).unwrap();
    wav.finish().unwrap();
    let mut p = Project::default();
    let id = p.add_media(path.clone(), 8 * SECOND, None, 1);
    let group = p.append(id).unwrap();
    p.set_speed(group, -100);
    let heard = left(&p, 0, 7 * 48_000);
    // In a pure tone each sample follows from the two before it.
    let next = 2.0 * (turn / 48_000.0).cos();
    let worst = heard[4_800..]
        .windows(3)
        .map(|w| (w[2] + w[0] - next * w[1]).abs())
        .fold(0.0, f32::max);
    assert!(worst < 0.005, "{worst}");
    std::fs::remove_file(path).unwrap();
}

/// A compressed packet is only right after those before it: a clip that begins in the middle of its file, or playing
/// from there, must not start with a hole.
#[test]
fn playing_from_the_middle_of_compressed_sound_is_whole_from_its_first_sample() {
    crate::init().unwrap();
    for name in ["mp3", "m4a", "opus"] {
        let path = std::env::temp_dir().join(format!("one-audio-middle-{}.{name}", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("aevalsrc='0.4*sin(2*PI*t*(300+t*50))':s=48000:d=4")
            .arg(&path)
            .status()
            .expect("ffmpeg command");
        assert!(made.success());
        let mut p = Project::default();
        let id = p.add_media(path.clone(), 4 * SECOND, None, 1);
        p.append(id);
        let whole = left(&p, 0, 4 * 48_000);
        for from in [96_000, 100_000, 150_000] {
            let jumped = left(&p, from, 9600);
            let apart = whole[from as usize..]
                .iter()
                .zip(&jumped)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(apart < 0.01, "{name} from sample {from}: {apart}");
        }
        std::fs::remove_file(path).unwrap();
    }
}

/// The resampler holds the last sound back until it is told that no more comes: a file played twice in a row had a
/// short hole, a click, in between.
#[test]
fn a_file_of_another_rate_is_heard_to_its_very_end() {
    for (rate, speed) in [(8_000, 100), (44_100, 100), (44_100, 700), (44_100, -100)] {
        crate::init().unwrap();
        let path = std::env::temp_dir().join(format!("one-audio-end-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut wav = Wav::create(&path, rate, 2).unwrap();
        wav.push(&vec![0.5; rate as usize * 14 * CHANNELS]).unwrap();
        wav.finish().unwrap();
        let mut p = Project::default();
        let id = p.add_media(path.clone(), 14 * SECOND, None, 1);
        let group = p.append(id).unwrap();
        p.set_speed(group, speed);
        let heard = left(&p, 0, ticks_in(p.duration(), 48_000) as usize);
        let holes = heard.iter().filter(|s| (*s - 0.5).abs() > 0.1).count();
        assert_eq!(holes, 0, "{rate} Hz at {speed} %");
        std::fs::remove_file(path).unwrap();
    }
}

/// Sound that begins an hour into the file, in a clip at a tenth of the speed: the silence before it was 14 GB.
#[test]
fn sound_that_begins_late_waits_without_memory_for_the_silence() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-audio-late-{}.mkv", std::process::id()));
    let (picture, tone) = ("color=s=16x16:r=1:d=1", "sine=f=440:r=48000:d=1,volume=4");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", picture])
        .args(["-itsoffset", "3600", "-f", "lavfi", "-i", tone])
        .args(["-c:v", "ffv1", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status();
    assert!(made.unwrap().success());
    let mut source = Source::open(&path, (0, 1), (48_000, 10), 0, 0.0).unwrap();
    assert!(source.read(480).unwrap().all(|v| v == 0.0));
    assert!(source.fifo.len() < 1 << 20, "{}", source.fifo.len());
    drop(source);
    let peaks = peaks(&path, (0, 1)).unwrap();
    assert_eq!(peaks.iter().position(|&v| v > 50), Some(360_000));
    assert!((360_099..360_103).contains(&peaks.len()), "{}", peaks.len());
    // Across the end of the silence.
    let mut source = Source::open(&path, (0, 1), (48_000, 100), 3599 * SECOND, 0.0).unwrap();
    let both: Vec<f32> = source.read(96_000).unwrap().collect();
    assert!(both[..95_900].iter().all(|&v| v == 0.0));
    assert!(both[96_000..97_000].iter().any(|v| v.abs() > 0.3));
    drop(source);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_sample_that_is_no_number_is_only_silent_itself() {
    crate::init().unwrap();
    for (i, bad) in [f32::NAN, f32::INFINITY, f32::MAX].into_iter().enumerate() {
        let mut samples = vec![0.5; 48_000];
        samples[10_000] = bad;
        let path = std::env::temp_dir().join(format!("one-audio-nan-{i}-{}.wav", std::process::id()));
        let bytes: Vec<u8> = samples.iter().flat_map(|s: &f32| s.to_le_bytes()).collect();
        let size = bytes.len() as u32;
        let mut wav = [
            &b"RIFF"[..],
            &(size + 36).to_le_bytes(),
            b"WAVEfmt ",
            &16u32.to_le_bytes(),
        ]
        .concat();
        // Floats, one channel, 48 kHz.
        wav.extend([3u16, 1].iter().flat_map(|v| v.to_le_bytes()));
        wav.extend([48_000u32, 192_000].iter().flat_map(|v| v.to_le_bytes()));
        wav.extend([4u16, 32].iter().flat_map(|v| v.to_le_bytes()));
        std::fs::write(&path, [&wav, &b"data"[..], &size.to_le_bytes(), &bytes].concat()).unwrap();
        let mut p = Project::default();
        let id = p.add_media(path.clone(), SECOND, None, 1);
        p.append(id).unwrap();
        // The equalizer remembers what went through it.
        p.tracks[1].mix.low = 3.0;
        let mixed = Mixer::new(48_000).mix(&p, 0, 48_000).unwrap();
        assert!(mixed.iter().all(|s| s.is_finite()), "{bad}");
        assert!(mixed[90_000].abs() > 0.1, "{bad}: silent to the end");
        std::fs::remove_file(path).unwrap();
    }
}

/// Raw sound comes a packet at a time, however long that is: one of 2 MB at 1000 samples a second became 1.5 GB.
#[test]
fn a_block_that_becomes_gigabytes_is_refused() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-audio-block-{}.mkv", std::process::id()));
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=1000:cl=mono:d=2000",
        ])
        .args(["-af", "asetnsamples=n=2000000", "-c:a", "pcm_u8"])
        .arg(&path)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    let mut source = Source::open(&path, (0, 1), (48_000, 100), 0, 0.0).unwrap();
    let read = source.read(1).map(|samples| samples.len());
    let held = source.fifo.len();
    drop(source);
    std::fs::remove_file(path).unwrap();
    let error = read.expect_err("too long").to_string();
    assert_eq!((error.as_str(), held), ("소리 한 덩어리가 너무 깁니다", 0));
}
