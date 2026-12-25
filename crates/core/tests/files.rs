//! What a project may hold is what its file can hold: every state an edit makes saves and loads back.
mod common;
use common::*;
use one_core::{Cue, Project, load, srt};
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
