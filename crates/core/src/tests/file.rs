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
    large.subtitles = crate::Shared::new(vec![
        crate::Cue {
            start: 0,
            duration: 1,
            text: String::new(),
            words: Vec::new(),
            style: Default::default(),
        };
        5000
    ]);
    // Media, keyframes and title words take memory too.
    let mut heavy = small.clone();
    heavy.media = vec![heavy.media[0].clone(); 5000].into();
    let mut keyed = small.clone();
    let key = crate::Keyframe {
        at: 0,
        value: Default::default(),
        ease: Default::default(),
    };
    keyed
        .tracks
        .iter_mut()
        .flat_map(|t| &mut t.clips)
        .for_each(|c| c.keys = vec![key; 20_000]);
    let mut coloured = small.clone();
    let key = crate::Keyframe {
        at: 0,
        value: crate::Shared::default(),
        ease: Default::default(),
    };
    coloured
        .tracks
        .iter_mut()
        .flat_map(|t| &mut t.clips)
        .for_each(|c| c.look_keys = vec![key.clone(); 960_000 / (size_of_val(&key) + size_of::<crate::Look>())]);
    let mut wordy = small.clone();
    let text = "a".repeat(200 * 5000);
    wordy.add_title(
        crate::SECOND,
        crate::SECOND,
        crate::Title {
            text,
            ..Default::default()
        },
    );
    for (mut p, want) in [
        (small, 500),
        (large, 99),
        (heavy, 99),
        (keyed, 99),
        (wordy, 99),
        (coloured, 99),
    ] {
        let mut history = History::default();
        for _ in 0..600 {
            history.record(p.clone());
            changed_everywhere(&mut p);
        }
        assert_eq!(steps(&mut history, &mut p), want);
    }
}

/// As after an edit of every part: nothing is shared with the copies taken before.
fn changed_everywhere(p: &mut Project) {
    use std::ops::DerefMut;
    p.media.deref_mut();
    p.subtitles.deref_mut();
    p.markers.deref_mut();
    for track in &mut p.tracks {
        track.clips.deref_mut();
    }
}

/// A step counts only what it does not share with the one before: edits of one short track of a long film
/// keep as many steps as in a short one.
#[test]
fn steps_that_change_a_small_part_of_a_large_project_are_all_kept() {
    let mut p = crate::sample::cut_up("a.mp4".as_ref(), 50_000, 1);
    let mut short = crate::Track::new(crate::TrackKind::Video);
    short.clips = vec![p.tracks[0].clips[0].clone()].into();
    p.tracks.push(short);
    let mut history = History::default();
    for n in 0..600 {
        history.record(p.clone());
        p.tracks[2].clips[0].duration = crate::SECOND / 2 + n;
    }
    assert_eq!(steps(&mut history, &mut p), 500);
    // Each one changing the long track, they are costed as before.
    let mut history = History::default();
    for n in 0..600 {
        history.record(p.clone());
        p.tracks[0].clips[0].duration = crate::SECOND / 2 + n;
    }
    assert!(steps(&mut history, &mut p) < 10);
}

/// Long lines, and words with times of their own, are most of what a copy of the subtitles takes.
#[test]
fn steps_count_the_length_of_the_subtitles() {
    let long = [(1 << 20, 0), (0, 1 << 17)];
    for (letters, words) in long {
        let cue = crate::Cue {
            start: 0,
            duration: 1,
            text: "a".repeat(letters),
            words: vec![0; words],
            style: Default::default(),
        };
        let mut p = Project {
            subtitles: vec![cue].into(),
            ..Default::default()
        };
        let mut history = History::default();
        for _ in 0..200 {
            history.record(p.clone());
            changed_everywhere(&mut p);
        }
        // 1 MB each, of 100 MB.
        assert_eq!(steps(&mut history, &mut p), 95);
    }
}

/// What undo took off the stack no longer counts against what is kept, and redo's steps never did.
#[test]
fn undone_steps_free_their_room_for_new_ones() {
    let cue = crate::Cue {
        start: 0,
        duration: 1,
        text: String::new(),
        words: Vec::new(),
        style: Default::default(),
    };
    let mut p = Project {
        subtitles: vec![cue; 5000].into(),
        ..Default::default()
    };
    let mut history = History::default();
    for _ in 0..200 {
        history.record(p.clone());
        changed_everywhere(&mut p);
    }
    for _ in 0..50 {
        assert!(history.undo(&mut p));
    }
    // Redone and undone again, the steps go back to where they were.
    for _ in 0..20 {
        assert!(history.redo(&mut p));
    }
    for _ in 0..20 {
        assert!(history.undo(&mut p));
    }
    for _ in 0..50 {
        history.record(p.clone());
        changed_everywhere(&mut p);
    }
    assert_eq!(steps(&mut history, &mut p), 99);
    // A small one after a large one keeps them both and more.
    let mut history = History::default();
    history.record(p.clone());
    for _ in 0..10 {
        history.record(Project::default());
    }
    assert_eq!(steps(&mut history, &mut p), 11);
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
            Some(crate::tests::support::video_info(1280, 720)),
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
            let op = next() % 34;
            match op {
                0 => _ = p.append(media),
                1 => _ = p.append_range(media, t.min(u), t.max(u)),
                2 => _ = p.insert_range(media, t.min(u), t.max(u), t),
                3 => _ = p.split(t, None),
                4 => _ = p.split(t, Some(group)),
                5 => _ = p.delete(&[group], next().is_multiple_of(2)),
                6 => _ = p.move_group(group, t - u),
                7 => _ = p.trim(clip, edge, t),
                8 => _ = p.roll(clip, edge, t),
                9 => _ = p.slip(clip, t - u),
                10 => _ = p.slide(clip, t - u),
                11 => _ = p.ripple_trim(t, edge),
                12 => _ = p.set_speed(group, (next() % 1200) as i32 - 100),
                13 => _ = p.set_ramp(group, (next() % 900) as i32, (next() % 900) as i32),
                14 => _ = p.overlay(media, t),
                15 => _ = p.shift_track(&[group], (next() % 5) as i32 - 2),
                16 => _ = p.unlink(&[group]),
                17 => {
                    let ids: Vec<u32> = clips.iter().map(|c| c.0).filter(|_| next().is_multiple_of(2)).collect();
                    _ = p.link(&ids);
                }
                18 => _ = p.add_title(t, u.max(1), crate::Title::default()),
                19 => p.toggle_marker(t),
                20 => p.set_sound(clip, (next() % 400) as f32 / 100.0, t, u),
                21 => _ = p.remove_empty_tracks(),
                22 => _ = history.undo(&mut p),
                23 => {
                    if let Some(i) = p.add_cue(t, u.max(1), "하나 둘") {
                        p.subtitles[i].words = vec![0, p.subtitles[i].duration / 2];
                    }
                }
                24 => p.set_cue(next() as usize % 8, t, u, "하나 둘"),
                25 => _ = p.move_cue(next() as usize % 8, t),
                26 => _ = p.nest(&[clip, pick(&mut next).0]),
                27 => _ = p.unnest(group),
                28 => {
                    let sequence = p.clip(clip).map_or(0, |c| c.media);
                    if let Some(mut inner) = p.open_sequence(sequence) {
                        match next() % 4 {
                            0 => _ = inner.append(media),
                            1 => _ = inner.ripple_trim(t, edge),
                            2 => _ = inner.add_title(t, u.max(1), crate::Title::default()),
                            _ => inner.tracks.iter_mut().for_each(|t| t.clips.clear()),
                        }
                        p.set_sequence(sequence, inner);
                    }
                }
                29 => {
                    let copied = p.copy_clips(&[clip, pick(&mut next).0]);
                    p.paste(&copied, t);
                }
                30 => _ = p.freeze(group, t),
                31 => {
                    let kind = [crate::Zoom::SlowIn, crate::Zoom::SlowOut, crate::Zoom::Punch][next() as usize % 3];
                    p.zoom(clip, kind, t);
                }
                32 => _ = p.remove_ranges(&[(t.min(u), t.max(u))]),
                33 => {
                    let track = next() as usize % p.tracks.len();
                    p.tracks[track].locked = !p.tracks[track].locked && next().is_multiple_of(3);
                }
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

/// A moved bundle holds the paths of the folder it was made in. The project is the one file whose own path
/// is known, so a file gone from its old place but sitting beside it is that file.
#[test]
fn a_moved_bundle_finds_its_files_beside_the_project() {
    let dir = std::env::temp_dir().join(format!("one-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut p = Project::default();
    let moved = p.add_media("D:/gone/a.mkv".into(), crate::SECOND, None, 1);
    let still_there = p.add_media(dir.join("b.mkv"), crate::SECOND, None, 1);
    for name in ["a.mkv", "b.mkv"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let file = dir.join("p.one.json");
    save(&p, &file).unwrap();
    let mut back = load(&file).unwrap();
    beside(&mut back, &dir);
    assert_eq!(back.media(moved).unwrap().path, dir.join("a.mkv"));
    assert_eq!(back.media(still_there).unwrap().path, dir.join("b.mkv"));
    // A file that is nowhere keeps the path it had: the user is shown which one is missing.
    std::fs::remove_file(dir.join("a.mkv")).unwrap();
    let mut gone = load(&file).unwrap();
    beside(&mut gone, &dir);
    assert_eq!(gone.media(moved).unwrap().path, Path::new("D:/gone/a.mkv"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writing a subtitle or any other text over a project file would lose it, so a project is known by its
/// shape, not by whether this build can open it.
#[test]
fn a_project_file_is_known_even_when_it_cannot_be_opened() {
    let dir = std::env::temp_dir().join(format!("one-isproject-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let newer = dir.join("newer.one.json");
    std::fs::write(&newer, br#"{"version":99,"project":{"rate":{"num":30,"den":1}}}"#).unwrap();
    assert!(load(&newer).is_err());
    assert!(is_project(&newer));
    let damaged = dir.join("damaged.one.json");
    std::fs::write(&damaged, br#"{"version":9,"project":{"tracks":"nonsense"}}"#).unwrap();
    assert!(load(&damaged).is_err());
    assert!(is_project(&damaged));
    let plain = dir.join("subtitles.srt");
    std::fs::write(&plain, b"1\n00:00:00,000 --> 00:00:01,000\nhello\n").unwrap();
    assert!(!is_project(&plain));
    assert!(!is_project(&dir.join("nothing.json")));
    let _ = std::fs::remove_dir_all(&dir);
}
