use crate::*;

const S: Time = SECOND;

/// Two 10 s recordings, each with picture and two audio streams.
fn project() -> (Project, u32, u32) {
    let mut p = Project::default();
    let info = Some(VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    });
    let a = p.add_media("a.mkv".into(), 10 * S, info.clone(), 2);
    let b = p.add_media("b.mkv".into(), 10 * S, info, 2);
    let (a, b) = (p.append(a).unwrap(), p.append(b).unwrap());
    (p, a, b)
}

fn spans(p: &Project, track: usize) -> Vec<(i64, i64)> {
    p.tracks[track]
        .clips
        .iter()
        .map(|c| (c.start / S, c.end() / S))
        .collect()
}

#[test]
fn frames_round_trip_at_ntsc_rate() {
    let r = Rate { num: 60000, den: 1001 };
    for n in [0, 1, 59, 60, 12345, 215_784] {
        assert_eq!(r.frame_at(r.frame_time(n)), n);
        assert_eq!(r.frame_at(r.frame_time(n + 1) - 1), n);
    }
}

#[test]
fn append_puts_each_audio_stream_on_its_own_track() {
    let (p, ..) = project();
    assert_eq!(p.tracks.len(), 3);
    for t in 0..3 {
        assert_eq!(spans(&p, t), [(0, 10), (10, 20)]);
    }
    assert_eq!(p.tracks[2].clips[0].stream, 1);
}

#[test]
fn split_cuts_all_tracks_and_keeps_source_position() {
    let (mut p, a, _) = project();
    assert!(p.split(4 * S, None));
    for t in 0..3 {
        assert_eq!(spans(&p, t), [(0, 4), (4, 10), (10, 20)]);
        assert_eq!(p.tracks[t].clips[1].source_in, 4 * S);
    }
    let right = p.tracks[0].clips[1].group;
    assert_ne!(right, a);
    assert_eq!(p.group(right).count(), 3, "the right halves stay linked");
    assert!(!p.split(4 * S, None), "nothing to cut on an edge");
}

#[test]
fn ripple_delete_closes_the_gap_and_plain_delete_keeps_it() {
    let (mut p, a, _) = project();
    let mut keep = p.clone();
    assert!(p.delete(a, true));
    assert_eq!(spans(&p, 0), [(0, 10)]);
    assert!(keep.delete(a, false));
    assert_eq!(spans(&keep, 0), [(10, 20)]);
}

#[test]
fn ripple_never_desyncs_or_overlaps() {
    let (mut p, a, _) = project();
    // A music track: one long clip over both recordings, then one after it.
    let m = p.add_media("music.mp3".into(), 100 * S, None, 1);
    let long = Clip {
        id: 900,
        media: m,
        stream: 0,
        group: 901,
        start: 0,
        source_in: 0,
        duration: 15 * S,
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
    };
    let late = Clip {
        id: 902,
        group: 903,
        start: 18 * S,
        duration: S,
        ..long.clone()
    };
    p.tracks.push(Track {
        kind: TrackKind::Audio,
        muted: false,
        clips: vec![long, late],
    });
    p.delete(a, true);
    // The late music clip can only move 3 s before hitting the long one, so everything moves 3 s.
    assert_eq!(spans(&p, 0), [(7, 17)]);
    assert_eq!(spans(&p, 3), [(0, 15), (15, 16)]);
}

#[test]
fn move_stops_next_to_an_obstacle() {
    let (mut p, a, b) = project();
    assert_eq!(p.move_group(b, 5 * S), 5 * S);
    assert_eq!(spans(&p, 1), [(0, 10), (15, 25)]);
    // Dragging the first onto the second lands next to it instead.
    p.move_group(a, 8 * S);
    assert_eq!(spans(&p, 0), [(5, 15), (15, 25)]);
    assert_eq!(p.move_group(a, -100 * S), -5 * S, "not before zero");
}

#[test]
fn trim_is_limited_by_source_and_neighbours() {
    let (mut p, ..) = project();
    let first = p.tracks[0].clips[0].id;
    assert!(!p.trim(first, Edge::End, 14 * S), "neighbour in the way");
    assert!(p.trim(first, Edge::End, 6 * S));
    assert!(p.trim(first, Edge::Start, 2 * S));
    for t in 0..3 {
        assert_eq!(spans(&p, t), [(2, 6), (10, 20)]);
        assert_eq!(p.tracks[t].clips[0].source_in, 2 * S);
    }
    assert!(p.trim(first, Edge::End, 100 * S));
    assert_eq!(spans(&p, 0)[0], (2, 10), "stops at the neighbour");
}

#[test]
fn fades_scale_gain() {
    let (mut p, ..) = project();
    let id = p.tracks[1].clips[0].id;
    p.set_sound(id, 0.5, 2 * S, 2 * S);
    let c = p.clip(id).unwrap();
    assert_eq!(
        (c.gain(0), c.gain(S), c.gain(5 * S), c.gain(9 * S)),
        (0.0, 0.25, 0.5, 0.25)
    );
}

#[test]
fn undo_redo() {
    let (mut p, a, _) = project();
    let mut h = History::default();
    let original = p.clone();
    h.record(p.clone());
    p.delete(a, true);
    let deleted = p.clone();
    assert!(h.undo(&mut p));
    assert_eq!(p, original);
    assert!(h.redo(&mut p));
    assert_eq!(p, deleted);
}

#[test]
fn save_load_and_reject_damage() {
    let (p, ..) = project();
    let dir = std::env::temp_dir().join(format!("one-core-test-{}", std::process::id()));
    let path = dir.join("p.one.json");
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);
    let mut broken = p.clone();
    broken.tracks[0].clips[1].start = S; // overlaps the first clip
    save(&broken, &path).unwrap();
    assert!(load(&path).is_err());
    std::fs::write(&path, b"{").unwrap();
    assert!(load(&path).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_first_video_sets_the_format_even_after_music() {
    let mut p = Project::default();
    let music = p.add_media("music.mp3".into(), 100 * S, None, 1);
    p.append(music);
    let info = VideoInfo {
        width: 2560,
        height: 1440,
        rate: Rate { num: 30, den: 1 },
    };
    let video = p.add_media("a.mp4".into(), 10 * S, Some(info), 1);
    p.append(video);
    assert_eq!((p.size, p.rate), ((2560, 1440), Rate { num: 30, den: 1 }));
}

#[test]
fn media_search_ignores_case_and_matches_the_file_name_only() {
    let mut p = Project::default();
    for path in [
        "/rec/Boss Fight.mkv",
        "/rec/intro.mp4",
        "/boss/outro.mp4",
        "/rec/보스전.mkv",
    ] {
        p.add_media(path.into(), S, None, 1);
    }
    let found = |q: &str| p.search_media(q).map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(found("boss"), [1]);
    assert_eq!(found("보스"), [4]);
    assert_eq!(found("  "), [1, 2, 3, 4]);
}
