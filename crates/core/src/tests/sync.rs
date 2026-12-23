use super::*;
use crate::SECOND;
use crate::tests::support::noise;

/// 40 s of quiet with a clap-like burst every 1.7 s, the first at bin `first`.
fn claps(first: usize, length: usize) -> Vec<u8> {
    let mut v = vec![3u8; length];
    for n in 0..20 {
        let at = first + n * 170 + (n * n * 7) % 40;
        for (i, level) in [200, 120, 60, 30].into_iter().enumerate() {
            if let Some(slot) = v.get_mut(at + i) {
                *slot = level;
            }
        }
    }
    v
}

#[test]
fn the_shift_between_two_recordings_of_the_same_claps_is_found() {
    let reference = claps(100, 4000);
    // The same sound heard 0.5 s later in `other`, at another level.
    let other: Vec<u8> = claps(150, 4000).iter().map(|&x| x / 2).collect();
    let (lag, score) = best_lag(&reference, &other).unwrap();
    // Moving `other` 50 bins earlier lines it up.
    assert_eq!(lag, -50);
    assert!(score > 0.9, "{score}");
}

#[test]
fn recordings_started_minutes_apart_are_still_matched() {
    let long = noise(12345, 40_000);
    for apart in [9_003, 25_007] {
        // `other` was started later: what it has first, the reference has `apart` bins in.
        assert_eq!(best_lag(&long, &long[apart..]).map(|b| b.0), Some(apart as isize));
        assert_eq!(best_lag(&long[apart..], &long).map(|b| b.0), Some(-(apart as isize)));
    }
}

#[test]
fn unrelated_sounds_are_not_matched() {
    let (first, other) = (noise(12345, 4000), noise(987_654_321, 4000));
    assert_eq!(best_lag(&first, &other), None);
    assert_eq!(best_lag(&[1, 2, 3], &[1, 2, 3]), None);
}

#[test]
fn the_second_clip_is_moved_to_line_up_with_the_first() {
    let mut p = Project::default();
    let a = p.add_media("a.wav".into(), 40 * SECOND, None, 1);
    let b = p.add_media("b.wav".into(), 40 * SECOND, None, 1);
    p.append(a);
    // `b` sits 5 s in and hears every clap 0.7 s earlier than `a`, so it belongs 0.7 s later.
    p.overlay(b, 5 * SECOND);
    let (first, second) = (p.tracks[1].clips[0].id, p.tracks[2].clips[0].id);
    let (pa, pb) = (claps(300, 4000), claps(230, 4000));
    let peaks = |media: u32, _| Some(if media == a { pa.as_slice() } else { pb.as_slice() });
    let moved = p.sync(first, second, peaks).unwrap();
    assert_eq!(p.tracks[2].clips[0].start, 7 * SECOND / 10);
    assert_eq!(moved.0, moved.1);
    // Clips that are already one recording have nothing to line up.
    assert_eq!(p.sync(first, first, peaks), None);
}
