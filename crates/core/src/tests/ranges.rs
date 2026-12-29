use super::*;

#[test]
fn an_incomplete_waveform_only_marks_measured_silence() {
    let p = crate::tests::support::tiny_recording(4, 1);
    let wave = [0; 100];
    assert_eq!(p.silences(1, |_, _| Some(&wave), 10, SECOND, 0), [(0, SECOND)]);
    assert!(p.silences(1, |_, _| Some(&[]), 10, SECOND, 0).is_empty());
}

#[test]
fn word_cuts_round_inward_at_fractional_frame_boundaries() {
    let rate = crate::Rate { num: 29, den: 1 };
    let p = Project {
        rate,
        ..Default::default()
    };
    let start = rate.frame_time(2) + 1;
    let next = rate.frame_time(3);
    let end = rate.frame_time(4);
    let cue = crate::Cue {
        start,
        duration: end - start,
        ..Default::default()
    };
    assert_eq!(p.word_ranges(&[cue]), [(next, end)]);
}

/// Speech recognition times are not on frames: cutting two words in a row must not leave the frame between them.
#[test]
fn words_that_touch_between_two_frames_are_cut_as_one() {
    let p = Project::default();
    let word = |start: Time, end: Time| crate::Cue {
        start: start * SECOND / 1000,
        duration: (end - start) * SECOND / 1000,
        ..Default::default()
    };
    let words = [word(1000, 1310), word(1310, 1500), word(1600, 2000)];
    let frame = |ms: Time| ms * SECOND / 1000;
    assert_eq!(
        p.word_ranges(&words),
        [(frame(1000), frame(1500)), (frame(1600), frame(2000))]
    );
}

#[test]
fn subtitles_past_the_video_do_not_reduce_its_highlight_score() {
    let mut p = crate::tests::support::tiny_recording(4, 1);
    p.add_cue(3 * SECOND, SECOND, "여기가 하이라이트");
    p.add_cue(5 * SECOND, SECOND, "영상이 끝난 뒤의 자막");
    assert_eq!(p.highlights(|_, _| None, SECOND, 1), [(3 * SECOND, 4 * SECOND)]);
}

/// S1-16: a source time is found the same way as by trying every offset, and pieces of sound join up.
#[test]
fn sound_is_heard_where_the_clip_reaches_it() {
    let mut p = crate::tests::support::tiny_recording(4, 1);
    let group = p.tracks[1].clips[0].group;
    p.split(SECOND, None);
    p.split(3 * SECOND, None);
    let middle = p.tracks[1].clips[1].clone();
    assert_ne!(middle.group, group);
    let wave: Vec<u8> = (0..400).map(|i| i as u8).collect();
    for (speed, ramp) in [
        (100, None),
        (33, None),
        (800, None),
        (-100, None),
        (-70, None),
        (100, Some(300)),
        (250, Some(90)),
    ] {
        let mut clip = Clip {
            speed: speed * (crate::NORMAL / 100),
            ramp: ramp.map(|end: i32| end * (crate::NORMAL / 100)),
            ..middle.clone()
        };
        // A source that does not begin on a piece.
        clip.source_in += SECOND / 300;
        clip.duration = clip.duration * 100 / (speed.abs() + ramp.unwrap_or(speed).abs()) as Time;
        let used = clip.source_in..clip.source_in + clip.source_len();
        for source in (0..50).map(|i| used.start - SECOND / 10 + i * SECOND / 20 + i) {
            let at = offset_of(&clip, source);
            let reached = |offset: Time| match speed > 0 {
                true => clip.source_at(offset) >= source,
                false => clip.source_at(offset) <= source,
            };
            assert!((0..=clip.duration).contains(&at));
            assert!(at == clip.duration || reached(at), "{speed} {ramp:?} {source}");
            assert!(at == 0 || !reached(at - 1), "{speed} {ramp:?} {source}");
        }
        let pieces: Vec<_> = heard_peaks(&clip, &wave).collect();
        assert!(pieces.windows(2).all(|w| w[0].1 == w[1].0 && w[0].0 <= w[0].1));
        assert_eq!((pieces[0].0, pieces.last().unwrap().1), (clip.start, clip.end()));
    }
}

#[test]
fn a_gap_is_empty_on_every_unlocked_track_and_holds_no_subtitle() {
    let mut p = Project::default();
    let media = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
    p.append(media);
    p.remove_ranges(&[(0, SECOND)]);
    // Clips at 3..5 s and 7..9 s of what is left.
    for t in [3, 5, 7] {
        p.split(t * SECOND, None);
    }
    for start in [0, 5 * SECOND] {
        let group = p.clips().find(|c| c.start == start).unwrap().group;
        p.delete(&[group], false);
    }
    assert_eq!(p.gap_at(SECOND), Some((0, 3 * SECOND)));
    assert_eq!(p.gap_at(6 * SECOND), Some((5 * SECOND, 7 * SECOND)));
    assert_eq!(p.gap_at(4 * SECOND), None, "a clip is there");
    assert_eq!(p.gap_at(20 * SECOND), None, "nothing follows");
    p.add_cue(SECOND, SECOND, "안녕");
    let cue = p.subtitles[0].clone();
    assert_eq!(p.gap_at(cue.start), None);
    assert_eq!(p.gap_at(0), Some((0, cue.start)));
}

/// All the pauses of a recording go in one pass, which must link what is left as cutting them one by one does.
#[test]
fn stretches_cut_together_leave_picture_and_sound_linked_and_in_step() {
    let mut p = crate::tests::support::tiny_recording(20, 1);
    let sound = p.tracks[1].clips[0].id;
    // The sound begins later than the picture and is whole where the first cut is.
    assert!(p.unlink(&[p.tracks[0].clips[0].group]));
    assert!(p.trim(sound, crate::Edge::Start, 3 * SECOND));
    let ids: Vec<u32> = p.clips().map(|c| c.id).collect();
    assert!(p.link(&ids));
    let at = |from: Time, to: Time| (from * SECOND, to * SECOND);
    // Out of order, and two that overlap.
    assert!(p.remove_ranges(&[at(10, 12), at(1, 2), at(11, 14)]));
    let clips = |track: usize| {
        let clips = p.tracks[track].clips.iter();
        clips
            .map(|c| (c.start / SECOND, c.end() / SECOND, c.source_in / SECOND))
            .collect::<Vec<_>>()
    };
    assert_eq!(clips(0), [(0, 1, 0), (1, 9, 2), (9, 15, 14)]);
    assert_eq!(clips(1), [(2, 9, 3), (9, 15, 14)]);
    let groups = |track: usize| p.tracks[track].clips.iter().map(|c| c.group).collect::<Vec<_>>();
    assert_eq!(groups(0)[1..], groups(1));
    assert!(groups(0).is_sorted_by(|a, b| a != b));
}
