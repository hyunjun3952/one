//! Speed ramps, titles, adjustment layers, blend modes and nested sequences.
use crate::tests::support::one_recording;
use crate::*;

const S: Time = SECOND;

fn near(a: Time, b: Time) -> bool {
    (a - b).abs() <= S / 50
}

fn videos(p: &Project) -> Vec<&Track> {
    p.tracks.iter().filter(|t| t.kind == TrackKind::Video).collect()
}

/// The recording made into a sequence: the group of its clips, the sequence and what is inside.
fn nested_recording() -> (Project, u32, u32, Project) {
    let (mut p, _, v) = one_recording();
    let g = p.nest(&[v]).unwrap();
    let media = p.group(g).next().unwrap().media;
    let inner = p.open_sequence(media).unwrap();
    (p, g, media, inner)
}

#[test]
fn a_speed_ramp_uses_the_same_source_over_the_average_speed() {
    let (mut p, g, v) = one_recording();
    assert!(p.set_ramp(g, 100, 300));
    let c = p.clip(v).unwrap();
    assert_eq!((c.duration, c.speed, c.ramp), (5 * S, NORMAL, Some(3 * NORMAL)));
    assert_eq!(c.source_len(), 10 * S);
    // Half way through, speed is 200 % and a bit under half of the source has gone by.
    assert_eq!(c.speed_at(5 * S / 2), 2 * NORMAL);
    assert_eq!(c.source_at(5 * S / 2), 15 * S / 4);
    assert_eq!(c.source_at(5 * S), 10 * S);
    // Both halves of a cut show what the whole showed.
    p.split(5 * S / 2, None);
    let (a, b) = (&p.tracks[0].clips[0], &p.tracks[0].clips[1]);
    assert_eq!(
        (a.ramp, b.speed, b.ramp),
        (Some(2 * NORMAL), 2 * NORMAL, Some(3 * NORMAL))
    );
    assert!(near(b.source_at(0), 15 * S / 4) && near(b.source_at(b.duration), 10 * S));
    // A constant speed ends the ramp.
    assert!(p.set_speed(p.tracks[0].clips[0].group, 100));
    assert_eq!(p.tracks[0].clips[0].ramp, None);
}

#[test]
fn subtitles_and_markers_keep_their_place_in_a_picture_that_gets_or_loses_a_ramp() {
    let (mut p, g, v) = one_recording();
    let at = 6 * S;
    p.toggle_marker(at);
    p.add_cue(at, S, "a");
    for (from, to) in [(100, 300), (400, 50), (100, 100), (50, 800), (200, 200)] {
        assert!(p.set_ramp(g, from, to));
        let c = p.clip(v).unwrap();
        let cue = &p.subtitles[0];
        for (t, source) in [(p.markers[0].at, at), (cue.start, at), (cue.end(), at + S)] {
            assert!((c.source_at(t - c.start) - source).abs() < 100, "{from} to {to}");
        }
    }
}

#[test]
fn silences_of_a_ramped_clip_follow_its_changing_speed() {
    let (mut p, g, v) = one_recording();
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
    let (mut p, _, _) = one_recording();
    let id = p.add_title(2 * S, 3 * S, Title::default());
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
    p.add_title(0, S, Title::default());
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
    let (mut p, _, v) = one_recording();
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
    let (mut p, _, _) = one_recording();
    let title = p.add_title(S, 2 * S, Title::default());
    p.split(4 * S, None);
    let picked = [p.tracks[0].clips[0].id, title];
    let g = p.nest(&picked).unwrap();
    let outer: Vec<&Clip> = p.group(g).collect();
    assert_eq!(outer.len(), 2, "one picture and one sound");
    assert_eq!((outer[0].start, outer[0].duration), (0, 4 * S));
    let inner = p.sequence(outer[0].media).unwrap();
    assert_eq!(inner.duration(), 4 * S);
    assert_eq!(inner.layers(2 * S).len(), 2);
    assert_eq!(p.files_read(), [std::path::PathBuf::from("a.mkv")]);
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
    let (mut p, _, v) = one_recording();
    p.nest(&[v]).unwrap();
    let info = Some(VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    });
    p.relink(p.media[0].id, "b.mkv".into(), 10 * S, info, 1).unwrap();
    assert_eq!(p.files_read(), [std::path::PathBuf::from("b.mkv")]);
}

#[test]
fn new_work_survives_a_save_and_a_damaged_file_is_refused() {
    let (mut p, g, v) = one_recording();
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
    p.add_title(0, S, Title::default());
    p.add_adjustment(0, S);
    p.nest(&[v]).unwrap();
    let path = std::env::temp_dir().join(format!("one-m5-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"ramp\": 200000000"));
    std::fs::write(&path, text.replace("\"ramp\": 200000000", "\"ramp\": 2000000000")).unwrap();
    assert!(load(&path).is_err(), "a bad value inside a nested sequence");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn narration_does_not_land_on_the_music_that_ducks() {
    let (mut p, _, _) = one_recording();
    let m = p.add_media("n.wav".into(), 2 * S, None, 1);
    let music = TrackMix {
        duck: 1.0,
        ..TrackMix::default()
    };
    p.overlay(m, 20 * S);
    p.set_mix(1, music);
    let g = p.overlay(m, 40 * S).unwrap();
    let id = p.group(g).next().unwrap().id;
    let track = p.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == id)).unwrap();
    assert_eq!(track.mix.duck, 0.0);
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
    let (mut p, _, v) = one_recording();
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

/// Halves of a cut in a ramp begin at the source the whole had there, however often it is cut or trimmed.
#[test]
fn cutting_or_trimming_a_ramp_skips_no_source() {
    let (mut p, g, _) = one_recording();
    assert!(p.set_ramp(g, 100, 237));
    let whole = p.tracks[0].clips[0].clone();
    for n in [7, 31, 32, 100, 101, 180] {
        assert!(p.split(p.rate.frame_time(n), None));
    }
    let first = p.tracks[0].clips[0].id;
    assert!(p.trim(first, Edge::End, p.rate.frame_time(3)));
    for c in &p.tracks[0].clips {
        for at in [0, c.duration / 2, c.duration] {
            let off = c.source_at(at) - whole.source_at(c.start + at);
            assert!(off.abs() < S / 100_000, "{off}");
        }
    }
}

#[test]
fn a_ramped_clip_stretches_along_its_speed_line() {
    let (mut p, g, v) = one_recording();
    p.split(8 * S, None);
    let rest = p.tracks[0].clips[1].group;
    p.delete(&[rest], false);
    // 8 s of source at 100 % rising to 300 %: 4 s on the timeline, 2 s of source left over.
    assert!(p.set_ramp(g, 100, 300));
    let before = p.clip(v).unwrap().source_at(2 * S);
    p.trim(v, Edge::End, 5 * S);
    let c = p.clip(v).unwrap();
    assert!(c.duration > 4 * S, "{}", c.duration);
    assert!(c.ramp > Some(3 * NORMAL), "the line goes on: {:?}", c.ramp);
    assert!(near(c.source_at(2 * S), before), "what was shown before stays");
    // It stops where the recording ends.
    p.trim(v, Edge::End, 60 * S);
    let c = p.clip(v).unwrap();
    assert!(c.source_in + c.source_len() <= 10 * S);
}

#[test]
fn a_ramped_clip_gets_its_start_back_after_a_trim() {
    let (mut p, g, v) = one_recording();
    assert!(p.set_ramp(g, 100, 300));
    p.trim(v, Edge::Start, 2 * S);
    p.trim(v, Edge::Start, 0);
    let c = p.clip(v).unwrap();
    assert!(c.start < S / 50, "{}", c.start);
    assert!(
        c.source_in < S / 10 && (99..=101).contains(&percent(c.speed)),
        "{} {}",
        c.source_in,
        c.speed
    );
}

#[test]
fn the_cuts_and_files_inside_a_nested_sequence_are_seen_from_outside() {
    let (mut p, g, _) = one_recording();
    p.split(4 * S, None);
    let later = p.tracks[0].clips[1].group;
    let nested = p.nest(&[p.tracks[0].clips[0].id, p.tracks[0].clips[1].id]);
    assert!(nested.is_some() && g != later);
    assert!(p.cuts().contains(&(4 * S)), "{:?}", p.cuts());
    let files = p.file_layers(5 * S);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].media.path, std::path::Path::new("a.mkv"));
    assert!(near(files[0].source, 5 * S) && files[0].speed == NORMAL);
    // At double speed the cut comes twice as soon.
    let outer = p.tracks[0].clips[0].group;
    assert!(p.set_speed(outer, 200));
    assert!(p.cuts().iter().any(|&c| near(c, 2 * S)), "{:?}", p.cuts());
    assert_eq!(p.file_layers(3 * S)[0].speed, 2 * NORMAL);
}

#[test]
fn a_sequence_edited_inside_goes_back_and_its_clips_fit_the_new_length() {
    let (mut p, g, media, mut inner) = nested_recording();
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
    let (mut p, _, media, mut inner) = nested_recording();
    inner.tracks.iter_mut().for_each(|t| t.clips.clear());
    assert!(p.set_sequence(media, inner));
    assert_eq!((p.clips().count(), p.media(media)), (0, None));
}

#[test]
fn sound_added_to_a_silent_sequence_gets_a_clip_outside() {
    let (mut p, _, v) = one_recording();
    let audio = p.tracks_of(TrackKind::Audio)[0];
    p.tracks[audio].clips.clear();
    let g = p.nest(&[v]).unwrap();
    let media = p.group(g).next().unwrap().media;
    assert_eq!(p.group(g).count(), 1);
    let mut inner = p.open_sequence(media).unwrap();
    let music = inner.add_media("m.mp3".into(), 4 * S, None, 1);
    inner.append(music).unwrap();
    assert!(p.set_sequence(media, inner));
    // Picture and sound in one group, over the same span.
    let spans: Vec<(Time, Time)> = p.group(g).map(|c| (c.start, c.duration)).collect();
    assert_eq!(spans, [(0, 10 * S), (0, 10 * S)]);
    assert!(
        p.tracks_of(TrackKind::Audio)
            .iter()
            .any(|&i| p.tracks[i].clips.iter().any(|c| c.media == media))
    );
}

#[test]
fn restoring_nested_sound_reuses_the_outer_audio_clip() {
    let (mut p, _, v) = one_recording();
    let g = p.nest(&[v]).unwrap();
    let media = p.group(g).next().unwrap().media;
    let original = p.open_sequence(media).unwrap();
    let mut silent = original.clone();
    silent.tracks.retain(|t| t.kind != TrackKind::Audio);
    assert!(p.set_sequence(media, silent));
    assert!(p.set_sequence(media, original));
    assert_eq!(p.group(g).count(), 2);
}

#[test]
fn a_ramped_clip_of_a_shortened_sequence_stays_clear_of_its_neighbour() {
    let (mut p, _, v) = one_recording();
    let tracks = p.tracks.len();
    let g = p.nest(&[v]).unwrap();
    let after = p.add_media("b.mkv".into(), 10 * S, p.media[0].video.clone(), 0);
    p.append(after).unwrap();
    assert!(p.set_ramp(g, 50, 200));
    let media = p.group(g).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    let ic = inner.tracks[0].clips[0].id;
    assert!(inner.trim(ic, Edge::End, 6 * S));
    assert!(p.set_sequence(media, inner));
    for t in &p.tracks[..tracks] {
        assert!(t.clips.windows(2).all(|w| w[0].end() <= w[1].start), "{:?}", t.clips);
    }
    let c = p.group(g).next().unwrap();
    assert!(c.source_in + c.source_len() <= p.media(media).unwrap().duration);
    let path = std::env::temp_dir().join(format!("one-m5-ramp-{}.json", std::process::id()));
    save(&p, &path).unwrap();
    let loaded = load(&path);
    std::fs::remove_file(&path).ok();
    assert!(loaded.is_ok(), "{loaded:?}");
}

#[test]
fn a_ramp_with_an_odd_sum_of_speeds_stays_inside_its_source() {
    let (mut p, g, v) = one_recording();
    assert!(p.set_ramp(g, 100, 301));
    let c = p.clip(v).unwrap();
    assert!(c.source_in + c.source_len() <= 10 * S, "{}", c.source_len());
}

#[test]
fn unnesting_a_muted_inner_track_mutes_nothing_else() {
    let (mut p, g, v) = one_recording();
    let b = p.add_media("b.mkv".into(), 5 * S, p.media[0].video.clone(), 0);
    p.append(b).unwrap();
    let after = p.tracks[0].clips[1].id;
    let nested = p.nest(&[v]).unwrap();
    let _ = g;
    let media = p.group(nested).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    inner.tracks[0].muted = true;
    assert!(p.set_sequence(media, inner));
    assert!(p.unnest(nested));
    let home = p.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == after)).unwrap();
    assert!(!home.muted);
    assert_eq!(p.visible(12 * S).map(|c| c.id), Some(after));
    // The unnested picture is still muted.
    assert!(
        p.tracks
            .iter()
            .any(|t| t.muted && t.kind == TrackKind::Video && !t.clips.is_empty())
    );
}

/// The user set the empty track up: nothing of the sequence belongs there.
#[test]
fn unnesting_leaves_an_empty_track_with_a_solo_alone() {
    let (mut p, _, v) = one_recording();
    let empty = p.add_track(TrackKind::Audio);
    p.tracks[empty].solo = true;
    let nested = p.nest(&[v]).unwrap();
    let solo = |p: &Project| p.tracks.iter().filter(|t| t.solo && t.clips.is_empty()).count();
    assert_eq!(solo(&p), 1);
    // The sound of the sequence has two tracks inside, and one outside.
    let media = p.group(nested).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    let extra = inner.add_media("m.wav".into(), 3 * S, None, 1);
    inner.overlay(extra, 0).unwrap();
    assert!(p.set_sequence(media, inner) && p.unnest(nested));
    assert_eq!(solo(&p), 1);
    assert!(p.clips().any(|c| c.media != 1 && c.duration == 3 * S));
}

#[test]
fn unnesting_puts_no_picture_over_what_was_above_the_sequence() {
    let (mut p, _, v) = one_recording();
    let film = p.media[0].id;
    p.overlay(film, 0).unwrap();
    let nested = p.nest(&p.clips().map(|c| c.id).collect::<Vec<_>>()).unwrap();
    assert!(p.clip(v).is_none());
    let above = p.overlay(film, 2 * S).unwrap();
    let above = p.group(above).next().unwrap().id;
    for locked in [false, true] {
        let mut p = p.clone();
        let over = p.track_index(above).unwrap();
        p.tracks[over].locked = locked;
        assert!(p.unnest(nested));
        let top = videos(&p)
            .last()
            .unwrap()
            .clips
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>();
        assert_eq!((top, videos(&p).len()), (vec![above], 3), "locked {locked}");
    }
}

#[test]
fn unnesting_gives_back_the_solo_and_mix_of_the_sound() {
    let mut p = Project::default();
    let info = Some(VideoInfo {
        width: 1920,
        height: 1080,
        rate: Rate { num: 60, den: 1 },
    });
    let a = p.add_media("a.mkv".into(), 10 * S, info, 2);
    let music = p.add_media("m.mp3".into(), 30 * S, None, 1);
    p.append(a).unwrap();
    p.overlay(music, 0);
    let audio = p.tracks_of(TrackKind::Audio);
    for &i in &audio[..2] {
        p.tracks[i].solo = true;
        p.tracks[i].mix.volume = 0.5;
    }
    let v = p.tracks[0].clips[0].id;
    let g = p.nest(&[v]).unwrap();
    assert!(p.unnest(g));
    let sound: Vec<(bool, f32)> = p
        .tracks
        .iter()
        .filter(|t| t.clips.iter().any(|c| c.media == a && t.kind == TrackKind::Audio))
        .map(|t| (t.solo, t.mix.volume))
        .collect();
    assert_eq!(sound, [(true, 0.5), (true, 0.5)]);
    // The music keeps its track as it was.
    let m = p
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.media == music))
        .unwrap();
    assert_eq!((m.solo, m.mix.volume), (false, 1.0));
}

#[test]
fn unnesting_combines_the_mix_inside_with_that_of_the_nested_clips_track() {
    let mut p = Project::default();
    let a = p.add_media("a.wav".into(), 10 * S, None, 1);
    p.append(a).unwrap();
    let sound = p.tracks_of(TrackKind::Audio)[0];
    let id = p.tracks[sound].clips[0].id;
    let g = p.nest(&[id]).unwrap();
    // Set inside the sequence, and then on the track the nested clip lies on.
    let nested = p.media.iter_mut().find_map(|m| match &mut m.generated {
        Some(crate::Generated::Sequence(inner)) => Some(inner),
        _ => None,
    });
    let inner = nested.unwrap();
    let inside = inner.tracks_of(TrackKind::Audio)[0];
    inner.tracks[inside].mix = TrackMix {
        volume: 0.5,
        pan: -0.5,
        low: 6.0,
        denoise: 1.0,
        ..Default::default()
    };
    let outside = p.tracks_of(TrackKind::Audio)[0];
    p.tracks[outside].mix = TrackMix {
        volume: 0.5,
        pan: -0.75,
        low: 8.0,
        high: -3.0,
        compress: 1.0,
        ..Default::default()
    };
    assert!(p.unnest(g));
    let mix = p
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio && !t.clips.is_empty());
    let both = TrackMix {
        volume: 0.25,
        pan: -1.0,
        low: 12.0,
        high: -3.0,
        compress: 1.0,
        denoise: 1.0,
        ..Default::default()
    };
    assert_eq!(mix.unwrap().mix, both.clamped());
}

#[test]
fn slipping_a_clip_moves_past_a_linked_title_and_still() {
    let (mut p, _, v) = one_recording();
    assert!(p.trim(v, Edge::Start, 2 * S));
    assert!(p.trim(v, Edge::End, 6 * S));
    let title = p.add_title(2 * S, 2 * S, Title::default());
    let png = p.add_media("logo.png".into(), 0, p.media[0].video.clone(), 0);
    p.overlay(png, 2 * S);
    let still = p.clips().find(|c| c.media == png).unwrap().id;
    assert!(p.link(&[v, title, still]));
    let before = p.clip(v).unwrap().source_in;
    assert!(p.slip(v, S));
    assert_eq!(p.clip(v).unwrap().source_in, before + S);
    assert!(p.slip(v, -S));
    assert_eq!(p.clip(v).unwrap().source_in, before);
}

#[test]
fn a_clip_copied_outside_pastes_into_a_nested_sequence_and_back() {
    let (mut p, _, v) = one_recording();
    let b = p.add_media("b.mkv".into(), 5 * S, p.media[0].video.clone(), 0);
    p.append(b).unwrap();
    let other = p.tracks[0].clips[1].id;
    let title = p.add_title(0, S, Title::default());
    let copied = p.copy_clips(&[other, title]);
    let g = p.nest(&[v]).unwrap();
    let media = p.group(g).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    let new = inner.paste(&copied, 5 * S);
    assert_eq!(new.len(), 2);
    assert!(
        new.iter()
            .all(|&id| inner.media(inner.clip(id).unwrap().media).is_some())
    );
    assert!(inner.media.iter().any(|m| m.path == std::path::Path::new("b.mkv")));
    // And from inside out: the file is found by its path, not added twice.
    let back = inner.copy_clips(&[inner.tracks[0].clips[0].id]);
    let files = p.media.len();
    assert_eq!(p.paste(&back, 30 * S).len(), 2);
    assert_eq!(p.media.len(), files);
}

#[test]
fn a_nested_clip_pasted_after_its_sequence_got_shorter_fits_it() {
    let (mut p, _, v) = one_recording();
    let g = p.nest(&[v]).unwrap();
    let nested = p.group(g).next().unwrap().id;
    let media = p.clip(nested).unwrap().media;
    let copied = p.copy_clips(&[nested]);
    let mut inner = p.open_sequence(media).unwrap();
    let ic = inner.tracks[0].clips[0].id;
    assert!(inner.trim(ic, Edge::End, 4 * S));
    assert!(p.set_sequence(media, inner));
    let new = p.paste(&copied, 20 * S);
    assert!(!new.is_empty());
    for id in new {
        let c = p.clip(id).unwrap();
        assert!(c.source_in + c.source_len() <= 4 * S, "{}", c.duration);
    }
}

/// A file imported again inside a sequence is the same file when it comes out.
/// A file someone else wrote may give one number to two files.
#[test]
fn unnesting_does_not_take_another_file_of_the_same_number() {
    let (mut p, _, v) = one_recording();
    let nested = p.nest(&[v]).unwrap();
    let media = p.group(nested).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    inner.media[0].path = "inside.mkv".into();
    p.set_sequence(media, inner);
    assert!(p.unnest(nested));
    let shown: Vec<_> = p.clips().map(|c| p.media(c.media).unwrap().path.clone()).collect();
    assert!(shown.iter().all(|path| path.as_os_str() == "inside.mkv"), "{shown:?}");
}

#[test]
fn unnesting_does_not_list_a_file_twice() {
    let (mut p, _, v) = one_recording();
    let b = p.add_media("b.mkv".into(), 5 * S, p.media[0].video.clone(), 0);
    let nested = p.nest(&[v]).unwrap();
    let media = p.group(nested).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    let again = inner.add_media("b.mkv".into(), 5 * S, p.media(b).unwrap().video.clone(), 0);
    inner.append(again).unwrap();
    p.set_sequence(media, inner);
    let outer = p.group(nested).next().unwrap().id;
    // The sequence is longer now, and the clip of it shows all of it.
    p.trim(outer, Edge::End, 15 * S);
    assert!(p.unnest(nested));
    let paths = p.media.iter().filter(|m| m.path.as_os_str() == "b.mkv");
    assert_eq!(paths.count(), 1, "{:?}", p.media);
    assert!(p.clips().any(|c| c.media == b));
}
