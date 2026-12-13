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
    p.tracks[1].mix.duck = true;
    assert!(
        p.highlights(|_, _| Some(&wave), 30 * S, 1).is_empty(),
        "music ducks under the voice"
    );
    (p.tracks[1].mix.duck, p.tracks[1].muted) = (false, true);
    assert!(p.highlights(|_, _| Some(&wave), 30 * S, 1).is_empty());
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
