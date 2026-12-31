use crate::tests::support::one_recording;
use crate::*;

const S: Time = SECOND;
const ALL: [Keyed; 4] = [Keyed::Transform, Keyed::Opacity, Keyed::Colour, Keyed::Volume];

fn exposed(exposure: f32) -> Look {
    Look {
        exposure,
        ..Default::default()
    }
}

/// The recording with the opacity, the exposure and the volume going from 0 at 2 s to 1 at 6 s, and its clips.
fn animated() -> (Project, u32, u32) {
    let (mut p, _, picture) = one_recording();
    let sound = p.tracks[1].clips[0].id;
    for (t, v) in [(2 * S, 0.0), (6 * S, 1.0)] {
        p.add_key(picture, t, Keyed::Opacity);
        p.set_opacity(picture, t, v);
        p.add_key(picture, t, Keyed::Colour);
        p.set_look_at(picture, t, exposed(v));
        p.add_key(sound, t, Keyed::Volume);
        p.set_volume(sound, t, v);
    }
    (p, picture, sound)
}

/// Opacity, exposure and volume as they are seen and heard at `t`.
fn values(p: &Project, t: Time) -> [f32; 3] {
    let layers = p.layers(t);
    let track = &p.tracks[1];
    let gain = track
        .heard(p.rate, t, t + 1)
        .find(|h| h.clip.contains(t))
        .unwrap()
        .gain(t);
    assert_eq!(
        track.clip_at(t).unwrap().gain(t),
        gain,
        "the waveform shows what is heard"
    );
    [layers[0].opacity, layers[0].look.exposure, gain]
}

#[test]
fn opacity_colour_and_volume_move_between_their_keyframes() {
    let (mut p, picture, sound) = animated();
    let at = |p: &Project, t| values(p, t)[0];
    for (t, v) in [(0, 0.0), (3 * S, 0.25), (6 * S, 1.0), (9 * S, 1.0)] {
        assert_eq!(values(&p, t), [v; 3], "{t}");
    }
    assert!(p.clip(picture).unwrap().keys.is_empty(), "each has its own");
    for (id, of) in [
        (picture, Keyed::Opacity),
        (picture, Keyed::Colour),
        (sound, Keyed::Volume),
    ] {
        p.set_ease(id, 3 * S, of, Ease::Hold);
        assert_eq!(p.ease_at(id, 3 * S, of), Some(Ease::Hold));
    }
    assert_eq!(values(&p, 5 * S), [0.0; 3]);
    // The last keyframe leaves its value behind.
    for t in [2 * S, 6 * S] {
        p.remove_key(picture, t, Keyed::Opacity);
        p.remove_key(picture, t, Keyed::Colour);
        p.remove_key(sound, t, Keyed::Volume);
    }
    assert!(p.clips().all(|c| ALL.iter().all(|&of| c.keyframes(of).is_empty())));
    assert_eq!((values(&p, 0), at(&p, 5 * S)), ([1.0; 3], 1.0));
}

/// What a clip shows and sounds like at a moment of its source does not change when it is cut, trimmed, moved into a
/// sequence and back, or copied.
#[test]
fn keyframes_stay_with_the_content_through_edits() {
    let (before, ..) = animated();
    let times = [S, 3 * S, 5 * S + S / 2, 7 * S];
    let same = |p: &Project, by: Time| {
        for t in times {
            assert_eq!(values(p, t + by), values(&before, t), "{t}");
        }
    };
    let mut p = before.clone();
    p.split(4 * S, None);
    same(&p, 0);
    let first = p.tracks[0].clips[0].id;
    assert!(p.trim(first, Edge::Start, S / 2));
    same(&p, 0);
    let ids: Vec<u32> = p.clips().map(|c| c.id).collect();
    let group = p.nest(&ids).unwrap();
    assert!(p.unnest(group));
    same(&p, 0);
    let ids: Vec<u32> = p.clips().map(|c| c.id).collect();
    let copied = p.copy_clips(&ids);
    p.paste(&copied, 20 * S + S / 2);
    same(&p, 20 * S);

    let mut fast = before.clone();
    fast.set_speed(fast.tracks[0].clips[0].group, 200);
    for t in times {
        assert_eq!(values(&fast, t / 2), values(&before, t), "{t}");
    }
}

#[test]
fn a_nested_sequence_can_fade_in_volume_and_opacity_as_a_whole() {
    let (mut p, picture, sound) = animated();
    let group = p.nest(&[picture, sound]).unwrap();
    let ids: Vec<u32> = p.group(group).map(|c| c.id).collect();
    let [picture, sound] = ids[..] else { panic!("{ids:?}") };
    for (t, v) in [(0, 1.0), (8 * S, 0.0)] {
        p.add_key(picture, t, Keyed::Opacity);
        p.set_opacity(picture, t, v);
        p.add_key(sound, t, Keyed::Volume);
        p.set_volume(sound, t, v);
    }
    let [opacity, _, gain] = values(&p, 4 * S);
    assert_eq!((opacity, gain), (0.5, 0.5));
}

/// The volume also has the fades, and a transition plays the clip on past its end.
#[test]
fn a_volume_between_keyframes_is_multiplied_with_the_fades() {
    let (mut p, _, sound) = animated();
    p.set_sound(sound, 1.0, 6 * S, 0);
    assert_eq!(values(&p, 3 * S)[2], 0.25 * 0.5);
    assert_eq!(p.clip(sound).unwrap().volume_at(20 * S), 1.0);
}

#[test]
fn what_is_not_colour_holds_for_the_whole_clip_and_makes_no_keyframe() {
    let (mut p, picture, _) = animated();
    let at = |p: &Project, t: Time| p.clip(picture).unwrap().look_at(t).into_inner();
    let blurred = Look {
        blur: 0.5,
        lut: Some("a.cube".into()),
        ..at(&p, 4 * S)
    };
    p.set_look_at(picture, 4 * S, blurred);
    let c = p.clip(picture).unwrap();
    assert_eq!(c.look_keys.len(), 2);
    assert!(c.look_keys.iter().all(|k| k.value.lut.is_none() && k.value.blur == 0.0));
    for (t, exposure) in [(0, 0.0), (4 * S, 0.5), (8 * S, 1.0)] {
        let look = at(&p, t);
        assert_eq!((look.blur, look.exposure), (0.5, exposure));
        assert_eq!(look.lut.as_deref(), Some("a.cube".as_ref()));
    }
    // A change of the colour does make one.
    let look = at(&p, 4 * S);
    p.set_look_at(picture, 4 * S, Look { exposure: 0.0, ..look });
    assert_eq!(p.clip(picture).unwrap().look_keys.len(), 3);
    assert_eq!(at(&p, 5 * S).exposure, 0.5);
}

#[test]
fn values_and_keyframes_are_copied_to_another_clip() {
    let (mut p, picture, _) = animated();
    p.append(p.media[0].id);
    let other = p.tracks[0].clips[1].id;
    p.copy_opacity(picture, other);
    p.copy_look(picture, other);
    let [from, to] = [picture, other].map(|id| p.clip(id).unwrap());
    assert_eq!((&from.opacity_keys, &from.look_keys), (&to.opacity_keys, &to.look_keys));
    let adjust = p.add_adjustment(0, S);
    p.copy_opacity(picture, adjust);
    assert_eq!(p.clip(adjust).unwrap().opacity_keys.len(), 2);
}

#[test]
fn every_slider_value_is_kept_within_what_a_file_may_hold() {
    let (mut p, picture, sound) = animated();
    for v in [f32::NAN, f32::INFINITY, 1e9, -1e9] {
        p.set_opacity(picture, 4 * S, v);
        p.set_volume(sound, 4 * S, v);
        p.set_look_at(picture, 4 * S, exposed(v));
        saved(&p, |file| file).unwrap();
    }
}

/// `p` written to a file, which `change` may change, and read back.
fn saved(p: &Project, change: impl Fn(String) -> String) -> anyhow::Result<Project> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("one-keyframes-{}-{n}.json", std::process::id()));
    save(p, &path).unwrap();
    let file = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, change(file)).unwrap();
    let read = load(&path);
    std::fs::remove_file(path).unwrap();
    read
}

#[test]
fn keyframes_are_saved_and_impossible_ones_are_refused() {
    let (mut p, picture, sound) = animated();
    assert_eq!(saved(&p, |file| file).unwrap(), p);
    // Never two at a time, never out of order, never far off.
    for at in [2 * S, 7 * S, TIMELINE_LIMIT, Time::MIN] {
        let mut bad = p.clone();
        bad.clip_mut(sound).unwrap().volume_keys[0].at = at;
        assert_eq!(saved(&bad, |file| file).is_ok(), at == 2 * S, "{at}");
        let mut bad = p.clone();
        bad.clip_mut(picture).unwrap().opacity_keys[0].at = at;
        assert_eq!(saved(&bad, |file| file).is_ok(), at == 2 * S, "{at}");
        let mut bad = p.clone();
        bad.clip_mut(picture).unwrap().look_keys[0].at = at;
        assert_eq!(saved(&bad, |file| file).is_ok(), at == 2 * S, "{at}");
    }
    type Break = fn(&mut Clip, &mut Clip);
    let broken: [Break; 7] = [
        |_, s| s.volume_keys[0].value = 11.0,
        |_, s| s.volume_keys[0].value = -1.0,
        |c, _| c.opacity_keys[0].value = 1.5,
        |c, _| c.opacity = 2.0,
        |c, _| c.look_keys[0].value.exposure = 9.0,
        // A file named here would be missed by all that looks after the files of a project.
        |c, _| c.look_keys[0].value.lut = Some("b.cube".into()),
        |c, _| c.look_keys[0].value.blur = 0.5,
    ];
    for (i, broken) in broken.into_iter().enumerate() {
        let mut bad = p.clone();
        let (mut c, mut s) = (bad.clip(picture).unwrap().clone(), bad.clip(sound).unwrap().clone());
        broken(&mut c, &mut s);
        *bad.clip_mut(picture).unwrap() = c;
        *bad.clip_mut(sound).unwrap() = s;
        assert!(saved(&bad, |file| file).is_err(), "{i}");
    }
    p.set_volume(sound, 2 * S, 0.125);
    for number in ["1e39", "null", "\"a\""] {
        assert!(saved(&p, |file| file.replacen("0.125", number, 1)).is_err(), "{number}");
    }
}

/// Slowing a clip down moves its keyframes apart: one that a damaged file has far away must not leave a project that
/// cannot be opened.
#[test]
fn keyframes_far_away_stay_where_a_file_may_have_them() {
    let (mut p, picture, sound) = animated();
    let group = p.clip(picture).unwrap().group;
    for at in [TIMELINE_LIMIT - 2, TIMELINE_LIMIT - 1] {
        let key = Keyframe {
            at,
            value: 1.0,
            ease: Ease::Linear,
        };
        p.clip_mut(sound).unwrap().volume_keys.push(key);
    }
    assert!(p.set_speed(group, 10));
    assert_eq!(p.clip(sound).unwrap().volume_keys.len(), 3);
    saved(&p, |file| file).unwrap();
}

#[test]
fn another_camera_does_not_get_the_moving_colour_of_the_one_before() {
    let (mut p, picture, _) = animated();
    p.append(p.media[0].id);
    let other = p.tracks[0].clips[1].id;
    p.multicams = vec![vec![Angle {
        media: p.media[0].id,
        lead: 0,
        style: None,
    }]];
    // The other part gets one look, also when its own moved; the one it comes from keeps its keyframes.
    p.copy_look(picture, other);
    assert_eq!(p.grade_camera(picture), 1);
    assert_eq!(p.clip(picture).unwrap().look_keys.len(), 2);
    assert!(p.clip(other).unwrap().look_keys.is_empty());
    assert_eq!(p.grade_camera(picture), 0);
}
