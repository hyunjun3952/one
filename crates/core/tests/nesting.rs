//! Nested sequences: how deep they go, and what becomes of one that no clip uses.
mod common;
use common::*;
use one_core::{Angle, Generated, Project, Rate, TrackKind, Transition, TransitionKind, load, save};

fn nest_all(p: &mut Project) -> Option<u32> {
    let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
    p.nest(&clips)
}

fn sequences(p: &Project) -> usize {
    let nested = |m: &&one_core::Media| matches!(m.generated, Some(Generated::Sequence(_)));
    p.media.iter().filter(nested).count()
}

/// S1-2: past some depth the file could be written but never read again.
#[test]
fn nesting_stops_before_a_depth_that_no_file_can_hold() {
    let dir = Folder::new("deep");
    let (mut p, _) = film(5);
    let depth = (0..40).take_while(|_| nest_all(&mut p).is_some()).count();
    assert!((8..30).contains(&depth), "{depth}");
    assert_eq!(dir.round_trip(&p).unwrap(), p);
}

/// The same for sequences pasted into each other: refused with a reason, and the file that was there stays.
#[test]
fn a_project_nested_too_deep_is_not_written_over_a_good_one() {
    let dir = Folder::new("pasted");
    let path = dir.0.join("p.one");
    let (mut p, _) = film(5);
    save(&p, &path).unwrap();
    let good = load(&path).unwrap();
    for _ in 0..40 {
        let mut outer = Project::default();
        outer.media.push(one_core::Media {
            generated: Some(Generated::Sequence(Box::new(p.clone()))),
            ..p.media[0].clone()
        });
        p = outer;
    }
    assert!(save(&p, &path).is_err());
    assert_eq!(load(&path).unwrap(), good);
}

/// S1-6: a sequence nobody uses is gone, and its clips hold no file back.
#[test]
fn a_deleted_sequence_leaves_the_project_and_undo_brings_it_back() {
    let (mut p, _) = film(10);
    let group = nest_all(&mut p).unwrap();
    let before = p.clone();
    assert!(p.delete(&[group], false));
    assert_eq!(sequences(&p), 0);
    let file = p.media[0].clone();
    p.relink(file.id, "short.mkv".into(), 5 * S, file.video, 1).unwrap();
    assert_eq!(p.files_read().len(), 1);
    let mut history = one_core::History::default();
    history.record(before);
    assert!(history.undo(&mut p));
    assert_eq!(sequences(&p), 1);
}

#[test]
fn nesting_a_sequence_again_or_cutting_it_out_leaves_no_copy_behind() {
    let (mut p, _) = film(10);
    nest_all(&mut p).unwrap();
    nest_all(&mut p).unwrap();
    assert_eq!(sequences(&p), 1);
    assert!(p.remove_ranges(&[(0, 10 * S)]));
    assert_eq!(sequences(&p), 0);
    title(&mut p, 0, 2);
    assert!(p.remove_ranges(&[(0, 10 * S)]));
    assert_eq!(p.media.len(), 1, "the film alone");
}

/// S1-6: what older builds left in a file goes when it is opened.
#[test]
fn an_unused_sequence_in_a_file_is_dropped_when_it_is_opened() {
    let dir = Folder::new("orphan");
    let (mut p, _) = film(10);
    nest_all(&mut p).unwrap();
    for t in &mut p.tracks {
        t.clips.clear();
    }
    let opened = dir.round_trip(&p).unwrap();
    assert_eq!((sequences(&p), sequences(&opened)), (1, 0));
}

/// S1-7: a file used only inside a sequence is in use.
#[test]
fn a_file_used_only_inside_a_sequence_cannot_be_removed() {
    let (mut p, _) = film(10);
    let file = p.media[0].id;
    let spare = p.add_media("spare.mkv".into(), S, None, 1);
    nest_all(&mut p).unwrap();
    nest_all(&mut p).unwrap();
    assert!(p.media_in_use(file) && !p.media_in_use(spare));
    assert!(!p.remove_media(file) && p.remove_media(spare));
}

/// The sequence may list the same file under an id of its own.
#[test]
fn a_file_a_sequence_lists_under_another_id_is_in_use_too() {
    let (mut p, _) = film(10);
    let group = nest_all(&mut p).unwrap();
    let sequence = p.group(group).next().unwrap().media;
    let mut inner = p.open_sequence(sequence).unwrap();
    let inside = inner.add_media("extra.mkv".into(), S, None, 1);
    inner.append(inside).unwrap();
    p.set_sequence(sequence, inner);
    let outside = p.add_media("extra.mkv".into(), S, None, 1);
    assert_ne!(inside, outside);
    assert!(p.media_in_use(outside));
}

/// The deepest project that is written is one that is read.
#[test]
fn the_deepest_project_that_saves_opens_again() {
    let dir = Folder::new("deepest");
    let (mut p, _) = film(5);
    let style = one_core::Style {
        look: Default::default(),
        transform: Default::default(),
    };
    p.multicams = vec![vec![one_core::Angle {
        media: p.media[0].id,
        lead: 0,
        style: Some(Box::new(style)),
    }]];
    let mut saved = 0;
    loop {
        let mut outer = p.clone();
        outer.media[0].generated = Some(Generated::Sequence(Box::new(p)));
        p = outer;
        match save(&p, &dir.0.join("p.one")) {
            Ok(()) => assert!(load(&dir.0.join("p.one")).is_ok(), "{saved}"),
            Err(_) => break,
        }
        saved += 1;
    }
    assert!(saved > 20, "{saved}");
    // Every level has a picture and a sound: looked at in both, each would double the work of the one inside.
    assert!(p.cuts().len() < 200);
}

/// Two linked copies of one sequence clip come out as two sets of clips. A title in the sequence must not
/// end up as one text that both show, or typing in one would change the other.
#[test]
fn unnesting_linked_copies_gives_each_title_its_own_text() {
    let (mut p, _) = film(5);
    title(&mut p, 0, 2);
    let group = nest_all(&mut p).unwrap();
    let sequence = p.group(group).next().unwrap().media;
    let copy = p.overlay(sequence, 10 * S).unwrap();
    let pair: Vec<u32> = [group, copy].iter().flat_map(|&g| p.group(g).map(|c| c.id)).collect();
    assert!(p.link(&pair));
    assert!(p.unnest(group));
    let titles: Vec<u32> = p
        .clips()
        .filter(|c| p.title(c.media).is_some())
        .map(|c| c.media)
        .collect();
    assert_eq!(titles.len(), 2, "both copies have a title");
    assert_ne!(titles[0], titles[1], "the two titles are one text");
}

/// The sequence of the clips of `group`.
fn sequence_of(p: &Project, group: u32) -> u32 {
    p.group(group).next().unwrap().media
}

#[test]
fn a_picture_nested_with_a_hidden_one_below_is_still_seen() {
    let (mut p, _) = film(10);
    cover(&mut p, 0, 10);
    p.tracks[0].muted = true;
    nest_all(&mut p).unwrap();
    assert!(p.visible(S).is_some());
}

/// The files heard on the sound tracks, those inside sequences by what is heard in there.
fn heard(p: &Project) -> Vec<u32> {
    let clips = p.heard_tracks().flat_map(|(_, t)| &t.clips);
    clips
        .flat_map(|c| p.sequence(c.media).map_or_else(|| vec![c.media], heard))
        .collect()
}

#[test]
fn a_sound_silenced_by_a_solo_stays_silent_when_nested_and_unnested() {
    let (mut p, _) = film(10);
    let music = p.add_media("music.mp3".into(), 10 * S, None, 1);
    p.overlay(music, 0).unwrap();
    let voice = p.media[0].id;
    let sounds = p.tracks_of(TrackKind::Audio);
    p.tracks[sounds[0]].solo = true;
    assert_eq!(heard(&p), [voice]);
    let group = nest_all(&mut p).unwrap();
    assert_eq!(heard(&p), [voice]);
    let mut quiet = p.clone();
    assert!(p.unnest(group));
    assert_eq!(heard(&p), [voice]);
    // The music is only silenced: without the solo it is back.
    p.tracks.iter_mut().for_each(|t| t.solo = false);
    assert_eq!(heard(&p), [voice, music]);
    // With the solo off outside and on inside, the music is no louder than it was.
    quiet.tracks.iter_mut().for_each(|t| t.solo = false);
    assert_eq!(heard(&quiet), [voice]);
    assert!(quiet.unnest(group));
    assert_eq!(heard(&quiet), [voice]);
}

#[test]
fn a_dissolve_from_the_clip_before_survives_nesting_and_unnesting() {
    let (mut p, _) = film(10);
    p.split(4 * S, None);
    let right = p.tracks[0].clips[1].id;
    p.set_transition(
        right,
        Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: S,
        }),
    );
    let mixed = |p: &Project| p.layers(4 * S + S / 2).iter().map(|l| l.opacity).collect::<Vec<_>>();
    let before = mixed(&p);
    assert_eq!(before.len(), 2);
    let crossing: Vec<_> = p.tracks[1].clips.iter().map(|c| c.transition).collect();
    assert!(crossing[1].is_some());
    let group = p.nest(&[right]).unwrap();
    assert_eq!(mixed(&p), before);
    let inner = p.sequence(sequence_of(&p, group)).unwrap();
    assert!(inner.clips().all(|c| c.transition.is_none()), "not dissolved twice");
    let sounds = |p: &Project| p.tracks[1].clips.iter().map(|c| c.transition).collect::<Vec<_>>();
    assert_eq!(sounds(&p), crossing, "the nested sound crosses over in its place");
    assert!(p.unnest(group));
    assert_eq!((mixed(&p), sounds(&p)), (before, crossing));
}

#[test]
fn a_multicam_made_inside_a_sequence_comes_out_with_it() {
    let (mut p, _) = film(10);
    let group = nest_all(&mut p).unwrap();
    let sequence = sequence_of(&p, group);
    let mut inner = p.open_sequence(sequence).unwrap();
    let first = inner.media[0].id;
    let second = inner.add_media("second.mkv".into(), 10 * S, Some(video(1920, 1080)), 1);
    let angle = |media| Angle {
        media,
        lead: 0,
        style: None,
    };
    inner.multicams.push(vec![angle(first), angle(second)]);
    p.set_sequence(sequence, inner);
    // The same file, listed outside under an id of its own since.
    let outside = p.add_media("second.mkv".into(), 10 * S, Some(video(1920, 1080)), 1);
    assert!(p.unnest(group));
    assert!(p.switch_angle(3 * S, 1));
    assert_eq!(p.visible(4 * S).unwrap().media, outside);
    // Nested again and brought back, it is the same one.
    let made = p.multicams.clone();
    let group = nest_all(&mut p).unwrap();
    assert!(p.unnest(group));
    assert_eq!(p.multicams, made);
}

/// Two takes with two sounds each, and a transition into the second on the tracks that `crossed` says.
fn takes(crossed: [bool; 3]) -> Project {
    let mut p = Project::default();
    for name in ["a.mkv", "b.mkv"] {
        let media = p.add_media(name.into(), 10 * S, Some(video(1920, 1080)), 2);
        p.append(media).unwrap();
    }
    for (track, crossed) in p.tracks.iter_mut().zip(crossed) {
        track.clips[1].transition = crossed.then_some(Transition {
            kind: TransitionKind::Dissolve,
            duration: S,
        });
    }
    p
}

fn crossings(p: &Project) -> Vec<bool> {
    p.tracks
        .iter()
        .map(|t| t.clips.get(1).is_some_and(|c| c.transition.is_some()))
        .collect()
}

#[test]
fn nesting_does_not_cross_the_sound_under_a_transition_of_the_picture_alone() {
    // As in a project from before sounds crossed over.
    let mut p = takes([true, false, false]);
    let group = p.nest(&[p.tracks[0].clips[1].id]).unwrap();
    assert_eq!(crossings(&p)[..2], [true, false]);
    assert!(p.unnest(group));
    assert_eq!(crossings(&p), [true, false, false]);
}

#[test]
fn unnesting_crosses_every_sound_over_again() {
    let mut p = takes([true; 3]);
    let group = p.nest(&[p.tracks[0].clips[1].id]).unwrap();
    assert!(p.unnest(group));
    assert_eq!(crossings(&p), [true; 3]);
}

#[test]
fn the_cuts_of_a_sequence_with_another_frame_rate_come_out_on_frames() {
    let (mut p, _) = film(10);
    p.split(61 * p.rate.frame_time(1), None);
    let group = nest_all(&mut p).unwrap();
    p.set_format(p.size, Rate { num: 24, den: 1 });
    assert!(p.unnest(group));
    assert_eq!(p.clips().count(), 4);
    for t in &p.tracks {
        assert_eq!(t.clips[0].end(), t.clips[1].start);
        assert_eq!(t.clips[1].start, p.rate.snap(t.clips[1].start));
        assert_eq!(t.clips[1].start, t.clips[1].source_in, "the same is played at a moment");
    }
}

#[test]
fn a_dissolve_into_a_sequence_stays_when_the_sequence_gets_shorter() {
    let (mut p, _) = film(10);
    p.split(4 * S, None);
    let right = p.tracks[0].clips[1].id;
    let (kind, duration) = (TransitionKind::Dissolve, S);
    p.set_transition(right, Some(Transition { kind, duration }));
    let group = p.nest(&[right]).unwrap();
    let sequence = sequence_of(&p, group);
    let mut inner = p.open_sequence(sequence).unwrap();
    assert!(inner.remove_ranges(&[(3 * S, 4 * S)]));
    p.set_sequence(sequence, inner);
    for track in &p.tracks {
        assert_eq!(track.clips[1].duration, 5 * S);
        assert!(track.clips[1].transition.is_some());
    }
}
