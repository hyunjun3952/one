use super::*;

fn steps(history: &mut History, p: &mut Project) -> usize {
    std::iter::from_fn(|| history.undo(p).then_some(())).count()
}

#[test]
fn a_long_video_keeps_fewer_undo_steps_and_a_short_one_keeps_them_all() {
    let mut small = Project::default();
    let id = small.add_media("a".into(), crate::SECOND, None, 1);
    small.append(id);
    let mut large = small.clone();
    large.subtitles = vec![
        crate::Cue {
            start: 0,
            duration: 1,
            text: String::new(),
            words: Vec::new(),
        };
        2000
    ];
    // Media, keyframes and title words take memory too.
    let mut heavy = small.clone();
    heavy.media = vec![heavy.media[0].clone(); 2000];
    let mut keyed = small.clone();
    let key = crate::Keyframe {
        at: 0,
        transform: Default::default(),
        ease: Default::default(),
    };
    keyed
        .tracks
        .iter_mut()
        .flat_map(|t| &mut t.clips)
        .for_each(|c| c.keys = vec![key; 16_000]);
    let mut wordy = small.clone();
    let text = "a".repeat(500 * 2000);
    wordy.add_title(
        crate::SECOND,
        crate::SECOND,
        crate::Title {
            text,
            ..Default::default()
        },
    );
    for (mut p, want) in [(small, 500), (large, 99), (heavy, 99), (keyed, 99), (wordy, 99)] {
        let mut history = History::default();
        for _ in 0..600 {
            history.record(p.clone());
        }
        assert_eq!(steps(&mut history, &mut p), want);
    }
}

/// Operations of every kind, in an order and with values that no one chose, including ones that make no sense:
/// whatever they do, the project keeps the rules a file is checked by, and nothing panics.
#[test]
fn random_edits_keep_every_invariant() {
    use crate::{Edge, SECOND, Time};
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..60 {
        let (mut p, _, _) = crate::tests::support::one_recording();
        let b = p.add_media(
            "b.mkv".into(),
            7 * SECOND,
            crate::tests::support::video_info(1280, 720),
            2,
        );
        let c = p.add_media("c.wav".into(), 4 * SECOND, None, 1);
        let mut history = History::default();
        for step in 0..300 {
            // Mostly times inside the project, now and then none that a project could hold.
            let time = |n: &mut dyn FnMut() -> u64| -> Time {
                match n() % 12 {
                    0 => 0,
                    1 => -((n() % (3 * SECOND as u64)) as Time),
                    2 => (n() % u64::MAX / 4) as Time,
                    3 => i64::MAX / 8,
                    _ => (n() % (30 * SECOND as u64)) as Time,
                }
            };
            let clips: Vec<(u32, u32)> = p
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .map(|c| (c.id, c.group))
                .collect();
            let pick = |n: &mut dyn FnMut() -> u64| -> (u32, u32) {
                if clips.is_empty() || n().is_multiple_of(16) {
                    (n() as u32 % 50, n() as u32 % 50)
                } else {
                    clips[n() as usize % clips.len()]
                }
            };
            let (clip, group) = pick(&mut next);
            let edge = if next().is_multiple_of(2) {
                Edge::Start
            } else {
                Edge::End
            };
            let (t, u) = (time(&mut next), time(&mut next));
            let media = [p.media[0].id, b, c][next() as usize % 3];
            let op = next() % 24;
            match op {
                0 => _ = p.append(media),
                1 => _ = p.append_range(media, t.min(u), t.max(u)),
                2 => _ = p.insert_range(media, t.min(u), t.max(u), t),
                3 => _ = p.split(t, None),
                4 => _ = p.split(t, Some(group)),
                5 => _ = p.delete(group, next().is_multiple_of(2)),
                6 => _ = p.move_group(group, t - u),
                7 => _ = p.trim(clip, edge, t),
                8 => _ = p.roll(clip, edge, t),
                9 => _ = p.slip(clip, t - u),
                10 => _ = p.slide(clip, t - u),
                11 => _ = p.ripple_trim(t, edge),
                12 => _ = p.set_speed(group, (next() % 1200) as i32 - 100),
                13 => _ = p.set_ramp(group, (next() % 900) as i32, (next() % 900) as i32),
                14 => _ = p.overlay(media, t),
                15 => _ = p.shift_track(group, (next() % 5) as i32 - 2),
                16 => _ = p.unlink(group),
                17 => {
                    let ids: Vec<u32> = clips.iter().map(|c| c.0).filter(|_| next().is_multiple_of(2)).collect();
                    _ = p.link(&ids);
                }
                18 => _ = p.add_title(t, u.max(1), crate::Title::default()),
                19 => p.toggle_marker(t),
                20 => p.set_sound(clip, (next() % 400) as f32 / 100.0, t, u),
                21 => _ = p.remove_empty_tracks(),
                22 => _ = history.undo(&mut p),
                _ => history.record(p.clone()),
            }
            if let Err(e) = check(&p) {
                let limit = crate::TIMELINE_LIMIT;
                let bad: Vec<_> = p
                    .clips()
                    .filter(|c| c.start >= limit || !(1..limit).contains(&c.duration))
                    .map(|c| (c.id, c.start, c.duration))
                    .collect();
                panic!(
                    "round {round} step {step}, operation {op} with {clip} {group} {edge:?} {t} {u}: {e:#}, out of range: {bad:?}"
                );
            }
            let _ = p.layers(t.rem_euclid(30 * SECOND));
        }
    }
}

/// What was copied or selected before an undo names things by id, so an id must not come to mean another.
#[test]
fn an_undone_id_is_not_given_out_again() {
    let (mut p, mut h) = (Project::default(), History::default());
    h.record(p.clone());
    let first = p.add_media("a".into(), crate::SECOND, None, 1);
    h.undo(&mut p);
    let second = p.add_media("b".into(), crate::SECOND, None, 1);
    assert_ne!(first, second);
    h.record(p.clone());
    h.undo(&mut p);
    h.redo(&mut p);
    assert_ne!(p.add_media("c".into(), crate::SECOND, None, 1), first);
}
