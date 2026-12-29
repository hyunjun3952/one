use crate::tests::support::{marker_times, video_info};
use crate::*;

const S: Time = SECOND;

/// One 20 s recording with picture and one sound stream.
fn project() -> Project {
    let mut p = Project::default();
    let info = Some(video_info(1920, 1080));
    let a = p.add_media("a.mkv".into(), 20 * S, info, 1);
    p.append(a);
    p
}

fn cues(p: &Project) -> Vec<(i64, i64, &str)> {
    p.subtitles
        .iter()
        .map(|c| (c.start / S, c.end() / S, c.text.as_str()))
        .collect()
}

#[test]
fn subtitles_stay_sorted_and_never_overlap() {
    let mut p = project();
    assert_eq!(p.add_cue(5 * S, 2 * S, "둘"), Some(0));
    assert_eq!(p.add_cue(S, 10 * S, "하나"), Some(0), "cut short at the next one");
    assert_eq!(p.add_cue(2 * S, S, "안"), None, "already a subtitle here");
    assert_eq!(cues(&p), [(1, 5, "하나"), (5, 7, "둘")]);
    p.set_cue(0, 0, 9 * S, "고침");
    assert_eq!(cues(&p), [(0, 5, "고침"), (5, 7, "둘")]);
    assert_eq!(p.subtitle_at(6 * S).map(|c| c.text.as_str()), Some("둘"));
    assert!(p.subtitle_at(7 * S).is_none());
    p.remove_cue(0);
    assert_eq!(cues(&p), [(5, 7, "둘")]);
}

#[test]
fn srt_goes_out_and_comes_back() {
    let text = "\u{feff}1\r\n00:00:01,500 --> 00:00:03,000\r\n첫 줄\r\n둘째 줄\r\n\r\n2\r\n01:02:03,004 --> 01:02:04.000\r\n끝\r\n";
    let parsed = srt::parse(text).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].text, "첫 줄\n둘째 줄");
    assert_eq!((parsed[0].start, parsed[0].duration), (S * 3 / 2, S * 3 / 2));
    assert_eq!(parsed[1].start, 3723 * S + S * 4 / 1000);
    assert_eq!(srt::parse(&srt::format(&parsed)).unwrap(), parsed);
    assert!(srt::parse("not subtitles").is_err());
}

#[test]
fn word_by_word_srt_with_an_empty_first_line_is_read() {
    // What whisper-cli writes with -ml 1 -sow: an empty cue at 0 before the words.
    let text = "1\n00:00:00,000 --> 00:00:00,000\n\n\n2\n00:00:00,000 --> 00:00:00,980\n 스파이크가\n\n3\n00:00:00,980 --> 00:00:01,390\n 중앙에\n\n";
    let parsed = srt::parse(text).unwrap();
    let words: Vec<&str> = parsed.iter().map(|c| c.text.trim()).filter(|t| !t.is_empty()).collect();
    assert_eq!(words, ["스파이크가", "중앙에"]);
}

#[test]
fn srt_markup_is_not_shown_and_other_brackets_are() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>안녕 <3</i>\n<font color=\"#ff0000\">a < b > c</FONT>\n<b>\n\n<u>이어서</u> <s>1</s>\n\n2\n00:00:03,000 --> 00:00:04,000\n<bravo> {웃음} <i 1\n\n";
    let parsed = srt::parse(text).unwrap();
    let shown: Vec<&str> = parsed.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(shown, ["안녕 <3\na < b > c\n이어서 1", "<bravo> {웃음} <i 1"]);
}

#[test]
fn imported_subtitles_are_put_in_order_without_overlap() {
    let mut p = project();
    let cue = |start, duration, text: &str| Cue {
        start,
        duration,
        text: text.into(),
        words: Vec::new(),
        style: Default::default(),
    };
    p.set_cues(vec![cue(4 * S, 4 * S, "b"), cue(0, 6 * S, "a"), cue(9 * S, 0, "empty")]);
    assert_eq!(cues(&p), [(0, 4, "a"), (4, 8, "b")]);
}

#[test]
fn removing_stretches_closes_every_gap_and_moves_subtitles_and_markers() {
    let mut p = project();
    p.add_cue(S, 2 * S, "stays");
    p.add_cue(5 * S, 4 * S, "shortened");
    p.add_cue(11 * S, S, "gone");
    p.add_cue(15 * S, S, "moves");
    p.toggle_marker(11 * S);
    p.toggle_marker(16 * S);
    assert!(p.remove_ranges(&[(7 * S, 8 * S), (10 * S, 13 * S)]));
    assert_eq!(p.duration(), 16 * S);
    assert_eq!(cues(&p), [(1, 3, "stays"), (5, 8, "shortened"), (11, 12, "moves")]);
    assert_eq!(marker_times(&p), [12 * S]);
    for track in &p.tracks {
        assert_eq!(track.clips.len(), 3);
        assert_eq!(track.clips[2].source_in, 13 * S);
    }
}

#[test]
fn ripple_edits_take_subtitles_along() {
    let mut p = project();
    p.add_cue(12 * S, S, "later");
    p.split(4 * S, None);
    p.ripple_trim(6 * S, Edge::Start);
    assert_eq!(cues(&p), [(10, 11, "later")]);
}

#[test]
fn ripple_deleting_a_title_over_one_recording_leaves_its_subtitles() {
    let mut p = project();
    let title = p.add_title(0, 3 * S, Title::default());
    let group = p.clip(title).unwrap().group;
    p.add_cue(0, 4 * S, "words");
    p.add_cue(6 * S, S, "later");
    p.toggle_marker(5 * S);
    // Nothing comes after the title: there is no gap to close, and nothing to shorten.
    assert!(p.delete(&[group], true));
    assert_eq!(cues(&p), [(0, 4, "words"), (6, 7, "later")]);
    assert_eq!(p.markers[0].at, 5 * S);
    assert_eq!(p.duration(), 20 * S);
}

#[test]
fn a_freeze_holds_the_picture_under_the_playhead() {
    let mut p = project();
    let group = p.tracks[0].clips[0].group;
    assert!(p.freeze(group, 7 * S));
    let c = &p.tracks[0].clips[0];
    assert_eq!((c.speed, c.source_in, c.duration), (0, 7 * S, 20 * S));
    // Outside the clip it holds the first picture, as before.
    let mut q = project();
    let group = q.tracks[0].clips[0].group;
    assert!(q.freeze(group, 30 * S));
    assert_eq!(q.tracks[0].clips[0].source_in, 0);
}

#[test]
fn quiet_stretches_of_a_voice_track_are_found() {
    let p = project();
    // 10 ms bins: loud, then quiet from 5 s to 9 s, loud again, and a short pause at 15 s.
    let mut peaks = vec![200u8; 2000];
    peaks[500..900].fill(2);
    peaks[1500..1520].fill(2);
    let track = 1;
    let found = p.silences(track, |_, _| Some(&peaks), 10, S, S / 2);
    assert_eq!(found, [(S * 11 / 2, S * 17 / 2)]);
}

#[test]
fn chapters_list_the_markers_for_youtube() {
    let mut p = project();
    p.toggle_marker(5 * S);
    p.toggle_marker(15 * S);
    let whole = (0, 20 * S);
    assert_eq!(p.chapters(whole), "00:00 챕터 1\n00:05 챕터 2\n00:15 챕터 3\n");
    p.set_marker(5 * S, MarkerColor::Red, "게임 시작");
    assert_eq!(p.chapters(whole), "00:00 챕터 1\n00:05 게임 시작\n00:15 챕터 3\n");
    // Of a part, as that video plays: a marker at its start names the first chapter.
    assert_eq!(p.chapters((3 * S, 15 * S)), "00:00 챕터 1\n00:02 게임 시작\n");
    assert_eq!(p.chapters((5 * S, 20 * S)), "00:00 게임 시작\n00:10 챕터 2\n");
    p.toggle_marker(0);
    p.set_marker(0, MarkerColor::Red, "인사");
    assert!(p.chapters(whole).starts_with("00:00 인사\n00:05 게임 시작\n"));
}

#[test]
fn youtube_ignores_chapters_unless_there_are_three_ten_seconds_apart() {
    let mut p = project();
    let problem = |p: &Project| p.chapter_problem((0, p.duration()));
    assert!(problem(&p).is_some(), "one chapter");
    p.toggle_marker(5 * S);
    p.toggle_marker(8 * S);
    let short = problem(&p).unwrap();
    assert!(short.contains("10초"), "{short}");
    p.toggle_marker(8 * S);
    p.append(p.media[0].id);
    p.toggle_marker(15 * S);
    p.toggle_marker(5 * S);
    p.toggle_marker(30 * S);
    assert_eq!(problem(&p), None);
    assert!(p.chapter_problem((0, 35 * S)).is_some(), "the last is cut to 5 s");
}

#[test]
fn track_settings_are_clamped_and_saved() {
    let mut p = project();
    p.set_mix(
        1,
        TrackMix {
            volume: 9.0,
            pan: -3.0,
            mid: f32::NAN,
            duck: 1.0,
            ..Default::default()
        },
    );
    let mix = p.tracks[1].mix;
    assert_eq!((mix.volume, mix.pan, mix.mid, mix.duck), (4.0, -1.0, 0.0, 1.0));
    p.add_cue(S, S, "자막");
    p.style.size = 0.1;
    let path = std::env::temp_dir().join(format!("one-m3-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);
    std::fs::remove_file(path).unwrap();
}

/// 0.1.0 could save a clip that started a fraction of a frame before the previous one ended.
#[test]
fn a_file_overlapped_by_the_first_version_opens() {
    let mut p = project();
    p.split(4 * S, None);
    for track in &mut p.tracks {
        track.clips[0].duration += Rate { num: 60, den: 1 }.frame_time(1) / 2;
        for c in &mut track.clips {
            c.speed = 100;
        }
    }
    let path = std::env::temp_dir().join(format!("one-overlap-{}.json", std::process::id()));
    let write = |version: u32| {
        let file = serde_json::json!({ "version": version, "project": &p });
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    };
    write(1);
    assert_eq!(load(&path).unwrap().tracks[0].clips[0].end(), 4 * S);
    write(2);
    assert!(load(&path).is_err(), "later versions never wrote that");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_moved_subtitle_keeps_its_length_between_its_neighbours() {
    let mut p = project();
    p.add_cue(0, 2 * S, "a");
    p.add_cue(4 * S, 2 * S, "b");
    p.add_cue(10 * S, 2 * S, "c");
    assert_eq!(p.move_cue(1, 0), Some(2 * S));
    assert_eq!(p.move_cue(1, 15 * S), Some(8 * S));
    assert_eq!(cues(&p), [(0, 2, "a"), (8, 10, "b"), (10, 12, "c")]);
}

#[test]
fn a_file_with_a_subtitle_beyond_what_edits_allow_is_refused() {
    let mut p = project();
    p.subtitles.push(Cue {
        start: Time::MAX / 12,
        duration: S,
        text: String::new(),
        words: Vec::new(),
        style: Default::default(),
    });
    let path = std::env::temp_dir().join(format!("one-far-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    assert!(load(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

fn word(start: f64, end: f64, text: &str) -> Cue {
    Cue {
        start: (start * S as f64) as Time,
        duration: ((end - start) * S as f64) as Time,
        text: text.to_owned(),
        words: Vec::new(),
        style: Default::default(),
    }
}

#[test]
fn filler_words_are_found_and_real_words_are_not() {
    let p = project();
    let words = [
        word(1.0, 1.4, "안녕하세요"),
        word(2.0, 2.5, "음..."),
        word(2.5, 3.0, "어"),
        word(4.0, 4.4, "아름답다"),
        word(5.0, 5.5, "[음악]"),
        word(6.0, 6.4, " 으음, "),
    ];
    // The two touching ones are one stretch; all land on whole frames.
    let found = p.fillers(&words);
    assert_eq!(
        found,
        [
            (2 * S, 3 * S),
            (6 * S, p.rate.frame_time(p.rate.frame_at(6 * S + S * 2 / 5)))
        ]
    );
}

#[test]
fn the_word_being_said_follows_the_letters_of_the_cue() {
    let cue = Cue {
        start: 10 * S,
        duration: 6 * S,
        text: "가 나나나 다다".to_owned(),
        words: Vec::new(),
        style: Default::default(),
    };
    // 1 + 3 + 2 letters over 6 s: one second each.
    let word = |s: f64| cue.word_at((s * S as f64) as Time);
    assert_eq!(
        (word(0.0), word(0.99), word(1.0), word(3.9), word(4.0), word(5.9)),
        (0, 0, 1, 1, 2, 2)
    );
    // Outside the cue, the nearest word.
    assert_eq!((cue.word_at(-S), cue.word_at(99 * S)), (0, 2));
    let empty = Cue {
        text: "  ".to_owned(),
        ..cue
    };
    assert_eq!(empty.word_at(S), 0);
}

#[test]
fn picked_words_are_cut_and_the_rest_move_up() {
    let p = project();
    let words = [
        word(1.0, 1.5, "안녕"),
        word(2.0, 2.5, "하세요"),
        word(3.0, 3.5, "여러분"),
    ];
    let cut = p.word_ranges(&words[1..2]);
    assert_eq!(cut, [(2 * S, 5 * S / 2)]);
    let left = after_cut(&words, &cut);
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].start, words[0].start);
    // The word after the cut starts where the cut began, plus the gap it had.
    assert_eq!(left[1].start, 5 * S / 2);
    assert_eq!(left[1].text, "여러분");
}

#[test]
fn a_translation_joins_cue_by_cue_whatever_its_times() {
    let mut p = project();
    p.add_cue(S, S, "안녕");
    p.add_cue(5 * S, S, "잘 가");
    let line = |start, text: &str| Cue {
        start,
        duration: S,
        text: text.into(),
        words: Vec::new(),
        style: Default::default(),
    };
    assert!(p.add_translation(&[line(0, "hello")]).is_err(), "count differs");
    assert_eq!(cues(&p)[0].2, "안녕");
    p.add_translation(&[line(0, "hello"), line(9 * S, "bye")]).unwrap();
    assert_eq!(cues(&p), [(1, 2, "안녕\nhello"), (5, 6, "잘 가\nbye")]);
}

#[test]
fn chapters_are_suggested_after_the_longest_pauses_far_enough_apart() {
    let mut p = project();
    p.append(p.media[0].id);
    p.append(p.media[0].id); // 60 s
    p.toggle_marker(30 * S);
    // Pauses (start, end): the second is the longest but sits next to the marker at 30 s.
    let pauses = [(10 * S, 12 * S), (29 * S, 33 * S), (45 * S, 46 * S), (50 * S, 52 * S)];
    let added = p.suggest_chapters(&pauses, 10 * S);
    assert_eq!(
        added, 2,
        "10-12 s and 45-46 s fit; 29-33 s is by the marker, 50-52 s too near the end"
    );
    let at: Vec<Time> = p.markers.iter().map(|m| m.at / S).collect();
    assert_eq!(at.len(), 3);
    assert!(at.contains(&30) && at.iter().any(|&t| (10..=12).contains(&t)));
    assert!(p.markers.windows(2).all(|w| w[0].at < w[1].at), "sorted");
}

#[test]
fn a_suggested_chapter_is_named_by_what_is_said_as_it_begins() {
    let mut p = project();
    p.append(p.media[0].id);
    p.append(p.media[0].id); // 60 s
    p.add_cue(12 * S, 2 * S, "두 번째 주제를\n시작합니다 여러분 반갑습니다 오늘은");
    p.suggest_chapters(&[(10 * S, 12 * S), (40 * S, 42 * S)], 10 * S);
    let notes: Vec<&str> = p.markers.iter().map(|m| m.note.as_str()).collect();
    assert_eq!(
        notes,
        ["두 번째 주제를 시작합니다 여러분", ""],
        "nothing is said at 42 s"
    );
}

#[test]
fn a_chapter_is_suggested_where_the_talk_changes_subject_rather_than_at_the_longest_pause() {
    let mut p = project();
    for _ in 0..5 {
        p.append(p.media[0].id); // 120 s
    }
    // Cooking with a long silence in it, and after a short one the talk is about a game.
    for (at, text) in [
        (5, "오늘은 김치찌개를 끓여 보겠습니다"),
        (20, "냄비에 김치를 넣고 볶아 주세요"),
        (40, "김치가 익으면 물을 붓고 찌개를 끓입니다"),
        (55, "찌개가 끓으면 김치 간을 봅니다"),
        (65, "이제 게임 이야기를 해 볼게요"),
        (80, "이번 게임은 보스가 정말 어렵습니다"),
        (100, "보스를 잡으려면 게임 장비가 필요해요"),
    ] {
        p.add_cue(at * S, 4 * S, text);
    }
    let pauses = [(30 * S, 37 * S), (61 * S, 64 * S)];
    assert_eq!(p.suggest_chapters(&pauses, 30 * S), 1);
    let at: Vec<Time> = p.markers.iter().map(|m| m.at / S).collect();
    assert!(
        at.iter().any(|t| (61..=64).contains(t)) && !at.iter().any(|t| (30..=37).contains(t)),
        "{at:?}"
    );
}

#[test]
fn heard_word_times_say_which_word_is_being_said_until_the_text_is_edited() {
    let mut p = project();
    p.set_cues(vec![Cue {
        start: 10 * S,
        duration: 6 * S,
        text: "가 나나나 다다".to_owned(),
        // Said slowly at first: the letters would put the second word at 1 s.
        words: vec![0, 3 * S, 5 * S],
        style: Default::default(),
    }]);
    let word = |p: &Project, s: f64| p.subtitles[0].word_at((s * S as f64) as Time);
    assert_eq!(
        (word(&p, 2.9), word(&p, 3.0), word(&p, 4.9), word(&p, 5.0)),
        (0, 1, 1, 2)
    );
    // A translation under it is not said: the words above keep their times.
    let mut both = p.clone();
    let line = Cue {
        text: "one two three four".to_owned(),
        ..p.subtitles[0].clone()
    };
    both.add_translation(&[line]).unwrap();
    assert_eq!((word(&both, 2.9), word(&both, 3.0), word(&both, 5.9)), (0, 1, 2));
    // Moving a cue or its start keeps the words where they were said.
    p.move_cue(0, 12 * S);
    p.set_cue(0, 13 * S, 18 * S, "가 나나나 다다");
    assert_eq!((word(&p, 1.9), word(&p, 2.0)), (0, 1));
    // Edited text has no heard times: back to the share of the letters.
    p.set_cue(0, 13 * S, 18 * S, "가 나나나 다다라");
    assert!(p.subtitles[0].words.is_empty());
    // A cut out of the middle of a cue takes the word that begins in it and pulls the later ones up.
    p.set_cues(vec![Cue {
        start: 0,
        duration: 6 * S,
        text: "가 나 다".to_owned(),
        words: vec![0, 2 * S, 4 * S],
        style: Default::default(),
    }]);
    p.cut_time(&[(S, 3 * S)], |_| true);
    assert_eq!(p.subtitles[0].text, "가 다");
    assert_eq!(p.subtitles[0].words, [0, 2 * S]);
}

#[test]
fn a_cue_from_an_older_file_has_no_word_times_and_one_without_them_is_saved_as_before() {
    let cue: Cue = serde_json::from_str(r#"{"start":0,"duration":10,"text":"가 나"}"#).unwrap();
    assert!(cue.words.is_empty());
    assert_eq!(
        serde_json::to_string(&cue).unwrap(),
        r#"{"start":0,"duration":10,"text":"가 나"}"#
    );
}

/// What `whisper-cli -ojf` writes, cut down. A token can end in the middle of a letter, which leaves the file
/// with bytes that are not UTF-8.
#[test]
fn word_times_come_from_the_tokens_whisper_writes_with_its_subtitles() {
    let token = |text: &[u8], from: i64| {
        [
            &br#"{"text": ""#[..],
            text,
            format!(
                r#"", "offsets": {{"from": {from}, "to": {}}}, "id": 1, "p": 0.9, "t_dtw": -1}}"#,
                from + 100
            )
            .as_bytes(),
        ]
        .concat()
    };
    let tokens = [
        token(b"[_BEG_]", 1000),
        token(b" \xec\x95", 1000),
        token(&[&b"\x88"[..], "녕하세요".as_bytes()].concat(), 1200),
        token(" 여러".as_bytes(), 2500),
        token("분.".as_bytes(), 2700),
        token(b"[_TT_150]", 3000),
    ]
    .join(&b","[..]);
    let json = [
        r#"{"result": {"language": "ko"}, "transcription": [{"timestamps": {"from": "00:00:01,000", "to": "00:00:03,000"}, "offsets": {"from": 1000, "to": 3000}, "text": " 안녕하세요 여러분.", "tokens": ["#.as_bytes(),
        &tokens,
        r#"]}, {"offsets": {"from": 4000, "to": 5000}, "text": " 네", "tokens": []}]}"#.as_bytes(),
    ]
    .concat();
    let mut cues =
        srt::parse("1\n00:00:01,000 --> 00:00:03,000\n안녕하세요 여러분.\n\n2\n00:00:04,000 --> 00:00:05,000\n네\n")
            .unwrap();
    whisper::add_word_times(&mut cues, &json);
    assert_eq!(cues[0].words, [0, 3 * S / 2]);
    assert!(cues[1].words.is_empty(), "no tokens, no times");
    // Nothing usable: the cues stay as they were.
    let before = cues.clone();
    whisper::add_word_times(&mut cues, b"not json");
    let untimed = [
        r#"{"transcription": [{"offsets": {"from": 4000, "to": 5000}, "tokens": ["#.as_bytes(),
        &token(" 네".as_bytes(), -10),
        b"]}]}",
    ]
    .concat();
    whisper::add_word_times(&mut cues, &untimed);
    assert_eq!(cues, before);
}

#[test]
fn the_size_and_angle_of_an_area_hold_for_the_whole_clip_and_leave_its_path() {
    let mut p = Project::default();
    let adjust = p.add_adjustment(0, 4 * S);
    let at = |x| Transform {
        x,
        ..Transform::default()
    };
    p.set_keys(
        adjust,
        vec![
            Keyframe {
                at: 0,
                transform: at(0.1),
                ease: Ease::Linear,
            },
            Keyframe {
                at: 2 * S,
                transform: at(0.3),
                ease: Ease::Linear,
            },
        ],
    );
    p.set_area_shape(adjust, 2.0, 30.0);
    let c = p.clip(adjust).unwrap();
    for (t, x) in [(0, 0.1), (2 * S, 0.3)] {
        let now = c.transform_at(t);
        assert_eq!((now.x, now.scale, now.rotate), (x, 2.0, 30.0), "at {t}");
    }
}
