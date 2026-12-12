//! Speed ramps, titles, adjustment layers, blend modes and nested sequences.
use crate::*;

const S: Time = SECOND;

/// One 10 s recording with picture and one audio stream, 60 fps.
fn project() -> (Project, u32, u32) {
    let mut p = Project::default();
    let info = Some(VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    });
    let m = p.add_media("a.mkv".into(), 10 * S, info, 1);
    let g = p.append(m).unwrap();
    let video = p.tracks[0].clips[0].id;
    (p, g, video)
}

fn near(a: Time, b: Time) -> bool {
    (a - b).abs() <= S / 50
}

fn videos(p: &Project) -> Vec<&Track> {
    p.tracks.iter().filter(|t| t.kind == TrackKind::Video).collect()
}

#[test]
fn a_speed_ramp_uses_the_same_source_over_the_average_speed() {
    let (mut p, g, v) = project();
    assert!(p.set_ramp(g, 100, 300));
    let c = p.clip(v).unwrap();
    assert_eq!((c.duration, c.speed, c.ramp), (5 * S, 100, Some(300)));
    assert_eq!(c.source_len(), 10 * S);
    // Half way through, speed is 200 % and a bit under half of the source has gone by.
    assert_eq!(c.speed_at(5 * S / 2), 200);
    assert_eq!(c.source_at(5 * S / 2), 15 * S / 4);
    assert_eq!(c.source_at(5 * S), 10 * S);
    // Both halves of a cut show what the whole showed.
    p.split(5 * S / 2, None);
    let (a, b) = (&p.tracks[0].clips[0], &p.tracks[0].clips[1]);
    assert_eq!((a.ramp, b.speed, b.ramp), (Some(200), 200, Some(300)));
    assert!(near(b.source_at(0), 15 * S / 4) && near(b.source_at(b.duration), 10 * S));
    // A constant speed ends the ramp.
    assert!(p.set_speed(p.tracks[0].clips[0].group, 100));
    assert_eq!(p.tracks[0].clips[0].ramp, None);
}

#[test]
fn silences_of_a_ramped_clip_follow_its_changing_speed() {
    let (mut p, g, v) = project();
    assert!(p.set_ramp(g, 100, 300));
    // Quiet from 3.75 s of the source, which this ramp reaches after 2.5 s.
    let mut wave = vec![200u8; 1000];
    wave[375..].fill(0);
    let found = p.silences(1, |_, _| Some(&wave), 10, S, 0);
    let end = p.clip(v).unwrap().duration;
    assert!(
        found.len() == 1 && near(found[0].0, 5 * S / 2) && near(found[0].1, end),
        "{found:?}"
    );
}

#[test]
fn a_title_goes_above_the_picture_and_stretches_without_limit() {
    let (mut p, _, _) = project();
    let id = p.add_title(2 * S, 3 * S, Title::default()).unwrap();
    assert_eq!(videos(&p).len(), 2);
    assert_eq!(videos(&p)[1].clips[0].id, id);
    assert_eq!(p.layers(3 * S).len(), 2);
    assert!(p.trim(id, Edge::Start, 0) && p.trim(id, Edge::End, 30 * S));
    let c = p.clip(id).unwrap();
    assert_eq!((c.start, c.duration), (0, 30 * S));
    // Each half of a cut title has its own text.
    p.split(10 * S, Some(c.group));
    let [a, b] = [0, 1].map(|i| videos(&p)[1].clips[i].media);
    assert_ne!(a, b);
    p.set_title(
        b,
        Title {
            text: "둘".into(),
            ..Title::default()
        },
    );
    assert_ne!(p.title(a).unwrap().text, "둘");
}

#[test]
fn a_title_does_not_decide_the_format_of_the_video_imported_later() {
    let mut p = Project::default();
    p.add_title(0, S, Title::default()).unwrap();
    let info = Some(VideoInfo {
        width: 1280,
        height: 720,
        rate: Rate { num: 30, den: 1 },
    });
    let m = p.add_media("a.mkv".into(), 10 * S, info, 0);
    p.append(m);
    assert_eq!((p.size, p.rate.num), ((1280, 720), 30));
}

#[test]
fn an_entrance_moves_only_the_start_of_a_clip() {
    let (mut p, _, v) = project();
    p.set_enter(v, Anim::Fade);
    assert_eq!(p.layers(0)[0].opacity, 0.0);
    assert!(p.layers(S / 4)[0].opacity > 0.4);
    assert_eq!(p.layers(2 * S)[0].opacity, 1.0);
    p.set_enter(v, Anim::Rise);
    assert!(p.layers(S / 8)[0].transform.y > 0.0);
    assert_eq!(p.layers(2 * S)[0].transform, Transform::default());
    p.set_enter(v, Anim::Pop);
    assert!(p.layers(S / 8)[0].transform.scale < 1.0);
    p.set_enter(v, Anim::Reveal);
    assert!(p.layers(S / 8)[0].transform.crop[2] > 0.5);
    p.split(4 * S, None);
    assert_eq!(p.tracks[0].clips[1].enter, Anim::None);
}

#[test]
fn nesting_folds_clips_into_one_and_unnesting_brings_them_back() {
    let (mut p, _, _) = project();
    let title = p.add_title(S, 2 * S, Title::default()).unwrap();
    p.split(4 * S, None);
    let picked = [p.tracks[0].clips[0].id, title];
    let g = p.nest(&picked).unwrap();
    let outer: Vec<&Clip> = p.group(g).collect();
    assert_eq!(outer.len(), 2, "one picture and one sound");
    assert_eq!((outer[0].start, outer[0].duration), (0, 4 * S));
    let inner = p.sequence(outer[0].media).unwrap();
    assert_eq!(inner.duration(), 4 * S);
    assert_eq!(inner.layers(2 * S).len(), 2);
    assert_eq!(p.files(), vec![std::path::Path::new("a.mkv")]);
    assert_eq!(p.layers(2 * S).len(), 1);
    // Trimmed, only what is left comes out.
    let id = p.group(g).next().unwrap().id;
    p.trim(id, Edge::End, 3 * S);
    assert!(p.unnest(g));
    assert_eq!(p.layers(2 * S).len(), 2);
    assert_eq!(p.tracks[0].clips[0].duration, 3 * S);
    assert!(p.clips().all(|c| p.sequence(c.media).is_none()));
    let mut ids: Vec<u32> = p.clips().map(|c| c.id).chain(p.media.iter().map(|m| m.id)).collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count, "ids stay unique");
}

#[test]
fn relinking_reaches_into_nested_sequences() {
    let (mut p, _, v) = project();
    p.nest(&[v]).unwrap();
    let info = Some(VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    });
    p.relink(p.media[0].id, "b.mkv".into(), 10 * S, info, 1).unwrap();
    assert_eq!(p.files(), vec![std::path::Path::new("b.mkv")]);
}

#[test]
fn new_work_survives_a_save_and_a_damaged_file_is_refused() {
    let (mut p, g, v) = project();
    p.set_ramp(g, 50, 200);
    p.set_blend(v, Blend::Screen);
    p.set_look(
        v,
        Look {
            lift: [0.1, 0.0, 0.0],
            curves: [[0.0, 0.1, 0.2, 0.1, 0.0]; 4],
            key: Some(Key::default()),
            mask: Some(Mask::default()),
            ..Look::default()
        },
    );
    p.add_title(0, S, Title::default()).unwrap();
    p.add_adjustment(0, S).unwrap();
    p.nest(&[v]).unwrap();
    let path = std::env::temp_dir().join(format!("one-m5-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"ramp\": 200"));
    std::fs::write(&path, text.replace("\"ramp\": 200", "\"ramp\": 100000")).unwrap();
    assert!(load(&path).is_err(), "a bad value inside a nested sequence");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn narration_does_not_land_on_the_music_that_ducks() {
    let (mut p, _, _) = project();
    let m = p.add_media("n.wav".into(), 2 * S, None, 1);
    let music = TrackMix {
        duck: true,
        ..TrackMix::default()
    };
    p.overlay(m, 20 * S);
    p.set_mix(1, music);
    let g = p.overlay(m, 40 * S).unwrap();
    let id = p.group(g).next().unwrap().id;
    let track = p.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == id)).unwrap();
    assert!(!track.mix.duck);
}

#[test]
fn a_curve_passes_through_its_points() {
    let points = [0.0, 0.1, -0.2, 0.0, 0.3];
    for (i, want) in points.into_iter().enumerate() {
        assert!((Look::bend(&points, i as f32 / 4.0) - want).abs() < 1e-6);
    }
}

#[test]
fn a_refused_relink_changes_nothing() {
    let (mut p, _, v) = project();
    p.nest(&[v]).unwrap();
    // Long enough for the outer project, which only has the nest, but not for the clip inside.
    let before = p.clone();
    let info = Some(VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    });
    assert!(p.relink(p.media[0].id, "short.mkv".into(), S, info, 1).is_err());
    assert_eq!(p, before);
}

#[test]
fn a_ramped_clip_stretches_along_its_speed_line() {
    let (mut p, g, v) = project();
    p.split(8 * S, None);
    let rest = p.tracks[0].clips[1].group;
    p.delete(rest, false);
    // 8 s of source at 100 % rising to 300 %: 4 s on the timeline, 2 s of source left over.
    assert!(p.set_ramp(g, 100, 300));
    let before = p.clip(v).unwrap().source_at(2 * S);
    p.trim(v, Edge::End, 5 * S);
    let c = p.clip(v).unwrap();
    assert!(c.duration > 4 * S, "{}", c.duration);
    assert!(c.ramp > Some(300), "the line goes on: {:?}", c.ramp);
    assert!(near(c.source_at(2 * S), before), "what was shown before stays");
    // It stops where the recording ends.
    p.trim(v, Edge::End, 60 * S);
    let c = p.clip(v).unwrap();
    assert!(c.source_in + c.source_len() <= 10 * S);
}

#[test]
fn a_ramped_clip_gets_its_start_back_after_a_trim() {
    let (mut p, g, v) = project();
    assert!(p.set_ramp(g, 100, 300));
    p.trim(v, Edge::Start, 2 * S);
    p.trim(v, Edge::Start, 0);
    let c = p.clip(v).unwrap();
    assert!(c.start < S / 50, "{}", c.start);
    assert!(
        c.source_in < S / 10 && (99..=101).contains(&c.speed),
        "{} {}",
        c.source_in,
        c.speed
    );
}

#[test]
fn the_cuts_and_files_inside_a_nested_sequence_are_seen_from_outside() {
    let (mut p, g, _) = project();
    p.split(4 * S, None);
    let later = p.tracks[0].clips[1].group;
    let nested = p.nest(&[p.tracks[0].clips[0].id, p.tracks[0].clips[1].id]);
    assert!(nested.is_some() && g != later);
    assert!(p.cuts().contains(&(4 * S)), "{:?}", p.cuts());
    let files = p.file_layers(5 * S);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].media.path, std::path::Path::new("a.mkv"));
    assert!(near(files[0].source, 5 * S) && files[0].speed == 100);
    // At double speed the cut comes twice as soon.
    let outer = p.tracks[0].clips[0].group;
    assert!(p.set_speed(outer, 200));
    assert!(p.cuts().iter().any(|&c| near(c, 2 * S)), "{:?}", p.cuts());
    assert_eq!(p.file_layers(3 * S)[0].speed, 200);
}

#[test]
fn a_sequence_edited_inside_goes_back_and_its_clips_fit_the_new_length() {
    let (mut p, _, v) = project();
    let g = p.nest(&[v]).unwrap();
    let media = p.group(g).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    // Something new inside must not take an id that is used outside.
    let added = inner.add_media("b.mkv".into(), S, None, 1);
    assert!(p.media(added).is_none() && p.clips().all(|c| c.id != added));
    let clip = inner.tracks[0].clips[0].id;
    inner.trim(clip, Edge::End, 3 * S);
    let audio = inner.clips().find(|c| c.id != clip).unwrap().id;
    inner.trim(audio, Edge::End, 3 * S);
    assert!(p.set_sequence(media, inner.clone()));
    assert_eq!(p.sequence(media), Some(&inner));
    assert_eq!(p.media(media).unwrap().duration, 3 * S);
    assert!(p.group(g).all(|c| (c.start, c.duration) == (0, 3 * S)));
    assert!(p.add_media("c.mkv".into(), S, None, 1) > added);
}

#[test]
fn an_emptied_sequence_leaves_with_its_clips() {
    let (mut p, _, v) = project();
    let g = p.nest(&[v]).unwrap();
    let media = p.group(g).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    inner.tracks.iter_mut().for_each(|t| t.clips.clear());
    assert!(p.set_sequence(media, inner));
    assert_eq!((p.clips().count(), p.media(media)), (0, None));
}
