use super::*;
use crate::sample::cut_up;
use crate::{Project, SECOND};

#[test]
fn a_copy_of_a_project_shares_its_parts_until_one_is_changed() {
    let p: Project = cut_up("a.mp4".as_ref(), 1000, 2);
    let mut copy = p.clone();
    for (a, b) in p.tracks.iter().zip(&copy.tracks) {
        assert!(Shared::same(&a.clips, &b.clips));
    }
    assert!(Shared::same(&p.media, &copy.media));
    assert!(Shared::same(&p.subtitles, &copy.subtitles));
    // Trimming a clip of the first track copies that track's clips, and only them.
    copy.tracks[0].clips[3].duration = SECOND / 2;
    assert!(!Shared::same(&p.tracks[0].clips, &copy.tracks[0].clips));
    assert!(Shared::same(&p.tracks[1].clips, &copy.tracks[1].clips));
    assert_eq!(p.tracks[0].clips[3].duration, SECOND, "the original is as it was");
    assert_ne!(p, copy);
    // Equal values that are not shared still compare equal.
    copy.tracks[0].clips[3].duration = SECOND;
    assert_eq!(p, copy);
}

#[test]
fn a_shared_part_is_written_and_read_as_the_value_itself() {
    let list: Shared<Vec<u32>> = vec![1, 2, 3].into();
    let text = serde_json::to_string(&list).unwrap();
    assert_eq!(text, "[1,2,3]");
    let back: Shared<Vec<u32>> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, list);
    let mut walked = Vec::new();
    for n in &back {
        walked.push(*n);
    }
    assert_eq!(walked, [1, 2, 3]);
}

/// Trimming, slipping or changing one clip takes for writing only the tracks that hold what changes: the
/// others stay shared with the copy from before, and so cost nothing to keep for undo.
#[test]
fn an_edit_of_one_group_copies_only_the_tracks_it_changes() {
    let mut p: Project = cut_up("a.mp4".as_ref(), 300, 3);
    let clip = p.tracks[1].clips[5].clone();
    let only = |p: &Project, before: &Project, changed: &[usize]| {
        for (i, (a, b)) in p.tracks.iter().zip(&before.tracks).enumerate() {
            assert_eq!(!Shared::same(&a.clips, &b.clips), changed.contains(&i), "track {i}");
        }
    };
    let before = p.clone();
    assert!(p.trim(clip.id, crate::Edge::End, clip.end() - SECOND / 4));
    only(&p, &before, &[1]);
    let before = p.clone();
    p.set_sound(clip.id, 0.5, 0, 0);
    only(&p, &before, &[1]);
    // A picture and its sound: the first track and the sound track.
    let linked = p.tracks[0].clips[5].clone();
    let before = p.clone();
    assert!(p.trim(linked.id, crate::Edge::Start, linked.start + SECOND / 4));
    only(&p, &before, &[0, 3]);
    let before = p.clone();
    assert!(p.slip(linked.id, SECOND / 10));
    only(&p, &before, &[0, 3]);
}
