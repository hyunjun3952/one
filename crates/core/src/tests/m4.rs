//! Speed, transitions, keyframes and looks.
use crate::tests::support::{marker_times, one_recording};
use crate::*;

const S: Time = SECOND;

fn clip(p: &Project, i: usize) -> &Clip {
    &p.tracks[0].clips[i]
}

fn span(c: &Clip) -> (Time, Time, Time) {
    (c.start, c.duration, c.source_in)
}

fn half_frame(p: &Project) -> Time {
    p.rate.frame_time(1) / 2
}

fn source(p: &Project, t: Time) -> Time {
    p.layers(t)[0].source - half_frame(p)
}

/// The recording cut at 4 s, with a transition of 2 s into the second part, which is returned.
fn cut_with(kind: TransitionKind) -> (Project, u32) {
    let (mut p, _, _) = one_recording();
    p.split(4 * S, None);
    let second = clip(&p, 1).id;
    p.set_transition(second, Some(Transition { kind, duration: 2 * S }));
    (p, second)
}

/// A picture moved `x` to the side.
fn shifted(x: f32) -> Transform {
    Transform {
        x,
        ..Default::default()
    }
}

#[test]
fn speed_keeps_the_source_range_and_moves_what_follows() {
    let (mut p, g, _) = one_recording();
    p.append(p.media[0].id);
    p.toggle_marker(12 * S);
    p.set_cues(vec![Cue {
        start: 13 * S,
        duration: S,
        text: "a".into(),
        words: Vec::new(),
        style: Default::default(),
    }]);
    assert!(p.set_speed(g, 50));
    for track in &p.tracks {
        assert_eq!(span(&track.clips[0]), (0, 20 * S, 0));
        assert_eq!(track.clips[1].start, 20 * S);
    }
    assert_eq!((p.markers[0].at, p.subtitles[0].start), (22 * S, 23 * S));
    assert!(p.set_speed(g, 200));
    assert_eq!(span(clip(&p, 0)), (0, 5 * S, 0));
    assert_eq!((clip(&p, 1).start, p.markers[0].at), (5 * S, 7 * S));
    // The picture runs twice as fast.
    assert!((source(&p, 2 * S) - 4 * S).abs() <= p.rate.frame_time(1));
}

#[test]
fn speed_is_clamped() {
    let (mut p, g, _) = one_recording();
    p.set_speed(g, 5000);
    assert_eq!(percent(clip(&p, 0).speed), 800);
    p.set_speed(g, -3);
    assert_eq!(percent(clip(&p, 0).speed), -10);
}

#[test]
fn reverse_plays_the_range_backwards_and_cuts_the_right_end() {
    let (mut p, g, id) = one_recording();
    p.set_speed(g, -100);
    assert_eq!(span(clip(&p, 0)), (0, 10 * S, 0));
    let f = p.rate.frame_time(1);
    assert_eq!(source(&p, 0), 10 * S - f);
    assert_eq!(source(&p, 4 * S), 6 * S - f);
    p.split(4 * S, None);
    // The first piece shows the end of the recording, so it uses source 6..10.
    assert_eq!(span(clip(&p, 0)), (0, 4 * S, 6 * S));
    assert_eq!(span(clip(&p, 1)), (4 * S, 6 * S, 0));
    assert_eq!(source(&p, 4 * S), 6 * S - f);
    // Extending the start of a reversed clip needs source after it: there is none left.
    assert!(!p.trim(id, Edge::Start, 0));
    p.trim(id, Edge::End, 3 * S);
    assert_eq!(span(clip(&p, 0)), (0, 3 * S, 7 * S));
}

#[test]
fn freeze_holds_one_frame_and_stretches_freely() {
    let (mut p, ..) = one_recording();
    p.split(2 * S, None);
    let right = clip(&p, 1).group;
    p.set_speed(right, 0);
    assert_eq!(span(clip(&p, 1)), (2 * S, 8 * S, 2 * S));
    assert_eq!((source(&p, 2 * S), source(&p, 9 * S)), (2 * S, 2 * S));
    let frozen = clip(&p, 1).id;
    assert!(p.trim(frozen, Edge::End, 30 * S));
    assert_eq!(clip(&p, 1).duration, 28 * S);
}

#[test]
fn trimming_a_fast_clip_moves_the_source_twice_as_far() {
    let (mut p, g, id) = one_recording();
    p.set_speed(g, 200);
    p.trim(id, Edge::Start, S);
    assert_eq!(span(clip(&p, 0)), (S, 4 * S, 2 * S));
    p.trim(id, Edge::End, 4 * S);
    assert_eq!(span(clip(&p, 0)), (S, 3 * S, 2 * S));
    // Only 2 s of source remain after it: one second of timeline.
    assert!(p.trim(id, Edge::End, 20 * S));
    assert_eq!(clip(&p, 0).end(), 5 * S);
}

#[test]
fn roll_and_slide_use_the_speed_of_each_side() {
    let (mut p, _, _) = one_recording();
    p.split(2 * S, None);
    p.split(6 * S, None);
    let left = clip(&p, 0).group;
    p.set_speed(left, 200);
    // 0..1 at 200%, then 1..5 and 5..9 at 100%.
    let middle = clip(&p, 1).id;
    assert!(p.roll(middle, Edge::Start, 2 * S));
    assert_eq!(span(clip(&p, 0)), (0, 2 * S, 0));
    assert_eq!(span(clip(&p, 1)), (2 * S, 3 * S, 3 * S));
    assert!(p.slide(middle, S));
    assert_eq!(span(clip(&p, 0)), (0, 3 * S, 0));
    assert_eq!(span(clip(&p, 2)), (6 * S, 3 * S, 7 * S));
}

#[test]
fn relink_needs_the_source_a_fast_clip_uses() {
    let (mut p, g, _) = one_recording();
    p.set_speed(g, 200);
    let m = p.media[0].clone();
    assert!(p.relink(m.id, "b.mkv".into(), 9 * S, m.video.clone(), 1).is_err());
    assert!(p.relink(m.id, "b.mkv".into(), 10 * S, m.video, 1).is_ok());
}

#[test]
fn silences_of_a_fast_clip_land_where_they_are_heard() {
    let (mut p, g, _) = one_recording();
    p.set_speed(g, 200);
    let mut wave = vec![200u8; 1000];
    wave[400..800].fill(0);
    let found = p.silences(1, |_, _| Some(&wave), 10, S, 0);
    assert_eq!(found, [(2 * S, 4 * S)]);
    // Reversed, the quiet part of the source is heard from the other end.
    p.set_speed(g, -200);
    assert_eq!(p.silences(1, |_, _| Some(&wave), 10, S, 0), [(S, 3 * S)]);
    // A frozen clip makes no sound, which is not a reason to cut its picture away.
    p.set_speed(g, 0);
    assert!(p.silences(1, |_, _| Some(&wave), 10, S, 0).is_empty());
}

#[test]
fn a_dissolve_plays_the_previous_clip_past_its_end() {
    let (mut p, second) = cut_with(TransitionKind::Dissolve);
    assert_eq!(p.layers(4 * S - p.rate.frame_time(1)).len(), 1);
    let l = p.layers(5 * S);
    assert_eq!(l.len(), 2);
    assert_eq!((l[0].clip.id, l[1].clip.id), (clip(&p, 0).id, second));
    assert_eq!((l[0].opacity, l[1].opacity), (1.0, 0.5));
    assert_eq!(l[0].source - half_frame(&p), 5 * S);
    assert_eq!(p.layers(6 * S).len(), 1);
    // Without a touching clip before it, it comes out of black.
    let first = clip(&p, 0).group;
    p.delete(&[first], false);
    let l = p.layers(5 * S);
    assert_eq!((l.len(), l[0].opacity), (1, 0.5));
}

#[test]
fn a_wipe_is_a_crop_of_the_incoming_picture() {
    let (p, _) = cut_with(TransitionKind::Wipe(Direction::Right));
    let l = p.layers(4 * S + S / 2);
    assert_eq!((l[1].opacity, l[1].transform.crop), (1.0, [0.0, 0.0, 0.75, 0.0]));
}

#[test]
fn a_wipe_can_come_from_every_side() {
    for (toward, crop) in [
        (Direction::Left, [0.75, 0.0, 0.0, 0.0]),
        (Direction::Down, [0.0, 0.0, 0.0, 0.75]),
        (Direction::Up, [0.0, 0.75, 0.0, 0.0]),
    ] {
        let (p, _) = cut_with(TransitionKind::Wipe(toward));
        assert_eq!(p.layers(4 * S + S / 2)[1].transform.crop, crop, "{toward:?}");
    }
}

#[test]
fn a_push_moves_both_pictures_and_starts_with_a_large_one_out_of_sight() {
    let at = |toward, scale| {
        let (mut p, second) = cut_with(TransitionKind::Push(toward));
        let large = Transform {
            scale,
            ..Default::default()
        };
        p.set_transform(second, large);
        let place = |t: Time| [0, 1].map(|i| p.layers(t)[i].transform).map(|t| (t.x, t.y));
        (place(4 * S), place(4 * S + S / 2))
    };
    assert_eq!(
        at(Direction::Right, 1.0),
        ([(0.0, 0.0), (-1.0, 0.0)], [(0.25, 0.0), (-0.75, 0.0)])
    );
    assert_eq!(at(Direction::Left, 1.0).1, [(-0.25, 0.0), (0.75, 0.0)]);
    assert_eq!(at(Direction::Down, 1.0).1, [(0.0, 0.25), (0.0, -0.75)]);
    assert_eq!(at(Direction::Up, 1.0).1, [(0.0, -0.25), (0.0, 0.75)]);
    // Twice as large, its middle has to be half a canvas further away.
    assert_eq!(at(Direction::Left, 2.0).0, [(0.0, 0.0), (1.5, 0.0)]);
}

#[test]
fn a_fade_through_a_colour_shows_one_picture_at_a_time() {
    for (kind, full) in [(TransitionKind::Black, -1.0), (TransitionKind::White, 1.0)] {
        let (mut p, _) = cut_with(kind);
        let seen = |p: &Project, t| p.layers(t).iter().map(|l| (l.opacity, l.veil)).collect::<Vec<_>>();
        assert_eq!(seen(&p, 4 * S)[0], (1.0, 0.0));
        assert_eq!(seen(&p, 4 * S + S / 2)[0], (1.0, full / 2.0));
        assert_eq!(seen(&p, 4 * S + S / 2)[1].0, 0.0);
        assert_eq!(seen(&p, 5 * S), [(0.0, full), (1.0, full)]);
        assert_eq!(seen(&p, 5 * S + S / 2)[0].0, 0.0);
        assert_eq!(seen(&p, 5 * S + S / 2)[1], (1.0, full / 2.0));
        assert_eq!(seen(&p, 6 * S), [(1.0, 0.0)]);
        // With nothing before it, the picture comes out of the colour all the way.
        let first = clip(&p, 0).group;
        p.delete(&[first], false);
        assert_eq!(seen(&p, 4 * S + S / 2), [(1.0, full * 0.75)]);
    }
}

#[test]
fn video_fades_are_opacity() {
    let (mut p, _, id) = one_recording();
    p.set_sound(id, 1.0, 2 * S, 4 * S);
    assert_eq!(p.layers(S)[0].opacity, 0.5);
    assert_eq!(p.layers(8 * S)[0].opacity, 0.5);
    assert_eq!(p.layers(4 * S)[0].opacity, 1.0);
}

#[test]
fn keyframes_ease_between_values_and_survive_cuts() {
    let (mut p, _, id) = one_recording();
    p.set_key(id, 2 * S, shifted(0.0));
    p.set_key(id, 6 * S, shifted(1.0));
    let x = |p: &Project, t| p.layers(t)[0].transform.x;
    assert_eq!((x(&p, 0), x(&p, 3 * S), x(&p, 9 * S)), (0.0, 0.25, 1.0));
    p.set_ease(id, 3 * S, Keyed::Transform, Ease::Smooth);
    assert_eq!(x(&p, 3 * S), 0.15625);
    p.set_ease(id, 3 * S, Keyed::Transform, Ease::Hold);
    assert_eq!(x(&p, 5 * S), 0.0);
    p.set_ease(id, 3 * S, Keyed::Transform, Ease::Linear);
    // Setting a key where one is replaces it.
    p.set_key(id, 2 * S, shifted(0.5));
    assert_eq!(clip(&p, 0).keys.len(), 2);
    p.set_key(id, 2 * S, shifted(0.0));

    p.split(4 * S, None);
    assert_eq!((x(&p, 3 * S), x(&p, 5 * S)), (0.25, 0.75));
    let right = clip(&p, 1).id;
    p.trim(right, Edge::Start, 5 * S);
    assert_eq!(x(&p, 5 * S), 0.75);
    assert_eq!(clip(&p, 1).keys.len(), 2, "no key is dropped");
    p.remove_key(right, 6 * S, Keyed::Transform);
    p.remove_key(right, 2 * S, Keyed::Transform);
    assert!(clip(&p, 1).keys.is_empty());
}

#[test]
fn version_4_round_trips_and_bad_values_are_rejected() {
    let (mut p, g, id) = one_recording();
    p.set_speed(g, 150);
    p.set_keep_pitch(g, true);
    p.set_key(id, S, Transform::default());
    p.set_look(
        id,
        Look {
            exposure: 1.0,
            lut: Some("grade.cube".into()),
            ..Default::default()
        },
    );
    p.set_transition(
        id,
        Some(Transition {
            kind: TransitionKind::Wipe(Direction::Right),
            duration: S,
        }),
    );
    let path = std::env::temp_dir().join(format!("one-m4-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);

    let good = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [
        ("\"speed\": 150000000", "\"speed\": 5000000"),
        ("\"exposure\": 1.0", "\"exposure\": 1e39"),
        ("\"blur\": 0.0", "\"blur\": 7.0"),
        ("\"duration\": 705600000\n", "\"duration\": 0\n"),
    ] {
        assert!(good.contains(from), "{from}");
        std::fs::write(&path, good.replacen(from, to, 1)).unwrap();
        assert!(load(&path).is_err(), "{to}");
    }
    // A clip saved by an older build plays normally.
    let old = r#"{"id":1,"media":1,"stream":0,"group":1,"start":0,"source_in":0,"duration":1,"volume":1.0,"fade_in":0,"fade_out":0}"#;
    let c: Clip = serde_json::from_str(old).unwrap();
    assert_eq!((c.speed, c.transition, c.keys.len()), (NORMAL, None, 0));
    assert_eq!(*c.look, Look::default());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn moving_an_animated_picture_keys_it_at_that_moment() {
    let (mut p, _, id) = one_recording();
    p.place_at(id, 2 * S, shifted(0.5));
    assert_eq!((clip(&p, 0).keys.len(), clip(&p, 0).transform.x), (0, 0.5));
    p.set_key(id, S, shifted(0.0));
    p.place_at(id, 3 * S, shifted(1.0));
    assert_eq!(clip(&p, 0).keys.len(), 2);
    p.reset_transform(id);
    assert_eq!(
        (clip(&p, 0).keys.len(), clip(&p, 0).transform),
        (0, Transform::default())
    );
}

#[test]
fn a_fast_clip_samples_half_a_frame_into_the_source() {
    let (mut p, g, _) = one_recording();
    let (frame, half) = (p.rate.frame_time(1), half_frame(&p));
    p.set_speed(g, 200);
    assert_eq!(p.layers(3 * frame)[0].source, 6 * frame + half);
    p.set_speed(g, -200);
    let end = clip(&p, 0).source_len();
    assert_eq!(p.layers(3 * frame)[0].source, end - 6 * frame - half);
}

#[test]
fn speeding_up_keeps_the_subtitles_and_markers_inside_the_clip() {
    let (mut p, g, _) = one_recording();
    p.append(p.media[0].id);
    p.toggle_marker(8 * S);
    let cue = |start| Cue {
        start,
        duration: S,
        text: "a".into(),
        words: Vec::new(),
        style: Default::default(),
    };
    p.set_cues(vec![cue(6 * S), cue(12 * S)]);
    p.set_speed(g, 200);
    assert_eq!(marker_times(&p), [4 * S]);
    let times: Vec<_> = p.subtitles.iter().map(|c| (c.start, c.duration)).collect();
    assert_eq!(times, [(3 * S, S / 2), (7 * S, S)]);
}

#[test]
fn the_ease_shown_is_the_ease_that_changes() {
    let (mut p, _, video) = one_recording();
    let near = S + p.rate.frame_time(1) / 4;
    p.set_key(video, 0, Transform::default());
    p.set_key(video, near, Transform::default());
    p.set_ease(video, S, Keyed::Transform, Ease::Hold);
    assert_eq!(p.ease_at(video, S, Keyed::Transform), Some(Ease::Hold));
    assert_eq!(p.ease_at(video, S / 2, Keyed::Transform), Some(Ease::Linear));
}

#[test]
fn heard_word_times_follow_the_speed_of_the_clip() {
    let (mut p, g, _) = one_recording();
    p.set_cues(vec![Cue {
        start: 2 * S,
        duration: 4 * S,
        text: "a b".into(),
        words: vec![0, 3 * S],
        style: Default::default(),
    }]);
    p.set_speed(g, 200);
    let c = &p.subtitles[0];
    assert_eq!((c.start, c.duration), (S, 2 * S));
    assert_eq!(c.words, [0, 3 * S / 2]);
}

#[test]
fn a_dissolve_plays_a_reversed_clip_on_past_its_end_too() {
    let (mut p, _, _) = one_recording();
    p.split(4 * S, None);
    // The first part shows 2 to 6 s of the file, backwards.
    let first = clip(&p, 0).id;
    p.slip(first, 2 * S);
    let group = clip(&p, 0).group;
    p.set_speed(group, -100);
    let second = clip(&p, 1).id;
    let kind = TransitionKind::Dissolve;
    p.set_transition(second, Some(Transition { kind, duration: 2 * S }));
    // Past its end it goes on towards the start of the file.
    let t = 4 * S + S / 2;
    assert_eq!(p.layers(t)[0].clip.id, first);
    assert_eq!(p.layers(t)[0].source, 3 * S / 2 - half_frame(&p));
}

#[test]
fn a_transition_reaches_the_sounds_that_start_with_the_picture() {
    let (mut p, second) = cut_with(TransitionKind::Dissolve);
    let transition = clip(&p, 1).transition;
    let of_sounds = |p: &Project| p.tracks[1].clips.iter().map(|c| c.transition).collect::<Vec<_>>();
    assert_eq!(of_sounds(&p), [None, transition]);
    p.set_transition(second, None);
    assert_eq!(of_sounds(&p), [None, None]);
    // Cut later than the picture, the sound has no part in its transition.
    p.tracks[1].clips[1].cut_start(S);
    p.set_transition(second, transition);
    assert_eq!(of_sounds(&p), [None, None]);
}

#[test]
fn a_file_from_before_sounds_crossed_over_keeps_its_sound() {
    let (mut old, _) = cut_with(TransitionKind::Dissolve);
    for c in &mut old.tracks[1].clips {
        c.transition = None;
    }
    let path = std::env::temp_dir().join(format!("one-cross-{}.json", std::process::id()));
    let mut file = serde_json::json!({ "version": 9, "project": &old });
    for track in file["project"]["tracks"].as_array_mut().unwrap() {
        for clip in track["clips"].as_array_mut().unwrap() {
            clip["speed"] = 100.into();
        }
    }
    std::fs::write(&path, file.to_string()).unwrap();
    assert_eq!(load(&path).unwrap(), old);
    std::fs::remove_file(path).unwrap();
}
