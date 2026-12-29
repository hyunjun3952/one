//! What an edit does not change stays shared with the copies kept for undo, and a drag stays quick on a long film.
mod common;
use common::*;
use one_core::sample::cut_up;
use one_core::{Project, Shared, Time, TrackKind};

/// S1-14: only the tracks that change are copied.
#[test]
fn an_edit_copies_only_the_tracks_it_changes() {
    type Edit = fn(&mut Project);
    let edits: [(&str, Edit); 4] = [
        ("delete", |p| _ = p.delete(&[p.tracks[3].clips[0].group], false)),
        ("ripple delete", |p| _ = p.delete(&[p.tracks[3].clips[0].group], true)),
        ("move", |p| _ = p.move_group(p.tracks[3].clips[0].group, 40 * S)),
        ("cut past the others", |p| _ = p.remove_ranges(&[(35 * S, 36 * S)])),
    ];
    for (name, edit) in edits {
        // Three full tracks of 20 s and a short clip on one of its own at 34 s.
        let mut p = cut_up("a.mp4".as_ref(), 40, 2);
        let media = p.media[0].id;
        let track = p.add_track(TrackKind::Video);
        let mut clip = p.tracks[0].clips[0].clone();
        (clip.id, clip.group, clip.start, clip.duration) = (9000, 9000, 34 * S, 2 * S);
        assert_eq!(clip.media, media);
        p.tracks[track].clips.push(clip);
        say(&mut p, &[1, 2]);
        let before = p.clone();
        edit(&mut p);
        for i in 0..3 {
            assert!(
                Shared::same(&p.tracks[i].clips, &before.tracks[i].clips),
                "{name}, track {i}"
            );
        }
        assert!(!Shared::same(&p.tracks[3].clips, &before.tracks[3].clips), "{name}");
        assert!(Shared::same(&p.subtitles, &before.subtitles), "{name}, subtitles");
        assert!(Shared::same(&p.markers, &before.markers), "{name}, markers");
    }
}

/// Where the group could go, by trying every place next to every clip.
fn walked(p: &Project, group: u32, delta: Time) -> Time {
    let pairs: Vec<_> = (p.tracks.iter())
        .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
        .filter(|(_, c)| c.group == group)
        .collect();
    let others = |t: &one_core::Track| -> Vec<(Time, Time)> {
        let others = t.clips.iter().filter(|o| o.group != group);
        others.map(|o| (o.start, o.end())).collect()
    };
    let mut places = vec![delta];
    for (t, c) in &pairs {
        places.push(-c.start);
        places.extend(others(t).iter().flat_map(|o| [o.0 - c.end(), o.1 - c.start]));
    }
    let fits = |d: Time| {
        pairs
            .iter()
            .all(|(t, c)| c.start + d >= 0 && others(t).iter().all(|o| c.end() + d <= o.0 || c.start + d >= o.1))
    };
    places.sort_by_key(|d| (d - delta).abs());
    places.into_iter().find(|&d| fits(d)).unwrap_or(0)
}

/// S1-15: the nearest free place, found from the clips in the way, is the one a walk over all of them finds.
#[test]
fn a_dragged_group_lands_in_the_nearest_free_place() {
    let mut p = cut_up("a.mp4".as_ref(), 60, 2);
    // Gaps of several lengths, some too short.
    for (i, t) in p.tracks.iter_mut().enumerate() {
        t.clips.retain(|c| (c.start / S * 7 + i as i64) % 5 > 1);
        for c in &mut t.clips {
            c.duration -= (c.start / S % 3) * S / 4;
        }
    }
    let groups: Vec<u32> = p.tracks[0].clips.iter().map(|c| c.group).collect();
    let pair = [p.tracks[0].clips[3].id, p.tracks[1].clips[5].id];
    p.link(&pair);
    for &group in &groups {
        for quarter in -130..130 {
            let delta = quarter * S / 4 + 1;
            let want = walked(&p, group, delta);
            let got = p.clone().move_group(group, delta);
            // Of two equally near either will do.
            assert_eq!(
                (got - delta).abs(),
                (want - delta).abs(),
                "group {group} by {delta}: {got}, {want}"
            );
            let mut moved = p.clone();
            moved.move_group(group, delta);
            for t in &moved.tracks {
                assert!(t.clips.windows(2).all(|w| w[0].end() <= w[1].start) && t.clips[0].start >= 0);
            }
        }
    }
}

/// S1-15: a track without a gap is passed once. Trying each place against each clip takes minutes here.
#[test]
fn a_clip_dragged_over_a_long_track_without_a_gap_goes_to_its_end() {
    let mut p = cut_up("a.mp4".as_ref(), 50_000, 1);
    let end = p.duration();
    let mut clip = p.tracks[0].clips[0].clone();
    (clip.id, clip.group, clip.start) = (900_000, 900_000, end + 10 * S);
    p.tracks[0].clips.push(clip);
    let to = end * 3 / 4 + S / 3;
    let moved = p.move_group(900_000, to - (end + 10 * S));
    assert_eq!(moved, -10 * S);
}
