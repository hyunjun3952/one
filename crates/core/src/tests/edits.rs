use crate::ripple::Ripple;
use crate::tests::support::{marker_times, video_info};
use crate::*;

const S: Time = SECOND;

/// Two 10 s recordings, each with picture and two audio streams.
fn project() -> (Project, u32, u32) {
    let mut p = Project::default();
    let info = Some(video_info(1920, 1080));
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

/// The project cut at 2 s and 6 s, and the picture clip in the middle.
fn in_three() -> (Project, u32) {
    let (mut p, ..) = project();
    p.split(2 * S, None);
    p.split(6 * S, None);
    let middle = p.tracks[0].clips[1].id;
    (p, middle)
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
    assert!(p.delete(&[a], true));
    assert_eq!(spans(&p, 0), [(0, 10)]);
    assert!(keep.delete(&[a], false));
    assert_eq!(spans(&keep, 0), [(10, 20)]);
}

#[test]
fn ripple_never_desyncs_or_overlaps() {
    let (mut p, a, _) = project();
    // A music track: one long clip over both recordings, then one after it.
    let m = p.add_media("music.mp3".into(), 100 * S, None, 1);
    let long = Clip {
        ramp: None,
        enter: Default::default(),
        blend: Default::default(),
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
        transform: Transform::default(),
        speed: NORMAL,
        transition: None,
        keep_pitch: false,
        keys: Vec::new(),
        stabilized: false,
        opacity: 1.0,
        opacity_keys: Vec::new(),
        volume_keys: Vec::new(),
        look_keys: Vec::new(),
        look: Default::default(),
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
        solo: false,
        locked: false,
        mix: Default::default(),
        clips: vec![long, late].into(),
    });
    p.delete(&[a], true);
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
fn a_quiet_clip_is_raised_by_up_to_20_db() {
    let (mut p, ..) = project();
    let id = p.tracks[1].clips[0].id;
    p.set_sound(id, 8.0, 0, 0);
    assert_eq!(p.clip(id).unwrap().volume, 8.0);
    p.set_sound(id, 50.0, 0, 0);
    assert_eq!(p.clip(id).unwrap().volume, 10.0);
}

#[test]
fn undo_redo() {
    let (mut p, a, _) = project();
    let mut h = History::default();
    let original = p.clone();
    h.record(p.clone());
    p.delete(&[a], true);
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
    let mut broken = p;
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

#[test]
fn unlink_frees_every_clip_and_link_joins_them_again() {
    let (mut p, a, _) = project();
    assert!(p.unlink(&[a]));
    let ids: Vec<u32> = p.tracks.iter().map(|t| t.clips[0].id).collect();
    let groups: std::collections::HashSet<u32> = p.tracks.iter().map(|t| t.clips[0].group).collect();
    assert_eq!(groups.len(), 3);
    assert!(p.link(&ids));
    assert_eq!(p.group(p.tracks[0].clips[0].group).count(), 3);
    assert!(!p.link(&ids), "already one group");
}

#[test]
fn roll_moves_the_cut_and_keeps_the_length() {
    let (mut p, ..) = project();
    p.split(4 * S, None);
    let right = p.tracks[0].clips[1].id;
    assert!(p.roll(right, Edge::Start, 6 * S));
    for t in 0..3 {
        assert_eq!(spans(&p, t), [(0, 6), (6, 10), (10, 20)]);
        assert_eq!(p.tracks[t].clips[1].source_in, 6 * S);
    }
    // Between two recordings: the left one has no more source, the right one none before its start.
    let b = p.tracks[0].clips[2].id;
    assert!(!p.roll(b, Edge::Start, 12 * S));
    assert!(!p.roll(b, Edge::Start, 8 * S));
}

#[test]
fn roll_leaves_a_linked_sound_without_a_neighbour_as_it_is() {
    let (mut p, ..) = project();
    p.split(4 * S, None);
    p.tracks[2].clips.remove(0);
    let right = p.tracks[0].clips[1].id;
    assert!(p.roll(right, Edge::Start, 6 * S));
    for t in 0..2 {
        assert_eq!(spans(&p, t), [(0, 6), (6, 10), (10, 20)]);
    }
    assert_eq!(spans(&p, 2), [(4, 10), (10, 20)]);
}

#[test]
fn slip_changes_what_is_shown_but_not_where() {
    let (mut p, middle) = in_three();
    assert!(p.slip(middle, 100 * S));
    for t in 0..3 {
        assert_eq!(spans(&p, t)[1], (2, 6));
        assert_eq!(p.tracks[t].clips[1].source_in, 6 * S);
    }
    assert!(p.slip(middle, -100 * S));
    assert_eq!(p.tracks[0].clips[1].source_in, 0);
    assert!(!p.slip(middle, -S));
}

#[test]
fn slide_moves_a_clip_and_trims_its_neighbours() {
    let (mut p, middle) = in_three();
    assert!(p.slide(middle, S));
    for t in 0..3 {
        assert_eq!(spans(&p, t), [(0, 3), (3, 7), (7, 10), (10, 20)]);
        assert_eq!(p.tracks[t].clips[1].source_in, 2 * S);
        assert_eq!(p.tracks[t].clips[2].source_in, 7 * S);
    }
}

#[test]
fn ripple_trim_cuts_from_the_playhead_to_the_nearest_cut() {
    let (mut p, ..) = project();
    assert_eq!(p.ripple_trim(3 * S, Edge::Start), Some(0));
    assert_eq!(spans(&p, 0), [(0, 7), (7, 17)]);
    assert_eq!(p.tracks[0].clips[0].source_in, 3 * S);
    assert_eq!(p.ripple_trim(5 * S, Edge::End), Some(5 * S));
    assert_eq!(spans(&p, 0), [(0, 5), (5, 15)]);
    assert_eq!(p.tracks[2].clips[1].start, 5 * S);
}

#[test]
fn markers_stay_sorted_toggle_and_follow_ripple_deletes() {
    let (mut p, a, _) = project();
    p.toggle_marker(15 * S);
    p.toggle_marker(5 * S);
    p.toggle_marker(12 * S);
    p.toggle_marker(12 * S);
    assert_eq!(marker_times(&p), [5 * S, 15 * S]);
    p.delete(&[a], true);
    assert_eq!(marker_times(&p), [5 * S], "the one inside goes, the later one moves");
}

#[test]
fn overlay_uses_a_free_track_above() {
    let (mut p, a, _) = project();
    let media = p.tracks[0].clips[0].media;
    let g = p.overlay(media, S).unwrap();
    assert_ne!(g, a);
    let videos: Vec<_> = p.tracks.iter().filter(|t| t.kind == TrackKind::Video).collect();
    assert_eq!(videos.len(), 2);
    assert_eq!(videos[1].clips[0].start, S);
    assert_eq!(p.layers(2 * S).len(), 2);
    assert!(p.layers(2 * S)[0].clip.group == a, "bottom first");
    assert_eq!(p.group(g).count(), 3);
    assert_eq!(p.clips().count(), 9);
}

#[test]
fn shift_track_moves_a_picture_up_and_down() {
    let (mut p, a, _) = project();
    assert!(p.shift_track(&[a], 1));
    assert_eq!(p.tracks.iter().filter(|t| t.kind == TrackKind::Video).count(), 2);
    assert!(p.shift_track(&[a], -1));
    assert!(!p.shift_track(&[a], -1), "nothing below V1");
    assert_eq!(spans(&p, 0), [(0, 10), (10, 20)]);
}

#[test]
fn tracks_stay_until_removed_and_v1_always_stays() {
    let (mut p, a, _) = project();
    let v2 = p.add_track(TrackKind::Video);
    p.add_track(TrackKind::Audio);
    assert!(p.shift_track(&[a], 1));
    assert_eq!(p.tracks[v2].clips.len(), 1);
    assert!(p.shift_track(&[a], -1));
    // The emptied V2 is not dropped behind the user's back.
    assert_eq!(p.tracks_of(TrackKind::Video).len(), 2);
    assert!(p.remove_empty_tracks());
    assert_eq!(p.tracks_of(TrackKind::Video).len(), 1);
    assert_eq!(p.tracks_of(TrackKind::Audio).len(), 2, "the used sound tracks stay");
    assert!(!p.remove_empty_tracks());
    let mut empty = Project::default();
    assert!(!empty.remove_empty_tracks(), "V1 stays when empty");
}

#[test]
fn an_empty_track_with_settings_is_not_thrown_away() {
    let (mut p, ..) = project();
    let tuned = p.add_track(TrackKind::Audio);
    p.tracks[tuned].mix.volume = 0.5;
    let muted = p.add_track(TrackKind::Audio);
    p.tracks[muted].muted = true;
    let soloed = p.add_track(TrackKind::Audio);
    p.tracks[soloed].solo = true;
    p.add_track(TrackKind::Audio);
    assert!(p.remove_empty_tracks());
    assert_eq!(
        p.tracks_of(TrackKind::Audio).len(),
        2 + 3,
        "only the plain empty one went"
    );
    assert!(!p.remove_empty_tracks());
}

/// A 10 s recording and one whose sound begins 2 s before its picture, at 10 s: a J-cut.
fn early_sound() -> (Project, u32, u32) {
    let mut p = Project::default();
    let info = Some(video_info(1920, 1080));
    let a = p.add_media("a.mkv".into(), 10 * S, info.clone(), 1);
    let b = p.add_media("b.mkv".into(), 30 * S, info, 1);
    let a = p.append(a).unwrap();
    let b = p.append_range(b, 5 * S, 25 * S).unwrap();
    p.unlink(&[a]);
    p.unlink(&[b]);
    let sound = p.tracks[1].clips[1].id;
    p.roll(sound, Edge::Start, 8 * S);
    for n in 0..2 {
        let linked = [p.tracks[0].clips[n].id, p.tracks[1].clips[n].id];
        assert!(p.link(&linked));
    }
    assert_eq!(
        (spans(&p, 0), spans(&p, 1)),
        (vec![(0, 10), (10, 30)], vec![(0, 8), (8, 30)])
    );
    let (a, b) = (p.tracks[0].clips[0].group, p.tracks[0].clips[1].group);
    (p, a, b)
}

#[test]
fn a_ripple_delete_moves_a_sound_that_begins_before_its_picture() {
    let (mut p, a, _) = early_sound();
    p.set_cues(vec![Cue {
        start: 12 * S,
        duration: S,
        text: "words".into(),
        words: Vec::new(),
        style: Default::default(),
    }]);
    assert!(p.delete(&[a], true));
    assert_eq!((spans(&p, 0), spans(&p, 1)), (vec![(2, 22)], vec![(0, 22)]));
    assert_eq!(p.subtitles[0].start, 4 * S, "the words stay with the picture");
}

#[test]
fn a_ripple_delete_leaves_a_linked_sound_that_has_no_room() {
    let (mut p, _, b) = early_sound();
    let c = p.append(p.media[0].id).unwrap();
    p.unlink(&[c]);
    // Sound under the whole of `b`, linked to the picture after it.
    let (picture, sound) = (p.tracks[0].clips[2].id, p.tracks[1].clips[1].id);
    assert!(p.unlink(&[b]));
    assert!(p.link(&[picture, sound]));
    let b = p.tracks[0].clips[1].group;
    p.trim(sound, Edge::End, 31 * S);
    let before = p.tracks[1].clips.clone();
    assert!(p.delete(&[b], true));
    assert_eq!(spans(&p, 0), [(0, 10), (30, 40)]);
    assert_eq!(p.tracks[1].clips, before);
}

#[test]
fn a_faster_or_slower_clip_keeps_later_picture_and_sound_together() {
    for speed in [50, 200] {
        let (mut p, a, _) = early_sound();
        assert!(p.set_speed(a, speed));
        let (picture, sound) = (&p.tracks[0].clips[1], &p.tracks[1].clips[1]);
        assert_eq!(picture.start - sound.start, 2 * S, "at {speed}%");
    }
}

/// How far the sources of a group, which are of one recording, are apart where two play at once, at most.
fn drift(p: &Project, group: u32) -> Time {
    let clips: Vec<&Clip> = p.open_group(group).collect();
    let mut most = None;
    for (n, a) in clips.iter().enumerate() {
        for b in &clips[n + 1..] {
            let (from, to) = (a.start.max(b.start), a.end().min(b.end()));
            for t in (0..100).map(|i| from + (to - from) / 100 * i).filter(|_| from < to) {
                most = most.max(Some((a.source_at(t - a.start) - b.source_at(t - b.start)).abs()));
            }
        }
    }
    most.unwrap()
}

/// The J-cut alone, its sound at 8 s and its picture at 10 s, with nothing before it.
fn early_sound_alone() -> (Project, u32) {
    let (mut p, a, b) = early_sound();
    assert!(p.delete(&[a], false));
    (p, b)
}

#[test]
fn a_new_speed_scales_how_much_earlier_the_sound_begins() {
    for (speed, picture, sound) in [
        (200, (9, 19), (8, 19)),
        (50, (12, 52), (8, 52)),
        (-100, (8, 28), (8, 30)),
        (-200, (8, 18), (8, 19)),
    ] {
        let (mut p, b) = early_sound_alone();
        let before = p.clone();
        assert!(p.set_speed(b, speed));
        assert_eq!((spans(&p, 0), spans(&p, 1)), (vec![picture], vec![sound]), "{speed}%");
        assert_eq!(drift(&p, b), 0, "{speed}%");
        assert!(p.set_speed(b, 100));
        assert_eq!(p, before, "{speed}% and back");
    }
}

#[test]
fn a_speed_that_puts_a_picture_between_frames_keeps_it_in_sync() {
    let (mut p, b) = early_sound_alone();
    let picture = p.tracks[0].clips[0].id;
    assert!(p.trim(picture, Edge::Start, 10 * S + p.rate.frame_time(1)));
    for speed in [200, 100, 300, -70, 130, 100] {
        assert!(p.set_speed(b, speed));
        assert!(drift(&p, b) <= 16, "{speed}%: {}", drift(&p, b));
        assert!(p.clips().all(|c| p.rate.snap(c.start) == c.start));
    }
}

#[test]
fn a_ramp_is_one_line_over_a_picture_and_its_earlier_sound() {
    let (mut p, b) = early_sound_alone();
    assert!(p.set_ramp(b, 100, 300));
    let (picture, sound) = (&p.tracks[0].clips[0], &p.tracks[1].clips[0]);
    assert_eq!(
        (sound.start, sound.speed, sound.ramp),
        (8 * S, NORMAL, Some(3 * NORMAL))
    );
    assert!(picture.start > 9 * S && picture.start < 10 * S);
    assert!((130..=132).contains(&percent(picture.speed)));
    assert_eq!(picture.end(), sound.end());
    assert!(drift(&p, b) <= 1000, "{}", drift(&p, b));
    assert_eq!(p.group_speed(picture), (100, Some(300)));
    assert!(!p.set_ramp(b, 100, 300), "nothing to change");
    assert!(p.set_speed(b, 100));
    let near = |t: Time, to: Time| (t - to).abs() <= S / 10;
    assert!(near(p.tracks[0].clips[0].start, 10 * S) && near(p.tracks[1].clips[0].end(), 30 * S));
    assert!(drift(&p, b) <= p.rate.frame_time(1));
}

/// A camera of 20 s and a microphone of 22 s, linked, both from 0, or as many times longer.
fn camera_and_longer_mic(times: Time) -> (Project, u32) {
    let mut p = Project::default();
    let camera = p.add_media("camera.mkv".into(), 20 * S * times, Some(video_info(1920, 1080)), 0);
    let mic = p.add_media("mic.wav".into(), 22 * S * times, None, 1);
    p.overlay(camera, 0).unwrap();
    p.overlay(mic, 0).unwrap();
    let ids: Vec<u32> = p.clips().map(|c| c.id).collect();
    assert!(p.link(&ids));
    let group = p.clip(ids[0]).unwrap().group;
    (p, group)
}

#[test]
fn a_ramp_is_one_line_over_a_camera_and_a_longer_microphone() {
    for (times, from, to) in [(1, 100, 300), (1, 300, 100), (60, 100, 110), (60, 50, 200)] {
        let (mut p, group) = camera_and_longer_mic(times);
        let frame = p.rate.frame_time(1);
        assert!(p.set_ramp(group, from, to));
        assert!(drift(&p, group) <= S / 100_000, "{from} to {to}: {}", drift(&p, group));
        assert!(p.open_group(group).all(|c| p.group_speed(c) == (from, Some(to))));
        assert_eq!(p.open_group(group).count(), 2, "{from} to {to}");
        assert!(p.set_speed(group, 100));
        assert!(drift(&p, group) <= 16, "{from} to {to} and back: {}", drift(&p, group));
        assert!((p.duration() - 22 * S * times).abs() <= 2 * frame);
    }
}

#[test]
fn a_second_ramp_leaves_no_gap_or_jump_in_a_cut_sound_and_stays_in_the_file() {
    let speeds = [100, 200, 50, 300, 20, 400, 800, 133];
    // How many frames later the picture begins, or earlier it ends, than its sound.
    for (edge, by) in [(Edge::Start, 1), (Edge::Start, 30), (Edge::End, 1), (Edge::End, 95)] {
        let mut p = Project::default();
        let film = p.add_media("a.mkv".into(), 20 * S, Some(video_info(1920, 1080)), 1);
        let group = p.append(film).unwrap();
        p.append(film).unwrap();
        let [picture, sound] = [0, 1].map(|n| p.tracks[n].clips[0].id);
        assert!(p.unlink(&[group]));
        let by = p.rate.frame_time(by);
        let to = if edge == Edge::Start { by } else { 20 * S - by };
        assert!(p.trim(picture, edge, to) && p.link(&[picture, sound]));
        let group = p.clip(picture).unwrap().group;
        for (n, &from) in speeds.iter().enumerate() {
            for (m, &again) in speeds.iter().enumerate() {
                let mut p = p.clone();
                p.set_ramp(group, from, speeds[(n + 3) % 8]);
                p.set_ramp(group, again, speeds[(m + 5) % 8]);
                p.set_speed(group, speeds[(n + m) % 8]);
                let what = format!("{edge:?} {from} {again}");
                for track in &p.tracks {
                    let clips: Vec<&Clip> = track.clips.iter().filter(|c| c.group == group).collect();
                    for [a, b] in clips.array_windows() {
                        assert_eq!(a.end(), b.start, "{what}");
                        assert!((a.source_at(a.duration) - b.source_at(0)).abs() <= 2, "{what}");
                    }
                    for c in clips {
                        let spare = sped(p.rate.frame_time(1), c.speed.max(c.ramp.unwrap_or(0)));
                        assert!(c.source_in + c.source_len() <= 20 * S + spare, "{what}");
                    }
                }
            }
        }
    }
}

/// The sound ends before the cut that the edit is at, its picture after it, and a third linked clip follows.
#[test]
fn a_sound_that_ends_before_the_edit_moves_with_its_picture() {
    for (speed, room) in [(200, true), (50, true), (50, false)] {
        let mut p = Project::default();
        let film = p.add_media("a.mkv".into(), 10 * S, Some(video_info(1920, 1080)), 1);
        let group = p.overlay(film, 2 * S).unwrap();
        let ids: Vec<u32> = p.group(group).map(|c| c.id).collect();
        assert!(p.unlink(&[group]) && p.trim(ids[1], Edge::End, 9 * S));
        let end = p.add_media("end.wav".into(), 2 * S, None, 1);
        let third = p.overlay(end, 11 * S).unwrap();
        let third = p.group(third).next().unwrap().id;
        assert!(p.link(&[ids[0], ids[1], third]));
        // Ends where the third one begins, on a track of its own.
        let effect = p.add_media("effect.wav".into(), S, None, 1);
        let effect = p.overlay(effect, 10 * S).unwrap();
        if !room {
            // Right after the sound, where it stays.
            let after = p.add_media("after.wav".into(), S, None, 1);
            let after = p.overlay(after, 20 * S).unwrap();
            let (from, to) = (p.group(after).next().unwrap().id, p.track_index(ids[1]).unwrap());
            let i = p.track_index(from).unwrap();
            let mut c = p.tracks[i].clips.pop().unwrap();
            c.start = 9 * S;
            p.insert(to, c);
        }
        let before: Vec<Time> = [ids[0], ids[1], third].map(|id| p.clip(id).unwrap().start).to_vec();
        assert!(p.set_speed(effect, speed));
        let moved: Vec<Time> = [ids[0], ids[1], third].map(|id| p.clip(id).unwrap().start).to_vec();
        let by: Vec<Time> = moved.iter().zip(&before).map(|(a, b)| a - b).collect();
        let grow = if speed == 50 { S } else { -S / 2 };
        assert_eq!(by, [grow, if room { grow } else { 0 }, grow], "{speed}% {room}");
        assert!(
            p.tracks
                .iter()
                .all(|t| t.clips.array_windows().all(|[a, b]| a.end() <= b.start))
        );
    }
}

/// Whole frames at a high speed are many frames of the recording, which show once the clip is slow again.
#[test]
fn clips_turned_round_after_a_high_speed_stay_in_sync_and_in_the_file() {
    let speeds = [&[-20, -800, 10][..], &[-800, -100], &[800, -100]];
    // How many frames later the picture begins, and earlier it ends, than its sound.
    for (late, early) in (0..100).map(|n| (n / 10, n % 10)).filter(|&n| n != (0, 0)) {
        let mut p = Project::default();
        // 597 frames, which no high speed divides.
        let length = p.rate.frame_time(597);
        let film = p.add_media("a.mkv".into(), length, Some(video_info(1920, 1080)), 1);
        let group = p.append(film).unwrap();
        let [picture, sound] = [0, 1].map(|n| p.tracks[n].clips[0].id);
        let frame = p.rate.frame_time(1);
        assert!(p.unlink(&[group]));
        p.trim(picture, Edge::Start, late * frame);
        p.trim(picture, Edge::End, length - early * frame);
        assert!(p.link(&[picture, sound]));
        let group = p.clip(picture).unwrap().group;
        for speeds in speeds {
            let mut p = p.clone();
            for &speed in speeds {
                assert!(p.set_speed(group, speed));
                let what = format!("{late} {early} {speeds:?} {speed}");
                assert!(drift(&p, group) <= 1000, "{what}: {}", drift(&p, group));
                for c in p.open_group(group) {
                    let past = c.source_in + c.source_len() - length;
                    assert!(past <= sped(frame, c.speed.abs()), "{what}: {past}");
                }
            }
        }
    }
}

/// Linked clips move together when they play together, in a chain too, and else stay where they are.
#[test]
fn an_edit_moves_all_that_plays_with_a_later_linked_clip_and_nothing_else() {
    for (last, moves) in [(9, true), (13, false)] {
        let mut p = Project::default();
        let mut lay = |name: &str, at: Time, length: Time| {
            let media = p.add_media(name.into(), length * S, None, 1);
            let group = p.overlay(media, at * S).unwrap();
            p.group(group).next().unwrap().id
        };
        // The edit ends at 10 s. The second plays with the first, the third with the second, the last with the third.
        let chain = [lay("a", 2, 3), lay("b", 4, 4), lay("c", 7, 5)];
        let effect = lay("effect", 8, 2);
        let after = lay("after", last + 2, 4);
        let ids = [chain[0], chain[1], chain[2], after];
        assert!(p.link(&ids));
        let starts = |p: &Project| ids.map(|id| p.clip(id).unwrap().start);
        let before = starts(&p);
        assert!(p.set_speed(p.clip(effect).unwrap().group, 200));
        let by = if moves { S } else { 0 };
        let want = [before[0] - by, before[1] - by, before[2] - by, before[3] - S];
        assert_eq!(starts(&p), want, "{last}");
    }
}

#[test]
fn a_faster_clip_with_a_longer_sound_leaves_no_gap_after_it() {
    let mut p = Project::default();
    let film = p.add_media("a.mkv".into(), 10 * S, Some(video_info(1920, 1080)), 1);
    let group = p.append(film).unwrap();
    p.append(film).unwrap();
    let [picture, sound] = [0, 1].map(|n| p.tracks[n].clips[0].id);
    assert!(p.unlink(&[group]) && p.trim(picture, Edge::End, 6 * S) && p.link(&[picture, sound]));
    p.toggle_marker(5 * S);
    p.toggle_marker(8 * S);
    assert!(p.set_speed(p.clip(picture).unwrap().group, 200));
    assert_eq!(spans(&p, 0), [(0, 3), (5, 15)]);
    assert_eq!(spans(&p, 1), [(0, 5), (5, 15)]);
    assert_eq!(marker_times(&p), [5 * S / 2, 4 * S]);
}

#[test]
fn a_short_steep_ramp_is_one_line_over_clips_that_end_apart() {
    let mut p = Project::default();
    let film = p.add_media("a.mkv".into(), 10 * S, Some(video_info(1920, 1080)), 1);
    let group = p.append(film).unwrap();
    p.set_format(p.size, Rate { num: 24, den: 1 });
    let [picture, sound] = [0, 1].map(|n| p.tracks[n].clips[0].id);
    assert!(p.unlink(&[group]) && p.trim(sound, Edge::End, 39 * S / 4) && p.link(&[picture, sound]));
    let group = p.clip(picture).unwrap().group;
    assert!(p.set_ramp(group, 800, 400));
    assert!(p.open_group(group).all(|c| p.group_speed(c) == (800, Some(400))));
}

#[test]
fn a_clip_between_two_linked_ones_moves_with_the_later_one() {
    // The sound from 5 s to 12 s is cut out, and an effect of 2 s is there from 9 s.
    for (speed, between, second) in [(50, (21, 23), 24), (200, (3, 5), 6)] {
        let (mut p, group) = camera_and_longer_mic(1);
        let mic = p.open_group(group).max_by_key(|c| c.end()).unwrap().id;
        let track = p.track_index(mic).unwrap();
        assert!(p.unlink(&[group]));
        p.split(5 * S, Some(p.clip(mic).unwrap().group));
        p.split(12 * S, Some(p.tracks[track].clips[1].group));
        let effect = p.add_media("effect.wav".into(), 2 * S, None, 1);
        let (id, clips) = (p.id(), &mut p.tracks[track].clips);
        clips[1] = Clip::new(id, effect, 0, id, 9 * S, 2 * S);
        let ids: Vec<u32> = p.clips().map(|c| c.id).filter(|&c| c != id).collect();
        assert!(p.link(&ids));
        let camera = p.clips().find(|c| c.media == p.media[0].id).unwrap().clone();
        assert!(p.set_speed(camera.group, speed));
        let sound = spans(&p, track);
        assert_eq!((sound[1], sound[2].0), (between, second), "{speed}%");
        let (camera, sound) = (p.clip(camera.id).unwrap(), &p.tracks[track].clips[2]);
        assert_eq!(camera.source_at(sound.start - camera.start), sound.source_at(0));
    }
}

#[test]
fn members_in_step_stay_so_beside_a_frozen_one_or_one_at_another_speed() {
    for other in [0, 400] {
        let (mut p, b) = early_sound_alone();
        let a = p.overlay(p.media[0].id, 0).unwrap();
        assert!(p.set_speed(a, other));
        let ids: Vec<u32> = [a, b].iter().flat_map(|&g| p.group(g).map(|c| c.id)).collect();
        assert!(p.link(&ids));
        let [picture, sound] = [0, 1].map(|n| p.tracks[n].clips.last().unwrap().id);
        let group = p.clip(picture).unwrap().group;
        assert!(p.set_speed(group, 200));
        let [picture, sound] = [picture, sound].map(|id| p.clip(id).unwrap());
        assert_eq!(picture.start - sound.start, S, "beside {other}%");
        assert_eq!(picture.source_at(0), sound.source_at(S), "beside {other}%");
        assert_eq!(p.group_speed(picture), (200, None));
    }
}

#[test]
fn a_faster_group_waits_for_the_clip_before_its_picture() {
    let (mut p, _, b) = early_sound();
    let c = p.append(p.media[0].id).unwrap();
    p.set_cues(vec![Cue {
        start: 20 * S,
        duration: S,
        text: "words".into(),
        words: Vec::new(),
        style: Default::default(),
    }]);
    assert!(p.set_speed(b, 200));
    assert_eq!(spans(&p, 0), [(0, 10), (10, 20), (20, 30)]);
    assert_eq!(spans(&p, 1), [(0, 8), (9, 20), (20, 30)]);
    assert_eq!((drift(&p, b), drift(&p, c)), (0, 0));
    assert_eq!(
        p.subtitles[0].start,
        15 * S,
        "the words keep their place in the picture"
    );
}

#[test]
fn a_cut_before_the_picture_links_it_to_the_right_half_of_its_sound() {
    let (mut p, _, b) = early_sound();
    assert!(p.split(9 * S, None));
    let right = p.tracks[1].clips[2].group;
    assert_ne!(right, b);
    assert_eq!(p.tracks[0].clips.last().unwrap().group, right);
    assert_eq!(p.group(b).count(), 1, "only the sound before the cut");
}

#[test]
fn relink_takes_the_same_file_after_a_change_of_rate() {
    let mut p = Project::default();
    let info = Some(video_info(1920, 1080));
    let length = p.rate.frame_time(602);
    let id = p.add_media("a.mkv".into(), length, info.clone(), 1);
    p.append(id).unwrap();
    p.set_format((1920, 1080), Rate { num: 24, den: 1 });
    let clip = &p.tracks[0].clips[0];
    assert!(clip.source_len() > length, "the cut moved to a frame past the end");
    assert!(p.relink(id, "short.mkv".into(), length - S, info.clone(), 1).is_err());
    p.relink(id, "moved.mkv".into(), length, info, 1).unwrap();
}

#[test]
fn relink_needs_a_file_that_covers_the_clips() {
    let (mut p, ..) = project();
    let id = p.media[0].id;
    let info = p.media[0].video.clone();
    assert!(p.relink(id, "short.mkv".into(), 5 * S, info.clone(), 2).is_err());
    assert!(p.relink(id, "mono.mkv".into(), 10 * S, info.clone(), 1).is_err());
    assert!(p.relink(id, "sound.wav".into(), 10 * S, None, 2).is_err());
    p.relink(id, "moved.mkv".into(), 10 * S, info, 2).unwrap();
    assert_eq!(p.media[0].path.to_str(), Some("moved.mkv"));
}

/// A file imported again inside a nested sequence has an id of its own there. Relinking by id alone would
/// leave that copy pointing at the file that moved away.
#[test]
fn a_relink_follows_the_same_file_imported_inside_a_nested_sequence() {
    let (mut p, _, other) = project();
    let info = Some(video_info(1920, 1080));
    // Only b.mkv goes inside, so a.mkv imported in there is new to that project and gets an id of its own.
    let picked: Vec<u32> = p.clips().filter(|c| c.group == other).map(|c| c.id).collect();
    let nested = p.nest(&picked).unwrap();
    let inside = p.clips().find(|c| c.group == nested).unwrap().media;
    let mut inner = p.open_sequence(inside).unwrap();
    let again = inner.add_media("a.mkv".into(), 10 * S, info.clone(), 2);
    inner.append(again).unwrap();
    let outer = p.media.iter().find(|m| m.path.to_str() == Some("a.mkv")).unwrap().id;
    assert_ne!(again, outer);
    assert!(p.set_sequence(inside, inner));
    p.relink(outer, "moved/a.mkv".into(), 10 * S, info, 2).unwrap();
    let mut paths: Vec<String> = Vec::new();
    collect_paths(&p, &mut paths);
    assert!(
        paths.iter().all(|path| path != "a.mkv"),
        "a.mkv was left behind: {paths:?}"
    );
}

fn collect_paths(p: &Project, out: &mut Vec<String>) {
    for m in &p.media {
        match &m.generated {
            Some(Generated::Sequence(inner)) => collect_paths(inner, out),
            _ => out.push(m.path.to_string_lossy().into_owned()),
        }
    }
}

#[test]
fn version_one_files_still_open() {
    let dir = std::env::temp_dir().join(format!("one-core-v1-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.one.json");
    std::fs::write(
        &path,
        r#"{"version":1,"project":{"media":[{"id":1,"path":"a.mp4","duration":705600000,"video":null,"audio_streams":1}],
        "tracks":[{"kind":"Audio","muted":false,"clips":[{"id":3,"media":1,"stream":0,"group":2,"start":0,"source_in":0,
        "duration":705600000,"volume":1.0,"fade_in":0,"fade_out":0}]}],"rate":{"num":60,"den":1},"size":[1920,1080],"next_id":4}}"#,
    )
    .unwrap();
    let p = load(&path).unwrap();
    assert_eq!(p.clip(3).unwrap().transform, Transform::default());
    assert!(p.markers.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A recording that ends between two frames, as one does after the frame rate of the project was changed.
fn off_grid() -> (Project, u32) {
    let mut p = Project::default();
    let id = p.add_media("a.wav".into(), 10 * S + S / 200, None, 1);
    p.append(id);
    p.tracks[1].clips[0].duration = 10 * S + S / 200;
    (p, id)
}

fn no_overlap(p: &Project) -> bool {
    p.tracks
        .iter()
        .all(|t| t.clips.windows(2).all(|w| w[0].end() <= w[1].start))
}

#[test]
fn append_never_overlaps_an_end_between_frames() {
    let (mut p, id) = off_grid();
    p.append(id);
    assert!(no_overlap(&p));
}

#[test]
fn ripple_trim_up_to_an_off_grid_cut_keeps_what_is_after_it() {
    let (mut p, id) = off_grid();
    let cut = p.duration();
    p.overlay(id, 5 * S);
    assert_eq!(p.ripple_trim(8 * S, Edge::End), Some(8 * S));
    assert!(no_overlap(&p));
    let tail = &p.tracks[2].clips[1];
    assert_eq!(
        (tail.start, tail.source_in),
        (8 * S, cut - 5 * S),
        "only the removed stretch goes"
    );
}

#[test]
fn slide_stops_on_a_frame() {
    let mut p = Project::default();
    let id = p.add_media("a.wav".into(), 10 * S + S / 200, None, 1);
    p.append(id);
    p.split(2 * S, None);
    p.split(4 * S, None);
    let first = p.tracks[1].clips[0].id;
    // The first has 0.505 s of source left to give, which is not a whole number of frames.
    let middle = p.tracks[1].clips[1].id;
    assert!(p.slip(first, 15 * S / 2));
    assert!(p.slide(middle, S));
    assert_eq!(p.tracks[1].clips[1].start, 5 * S / 2);
}

#[test]
fn an_overlay_avoids_muted_tracks() {
    let (mut p, ..) = project();
    let media = p.media[0].id;
    p.overlay(media, 30 * S);
    let top = p.tracks.iter().rposition(|t| t.kind == TrackKind::Video).unwrap();
    p.tracks[top].muted = true;
    let g = p.overlay(media, S).unwrap();
    assert!(p.layers(2 * S).iter().any(|c| c.clip.group == g));
    assert!(
        p.tracks
            .iter()
            .filter(|t| t.muted)
            .all(|t| t.clips.iter().all(|c| c.group != g))
    );
}

#[test]
fn load_rejects_ids_and_rates_that_would_break_later_edits() {
    let dir = std::env::temp_dir().join(format!("one-core-bad-{}", std::process::id()));
    let path = dir.join("p.one.json");
    let (p, ..) = project();
    let rejected = |bad: &Project| {
        save(bad, &path).unwrap();
        load(&path).is_err()
    };
    let mut bad = p.clone();
    bad.tracks[0].clips[0].group = 9999;
    assert!(rejected(&bad), "a group id a later edit would hand out again");
    for rate in [
        Rate {
            num: 1,
            den: 4_000_000_000,
        },
        Rate {
            num: u32::MAX,
            den: u32::MAX,
        },
    ] {
        let mut bad = p.clone();
        bad.rate = rate;
        assert!(rejected(&bad), "{rate:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_speed_leaves_a_linked_title_alone() {
    let mut p = Project::default();
    let media = p.add_media("a.mp4".into(), 10 * S, None, 1);
    let sound = p.append(media).unwrap();
    let title = p.add_title(0, 3 * S, Title::default());
    let clip = p.group(sound).next().unwrap().id;
    assert!(p.link(&[clip, title]));
    let group = p.clip(title).unwrap().group;
    assert!(p.set_speed(group, 200));
    let title = p.clip(title).unwrap();
    assert_eq!((title.speed, title.duration), (0, 3 * S));
    assert_eq!(p.clip(clip).unwrap().duration, 5 * S);
}

#[test]
fn two_subtitles_of_one_moment_are_both_kept() {
    let mut p = Project::default();
    let cue = |text: &str| Cue {
        start: S,
        duration: S,
        text: text.to_owned(),
        words: Vec::new(),
        style: Default::default(),
    };
    p.set_cues(vec![cue("안녕"), cue("Hello")]);
    assert_eq!(p.subtitles.len(), 1);
    assert_eq!(p.subtitles[0].text, "안녕\nHello");
}

#[test]
fn an_srt_blank_line_with_spaces_still_separates_entries() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\na\n  \n2\n00:00:03,000 --> 00:00:04,000\nb\n";
    let cues = srt::parse(text).unwrap();
    assert_eq!(cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

#[test]
fn a_soloed_sound_stays_heard_when_nested() {
    let (mut p, ..) = project();
    // Not the first sound track, which the nested sound would take by default.
    p.tracks[2].solo = true;
    let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
    let group = p.nest(&clips).unwrap();
    let outer = p
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio && t.clips.iter().any(|c| c.group == group));
    assert!(outer.unwrap().solo);
}

#[test]
fn moving_up_stops_at_the_track_limit() {
    let (mut p, ..) = project();
    let group = p.tracks[0].clips[0].group;
    for _ in 0..40 {
        p.shift_track(&[group], 1);
    }
    assert_eq!(p.tracks_of(TrackKind::Video).len(), MAX_TRACKS);
}

#[test]
fn a_range_is_appended_from_the_middle_of_its_source() {
    let (mut p, ..) = project();
    let a = p.media[0].id;
    let group = p.append_range(a, 2 * S, 5 * S).unwrap();
    let got: Vec<_> = p
        .group(group)
        .map(|c| (c.start / S, c.duration / S, c.source_in / S))
        .collect();
    assert_eq!(got, [(20, 3, 2); 3], "picture and both sounds");
}

#[test]
fn a_range_inserted_mid_clip_pushes_the_rest_on_and_stays_in_sync() {
    let (mut p, ..) = project();
    let a = p.media[0].id;
    let group = p.insert_range(a, S, 3 * S, 4 * S).unwrap();
    for t in 0..3 {
        assert_eq!(spans(&p, t), [(0, 4), (4, 6), (6, 12), (12, 22)]);
        assert_eq!(p.tracks[t].clips[1].group, group);
        assert_eq!(p.tracks[t].clips[1].source_in, S);
    }
}

#[test]
fn a_range_stays_inside_its_file_and_an_empty_one_is_refused() {
    let (mut p, ..) = project();
    let a = p.media[0].id;
    let before = p.clone();
    assert_eq!(p.insert_range(a, 5 * S, 5 * S, 0), None);
    assert_eq!(p, before, "refused, nothing is cut");
    let group = p.append_range(a, 8 * S, 30 * S).unwrap();
    assert_eq!(p.group(group).next().unwrap().duration, 2 * S);
}

#[test]
fn a_source_holds_the_one_file_whole() {
    let (p, ..) = project();
    let a = p.media[0].id;
    let source = p.source(a).unwrap();
    assert_eq!((source.media.len(), source.duration()), (1, 10 * S));
    assert_eq!(source.media[0].id, a, "proxies are found by the same id");
    assert_eq!((source.size, source.rate), ((1920, 1080), Rate { num: 60, den: 1 }));
    assert_eq!(p.source(999), None);
}

#[test]
fn a_drag_written_in_place_matches_one_made_from_a_fresh_copy() {
    let (mut before, middle) = in_three();
    // Gaps on both sides, so that a move can also pass the neighbours and come back.
    let ids: Vec<u32> = before.tracks[0].clips.iter().map(|c| c.id).collect();
    before.move_group(before.clip(ids[2]).unwrap().group, 40 * S);
    before.move_group(before.clip(ids[1]).unwrap().group, 20 * S);
    let group = before.clip(middle).unwrap().group;
    let start = in_three().0.clip(middle).unwrap().start;
    type Plan<'a> = Box<dyn Fn(&Project, Time) -> ClipEdits + 'a>;
    let plans: [(&str, Plan); 4] = [
        ("move", Box::new(|p, d| p.moved(&[group], d, None).1)),
        ("roll", Box::new(|p, d| p.rolled(middle, Edge::Start, start + d))),
        ("slip", Box::new(|p, d| p.slipped(middle, d))),
        ("slide", Box::new(|p, d| p.slid(middle, d))),
    ];
    for (name, plan) in plans {
        // A roll needs a neighbour that touches: with the gaps it plans nothing.
        let before = if name == "roll" { in_three().0 } else { before.clone() };
        let mut live = before.clone();
        let mut changed = false;
        for d in [S, 45 * S, -22 * S, 0, 30 * S, -S, 0] {
            let mut fresh = before.clone();
            fresh.place(plan(&before, d));
            live.place(plan(&before, d));
            assert!(live == fresh, "{name} by {}", d / S);
            changed |= live != before;
        }
        assert!(changed, "{name} never did anything");
        assert!(live == before, "{name} back where it began");
    }
}

#[test]
fn a_clip_between_two_members_is_cut_at_both_ends_by_a_slide() {
    let (mut p, _) = in_three();
    let [a, last] = [p.tracks[0].clips[0].id, p.tracks[0].clips[2].id];
    p.clip_mut(last).unwrap().group = p.clip(a).unwrap().group;
    assert!(p.slide(a, S));
    assert_eq!(spans(&p, 0), [(1, 3), (3, 7), (7, 11), (11, 20)]);
    assert_eq!(p.tracks[0].clips[1].source_in, 3 * S);
}

#[test]
fn several_groups_move_as_one_past_what_is_in_the_way() {
    // Three clips end to end: the first two are moved over the last.
    let mut p = Project::default();
    let m = p.add_media("a.wav".into(), 2 * S, None, 1);
    let groups: Vec<u32> = (0..3).map(|_| p.append(m).unwrap()).collect();
    let starts = |p: &Project| -> Vec<i64> { groups.iter().map(|&g| p.group(g).next().unwrap().start).collect() };
    let (used, edits) = p.moved(&groups[..2], 5 * S, None);
    p.place(edits);
    assert_eq!((used, starts(&p)), (6 * S, vec![6 * S, 8 * S, 4 * S]));
    // Onto each other's old places, which are free once both are gone, and no further than the start.
    let (used, edits) = p.moved(&groups[..2], -7 * S, None);
    p.place(edits);
    assert_eq!((used, starts(&p)), (-6 * S, vec![0, 2 * S, 4 * S]));
}

#[test]
fn a_clip_goes_on_another_track_of_its_kind_and_what_is_linked_to_it_stays() {
    let (mut p, a, _) = project();
    let above = p.add_track(TrackKind::Video);
    let picture = p.tracks[0].clips[0].id;
    let onto = |p: &mut Project, clip, track, delta| {
        let edits = p.moved(&[a], delta, Some((clip, track))).1;
        p.place(edits);
    };
    onto(&mut p, picture, above, 0);
    assert_eq!((spans(&p, above), spans(&p, 0)), (vec![(0, 10)], vec![(10, 20)]));
    assert_eq!(spans(&p, 1), [(0, 10), (10, 20)]);
    // Both sounds of the group would go down by one: there is no track for the second.
    let sound = p.tracks[1].clips[0].id;
    let before = p.clone();
    onto(&mut p, sound, 2, 0);
    assert_eq!(p, before);
    let below = p.add_track(TrackKind::Audio);
    onto(&mut p, sound, 2, 30 * S);
    assert_eq!((spans(&p, 1), spans(&p, 2)), (vec![(10, 20)], vec![(10, 20), (30, 40)]));
    assert_eq!(spans(&p, below), [(30, 40)]);
}

#[test]
fn a_clip_does_not_go_on_a_locked_track_and_goes_beside_what_is_on_the_other() {
    let mut p = Project::default();
    let m = p.add_media("a.mp4".into(), 4 * S, Some(video_info(1920, 1080)), 0);
    let (a, b) = (p.append(m).unwrap(), p.append(m).unwrap());
    let above = p.add_track(TrackKind::Video);
    let [first, second] = [0, 1].map(|i| p.tracks[0].clips[i].id);
    p.tracks[above].locked = true;
    let (_, edits) = p.moved(&[a], 0, Some((first, above)));
    assert!(!p.place(edits));
    p.tracks[above].locked = false;
    let (_, edits) = p.moved(&[a], 0, Some((first, above)));
    p.place(edits);
    // Over it at 1 s there is no room: right after it is nearer than before it.
    let (_, edits) = p.moved(&[b], -S, Some((second, above)));
    p.place(edits);
    assert_eq!((spans(&p, 0), spans(&p, above)), (vec![], vec![(0, 4), (4, 8)]));
}

#[test]
fn an_edge_dragged_to_the_end_of_its_footage_stays_on_a_frame() {
    // Files rarely end with a whole frame.
    let mut p = Project::default();
    let m = p.add_media(
        "a.mp4".into(),
        10 * SECOND + SECOND / 200,
        Some(video_info(640, 360)),
        1,
    );
    p.append(m).unwrap();
    let id = p.tracks[0].clips[0].id;
    p.trim(id, Edge::End, 20 * SECOND);
    let end = p.duration();
    assert_eq!(end, 10 * SECOND);
    // A source put in at the end, where the playhead stops, cuts no sliver off the clip.
    p.insert_range(m, 0, SECOND, p.rate.snap(end)).unwrap();
    assert_eq!(p.tracks[0].clips.len(), 2);

    // A cut rolled to the end of the footage before it, and to the start of that after it.
    let mut p = Project::default();
    let m = p.add_media(
        "a.mp4".into(),
        10 * SECOND + SECOND / 200,
        Some(video_info(640, 360)),
        0,
    );
    p.append_range(m, 0, 9 * SECOND);
    p.append_range(m, SECOND / 200, 5 * SECOND);
    let id = p.tracks[0].clips[0].id;
    for (to, at) in [(12, 10 * SECOND), (0, 9 * SECOND)] {
        p.roll(id, Edge::End, to * SECOND);
        assert_eq!(p.tracks[0].clips[1].start, at);
    }
    // And a start dragged back.
    let second = p.tracks[0].clips[1].id;
    p.tracks[0].clips.remove(0);
    p.trim(second, Edge::Start, 0);
    assert_eq!(p.tracks[0].clips[0].start, 9 * SECOND);
}

/// Every cut on a frame, and the sound still with its picture.
fn on_frames(p: &Project) -> bool {
    let whole = |t: Time| t == p.rate.snap(t);
    no_overlap(p) && p.clips().all(|c| whole(c.start) && whole(c.end()))
}

#[test]
fn another_frame_rate_moves_the_cuts_onto_its_frames() {
    let (mut p, _) = in_three();
    let frame = p.rate.frame_time(1);
    // A cut off the new frames, and two clips of a single frame, shorter than a new one.
    for n in [61, 303, 304, 305] {
        p.split(n * frame, None);
    }
    p.set_speed(p.tracks[0].clips[3].group, 150);
    let clips = p.clips().count();
    for (num, den) in [(24, 1), (30000, 1001), (25, 1)] {
        p.set_format(p.size, Rate { num, den });
        assert!(on_frames(&p), "{num}");
        assert_eq!(p.clips().count(), clips);
        for pair in p.tracks[0].clips.windows(2) {
            assert_eq!(pair[0].end(), pair[1].start, "no gap");
        }
        // Only the cuts moved, not what is played at a moment.
        for (picture, sound) in p.tracks[0].clips.iter().zip(&p.tracks[1].clips) {
            assert_eq!((picture.start, picture.source_in), (sound.start, sound.source_in));
        }
        let first = &p.tracks[0].clips[1];
        assert_eq!(first.start, first.source_in);
    }
    // The first film decides the frame rate of a project that has only sound so far.
    let mut p = Project::default();
    let music = p.add_media("a.wav".into(), 10 * S, None, 1);
    p.append(music);
    p.split(61 * p.rate.frame_time(1), None);
    let rate = Rate { num: 24, den: 1 };
    let info = VideoInfo {
        rate,
        ..video_info(1920, 1080)
    };
    let film = p.add_media("a.mkv".into(), 10 * S, Some(info), 1);
    p.append(film);
    assert!(p.rate == rate && on_frames(&p));
}

#[test]
fn another_frame_rate_keeps_a_ramp_that_a_file_can_hold() {
    let mut p = Project::default();
    let m = p.add_media("a.wav".into(), 10 * S, None, 1);
    p.append(m);
    let frame = p.rate.frame_time(1);
    p.split(61 * frame, None);
    p.split(64 * frame, None);
    for (clip, (from, to)) in [(1, (10, 800)), (2, (800, 10))] {
        let group = p.tracks[1].clips[clip].group;
        p.set_ramp(group, from, to);
    }
    p.set_format(p.size, Rate { num: 25, den: 1 });
    assert!(on_frames(&p));
    let path = std::env::temp_dir().join(format!("one-ramp-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_shorter_sequence_leaves_its_fast_clip_on_a_frame() {
    for speed in [200, -200] {
        let (mut p, _) = in_three();
        let group = p.nest(&p.clips().map(|c| c.id).collect::<Vec<_>>()).unwrap();
        let media = p.group(group).next().unwrap().media;
        p.set_speed(group, speed);
        let mut inner = p.open_sequence(media).unwrap();
        inner.remove_ranges(&[(0, inner.rate.frame_time(61))]);
        p.set_sequence(media, inner);
        assert!(on_frames(&p) && p.clips().count() > 0, "{speed}");
    }
}

/// The half frame at most that a cut moved for the frame rate needs past the footage costs the clip nothing.
#[test]
fn a_sequence_put_back_after_another_frame_rate_keeps_its_ramp_and_transition() {
    let mut p = Project::default();
    let m = p.add_media("a.wav".into(), 10 * S, None, 1);
    p.append(m);
    p.split(5 * S, None);
    p.trim(p.tracks[1].clips[1].id, Edge::End, 5 * S + 19 * p.rate.frame_time(1));
    let group = p.nest(&[p.tracks[1].clips[1].id]).unwrap();
    let clip = p.group(group).next().unwrap().clone();
    let transition = Transition {
        kind: TransitionKind::Dissolve,
        duration: S / 10,
    };
    p.set_transition(clip.id, Some(transition));
    p.set_format(p.size, Rate { num: 24, den: 1 });
    let before = p.group(group).next().unwrap().clone();
    assert!(before.source_len() > p.source_length(clip.media));
    let inner = p.open_sequence(clip.media).unwrap();
    p.set_sequence(clip.media, inner);
    assert_eq!(p.group(group).next().unwrap(), &before);
}

#[test]
fn srt_entries_without_a_blank_line_between_them_are_separate() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\nA\n7\n2\n00:00:03,000 --> 00:00:04,000\nB --> C\n";
    let cues = srt::parse(text).unwrap();
    let read: Vec<_> = cues.iter().map(|c| (c.start / S, c.text.as_str())).collect();
    assert_eq!(read, [(1, "A\n7"), (3, "B --> C")]);
}

/// The rules of `ripple.rs` once more, written to be read and not to be fast: every question looks at every clip.
impl Project {
    /// The clips that begin before `at` but play with a linked one starting there or later, which an edit that moves
    /// the later one must move too: the sound of a film may begin before its picture. So must what plays with those in
    /// turn. Not those that end before `at` and have no room to go `later`, and not those in `but`.
    fn carried(&self, at: Time, later: Time, but: &[u32]) -> Vec<u32> {
        let open = || self.tracks.iter().filter(|t| !t.locked);
        let goes_on = |c: &Clip| {
            open().any(|t| {
                let mut there = t.between(at, c.end()).iter();
                there.any(|o| o.group == c.group && o.start >= at)
            })
        };
        let mut along: Vec<&Clip> = open()
            .filter_map(|t| t.clip_at(at))
            .filter(|c| c.start < at && !but.contains(&c.id) && goes_on(c))
            .collect();
        let mut found = 0;
        while found < along.len() {
            found = along.len();
            for track in open() {
                // From the last one, which makes room for the one before it.
                let mut free = Time::MAX;
                for c in track.clips.iter().rev().filter(|c| c.start < at) {
                    let with = |a: &&Clip| a.group == c.group && a.start < c.end() && c.start < a.end();
                    let mut goes = along.iter().any(|a| a.id == c.id);
                    if !goes && !but.contains(&c.id) && c.end().saturating_add(later) <= free && along.iter().any(with)
                    {
                        along.push(c);
                        goes = true;
                    }
                    free = if goes { Time::MAX } else { c.start };
                }
            }
        }
        along.iter().map(|c| c.id).collect()
    }

    /// Moves everything from `to` on up by `to - from`, or by as much as every track has room for, and the clips
    /// `along` with it, see [`Self::carried`].
    /// Nothing moves when no clip comes after `to`. Subtitles and markers stay with the pictures under `lowest`, the
    /// track the gap was made on (a title deleted over a longer recording leaves the words on that recording as
    /// they were), see [`Self::staying`].
    fn close_gap(&mut self, from: Time, to: Time, lowest: Option<usize>, along: &[u32]) -> Time {
        let moves = |c: &Clip| c.start >= to || along.contains(&c.id);
        let mut shift = to - from;
        let mut later_any = false;
        // Where what moves begins: words said in a clip that comes along are not those of the gap.
        let mut edge = to;
        for track in self.tracks.iter().filter(|t| !t.locked) {
            // Where the last clip ends that stays, for the one after it.
            let mut before = Some(0);
            for c in &track.clips {
                if !moves(c) {
                    before = Some(c.end());
                } else if let Some(before) = before.take() {
                    later_any = true;
                    let floor = if c.start < to { before } else { before.max(from) };
                    shift = shift.min(c.start - floor);
                    edge = edge.min(c.start);
                }
            }
        }
        let (until, next) = self.staying(lowest, from, to, along);
        if let Some(next) = next {
            shift = shift.min(next - until);
        }
        let shift = if later_any { shift.max(0) } else { 0 };
        let edge = edge.max(from + shift);
        let said = |_: &str| true;
        if until <= edge - shift {
            self.cut_time(&[(edge - shift, edge)], said);
        } else if next.is_some() {
            self.cut_time(&[(until, until + shift)], said);
        } else if until < to {
            self.cut_time(&[(until, to)], said);
        }
        for clip in self.open_clips_where(moves) {
            clip.start -= shift;
        }
        shift
    }

    /// The words of a film belong to its lowest picture. For an edit of `from .. to` on video track `lowest` (None
    /// for an edit of sound alone) that moves every clip starting at `to` or later and those `along`: how far the
    /// pictures below that track stay where they are, `from` when there are none, and where the first picture after
    /// that begins which moves, on that track or below. Titles and adjustments say nothing, and stills only where
    /// there is no film.
    fn staying(&self, lowest: Option<usize>, from: Time, to: Time, along: &[u32]) -> (Time, Option<Time>) {
        let stays = |t: &Track, c: &Clip| t.locked || c.start < to && !along.contains(&c.id);
        let own = lowest.unwrap_or(self.tracks.len());
        let pictures = (self.tracks.iter().enumerate())
            .filter(|(n, t)| *n <= own && t.kind == TrackKind::Video)
            .flat_map(|(n, t)| t.clips.iter().map(move |c| (c, stays(t, c), n)))
            .filter(|(c, stays, n)| c.end() > from && !(*stays && *n == own))
            .map(|(c, stays, _)| (c, stays))
            .filter(|(c, _)| {
                self.media(c.media)
                    .is_some_and(|m| !matches!(m.generated, Some(Generated::Title(_) | Generated::Adjustment)))
            });
        let film = pictures.clone().any(|(c, _)| c.speed != 0);
        let pictures = pictures.filter(|(c, _)| c.speed != 0 || !film);
        let stay = pictures.clone().filter(|p| p.1).map(|(c, _)| c.end());
        let until = stay.max().unwrap_or(from);
        let moving = pictures.filter(|p| !p.1).map(|(c, _)| c.start);
        (until, moving.filter(|&start| start >= until).min())
    }
}

/// Edits of a large selection take one pass over the clips. What they leave is what one group after the other does.
#[test]
fn an_edit_of_many_groups_does_what_one_after_the_other_does() {
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let mut below = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    // The groups by their members: which number a new one gets does not matter.
    let plain = |mut p: Project| {
        let mut numbers = std::collections::HashMap::new();
        for c in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            let next = numbers.len() as u32;
            c.group = *numbers.entry(c.group).or_insert(next);
        }
        p.next_id = 0;
        p
    };
    for round in 0..400 {
        let (mut p, ..) = project();
        for t in 1..20 {
            p.split(t * S, None);
            if below(3) == 0 {
                p.add_cue(t * S - S / 2, S * 3 / 4, "말");
                p.toggle_marker(t * S);
            }
        }
        // Sounds that begin before their picture.
        for _ in 0..below(6) {
            let (n, early) = (1 + below(19), (1 + below(5)) as Time * S / 4);
            for track in &mut p.tracks[1..] {
                if let [.., before, c] = &mut track.clips[..=n]
                    && before.duration > early
                    && c.source_in >= early
                {
                    before.duration -= early;
                    (c.start, c.source_in, c.duration) = (c.start - early, c.source_in - early, c.duration + early);
                }
            }
        }
        // Music, titles, films over the others, gaps, sounds out of step and locks.
        for _ in 0..below(16) {
            let (at, media) = (below(20) as Time * S / 2, p.media[below(2)].id);
            let clips: Vec<(u32, u32)> = p.clips().map(|c| (c.id, c.group)).collect();
            let ((clip, group), other) = (clips[below(clips.len())], clips[below(clips.len())]);
            match below(13) {
                0 => {
                    let music = p.add_track(TrackKind::Audio);
                    let clip = Clip::new(p.id(), media, 0, p.next_id, at, 9 * S);
                    p.id();
                    p.insert(music, clip);
                }
                1 => _ = p.add_title(at, 3 * S, Title::default()),
                2 => _ = p.overlay(media, at),
                3 => _ = p.delete(&[group], false),
                4 => _ = p.unlink(&[group]),
                5 => _ = p.link(&[clip, other.0]),
                // Some in a row, so that one takes the next along.
                11 | 12 => {
                    let row: Vec<u32> = clips.iter().map(|c| c.0).skip_while(|&c| c != clip).take(3).collect();
                    p.link(&row);
                }
                6 => _ = p.move_group(group, at),
                7 => _ = p.trim(clip, Edge::Start, at),
                8 => _ = p.freeze(group, at),
                9 => _ = p.add_adjustment(at, 4 * S),
                _ => {
                    let track = below(p.tracks.len());
                    p.tracks[track].locked = true;
                }
            }
        }
        let mut groups: Vec<u32> = p.clips().map(|c| c.group).filter(|_| below(3) == 0).collect();
        groups.dedup();
        for ripple in [false, true] {
            let (mut many, mut each) = (p.clone(), p.clone());
            let mut spans: Vec<(Time, Time, u32)> = Vec::new();
            for &g in &groups {
                let (from, to) = (
                    p.open_group(g).map(|c| c.start).min(),
                    p.open_group(g).map(Clip::end).max(),
                );
                spans.extend(from.zip(to).map(|(from, to)| (from, to, g)));
            }
            spans.sort_unstable();
            spans.dedup();
            if ripple {
                for &(.., g) in spans.iter().rev() {
                    // A group between others may have moved with them.
                    let from = each.open_group(g).map(|c| c.start).min().unwrap();
                    let to = each.open_group(g).map(Clip::end).max().unwrap();
                    let lowest = each.lowest_picture(|c| c.group == g);
                    each.remove_open(|c| c.group == g);
                    let along = each.carried(to, 0, &[]);
                    each.close_gap(from, to, lowest, &along);
                }
                each.drop_unused();
            } else {
                for g in &groups {
                    each.delete(&[*g], false);
                }
            }
            assert_eq!(many.delete(&groups, ripple), !spans.is_empty());
            assert!(many == each, "round {round}, ripple {ripple}: {groups:?}");
        }
        // A speed change asks where a clip ends, for clips that need room later and with some that do not come along.
        for _ in 0..60 {
            let clips: Vec<&Clip> = p.clips().collect();
            let clip = clips[below(clips.len())];
            let (from, to) = (clip.start, clip.end());
            let later = below(4) as Time * S;
            let but: Vec<u32> = p.group(clip.group).filter(|_| below(2) == 0).map(|c| c.id).collect();
            let mut ripple = Ripple::new(&p);
            ripple.part_at(to);
            let along = ripple.carried(to, later, &but);
            let (mut ids, mut want) = (ripple.ids(&along), p.carried(to, later, &but));
            let lowest = Some(below(p.tracks.len())).filter(|&n| p.tracks[n].kind == TrackKind::Video);
            let lowest = lowest.filter(|&n| !p.tracks[n].locked);
            assert_eq!(
                ripple.staying(lowest, from, &along),
                p.staying(lowest, from, to, &want),
                "round {round}"
            );
            ids.sort_unstable();
            want.sort_unstable();
            assert_eq!(ids, want, "round {round}, {from}..{to} later by {later}");
        }
        let (mut many, mut each) = (p.clone(), p.clone());
        many.unlink(&groups);
        for g in &groups {
            each.unlink(&[*g]);
        }
        assert!(plain(many) == plain(each), "round {round}, unlink {groups:?}");
        for by in [1, -1] {
            let (mut many, mut each) = (p.clone(), p.clone());
            let moved = many.shift_track(&groups, by);
            let any = groups.iter().filter(|&&g| each.shift_track(&[g], by)).count() > 0;
            assert_eq!(moved, any);
            assert!(many == each, "round {round}, by {by}: {groups:?}");
        }
    }
}
