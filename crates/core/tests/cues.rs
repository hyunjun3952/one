//! Subtitles and markers stay with the pictures they are about when something over those is taken out or retimed.
mod common;
use common::*;
use one_core::{Cue, CueStyle, Project, TrackKind};

/// S1-4: the recording runs on under both titles, so the words on it do not move.
#[test]
fn ripple_deleting_a_title_over_one_recording_leaves_the_words_though_another_title_follows() {
    let (mut p, _) = film(60);
    let first = title(&mut p, 2, 2);
    let second = title(&mut p, 10, 2);
    say(&mut p, &[1, 2, 3, 11, 30]);
    assert!(p.delete(&[first], true));
    assert_eq!(said(&p), [1000, 2000, 3000, 11000, 30000]);
    assert_eq!(marked(&p), said(&p));
    assert_eq!(
        p.group(second).next().unwrap().start,
        8 * S,
        "the titles still close up"
    );
}

/// S1-4, further on: a second recording that closes up takes its own words along.
#[test]
fn words_on_a_recording_that_closes_up_go_with_it_and_those_before_it_stay() {
    let (mut p, group) = film(60);
    p.split(20 * S, None);
    let later = p.tracks[0].clips[1].group;
    p.move_group(later, 5 * S);
    let first = title(&mut p, 2, 2);
    title(&mut p, 10, 2);
    say(&mut p, &[3, 19, 26, 40]);
    assert!(p.delete(&[first], true));
    assert_eq!(p.group(later).next().unwrap().start, 23 * S);
    assert_eq!(p.group(group).next().unwrap().start, 0);
    assert_eq!(said(&p), [3000, 19000, 24000, 38000]);
}

/// A recording on another track that starts where the first ends does not slide over it.
#[test]
fn recordings_on_alternate_tracks_stay_in_step_when_a_title_goes() {
    let (mut p, _) = film(20);
    let next = cover(&mut p, 20, 20);
    let first = title(&mut p, 2, 2);
    title(&mut p, 10, 2);
    say(&mut p, &[3, 21]);
    assert!(p.delete(&[first], true));
    assert_eq!(p.group(next).next().unwrap().start, 20 * S);
    assert_eq!(said(&p), [3000, 21000]);
}

/// What is cut out of the lowest picture still takes its words, whatever lies over it.
#[test]
fn words_follow_the_lowest_picture_under_a_longer_overlay() {
    let (mut p, _) = film(60);
    p.split(10 * S, None);
    p.split(20 * S, None);
    let middle = p.tracks[0].clips[1].group;
    let camera = cover(&mut p, 0, 60);
    say(&mut p, &[5, 15, 30]);
    assert!(p.delete(&[middle], true));
    assert_eq!(p.group(camera).next().unwrap().start, 0);
    assert_eq!(said(&p), [5000, 20000]);
}

/// Music under a cut does not hold the ripple or the words back.
#[test]
fn music_under_a_cut_lets_the_words_close_up() {
    let mut p = Project::default();
    let media = p.add_media("silent.mkv".into(), 60 * S, Some(video(1920, 1080)), 0);
    p.append(media).unwrap();
    p.split(10 * S, None);
    p.split(20 * S, None);
    let music = p.add_media("music.mp3".into(), 100 * S, None, 1);
    p.overlay(music, 0).unwrap();
    say(&mut p, &[5, 15, 30]);
    let middle = p.tracks[0].clips[1].group;
    assert!(p.delete(&[middle], true));
    assert_eq!(said(&p), [5000, 20000]);
}

/// S1-5: faster or slower, the overlay changes nothing about the words on the recording under it.
#[test]
fn a_new_speed_of_an_overlay_leaves_the_words_on_the_recording_under_it() {
    for (percent, end) in [(200, 4), (50, 10), (-100, 6), (0, 6)] {
        let (mut p, _) = film(60);
        let overlay = cover(&mut p, 2, 4);
        cover(&mut p, 20, 3);
        say(&mut p, &[1, 3, 5, 7, 30]);
        assert!(p.set_speed(overlay, percent));
        assert_eq!(p.group(overlay).next().unwrap().end(), end * S, "{percent}");
        assert_eq!(said(&p), [1000, 3000, 5000, 7000, 30000], "{percent}");
        assert_eq!(marked(&p), said(&p), "{percent}");
    }
}

/// Over what stays under an overlay that gets shorter there may be words already.
#[test]
fn a_faster_overlay_past_the_end_of_the_film_loses_no_words_or_markers() {
    let (mut p, _) = film(10);
    let overlay = cover(&mut p, 5, 10);
    say(&mut p, &[7, 11, 13]);
    p.subtitles[1].words = vec![0, S / 2];
    assert!(p.set_speed(overlay, 200));
    // Each half as far into the overlay as before.
    assert_eq!(said(&p), [7000, 8000, 9000]);
    assert_eq!(marked(&p), said(&p));
    assert_eq!((p.subtitles[1].duration, p.subtitles[1].words[1]), (S / 2, S / 4));

    let (mut p, _) = film(10);
    let overlay = cover(&mut p, 5, 10);
    say(&mut p, &[8, 11, 12, 13]);
    assert!(p.set_speed(overlay, 200));
    // Where the film has its own words, the others go right after them.
    assert_eq!(said(&p), [8000, 9000, 9000 + 1000 / 60, 9000 + 2000 / 60]);
    assert!(p.subtitles.array_windows().all(|[a, b]| a.end() <= b.start));
    assert_eq!(p.markers.len(), 4);
    assert!(Folder::new("overlay-words").round_trip(&p).is_ok());
}

/// Nothing else is there that the words of a recorded voice could be about.
#[test]
fn a_new_speed_of_a_sound_alone_takes_its_words_along() {
    let mut p = Project::default();
    let voice = p.add_media("voice.wav".into(), 20 * S, None, 1);
    let group = p.append(voice).unwrap();
    p.append(voice).unwrap();
    say(&mut p, &[4, 18, 24]);
    assert!(p.set_speed(group, 200));
    assert_eq!(said(&p), [2000, 9000, 14000]);
    assert_eq!(marked(&p), said(&p));
}

/// S1-5 for a sound alone, and for a recording after the one that stays.
#[test]
fn a_new_speed_of_a_sound_moves_only_the_words_on_what_it_pushes() {
    let (mut p, _) = film(60);
    p.split(20 * S, None);
    let sound = p.add_media("effect.wav".into(), 4 * S, None, 1);
    let sound = p.overlay(sound, 2 * S).unwrap();
    say(&mut p, &[3, 7, 30]);
    assert!(p.set_speed(sound, 50));
    let v1: Vec<_> = p.tracks[0].clips.iter().map(|c| c.start / S).collect();
    assert_eq!(v1, [0, 24]);
    assert_eq!(said(&p), [3000, 7000, 34000]);
}

/// The words over the retimed recording itself still keep their place in it.
#[test]
fn a_new_speed_of_the_lowest_picture_takes_its_words_along_under_an_overlay() {
    let (mut p, group) = film(10);
    cover(&mut p, 0, 60);
    say(&mut p, &[4, 6]);
    assert!(p.set_speed(group, 200));
    assert_eq!(said(&p), [2000, 3000]);
    assert_eq!(p.tracks_of(TrackKind::Video).len(), 2);
}

/// The film stays under a source put in over it, so the words on it do too.
#[test]
fn inserting_over_a_locked_film_leaves_its_words_and_markers() {
    let (mut p, _) = film(20);
    cover(&mut p, 20, 10);
    p.tracks[0].locked = true;
    p.tracks[1].locked = true;
    say(&mut p, &[3, 10, 21]);
    let extra = p.add_media("extra.mkv".into(), 2 * S, Some(video(1920, 1080)), 0);
    p.insert_range(extra, 0, 2 * S, 5 * S).unwrap();
    // The recording after the film moves on, with its own words.
    assert_eq!(said(&p), [3000, 10000, 23000]);
    assert_eq!(marked(&p), said(&p));
    // Nothing but the film: no word moves, not even one after it.
    let (mut p, _) = film(20);
    p.tracks[0].locked = true;
    p.tracks[1].locked = true;
    say(&mut p, &[3, 10, 21]);
    let source = p.media[0].id;
    p.insert_range(source, 0, 2 * S, 5 * S).unwrap();
    assert_eq!(said(&p), [3000, 10000, 21000]);
}

/// A cue of 3 s at 2 s that says "음 하나" and "둘 셋" on two lines, a word at 0, 0.4, 1 and 2 s.
fn heard() -> Cue {
    Cue {
        start: 2 * S,
        duration: 3 * S,
        text: "음 하나\n둘 셋".to_owned(),
        words: vec![0, 2 * S / 5, S, 2 * S],
        style: Default::default(),
    }
}

#[test]
fn a_word_that_is_cut_out_leaves_the_text_of_its_subtitle() {
    let frame = S / 60;
    // A cut runs from whole frame to whole frame, so it may miss a little of the word on either side.
    for (from, to, text, words) in [
        (2 * S + frame, 2 * S + 2 * S / 5 - frame, "하나\n둘 셋", 3),
        (3 * S + frame, 4 * S - frame, "음 하나\n셋", 3),
        (2 * S, 4 * S, "셋", 1),
        // A pause after a word is no word.
        (3 * S + S / 2, 4 * S - frame, "음 하나\n둘 셋", 4),
        // Around the end of a word, a hair into the next one.
        (3 * S, 4 * S + frame, "음 하나\n셋", 3),
        (6 * S, 7 * S, "음 하나\n둘 셋", 4),
    ] {
        let (mut p, _) = film(20);
        p.set_cues(vec![heard()]);
        assert!(p.remove_ranges(&[(from, to)]));
        assert_eq!(
            (p.subtitles[0].text.as_str(), p.subtitles[0].words.len()),
            (text, words)
        );
    }
}

#[test]
fn cutting_words_leaves_a_translation_and_text_without_word_times() {
    let (mut p, _) = film(20);
    let typed = Cue {
        start: 10 * S,
        words: Vec::new(),
        ..heard()
    };
    p.set_cues(vec![heard(), typed.clone()]);
    p.add_translation(&[
        Cue {
            text: "one two three".to_owned(),
            ..heard()
        },
        Cue {
            text: "typed".to_owned(),
            ..typed
        },
    ])
    .unwrap();
    p.remove_ranges(&[(2 * S, 3 * S), (10 * S, 11 * S)]);
    let texts = |p: &Project| p.subtitles.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&p), ["둘 셋\none two three", "음 하나\n둘 셋\ntyped"]);
    // Every word is cut, though not every frame: no translation of nothing is left for a moment.
    p.remove_ranges(&[(2 * S + S / 60, 4 * S - S / 60)]);
    assert_eq!(texts(&p), ["음 하나\n둘 셋\ntyped"]);
}

/// Any edit that closes up cuts the words with the sound, not only the one that cuts words.
#[test]
fn a_ripple_delete_takes_the_words_of_its_clip() {
    let (mut p, _) = film(20);
    p.split(3 * S, None);
    p.split(4 * S, None);
    p.set_cues(vec![heard()]);
    let middle = p.tracks[0].clips[1].group;
    assert!(p.delete(&[middle], true));
    assert_eq!(p.subtitles[0].text, "음 하나\n셋");
}

fn texts(p: &Project) -> Vec<(i64, i64, &str)> {
    let ms = S / 1000;
    let cue = |c: &Cue| (c.start / ms, c.end() / ms);
    p.subtitles
        .iter()
        .map(|c| (cue(c).0, cue(c).1, c.text.as_str()))
        .collect()
}

#[test]
fn a_subtitle_is_split_between_the_words_heard_before_and_after() {
    let (mut p, _) = film(20);
    p.set_cues(vec![heard()]);
    // A frame after 둘 began at 3 s, as a playhead set by ear is.
    assert!(p.split_cue(3 * S + S / 60));
    assert_eq!(texts(&p), [(2000, 3016, "음 하나"), (3016, 5000, "둘 셋")]);
    assert_eq!([0, S].map(|t| p.subtitles[1].word_at(t)), [0, 1]);
    assert!(!p.split_cue(2 * S) && !p.split_cue(10 * S), "nothing to split there");
    assert!(p.merge_cue(0));
    assert_eq!(texts(&p), [(2000, 5000, "음 하나 둘 셋")]);
    assert_eq!(p.subtitles[0].words, heard().words);
    assert!(!p.merge_cue(0), "none follows");
}

#[test]
fn a_subtitle_without_word_times_is_split_by_its_letters_and_never_into_an_empty_one() {
    let typed = |text: &str| Cue {
        text: text.to_owned(),
        words: Vec::new(),
        ..heard()
    };
    for (text, at, left, right) in [
        (
            "첫 줄입니다\n둘째 줄입니다",
            7 * S / 2 - S / 10,
            "첫 줄입니다",
            "둘째 줄입니다",
        ),
        // Two languages: each half has both.
        (
            "안녕 여러분\nhello everyone",
            7 * S / 2,
            "안녕\nhello",
            "여러분\neveryone",
        ),
        ("하나 둘 셋", 2 * S + S / 60, "하나", "둘 셋"),
        ("하나 둘 셋", 5 * S - S / 60, "하나 둘", "셋"),
        ("하나", 3 * S, "하나", "하나"),
        ("", 3 * S, "", ""),
    ] {
        let mut p = Project::default();
        p.set_cues(vec![typed(text)]);
        assert!(p.split_cue(at));
        let parts: Vec<&str> = p.subtitles.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(parts, [left, right]);
    }
}

#[test]
fn a_translation_stays_under_both_parts_and_ends_the_word_times_of_a_merged_subtitle() {
    let mut p = Project::default();
    p.set_cues(vec![heard()]);
    let line = Cue {
        text: "one two three".to_owned(),
        ..heard()
    };
    p.add_translation(&[line]).unwrap();
    p.split_cue(3 * S);
    let parts: Vec<&str> = p.subtitles.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(parts, ["음 하나\none two three", "둘 셋\none two three"]);
    p.merge_cue(0);
    assert_eq!(p.subtitles[0].text, "음 하나\none two three\n둘 셋\none two three");
    assert!(p.subtitles[0].words.is_empty());
}

/// What is said across the insert point goes on after it, with the picture.
#[test]
fn a_subtitle_across_an_insert_is_cut_with_the_film() {
    let (mut p, _) = film(20);
    let source = p.media[0].id;
    p.add_cue(4 * S, 3 * S, "가 나 다");
    p.subtitles[0].words = vec![0, 2 * S, 5 * S / 2];
    p.insert_range(source, 0, 2 * S, 5 * S).unwrap();
    let spans: Vec<_> = p.subtitles.iter().map(|c| (c.start / S, c.end() / S)).collect();
    assert_eq!(spans, [(4, 5), (7, 9)]);
    assert!(p.subtitles.iter().all(|c| c.text == "가 나 다"));
    assert_eq!([0, S].map(|t| p.subtitles[1].word_at(t)), [0, 1]);
    // Past the film nothing goes on: the subtitle only ends there.
    let (mut p, _) = film(20);
    p.add_cue(19 * S, 3 * S, "끝");
    p.insert_range(source, 0, 2 * S, 20 * S).unwrap();
    let spans: Vec<_> = p.subtitles.iter().map(|c| (c.start / S, c.end() / S)).collect();
    assert_eq!(spans, [(19, 20)]);
}

/// Speech recognition writes a name wrong everywhere: one replacement puts it right.
#[test]
fn replacing_words_keeps_the_heard_times_that_still_fit_and_drops_cues_left_empty() {
    let cue = |start: i64, text: &str, words: &[i64]| Cue {
        start: start * S,
        duration: 2 * S,
        text: text.to_owned(),
        words: words.iter().map(|w| w * S / 2).collect(),
        style: Default::default(),
    };
    let (mut p, _) = film(60);
    p.subtitles = vec![
        cue(0, "One 편집기", &[0, 1]),
        cue(3, "그 one, ONE", &[0, 1, 2]),
        cue(6, "one", &[0]),
        cue(9, "둘째", &[0]),
    ]
    .into();
    let kept = p.subtitles[3].clone();
    assert_eq!(p.replace_in_cues("", "x"), 0);
    assert_eq!(p.replace_in_cues("oNe", "원"), 3);
    assert_eq!(p.subtitles[0], cue(0, "원 편집기", &[0, 1]));
    assert_eq!(p.subtitles[1], cue(3, "그 원, 원", &[0, 1, 2]));
    // Another count of words: their times are guessed again.
    assert_eq!(p.replace_in_cues("원 편집기", "one 영상 편집기"), 1);
    assert_eq!(p.subtitles[0], cue(0, "one 영상 편집기", &[]));
    assert_eq!(p.replace_in_cues("원", ""), 2);
    assert_eq!(p.subtitles.len(), 3, "the third said nothing else");
    assert_eq!(p.subtitles[2], kept);
    // What is put in is not looked through again, and letters that grow in small print are.
    p.subtitles[2].text = "aaa İstanbul".to_owned();
    p.replace_in_cues("a", "aa");
    assert_eq!(p.subtitles[2].text, "aaaaaa İstaanbul");
    assert_eq!(p.replace_in_cues("İSTAA", "이스타"), 1);
    assert_eq!(p.subtitles[2].text, "aaaaaa 이스타nbul");
}

#[test]
fn a_cue_keeps_its_own_style_through_edits_and_the_file() {
    let (mut p, _) = film(20);
    say(&mut p, &[1, 5, 12]);
    let own = CueStyle {
        color: Some([255, 0, 0]),
        size: Some(0.1),
        bottom: None,
    };
    p.subtitles[1].style = own;
    p.style.bottom = 0.5;
    let looks = p.subtitles[1].styled(&p.style);
    assert_eq!((looks.color, looks.size, looks.bottom), ([255, 0, 0], 0.1, 0.5));
    assert_eq!(p.subtitles[0].styled(&p.style), p.style);
    // Cut in two, both halves have it; what is before a cue gives its style to both.
    let (start, end) = (p.subtitles[1].start, p.subtitles[1].end());
    p.set_cue(1, start, end + S, "하나 둘");
    assert!(p.split_cue(start + S));
    let styles = |p: &Project| p.subtitles.iter().map(|c| c.style).collect::<Vec<_>>();
    let none = CueStyle::default();
    assert_eq!(styles(&p), [none, own, own, none]);
    p.remove_ranges(&[(2 * S, 3 * S)]);
    assert_eq!(styles(&p), [none, own, own, none]);
    assert!(p.merge_cue(2));
    assert_eq!(styles(&p), [none, own, own]);
    assert!(p.merge_cue(0));
    assert_eq!(styles(&p), [none, own]);
    let folder = Folder::new("cue-style");
    assert_eq!(folder.round_trip(&p).unwrap(), p);
    p.subtitles[1].style.size = Some(9.0);
    assert!(folder.round_trip(&p).is_err());
}
