//! A locked track: nothing on it is moved, trimmed, cut, deleted or put there by any edit.
use crate::tests::support::video_info;
use crate::{Clip, Edge, Project, SECOND, Time, Title, Track, TrackKind, Transform, Zoom};

/// A film of 10 s cut at 2 s and 6 s, its sound on A1 linked to it, and A1 locked.
fn locked_sound() -> Project {
    let mut p = Project::default();
    let m = p.add_media("a.mkv".into(), 20 * SECOND, video_info(640, 360), 1);
    p.append(m).unwrap();
    for c in [0, 1].map(|t| p.tracks[t].clips[0].id) {
        p.trim(c, Edge::End, 10 * SECOND);
    }
    p.split(2 * SECOND, None);
    p.split(6 * SECOND, None);
    p.tracks[1].locked = true;
    p
}

fn spans(t: &Track) -> Vec<(Time, Time)> {
    t.clips.iter().map(|c| (c.start / SECOND, c.end() / SECOND)).collect()
}

fn middle(p: &Project) -> Clip {
    p.tracks[0].clips[1].clone()
}

#[test]
fn edits_leave_the_linked_clips_of_a_locked_track_alone() {
    type Change = fn(&mut Project);
    let edits: [(&str, Change); 15] = [
        ("delete", |p| _ = p.delete(middle(p).group, false)),
        ("ripple delete", |p| _ = p.delete(middle(p).group, true)),
        ("split", |p| _ = p.split(4 * SECOND, None)),
        ("ripple trim", |p| _ = p.ripple_trim(4 * SECOND, Edge::Start)),
        ("silence removal", |p| _ = p.remove_ranges(&[(3 * SECOND, 4 * SECOND)])),
        ("move", |p| _ = p.move_group(middle(p).group, 20 * SECOND)),
        ("trim", |p| _ = p.trim(middle(p).id, Edge::End, 5 * SECOND)),
        ("roll", |p| _ = p.roll(middle(p).id, Edge::End, 5 * SECOND)),
        ("slip", |p| _ = p.slip(middle(p).id, SECOND)),
        ("slide", |p| _ = p.slide(middle(p).id, SECOND)),
        ("speed", |p| _ = p.set_speed(middle(p).group, 200)),
        ("unlink", |p| _ = p.unlink(middle(p).group)),
        ("link", |p| {
            let ids = [0, 1].map(|i| p.tracks[0].clips[i].id);
            p.link(&ids);
        }),
        ("nest", |p| _ = p.nest(&[middle(p).id])),
        ("shift", |p| _ = p.shift_track(middle(p).group, 1)),
    ];
    for (name, edit) in edits {
        let mut p = locked_sound();
        let before = p.tracks[1].clone();
        edit(&mut p);
        assert_eq!(p.tracks[1], before, "{name}");
    }
}

#[test]
fn the_unlocked_members_of_a_linked_group_are_still_edited() {
    let mut p = locked_sound();
    assert!(p.delete(middle(&p).group, true));
    assert_eq!(spans(&p.tracks[0]), [(0, 2), (2, 6)]);
    let mut p = locked_sound();
    assert!(p.remove_ranges(&[(3 * SECOND, 4 * SECOND)]));
    assert_eq!(spans(&p.tracks[0]), [(0, 2), (2, 3), (3, 5), (5, 9)]);
    let mut p = locked_sound();
    // The locked sound does not hold the picture back.
    assert_eq!(p.move_group(middle(&p).group, 20 * SECOND), 20 * SECOND);
    let mut p = locked_sound();
    assert!(p.set_speed(middle(&p).group, 200));
    assert_eq!(spans(&p.tracks[0]), [(0, 2), (2, 4), (4, 8)]);
}

#[test]
fn a_clip_on_a_locked_track_cannot_be_the_one_edited() {
    let mut p = locked_sound();
    let c = p.tracks[1].clips[1].clone();
    let before = p.clone();
    assert!(!p.delete(c.group, true) || p.tracks[1] == before.tracks[1]);
    p = before.clone();
    assert!(!p.trim(c.id, Edge::End, 5 * SECOND));
    assert!(!p.roll(c.id, Edge::End, 5 * SECOND));
    assert!(!p.slip(c.id, SECOND));
    assert!(!p.slide(c.id, SECOND));
    p.set_sound(c.id, 0.5, SECOND, SECOND);
    p.set_transform(
        c.id,
        Transform {
            scale: 2.0,
            ..Default::default()
        },
    );
    assert_eq!(p, before);
}

#[test]
fn settings_of_a_clip_on_a_locked_picture_track_stay() {
    let mut p = locked_sound();
    p.add_title(0, SECOND, Title::default()).unwrap();
    for t in &mut p.tracks {
        t.locked = true;
    }
    let before = p.clone();
    let c = middle(&p);
    assert!(!p.zoom(c.id, Zoom::SlowIn, 0));
    p.set_key(c.id, c.start, Transform::default());
    p.set_blend(c.id, crate::Blend::Screen);
    let title = p.tracks.last().unwrap().clips[0].media;
    p.set_title(
        title,
        Title {
            text: "x".into(),
            ..Default::default()
        },
    );
    assert_eq!(p, before);
}

#[test]
fn nothing_new_is_put_on_a_locked_track() {
    let base = || {
        let mut p = locked_sound();
        // Everything there is, locked, with room after the film.
        p.tracks[0].locked = true;
        let m = p.add_media("b.mkv".into(), 2 * SECOND, video_info(640, 360), 1);
        (p, m)
    };
    let kept = |p: &Project, before: &Project| assert_eq!(p.tracks[..2], before.tracks[..2]);
    let (before, m) = base();
    let mut p = before.clone();
    p.append(m).unwrap();
    kept(&p, &before);
    assert_eq!(p.group(p.tracks[2].clips[0].group).count(), 2);
    p = before.clone();
    p.overlay(m, 20 * SECOND).unwrap();
    kept(&p, &before);
    p = before.clone();
    let copied = p.copy_clips(&[p.tracks[0].clips[0].id]);
    assert_eq!(p.paste(&copied, 20 * SECOND).len(), 2);
    kept(&p, &before);
    p = before.clone();
    p.add_adjustment(20 * SECOND, SECOND).unwrap();
    kept(&p, &before);
    // Moving a layer up into a locked track.
    let mut p = locked_sound();
    let above = p.add_track(TrackKind::Video);
    p.tracks[above].locked = true;
    assert!(!p.shift_track(middle(&p).group, 1));
}

#[test]
fn a_pasted_copy_of_a_locked_title_does_not_change_it() {
    let mut p = Project::default();
    let id = p.add_title(0, SECOND, Title::default()).unwrap();
    p.tracks[0].locked = true;
    let before = p.tracks[0].clone();
    let copied = p.copy_clips(&[id]);
    let new = p.paste(&copied, 0);
    assert_eq!(p.tracks[0], before);
    assert_ne!(p.clip(new[0]).unwrap().media, before.clips[0].media);
}

#[test]
fn nesting_and_unnesting_keep_clear_of_locked_tracks() {
    let mut p = locked_sound();
    let before = p.tracks[1].clone();
    let group = p.nest(&[middle(&p).id]).unwrap();
    assert_eq!(p.tracks[1], before);
    assert!(p.unnest(group));
    assert_eq!(p.tracks[1], before);
    // A track locked inside a sequence comes out whole, and still locked.
    let mut p = locked_sound();
    p.tracks[1].locked = false;
    let group = p.nest(&[middle(&p).id]).unwrap();
    let media = p.group(group).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    inner.tracks[1].locked = true;
    p.set_sequence(media, inner);
    assert!(p.unnest(group));
    let out: Vec<_> = p.tracks.iter().filter(|t| t.locked).collect();
    assert_eq!(out.len(), 1);
    assert_eq!(spans(out[0]), [(2, 6)]);
}

#[test]
fn a_shorter_sequence_leaves_its_locked_clip_and_keeps_its_media() {
    let mut p = locked_sound();
    p.tracks[1].locked = false;
    let group = p.nest(&[middle(&p).id]).unwrap();
    let media = p.group(group).next().unwrap().media;
    for t in &mut p.tracks {
        t.locked = true;
    }
    let before = p.tracks.clone();
    let mut inner = p.open_sequence(media).unwrap();
    for t in &mut inner.tracks {
        t.clips.clear();
    }
    p.set_sequence(media, inner);
    assert_eq!(p.tracks, before);
    assert!(p.media(media).is_some());
}

#[test]
fn a_locked_track_is_not_cleaned_up_and_stays_locked_in_the_file() {
    let mut p = locked_sound();
    let empty = p.add_track(TrackKind::Audio);
    p.tracks[empty].locked = true;
    assert!(!p.remove_empty_tracks());

    let path = std::env::temp_dir().join(format!("one-lock-{}.json", std::process::id()));
    crate::save(&p, &path).unwrap();
    assert_eq!(crate::load(&path).unwrap(), p);
    // A file from before tracks could be locked.
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(
        json["version"].as_u64() >= Some(7),
        "an older build would drop the lock"
    );
    json["version"] = 6.into();
    for track in json["project"]["tracks"].as_array_mut().unwrap() {
        track.as_object_mut().unwrap().remove("locked");
    }
    std::fs::write(&path, json.to_string()).unwrap();
    assert!(crate::load(&path).unwrap().tracks.iter().all(|t| !t.locked));
    std::fs::remove_file(path).unwrap();
}

/// Two clips of one title can be in a file written by an older build. Giving each its own text again must
/// leave the one on a locked track alone rather than reach for a clip that no edit may change.
#[test]
fn a_cut_leaves_a_title_shared_with_a_locked_track_alone() {
    let mut p = Project::default();
    let clip = p.add_title(0, 4 * SECOND, Title::default()).unwrap();
    let mut locked = Track::new(TrackKind::Video);
    for (n, at) in [(500, 0), (502, 5 * SECOND)] {
        let mut copy = p.clip(clip).unwrap().clone();
        (copy.id, copy.group, copy.start) = (n, n + 1, at);
        locked.clips.push(copy);
    }
    locked.locked = true;
    p.tracks.push(locked);
    p.split(2 * SECOND, None);
    let on_lock = p.tracks[1].clips[0].clone();
    assert_eq!((on_lock.id, on_lock.start, on_lock.duration), (500, 0, 4 * SECOND));
}
