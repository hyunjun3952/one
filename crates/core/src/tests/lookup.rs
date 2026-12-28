//! Finding clips by time with a binary search gives what a walk over every clip gives.
use crate::sample::cut_up;
use crate::{Clip, Project, SECOND, Time, Track, TrackKind};

#[test]
fn a_file_spelled_in_another_case_is_the_same_on_windows_only() {
    let same = |a: &str, b: &str| crate::same_path(a.as_ref(), b.as_ref());
    assert!(same("C:/Rec/a.mkv", "C:/Rec/a.mkv") && !same("a.mkv", "b.mkv"));
    assert_eq!(same("C:/Rec/A.mkv", "C:/rec/a.MKV"), cfg!(windows));
    let mut p = Project::default();
    let ids = ["Rec/A.mkv", "rec/a.mkv"].map(|f| p.add_media(f.into(), SECOND, None, 1));
    assert_eq!(ids[0] == ids[1], cfg!(windows));
}

/// A track with gaps: clips at 0..1, 1..3, 5..6 and 6.5..9 seconds.
fn gappy() -> Track {
    let mut p = cut_up("a.mp4".as_ref(), 4, 1);
    let mut track = p.tracks.remove(0);
    let spans = [(0, 2), (2, 6), (10, 12), (13, 18)];
    for (c, (from, to)) in track.clips.iter_mut().zip(spans) {
        (c.start, c.duration) = (from * SECOND / 2, (to - from) * SECOND / 2);
    }
    track
}

fn walked(track: &Track, t: Time) -> Option<u32> {
    track.clips.iter().find(|c| c.contains(t)).map(|c| c.id)
}

fn overlapping(track: &Track, from: Time, to: Time) -> Vec<u32> {
    track
        .clips
        .iter()
        .filter(|c| c.start < to && c.end() > from)
        .map(|c| c.id)
        .collect()
}

fn ids(clips: &[Clip]) -> Vec<u32> {
    clips.iter().map(|c| c.id).collect()
}

#[test]
fn the_clip_at_a_time_is_found_at_every_edge_and_in_every_gap() {
    let track = gappy();
    let half = SECOND / 2;
    for t in (-2..20).flat_map(|n| [n * half - 1, n * half, n * half + 1]) {
        assert_eq!(track.clip_at(t).map(|c| c.id), walked(&track, t), "at {t}");
        assert_eq!(
            track.index_at(t).map(|i| track.clips[i].id),
            walked(&track, t),
            "at {t}"
        );
    }
    assert_eq!(Track::new(TrackKind::Video).clip_at(0), None);
}

#[test]
fn the_clips_in_a_stretch_are_those_that_overlap_it() {
    let track = gappy();
    let half = SECOND / 2;
    for from in (-2..20).map(|n| n * half) {
        for to in (from..20 * half).step_by(half as usize / 2) {
            assert_eq!(
                ids(track.between(from, to)),
                overlapping(&track, from, to),
                "{from}..{to}"
            );
        }
    }
    assert!(Track::new(TrackKind::Audio).between(0, SECOND).is_empty());
}

#[test]
fn the_cuts_in_a_stretch_are_the_cuts_of_the_whole_that_fall_in_it() {
    let mut p: Project = cut_up("a.mp4".as_ref(), 40, 3);
    // A gap, and a nested sequence of seconds 8..11 of the first track, so that the ends of lone clips and the
    // cuts inside count too.
    p.tracks[1].clips.retain(|c| c.start != 4 * SECOND);
    let inner: Vec<u32> = p.tracks[0].clips[8..11].iter().map(|c| c.id).collect();
    p.nest(&inner).unwrap();
    assert!(p.cuts().len() > 20);
    let all = p.cuts();
    for (from, to) in [
        (0, SECOND),
        (SECOND / 2, 7 * SECOND),
        (4 * SECOND, 4 * SECOND + 1),
        (20 * SECOND, 40 * SECOND),
    ] {
        let mut want: Vec<Time> = all.iter().copied().filter(|&c| c > from && c <= to).collect();
        want.sort_unstable();
        want.dedup();
        let mut got = p.cuts_between(from, to);
        got.sort_unstable();
        got.dedup();
        assert_eq!(got, want, "{from}..{to}");
    }
}

/// Snapping looks only near the point, and finds what a look at every edge and marker finds.
#[test]
fn snapping_finds_the_nearest_edge_or_marker_as_a_walk_over_all_of_them_does() {
    let mut p: Project = cut_up("a.mp4".as_ref(), 30, 2);
    p.tracks[1].clips.retain(|c| c.start != 4 * SECOND);
    p.toggle_marker(9 * SECOND + SECOND / 3);
    let walked = |t: Time, within: Time, skip: &[u32], extra: &[Time]| {
        p.clips()
            .filter(|c| !skip.contains(&c.group))
            .flat_map(|c| [c.start, c.end()])
            .chain(extra.iter().copied())
            .chain(p.markers.iter().map(|m| m.at))
            .chain([0])
            .filter(|x| (x - t).abs() <= within)
            .min_by_key(|x| (x - t).abs())
            .unwrap_or(t)
    };
    let group = [p.tracks[0].clips[3].group];
    for t in (-4..80).map(|n| n * SECOND / 4 + 7) {
        for within in [0, SECOND / 10, SECOND / 3, 2 * SECOND] {
            for (skip, extra) in [(&[][..], &[][..]), (&group[..], &[t + 5][..])] {
                assert_eq!(
                    p.snap(t, within, skip, extra),
                    walked(t, within, skip, extra),
                    "{t} {within}"
                );
            }
        }
    }
}

/// The gap at a time, found from the clips and cues next to it, is the one a walk over all of them finds.
#[test]
fn the_gap_at_a_time_is_found_from_its_neighbours_alone() {
    let mut p: Project = cut_up("a.mp4".as_ref(), 40, 2);
    p.tracks[0]
        .clips
        .retain(|c| c.start < 6 * SECOND || c.start >= 9 * SECOND);
    p.tracks[1]
        .clips
        .retain(|c| c.start < 5 * SECOND || c.start >= 10 * SECOND);
    p.tracks[2]
        .clips
        .retain(|c| c.start < 6 * SECOND || c.start >= 9 * SECOND);
    let cue = crate::Cue {
        start: 7 * SECOND,
        duration: SECOND / 2,
        text: "a".into(),
        words: Vec::new(),
        style: Default::default(),
    };
    p.subtitles = vec![cue].into();
    let walked = |p: &Project, t: Time| {
        let clips = p.tracks.iter().filter(|x| !x.locked).flat_map(|x| &x.clips);
        let taken = clips
            .map(|c| (c.start, c.end()))
            .chain(p.subtitles.iter().map(|c| (c.start, c.end())));
        let (mut from, mut to) = (0, None);
        for (start, end) in taken {
            if end <= t {
                from = from.max(end);
            } else if start > t {
                to = Some(to.map_or(start, |x: Time| x.min(start)));
            } else {
                return None;
            }
        }
        to.filter(|_| t >= 0).map(|to| (from, to))
    };
    for locked in [false, true] {
        p.tracks[1].locked = locked;
        for t in (-4..100).map(|n| n * SECOND / 8) {
            assert_eq!(p.gap_at(t), walked(&p, t), "at {t}, locked {locked}");
        }
    }
}
