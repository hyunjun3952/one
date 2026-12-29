//! Subtitle files as they come from elsewhere.
use one_core::{Cue, Project, SECOND, SubtitleFormat, read_cues};
use std::time::{Duration, Instant};

/// Reading once took the square of the length: minutes for files of this size, with the window frozen.
#[test]
fn a_large_file_of_open_brackets_or_equal_times_is_read_at_once() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\n";
    let files = [
        ("smi <", format!("<sync start=1>{}", "<".repeat(2 << 20))),
        ("smi <!--", format!("<sync start=1>{}", "<!--".repeat(1 << 19))),
        ("smi <a", format!("<sync start=1>{}>", "<a".repeat(1 << 20))),
        ("smi times", "<SYNC Start=1>a".repeat(1 << 17)),
        ("srt <", format!("{srt}{}", "<".repeat(2 << 20))),
        ("srt {", format!("{srt}{}", "{\\".repeat(1 << 20))),
        ("srt one time", format!("{srt}abcdefgh\n\n").repeat(1 << 16)),
        ("srt blocks", format!("{srt}{}", "\n\na".repeat(1 << 19))),
        ("vtt <!--", format!("WEBVTT\n\n{srt}{}", "<!--".repeat(1 << 19))),
    ];
    for (name, text) in files {
        let began = Instant::now();
        let (cues, _) = read_cues(&text).unwrap();
        Project::default().set_cues(cues);
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "{name}: {:?}",
            began.elapsed()
        );
    }
}

#[test]
fn markup_goes_and_an_open_bracket_stays() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>a</i> < b <b>c</b> {d}\n\ne\n";
    assert_eq!(read_cues(srt).unwrap().0[0].text, "a < b c {d}\ne");
    let smi = "<SAMI><!-- <b>no</b> --><SYNC Start=1000><!-->a &lt; <i>b</i> < c";
    assert_eq!(read_cues(smi).unwrap().0[0].text, "a < b < c");
}

#[test]
fn a_text_of_a_smi_file_ends_at_the_next_of_its_language() {
    let smi = "<SYNC Start=1000><P Class=KR>가<SYNC Start=1000><P Class=EN>a\
        <SYNC Start=2000><P Class=EN>b<SYNC Start=4000><P Class=KR>나<SYNC Start=5000>&nbsp;";
    let cues = read_cues(smi).unwrap().0;
    let seen: Vec<_> = cues.iter().map(|c| (c.text.as_str(), c.duration / SECOND)).collect();
    assert_eq!(seen, [("가", 3), ("a", 1), ("b", 3), ("나", 1)]);
}

/// Words that look like a part of the file made other subtitles of it, here and in every player.
#[test]
fn the_words_of_a_cue_never_become_other_cues() {
    let says = |start: i64, text: &str| Cue {
        start: start * SECOND,
        duration: SECOND,
        text: text.to_owned(),
        ..Default::default()
    };
    let cues = [
        says(1, "a\n5\n00:00:07,000 --> 00:00:08,000\nb"),
        says(3, "a\r\r00:00:07.000 --> 00:00:08.000\r--->\rb"),
        says(5, "<SYNC Start=1>a\nb"),
    ];
    for format in SubtitleFormat::ALL {
        let read = read_cues(&format.write(&cues)).unwrap().0;
        let times: Vec<_> = read.iter().map(|c| (c.start / SECOND, c.duration / SECOND)).collect();
        assert_eq!(times, [(1, 1), (3, 1), (5, 1)], "{format:?}");
        assert!(
            read.iter().all(|c| c.text.contains('a') && c.text.contains('b')),
            "{format:?}"
        );
    }
}

#[test]
fn a_time_past_the_limit_is_left_out() {
    let smi = format!("<SYNC Start={}>a<SYNC Start=1000>b<SYNC Start=2000>&nbsp;", i64::MAX);
    let (cues, skipped) = read_cues(&smi).unwrap();
    assert_eq!((cues.len(), cues[0].start, skipped), (1, SECOND, 1));
}
