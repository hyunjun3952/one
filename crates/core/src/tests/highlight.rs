//! Suggested highlights of a long recording.
use crate::*;

const S: Time = SECOND;

/// A 10 minute recording, voice at an ordinary level throughout, and its waveform (one peak every 10 ms).
fn recording() -> (Project, Vec<u8>) {
    let mut p = Project::default();
    let m = p.add_media("talk.mkv".into(), 600 * S, None, 1);
    p.append(m).unwrap();
    (p, vec![60; 60_000])
}

fn loud(wave: &mut [u8], from: usize, to: usize, level: u8) {
    wave[from * 100..to * 100].fill(level);
}

#[test]
fn the_loudest_reactions_are_suggested_best_first_and_never_overlap() {
    let (p, mut wave) = recording();
    loud(&mut wave, 400, 405, 150);
    loud(&mut wave, 200, 210, 230);
    let found = p.highlights(|_, _| Some(&wave), 30 * S, 3);
    assert_eq!(found.len(), 2, "a flat stretch is no highlight: {found:?}");
    let holds = |r: (Time, Time), a: i64, b: i64| r.0 <= a * S && r.1 >= b * S && r.1 - r.0 == 30 * S;
    assert!(holds(found[0], 200, 210) && holds(found[1], 400, 405), "{found:?}");
    // The same waveform, the same suggestions.
    assert_eq!(p.highlights(|_, _| Some(&wave), 30 * S, 3), found);
    let even = vec![60; 60_000];
    assert!(p.highlights(|_, _| Some(&even), 30 * S, 3).is_empty());
}

#[test]
fn many_words_said_quickly_count_where_the_voice_is_even() {
    let (mut p, wave) = recording();
    let cue = |start: i64, text: &str| Cue {
        start: start * S,
        duration: 3 * S,
        text: text.to_owned(),
        ..Default::default()
    };
    let calm: Vec<Cue> = (0..20).map(|i| cue(i * 30, "네 그렇죠")).collect();
    let quick: Vec<Cue> = (0..5)
        .map(|i| cue(300 + i * 3, "아니 이게 진짜 된다고 와 대박 미쳤다"))
        .collect();
    p.set_cues(calm.into_iter().chain(quick).collect());
    let found = p.highlights(|_, _| Some(&wave), 30 * S, 1);
    assert!(
        found.len() == 1 && found[0].0 <= 300 * S && found[0].1 >= 315 * S,
        "{found:?}"
    );
}

#[test]
fn background_music_and_muted_tracks_are_not_reactions() {
    let (mut p, mut wave) = recording();
    loud(&mut wave, 200, 210, 230);
    assert_eq!(p.highlights(|_, _| Some(&wave), 30 * S, 1).len(), 1);
    p.tracks[1].mix.duck = 1.0;
    assert!(
        p.highlights(|_, _| Some(&wave), 30 * S, 1).is_empty(),
        "music ducks under the voice"
    );
    (p.tracks[1].mix.duck, p.tracks[1].muted) = (0.0, true);
    assert!(p.highlights(|_, _| Some(&wave), 30 * S, 1).is_empty());
}

#[test]
fn audio_excluded_by_solo_does_not_create_highlights() {
    let (mut p, mut wave) = recording();
    let quiet = p.add_media("quiet.wav".into(), 600 * S, None, 1);
    p.append(quiet).unwrap();
    let track = p.tracks[1].clone();
    p.tracks[1].clips.retain(|c| c.media != quiet);
    let mut solo = track;
    solo.clips.retain(|c| c.media == quiet);
    solo.clips[0].start = 0;
    solo.solo = true;
    p.tracks.push(solo);
    loud(&mut wave, 200, 210, 230);
    let even = vec![60; 60_000];
    assert!(
        p.highlights(|m, _| Some(if m == quiet { &even } else { &wave }), 30 * S, 1)
            .is_empty()
    );
}

#[test]
fn reactions_from_two_voice_tracks_rank_above_loud_background_audio() {
    let (mut p, mut voice) = recording();
    let speaker = p.media[0].id;
    let second = p.add_media("second.wav".into(), 600 * S, None, 1);
    let music = p.add_media("music.wav".into(), 600 * S, None, 1);
    p.overlay(second, 0).unwrap();
    p.overlay(music, 0).unwrap();
    let music_track = p
        .tracks
        .iter_mut()
        .find(|track| track.clips.iter().any(|c| c.media == music))
        .unwrap();
    music_track.mix.duck = 1.0;
    let mut other = vec![50; 60_000];
    let mut background = vec![80; 60_000];
    loud(&mut voice, 150, 155, 115);
    loud(&mut other, 330, 335, 100);
    loud(&mut background, 480, 490, 255);
    let found = p.highlights(
        |id, _| {
            Some(if id == speaker {
                &voice
            } else if id == second {
                &other
            } else {
                &background
            })
        },
        30 * S,
        3,
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().any(|&(a, b)| a <= 150 * S && b >= 155 * S));
    assert!(found.iter().any(|&(a, b)| a <= 330 * S && b >= 335 * S));
}

#[test]
fn highlights_are_marked_at_both_ends_and_marking_again_adds_nothing() {
    let (mut p, _) = recording();
    let ranges = [(200 * S, 230 * S), (400 * S, 430 * S)];
    assert_eq!(p.mark_highlights(&ranges), 2);
    let notes: Vec<(Time, &str)> = p.markers.iter().map(|m| (m.at, m.note.as_str())).collect();
    assert_eq!(
        notes,
        [
            (200 * S, "하이라이트 1"),
            (230 * S, "하이라이트 1 끝"),
            (400 * S, "하이라이트 2"),
            (430 * S, "하이라이트 2 끝")
        ]
    );
    assert!(p.markers.iter().all(|m| m.color == MarkerColor::Red));
    let before = p.clone();
    assert_eq!(p.mark_highlights(&ranges), 0);
    assert_eq!(p, before);
}

/// A project someone else made can say its short file lasts for decades: a value for each second took gigabytes, and a
/// look at each 10 ms never ended.
#[test]
fn a_clip_said_to_last_for_decades_is_searched_at_once() {
    let mut p = Project::default();
    let voice = p.add_media("a.mp3".into(), crate::TIMELINE_LIMIT / 2, None, 1);
    p.append(voice);
    let mut wave = vec![20; 60 * 100];
    wave[1000..2000].fill(0);
    let found = p.silences(1, |_, _| Some(&wave), 5, S, 0);
    assert_eq!(found, [(10 * S, 20 * S)]);
    assert!(p.highlights(|_, _| Some(&wave), 30 * S, 3).is_empty());
}
