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
        p.delete(group, false);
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
