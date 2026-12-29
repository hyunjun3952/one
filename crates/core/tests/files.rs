//! What a project may hold is what its file can hold: every state an edit makes saves and loads back.
mod common;
use common::*;
use one_core::{Cue, Project, SubtitleFormat, load, read_cues, srt};
use std::path::PathBuf;

/// A path that is no valid Unicode, as file systems allow.
fn odd(name: &str) -> PathBuf {
    #[cfg(unix)]
    let bad = <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(vec![0xff]);
    #[cfg(windows)]
    let bad = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0xd800]);
    let mut path = std::ffi::OsString::from(name);
    path.push(bad);
    path.into()
}

/// S1-1: one odd file name must not stop every save after it.
#[test]
fn a_file_name_that_is_not_unicode_saves_and_comes_back() {
    let dir = Folder::new("odd");
    let mut p = Project::default();
    let media = p.add_media(odd("film"), 10 * S, Some(video(640, 360)), 1);
    p.append(media).unwrap();
    let clip = p.tracks[0].clips[0].id;
    p.set_look(
        clip,
        one_core::Look {
            lut: Some(odd("warm")),
            ..Default::default()
        },
    );
    p.set_matte(
        media,
        one_core::Matte {
            path: odd("matte"),
            ..Default::default()
        },
    );
    assert_eq!(dir.round_trip(&p).unwrap(), p);
}

/// The project of another system still opens: only that file has to be found again.
#[test]
fn an_odd_file_name_from_another_system_does_not_stop_the_project_from_opening() {
    let dir = Folder::new("other");
    let (p, _) = film(5);
    dir.round_trip(&p).unwrap();
    let path = dir.0.join("p.one");
    let text = std::fs::read_to_string(&path).unwrap();
    for raw in [r#"{"Unix": [97, 255]}"#, r#"{"Windows": [97, 55296]}"#] {
        one_core::write_whole(&path, text.replace(r#""film.mkv""#, raw)).unwrap();
        let name = load(&path).unwrap().media[0].path.clone();
        assert!(name.to_string_lossy().starts_with('a'), "{raw}: {name:?}");
    }
}

/// S1-3: a panorama wider than the largest canvas still gives a project that opens.
#[test]
fn the_canvas_of_an_oversized_film_is_one_that_a_file_may_hold() {
    let dir = Folder::new("wide");
    for (film, want) in [((20_000, 1001), (16384, 1000)), ((1, 40_000), (2, 16384))] {
        let mut p = Project::default();
        let media = p.add_media("wide.mkv".into(), S, Some(video(film.0, film.1)), 0);
        p.append(media).unwrap();
        assert_eq!(p.size, want);
        assert_eq!(dir.round_trip(&p).unwrap(), p);
        p.set_format(film, p.rate);
        assert_eq!(dir.round_trip(&p).unwrap(), p);
    }
}

/// S1-19
#[test]
fn a_volume_that_is_no_number_is_the_normal_one() {
    let dir = Folder::new("nan");
    let (mut p, _) = film(5);
    let clip = p.tracks[1].clips[0].id;
    p.set_sound(clip, f32::NAN, 0, 0);
    assert_eq!(p.clip(clip).unwrap().volume, 1.0);
    assert_eq!(dir.round_trip(&p).unwrap(), p);
}

/// S1-21: refused, not a crash.
#[test]
fn absurd_ramps_and_word_times_in_a_file_are_refused() {
    let dir = Folder::new("absurd");
    let (p, _) = film(5);
    let mut ramp = p.clone();
    ramp.tracks[0].clips[0].ramp = Some(i32::MAX);
    assert!(dir.round_trip(&ramp).is_err());
    let mut speed = p.clone();
    (speed.tracks[0].clips[0].speed, speed.tracks[0].clips[0].ramp) = (i32::MIN, Some(-1));
    assert!(dir.round_trip(&speed).is_err());
    for word in [i64::MAX, i64::MIN] {
        let mut words = p.clone();
        words.subtitles.push(Cue {
            start: S,
            duration: S,
            text: "a".into(),
            words: vec![word],
            style: Default::default(),
        });
        assert!(dir.round_trip(&words).is_err(), "{word}");
    }
}

/// S1-22: the reasons end up in Korean messages.
#[test]
fn a_refused_file_says_why_in_korean() {
    let korean = |e: anyhow::Error| {
        let text = format!("{e:#}");
        assert!(text.chars().any(|c| ('가'..='힣').contains(&c)), "{text}");
    };
    let (mut p, _) = film(5);
    let m = p.media[0].clone();
    for (length, picture, streams) in [(S, m.video.clone(), 1), (5 * S, None, 1), (5 * S, m.video.clone(), 0)] {
        korean(p.relink(m.id, "b.mkv".into(), length, picture, streams).unwrap_err());
    }
    let dir = Folder::new("korean");
    let path = dir.0.join("p.one");
    for bad in ["{", r#"{"version":99,"project":{}}"#, r#"{"version":9,"project":{}}"#] {
        one_core::write_whole(&path, bad).unwrap();
        korean(load(&path).unwrap_err());
    }
    p.size = (1, 1);
    korean(dir.round_trip(&p).unwrap_err());
    korean(srt::parse("nothing").unwrap_err());
}

/// S1-12
#[test]
fn srt_times_with_any_number_of_digits_are_read() {
    let entry = |time: &str| format!("1\n{time} --> 00:00:09,000\na\n");
    for (time, ms) in [
        ("00:00:01", 1000),
        ("00:00:01,5", 1500),
        ("00:00:01.25", 1250),
        ("00:00:01,500", 1500),
        ("00:00:01,500999", 1500),
        ("00:00:01, 7", 1700),
    ] {
        let cues = srt::parse(&entry(time)).unwrap();
        assert_eq!(cues[0].start, ms * (S / 1000), "{time}");
    }
}

#[test]
fn an_srt_blank_line_inside_an_entry_does_not_lose_the_text_after_it() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\na\n\nb\n\n2\n00:00:03,000 --> 00:00:04,000\nc\n";
    let cues = srt::parse(text).unwrap();
    let texts: Vec<&str> = cues.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["a\nb", "c"]);
}

#[test]
fn srt_entries_that_cannot_be_read_are_counted() {
    let text =
        "1\n00:00:01,000 --> 00:00:02,000\na\n\n2\nsoon --> later\nlost\n\nlost too\n\n3\n00:00:03 --> 00:00:04\nb\n";
    let (cues, skipped) = srt::read(text).unwrap();
    assert_eq!((cues.len(), skipped), (2, 1));
    assert_eq!(cues[0].text, "a");
}

/// The cues as start and end in milliseconds and text.
fn shown(cues: &[Cue]) -> Vec<(i64, i64, &str)> {
    let ms = S / 1000;
    let cue = |c: &Cue| (c.start / ms, c.end() / ms);
    cues.iter().map(|c| (cue(c).0, cue(c).1, c.text.as_str())).collect()
}

#[test]
fn webvtt_is_read_without_its_notes_styles_and_tags() {
    let text = "\u{feff}WEBVTT - title\nKind: captions\n\nSTYLE\n::cue { color: lime }\n\n\
        intro\n00:01.000 --> 00:02.500 align:start position:10%\n<v 철수>안녕 <c.loud>&lt;b&gt;</c> <3\n\n\
        NOTE not said\n\nNOTE\nnor this\n\n\
        01:00:03.000 --> 01:00:04.000\n- <00:00:03.500>하나 &amp;lt;&nbsp;둘\n- 셋 & 넷\n\n\
        soon --> later\nlost\n";
    let (cues, skipped) = read_cues(text).unwrap();
    let expected = [
        (1000, 2500, "안녕 <b> <3"),
        (3_603_000, 3_604_000, "- 하나 &lt; 둘\n- 셋 & 넷"),
    ];
    assert_eq!((shown(&cues), skipped), (expected.to_vec(), 1));
    assert!(read_cues("WEBVTT\n\nNOTE nothing\n").is_err());
}

/// YouTube's own subtitles have a line of one space above the words of a cue, or under them.
#[test]
fn a_line_of_one_space_does_not_end_a_webvtt_cue() {
    let text = "WEBVTT\n\n00:00.000 --> 00:02.000 align:start position:0%\n \n안녕<00:00:00.480><c> 하세요</c>\n\n\
        00:02.000 --> 00:03.000\n안녕 하세요\n \n\n";
    let (cues, _) = read_cues(text).unwrap();
    assert_eq!(shown(&cues), [(0, 2000, "안녕 하세요"), (2000, 3000, "안녕 하세요")]);
}

#[test]
fn smi_is_read_as_players_show_it() {
    let text = "<SAMI>\r\n<HEAD><TITLE>x</TITLE><STYLE TYPE=\"text/css\"><!--\r\n\
        P { color: white; }\r\n.KRCC { Name:한국어; lang:ko-KR; }\r\n--></STYLE></HEAD>\r\n<BODY>\r\n\
        <SYNC Start=1000><P Class=KRCC>\r\n<font color=\"#ff0000\">안녕</font><br>여러\r\n분 &quot;A&#38;B&quot; <3\r\n\
        <SYNC Start=3000><P Class=KRCC>&nbsp;\r\n\
        <!-- <SYNC Start=3500><P Class=KRCC>not shown -->\r\n\
        <sync start=\"4000\"><p class='KRCC'>둘</p>\r\n<SYNC Start=soon><P Class=KRCC>lost\r\n\
        <SYNC Start=5000><P Class=KRCC>셋<BR/>\r\n</BODY>\r\n</SAMI>\r\n";
    let (cues, skipped) = read_cues(text).unwrap();
    let expected = [
        (1000, 3000, "안녕\n여러 분 \"A&B\" <3"),
        (4000, 5000, "둘"),
        // Nothing says when the last one goes.
        (5000, 8000, "셋"),
    ];
    assert_eq!((shown(&cues), skipped), (expected.to_vec(), 1));
    assert!(read_cues("<SAMI><BODY><SYNC Start=0><P Class=KRCC>&nbsp</BODY></SAMI>").is_err());
}

/// One language after the other or both in each moment: a text goes with the next of its own language.
#[test]
fn an_smi_file_of_two_languages_shows_them_as_two_lines() {
    let sync = |ms: i64, class: &str, text: &str| format!("<SYNC Start={ms}><P Class={class}>{text}\n");
    let one_by_one = [
        sync(1000, "KRCC", "안녕"),
        sync(2000, "KRCC", "&nbsp;"),
        sync(1000, "ENCC", "hello"),
        sync(2000, "ENCC", "&nbsp;"),
    ]
    .concat();
    let together = "<SYNC Start=1000><P Class=KRCC>안녕<P Class=ENCC>hello\n<SYNC Start=2000>&nbsp;".to_owned();
    for text in [one_by_one, together] {
        let mut p = Project::default();
        p.set_cues(read_cues(&text).unwrap().0);
        assert_eq!(shown(&p.subtitles), [(1000, 2000, "안녕\nhello")], "{text}");
    }
}

#[test]
fn every_subtitle_format_comes_back_as_it_was_written() {
    let cue = |start, end, text: &str| Cue {
        start: start * S / 1000,
        duration: (end - start) * S / 1000,
        text: text.to_owned(),
        words: Vec::new(),
        style: Default::default(),
    };
    let cues = [
        cue(0, 1500, "첫 줄\n둘째 줄"),
        cue(1500, 2000, "바로 뒤"),
        cue(3_723_004, 3_724_000, "R&D <3 --> &lt;"),
    ];
    for format in SubtitleFormat::ALL {
        let text = format.write(&cues);
        assert_eq!(read_cues(&text).unwrap(), (cues.to_vec(), 0), "{text}");
    }
}
