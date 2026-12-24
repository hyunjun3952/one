//! Nested sequences: how deep they go, and what becomes of one that no clip uses.
mod common;
use common::*;
use one_core::{Generated, Project, load, save};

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
    assert!(p.delete(group, false));
    assert_eq!(sequences(&p), 0);
    let file = p.media[0].clone();
    p.relink(file.id, "short.mkv".into(), 5 * S, file.video, 1).unwrap();
    assert_eq!(p.files_read().len(), 1);
    let mut history = one_core::History::default();
    history.record(before.clone());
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
