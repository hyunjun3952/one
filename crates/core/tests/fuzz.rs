//! Random edits must never break what every edit relies on: clips sorted, not overlapping, positive length,
//! and a project that saves and loads back.
use one_core::{
    Direction, Ease, Edge, History, Keyed, Keyframe, Look, Project, Rate, SECOND, Time, Transform, Transition,
    TransitionKind, VideoInfo, Zoom, load, save,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn time(&mut self, max_seconds: i64) -> Time {
        (self.below(max_seconds as u64 * 1000) as i64) * SECOND / 1000
    }
}

fn sound(p: &Project) -> Result<(), String> {
    for (n, t) in p.tracks.iter().enumerate() {
        let mut end = 0;
        for c in &t.clips {
            if c.duration <= 0 {
                return Err(format!("track {n}: clip {} has length {}", c.id, c.duration));
            }
            if c.start < end {
                return Err(format!("track {n}: clip {} starts at {} before {end}", c.id, c.start));
            }
            if c.start < 0 {
                return Err(format!("track {n}: clip {} starts before zero", c.id));
            }
            end = c.end();
        }
    }
    let mut end = 0;
    for c in &p.subtitles {
        if c.duration <= 0 || c.start < end {
            return Err(format!("subtitle {}..{} after {end}", c.start, c.end()));
        }
        end = c.end();
    }
    if let Some(c) = p.clips().find(|c| c.stabilized && c.keys.is_empty()) {
        return Err(format!("clip {} is held still by no key", c.id));
    }
    if !p.markers.is_sorted_by_key(|m| m.at) {
        return Err("markers out of order".into());
    }
    Ok(())
}

fn check_split(before: &Project, after: &Project, at: Time, only: Option<u32>) -> Result<(), String> {
    if before.tracks.len() != after.tracks.len() {
        return Err("split changed the number of tracks".into());
    }
    for (old, new) in before.tracks.iter().zip(&after.tracks) {
        let mut actual = new.clips.iter().map(|c| (c.start, c.end()));
        for clip in &old.clips {
            let split =
                !old.locked && clip.start < at && at < clip.end() && only.is_none_or(|group| clip.group == group);
            let expected = if split {
                (clip.start, at)
            } else {
                (clip.start, clip.end())
            };
            if actual.next() != Some(expected) || (split && actual.next() != Some((at, clip.end()))) {
                return Err(format!("split changed the occupied interval of clip {}", clip.id));
            }
        }
        if actual.next().is_some() {
            return Err("split added an unexpected interval".into());
        }
    }
    Ok(())
}

fn run(seed: u64, steps: usize) -> Result<(), String> {
    let mut rng = Rng(seed.wrapping_mul(2654435761).wrapping_add(1));
    let mut p = Project::default();
    let info = Some(VideoInfo {
        width: 1280,
        height: 720,
        rate: Rate { num: 30, den: 1 },
    });
    let media: Vec<u32> = (0..3)
        .map(|i| {
            p.add_media(
                format!("m{i}.mkv").into(),
                (8 + i * 5) * SECOND,
                info.clone(),
                1 + i as u32 % 2,
            )
        })
        .collect();
    for &m in &media[..2] {
        p.append(m);
    }
    let initial = p.clone();
    let mut history = History::default();
    let mut edits = 0;
    let mut log = Vec::new();
    for step in 0..steps {
        let clips: Vec<(u32, u32)> = p.clips().map(|c| (c.id, c.group)).collect();
        let pick = |rng: &mut Rng| clips.get(rng.below(clips.len() as u64) as usize).copied();
        let edge = |rng: &mut Rng| if rng.below(2) == 0 { Edge::Start } else { Edge::End };
        let t = rng.time(40);
        let op = rng.below(38);
        let before = p.clone();
        let mut split_error = None;
        let what = match op {
            0 => {
                let only = pick(&mut rng).map(|c| c.1).filter(|_| rng.below(2) == 0);
                p.split(t, only);
                split_error = check_split(&before, &p, before.rate.snap(t), only).err();
                format!("split {t} {only:?}")
            }
            1 | 2 => match pick(&mut rng) {
                Some((_, g)) => {
                    let ripple = rng.below(2) == 0;
                    p.delete(&[g], ripple);
                    format!("delete {g} {ripple}")
                }
                None => continue,
            },
            3 | 4 => match pick(&mut rng) {
                Some((_, g)) => {
                    let by = rng.time(20) - 10 * SECOND;
                    p.move_group(g, by);
                    format!("move {g} {by}")
                }
                None => continue,
            },
            5 | 6 => match pick(&mut rng) {
                Some((c, _)) => {
                    let e = edge(&mut rng);
                    p.trim(c, e, t);
                    format!("trim {c} {e:?} {t}")
                }
                None => continue,
            },
            7 => match pick(&mut rng) {
                Some((c, _)) => {
                    let e = edge(&mut rng);
                    p.roll(c, e, t);
                    format!("roll {c} {e:?} {t}")
                }
                None => continue,
            },
            8 => match pick(&mut rng) {
                Some((c, _)) => {
                    let by = rng.time(6) - 3 * SECOND;
                    p.slip(c, by);
                    format!("slip {c} {by}")
                }
                None => continue,
            },
            9 => match pick(&mut rng) {
                Some((c, _)) => {
                    let by = rng.time(6) - 3 * SECOND;
                    p.slide(c, by);
                    format!("slide {c} {by}")
                }
                None => continue,
            },
            10 => {
                let e = edge(&mut rng);
                p.ripple_trim(t, e);
                format!("ripple_trim {t} {e:?}")
            }
            11 => {
                let m = media[rng.below(3) as usize];
                p.overlay(m, t);
                format!("overlay {m} {t}")
            }
            12 => match pick(&mut rng) {
                Some((_, g)) => {
                    let by = if rng.below(2) == 0 { 1 } else { -1 };
                    p.shift_track(&[g], by);
                    format!("shift_track {g} {by}")
                }
                None => continue,
            },
            13 => match pick(&mut rng) {
                Some((_, g)) => {
                    let pct = [25, 50, 100, 200, 400, 0, -100][rng.below(7) as usize];
                    p.set_speed(g, pct);
                    format!("speed {g} {pct}")
                }
                None => continue,
            },
            14 => match pick(&mut rng) {
                Some((_, g)) => {
                    let (a, b) = (
                        [50, 100, 300][rng.below(3) as usize],
                        [100, 200, 25][rng.below(3) as usize],
                    );
                    p.set_ramp(g, a, b);
                    format!("ramp {g} {a} {b}")
                }
                None => continue,
            },
            15 => {
                let ids: Vec<u32> = (0..2).filter_map(|_| pick(&mut rng).map(|c| c.0)).collect();
                p.link(&ids);
                format!("link {ids:?}")
            }
            16 => match pick(&mut rng) {
                Some((_, g)) => {
                    p.unlink(&[g]);
                    format!("unlink {g}")
                }
                None => continue,
            },
            17 => {
                let length = rng.time(4);
                if let Some(i) = p.add_cue(t, length, "하나 둘") {
                    p.subtitles[i].words = vec![0, length / 2];
                    p.subtitles[i].style.size = Some(0.1);
                }
                p.toggle_marker(t);
                format!("cue and marker {t} {length}")
            }
            18 => {
                let ids: Vec<u32> = (0..2).filter_map(|_| pick(&mut rng).map(|c| c.0)).collect();
                p.nest(&ids);
                format!("nest {ids:?}")
            }
            19 => match pick(&mut rng) {
                Some((_, g)) => {
                    p.unnest(g);
                    format!("unnest {g}")
                }
                None => continue,
            },
            20 => match pick(&mut rng).and_then(|(c, _)| Some(p.clip(c)?.media)) {
                Some(m) => {
                    if let Some(mut inner) = p.open_sequence(m) {
                        inner.ripple_trim(t, Edge::Start);
                        p.set_sequence(m, inner);
                    }
                    format!("ripple_trim {t} inside {m}")
                }
                None => continue,
            },
            21 => match pick(&mut rng) {
                Some((c, _)) => {
                    let copied = p.copy_clips(&[c]);
                    p.paste(&copied, t);
                    format!("paste {c} {t}")
                }
                None => continue,
            },
            22 => match pick(&mut rng) {
                Some((_, g)) => {
                    p.freeze(g, t);
                    format!("freeze {g} {t}")
                }
                None => continue,
            },
            23 => match pick(&mut rng) {
                Some((c, _)) => {
                    let kind = [Zoom::SlowIn, Zoom::SlowOut, Zoom::Punch][rng.below(3) as usize];
                    p.zoom(c, kind, t);
                    format!("zoom {c} {kind:?} {t}")
                }
                None => continue,
            },
            24 => {
                let (to, next) = (t + rng.time(3), t + rng.time(9));
                let ranges = [(t, to), (next, next + rng.time(3))];
                p.remove_ranges(&ranges);
                format!("remove {ranges:?}")
            }
            25 => {
                let (m, from) = (media[rng.below(3) as usize], rng.time(6));
                p.insert_range(m, from, from + 2 * SECOND, t);
                format!("insert {m} {from} {t}")
            }
            26 => {
                let merged = rng.below(2) == 0 && p.merge_cue(0);
                let split = !merged && p.split_cue(t);
                format!("subtitle at {t} merged {merged} split {split}")
            }
            27 => {
                let num = [24, 25, 30, 60][rng.below(4) as usize];
                p.set_format(p.size, Rate { num, den: 1 });
                format!("rate {num}")
            }
            28 => match pick(&mut rng) {
                Some((_, g)) => {
                    let ids: Vec<u32> = std::iter::once(g).chain(pick(&mut rng).map(|c| c.1)).collect();
                    let clip = p.group(g).next().map_or_default(|c| c.id);
                    let (track, by) = (rng.below(p.tracks.len() as u64) as usize, rng.time(20) - 10 * SECOND);
                    let edits = p.moved(&ids, by, Some((clip, track))).1;
                    p.place(edits);
                    format!("move {ids:?} {by} with {clip} onto {track}")
                }
                None => continue,
            },
            29 => {
                let track = rng.below(p.tracks.len() as u64) as usize;
                p.tracks[track].locked = !p.tracks[track].locked;
                format!("lock or unlock {track}")
            }
            30 => match pick(&mut rng) {
                Some((c, _)) => {
                    let duration = rng.time(3);
                    let kind = [
                        TransitionKind::Dissolve,
                        TransitionKind::Wipe(Direction::Up),
                        TransitionKind::Push(Direction::Left),
                        TransitionKind::White,
                    ][rng.below(4) as usize];
                    p.set_transition(c, Some(Transition { kind, duration }));
                    p.set_sound(c, 1.0, rng.time(2), rng.time(2));
                    format!("transition {c} {duration}")
                }
                None => continue,
            },
            31 => match pick(&mut rng) {
                Some((c, _)) => {
                    let transform = Transform {
                        x: rng.below(5) as f32 - 2.0,
                        scale: 0.1 + rng.below(100) as f32 / 10.0,
                        ..Default::default()
                    };
                    match rng.below(4) {
                        0 => p.set_stabilized(
                            c,
                            (0..5)
                                .map(|n| Keyframe {
                                    at: n * SECOND / 2,
                                    value: transform,
                                    ease: Default::default(),
                                })
                                .collect(),
                        ),
                        1 => p.remove_key(c, t, Keyed::Transform),
                        2 => p.place_at(c, t, transform),
                        _ => p.set_key(c, t, transform),
                    }
                    format!("key {c} {t} {transform:?}")
                }
                None => continue,
            },
            32 => {
                let c = p.add_adjustment(t, 2 * SECOND);
                let sides = std::array::from_fn(|_| rng.below(10) as f32 / 10.0);
                let look = Look {
                    area: sides,
                    ..Default::default()
                };
                p.set_look(c, look);
                format!("adjustment {c} {t} {sides:?}")
            }
            33 => match pick(&mut rng) {
                Some((c, _)) => {
                    let [x, y, w, h] = std::array::from_fn(|_| rng.below(10) as f32 / 10.0);
                    p.place_area(c, t, [x, y], [w, h]);
                    format!("area {c} {t} {x} {y} {w} {h}")
                }
                None => continue,
            },
            34 => match pick(&mut rng) {
                Some((from, _)) => {
                    let to = pick(&mut rng).map_or(from, |c| c.0);
                    p.copy_picture(from, to);
                    p.copy_look(from, to);
                    p.copy_opacity(from, to);
                    format!("copy the picture of {from} to {to}")
                }
                None => continue,
            },
            35 | 36 => match pick(&mut rng) {
                Some((c, _)) => {
                    let of = [Keyed::Opacity, Keyed::Colour, Keyed::Volume][rng.below(3) as usize];
                    let (what, v) = (rng.below(5), rng.below(120) as f32 / 10.0 - 1.0);
                    match what {
                        0 => p.remove_key(c, t, of),
                        1 => p.set_ease(c, t, of, Ease::Smooth),
                        _ => {
                            p.add_key(c, t, of);
                            p.set_opacity(c, t, v);
                            p.set_volume(c, t, v);
                            let look = Look {
                                exposure: v,
                                blur: v,
                                ..Default::default()
                            };
                            p.set_look_at(c, t, look);
                        }
                    }
                    format!("{what} key of {of:?} {c} {t} {v}")
                }
                None => continue,
            },
            _ => {
                p.remove_empty_tracks();
                let m = media[rng.below(3) as usize];
                p.append(m);
                format!("clean+append {m}")
            }
        };
        log.push(what);
        if let Some(error) = split_error {
            return Err(format!("seed {seed} step {step}: {error}\n{log:#?}"));
        }
        // Locking is one of the edits; no other touches a clip of a locked track.
        let mut locked = before.tracks.iter().filter(|t| t.locked).flat_map(|t| &t.clips);
        if let Some(c) = locked.find(|c| p.clip(c.id) != Some(c)) {
            return Err(format!(
                "seed {seed} step {step}: locked clip {} changed\n{log:#?}",
                c.id
            ));
        }
        if p != before {
            history.record(before);
            edits += 1;
        }
        sound(&p).map_err(|e| format!("seed {seed} step {step}: {e}\n{log:#?}"))?;
    }
    let path = std::env::temp_dir().join(format!("one-fuzz-{}-{seed}.json", std::process::id()));
    save(&p, &path).map_err(|e| format!("seed {seed}: save: {e:#}"))?;
    let back = load(&path).map_err(|e| format!("seed {seed}: the saved project does not load: {e:#}"));
    let _ = std::fs::remove_file(&path);
    if back? != p {
        return Err(format!("seed {seed}: save/load changed the project\n{log:#?}"));
    }
    let mut undone = 0;
    while history.undo(&mut p) {
        undone += 1;
    }
    let mut initial = initial;
    // Undo deliberately keeps the ID counter monotonic.
    initial.keep_ids(&p);
    if undone != edits || p != initial {
        return Err(format!(
            "seed {seed}: undid {undone} of {edits}, or the initial project changed\n{log:#?}"
        ));
    }
    Ok(())
}

#[test]
fn random_edits_keep_the_tracks_valid_and_the_file_loadable() {
    if let Ok(seed) = std::env::var("ONE_FUZZ_SEED") {
        run(seed.parse().expect("integer seed"), 60).unwrap();
        return;
    }
    let failures: Vec<String> = (1..=400).filter_map(|seed| run(seed, 60).err()).collect();
    assert!(
        failures.is_empty(),
        "{} of 400 runs failed; first:\n{}",
        failures.len(),
        failures[0]
    );
}
