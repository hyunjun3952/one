use crate::tests::support::{noise, video_info};
use crate::{Clip, Look, Project, SECOND, Time, TrackKind, Transform};

/// Camera `a` from 0 s and camera `b` laid at 5 s, whose first sound is 0.7 s into `a`'s.
fn two_cameras() -> (Project, [u32; 2], Vec<u8>) {
    let mut p = Project::default();
    let a = p.add_media("a.mkv".into(), 40 * SECOND, Some(video_info(640, 360)), 1);
    let b = p.add_media("b.mkv".into(), 40 * SECOND, Some(video_info(640, 360)), 1);
    p.append(a);
    p.overlay(b, 5 * SECOND);
    let picked = [p.tracks[0].clips[0].id, p.tracks[2].clips[0].id];
    (p, picked, noise(12345, 4000))
}

fn pictures(p: &Project) -> Vec<&Clip> {
    let video = p.tracks.iter().filter(|t| t.kind == TrackKind::Video);
    video.flat_map(|t| &t.clips).collect()
}

fn sounds(p: &Project) -> Vec<&Clip> {
    let audio = p.tracks.iter().filter(|t| t.kind == TrackKind::Audio);
    audio.flat_map(|t| &t.clips).collect()
}

/// Media and source time of the picture at `t`.
fn shown(p: &Project, t: Time) -> (u32, Time) {
    let c = p.multicam_at(t).unwrap();
    (c.media, c.source_at(t - c.start))
}

fn made() -> Project {
    let (mut p, picked, heard) = two_cameras();
    let peaks = |media, _| Some(if media == 1 { &heard[..] } else { &heard[70..] });
    p.make_multicam(&picked, peaks).unwrap();
    p
}

#[test]
fn recordings_lined_up_by_sound_become_one_picture_and_the_first_ones_sound() {
    let (mut p, picked, heard) = two_cameras();
    let peaks = |media, _| Some(if media == 1 { &heard[..] } else { &heard[70..] });
    let program = p.make_multicam(&picked, peaks).unwrap();
    let (pictures, sounds) = (pictures(&p), sounds(&p));
    assert_eq!(pictures.len(), 1);
    assert_eq!((pictures[0].id, pictures[0].media), (program, 1));
    assert_eq!(sounds.len(), 1);
    assert_eq!((sounds[0].media, sounds[0].group), (1, pictures[0].group));
    assert_eq!(p.multicams.len(), 1);
}

#[test]
fn a_number_cuts_at_the_playhead_and_shows_that_camera_from_there() {
    let mut p = made();
    let sound = sounds(&p)[0].clone();
    assert!(p.switch_angle(3 * SECOND, 1));
    // `b` hears everything 0.7 s after it started, so 3 s in it is 2.3 s into its file.
    assert_eq!(shown(&p, 3 * SECOND), (2, 23 * SECOND / 10));
    assert_eq!(shown(&p, 2 * SECOND), (1, 2 * SECOND));
    // The kept sound is still `a`'s, cut where the picture was and playing straight on.
    let after: Vec<(u32, Time, Time)> = sounds(&p).iter().map(|c| (c.media, c.start, c.source_in)).collect();
    assert_eq!(after, [(1, 0, 0), (1, 3 * SECOND, 3 * SECOND)]);
    assert_eq!(sounds(&p)[1].end(), sound.end());
    // The same camera again changes nothing.
    let before = p.clone();
    assert!(!p.switch_angle(4 * SECOND, 1));
    assert_eq!(p, before);
}

#[test]
fn a_camera_that_was_not_filming_yet_is_not_switched_to() {
    let mut p = made();
    let before = p.clone();
    assert!(!p.switch_angle(SECOND / 2, 1));
    assert_eq!(p, before);
}

#[test]
fn a_cut_part_changes_camera_as_a_whole_later() {
    let mut p = made();
    p.switch_angle(3 * SECOND, 1);
    let first = p.multicam_at(0).unwrap().id;
    // The first 3 s were filmed by `b` only from 0.7 s on.
    assert!(!p.set_angle(first, 1));
    let second = p.multicam_at(3 * SECOND).unwrap().id;
    assert!(p.set_angle(second, 0));
    assert_eq!(shown(&p, 3 * SECOND), (1, 3 * SECOND));
}

#[test]
fn a_sound_only_recording_picked_first_is_the_sound_kept() {
    let (mut p, cameras, heard) = two_cameras();
    let mic = p.add_media("mic.wav".into(), 40 * SECOND, None, 1);
    p.overlay(mic, 10 * SECOND);
    let wav = p.clips().find(|c| c.media == mic).unwrap().id;
    // The microphone started 0.2 s before `a`.
    let peaks = |media, _| Some(&heard[if media == mic { 0 } else { [20, 90][media as usize - 1] }..]);
    let program = p.make_multicam(&[wav, cameras[0], cameras[1]], peaks).unwrap();
    let sounds = sounds(&p);
    assert_eq!(sounds.len(), 1);
    assert_eq!((sounds[0].media, sounds[0].start), (mic, 10 * SECOND));
    let picture = p.clip(program).unwrap();
    assert_eq!(
        (picture.media, picture.start, picture.group),
        (1, 10 * SECOND + SECOND / 5, sounds[0].group)
    );
}

#[test]
fn recordings_that_cannot_be_a_multicam_are_refused_unchanged() {
    let (p, picked, heard) = two_cameras();
    let tries: [(&str, Vec<u32>, bool); 3] = [
        ("one camera", vec![picked[0]], true),
        ("unlike sound", picked.to_vec(), false),
        ("locked", picked.to_vec(), true),
    ];
    let unlike = noise(987_654_321, 4000);
    for (name, clips, alike) in tries {
        let mut p = p.clone();
        if name == "locked" {
            p.tracks[3].locked = true;
        }
        let before = p.clone();
        let other = if alike { &heard[70..] } else { &unlike[..] };
        let peaks = |media, _| Some(if media == 1 { &heard[..] } else { other });
        assert!(p.make_multicam(&clips, peaks).is_err(), "{name}");
        assert_eq!(p, before, "{name}");
    }
    let mut p = p;
    assert_eq!(p.make_multicam(&picked, |_, _| None), Err(super::WAVEFORM));
}

#[test]
fn a_locked_picture_does_not_change_camera() {
    let mut p = made();
    // Both edits work until the track is locked.
    assert!(p.switch_angle(3 * SECOND, 1));
    let id = p.multicam_at(3 * SECOND).unwrap().id;
    p.tracks[0].locked = true;
    let before = p.clone();
    assert!(!p.switch_angle(6 * SECOND, 0));
    assert!(!p.set_angle(id, 0));
    assert_eq!(p, before);
}

#[test]
fn alternate_camera_is_protected_and_missing_angles_cannot_be_selected() {
    let mut p = made();
    let b = p.multicams[0][1].media;
    assert!(!p.remove_media(b));
    p.media.retain(|m| m.id != b);
    assert_eq!(p.angle_views(SECOND)[1].source, None);
    assert!(!p.switch_angle(SECOND, 1));
}

#[test]
fn nested_angle_switch_survives_reload() {
    let mut p = made();
    let id = pictures(&p)[0].id;
    let g = p.nest(&[id]).unwrap();
    let media = p.group(g).next().unwrap().media;
    let mut inner = p.open_sequence(media).unwrap();
    assert!(inner.switch_angle(SECOND, 1));
    assert!(p.set_sequence(media, inner));
    reads_back_unless("nested-angle", p, |p| p.multicams[0][0].lead = Time::MAX);
}

#[test]
fn the_angles_are_kept_in_the_file_and_a_wild_one_is_refused() {
    let p = made();
    reads_back_unless("multicam", p, |p| p.multicams[0][1].lead = Time::MAX);
}

/// `p` comes back from a file as it was, and is refused once `damage` was done to it.
fn reads_back_unless(name: &str, mut p: Project, damage: fn(&mut Project)) {
    let path = std::env::temp_dir().join(format!("one-{name}-{}.json", std::process::id()));
    crate::save(&p, &path).unwrap();
    assert_eq!(crate::load(&path).unwrap(), p);
    damage(&mut p);
    crate::save(&p, &path).unwrap();
    assert!(crate::load(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

fn graded(p: &mut Project, t: Time, exposure: f32, scale: f32) {
    let id = p.multicam_at(t).unwrap().id;
    p.set_look(
        id,
        Look {
            exposure,
            ..Look::default()
        },
    );
    p.set_transform(
        id,
        Transform {
            scale,
            ..Transform::default()
        },
    );
}

/// Exposure and scale of the multicam picture at `t`.
fn grade(p: &Project, t: Time) -> (f32, f32) {
    let c = p.multicam_at(t).unwrap();
    (c.look.exposure, c.transform.scale)
}

#[test]
fn each_camera_keeps_its_own_look_and_framing() {
    let mut p = made();
    graded(&mut p, 0, 0.5, 1.5);
    // A camera that was never graded takes over what is there.
    assert!(p.switch_angle(3 * SECOND, 1));
    assert_eq!(grade(&p, 3 * SECOND), (0.5, 1.5));
    graded(&mut p, 3 * SECOND, -1.0, 2.0);
    // Back to the first camera: its own again, from the part that still shows it.
    assert!(p.switch_angle(6 * SECOND, 0));
    assert_eq!(grade(&p, 6 * SECOND), (0.5, 1.5));
    assert!(p.switch_angle(9 * SECOND, 1));
    assert_eq!(grade(&p, 9 * SECOND), (-1.0, 2.0));
}

/// The colour moved as the first camera needed it: another one shows its own.
#[test]
fn a_moving_colour_stays_with_its_camera() {
    let mut p = made();
    assert!(p.switch_angle(3 * SECOND, 1));
    graded(&mut p, 3 * SECOND, -1.0, 1.0);
    let first = p.multicam_at(0).unwrap().id;
    p.add_key(first, 0, crate::Keyed::Colour);
    assert!(p.switch_angle(2 * SECOND, 1));
    assert_eq!(p.multicam_at(SECOND).unwrap().look_keys.len(), 1);
    assert!(p.multicam_at(2 * SECOND).unwrap().look_keys.is_empty());
    assert_eq!(p.layers(2 * SECOND)[0].look.exposure, -1.0);
}

#[test]
fn a_cameras_look_is_remembered_when_no_part_shows_it_any_more() {
    let mut p = made();
    p.switch_angle(3 * SECOND, 1);
    graded(&mut p, 3 * SECOND, -1.0, 2.0);
    let part = p.multicam_at(3 * SECOND).unwrap().id;
    assert!(p.set_angle(part, 0));
    assert_eq!(grade(&p, 3 * SECOND), (0.0, 1.0));
    assert!(p.set_angle(part, 1));
    assert_eq!(grade(&p, 3 * SECOND), (-1.0, 2.0));
    reads_back_unless("style", p, |p| {
        p.multicams[0][0].style.as_mut().unwrap().look.exposure = 1000.0;
    });
}

#[test]
fn a_look_is_given_to_every_part_of_the_same_camera() {
    let mut p = made();
    p.switch_angle(3 * SECOND, 1);
    p.switch_angle(6 * SECOND, 0);
    p.switch_angle(9 * SECOND, 1);
    graded(&mut p, 3 * SECOND, -1.0, 2.0);
    let part = p.multicam_at(3 * SECOND).unwrap().id;
    assert_eq!(p.grade_camera(part), 1);
    assert_eq!(grade(&p, 9 * SECOND), (-1.0, 2.0));
    assert_eq!(grade(&p, 0), (0.0, 1.0));
    assert_eq!(grade(&p, 6 * SECOND), (0.0, 1.0));
    // Nothing left to change.
    assert_eq!(p.grade_camera(part), 0);
}

#[test]
fn stabilization_stays_with_the_footage_it_was_worked_out_for() {
    use crate::{Ease, Keyframe};
    let key = Keyframe {
        at: 0,
        value: Transform {
            x: 0.02,
            scale: 1.1,
            ..Transform::default()
        },
        ease: Ease::Linear,
    };
    let mut p = made();
    let part = p.multicam_at(SECOND).unwrap().id;
    p.set_stabilized(part, vec![key]);
    // Cut at 3 s: the part before keeps them, the other camera after it has none.
    assert!(p.switch_angle(3 * SECOND, 1));
    assert_eq!(p.multicam_at(SECOND).unwrap().keys.len(), 1);
    assert!(p.multicam_at(4 * SECOND).unwrap().keys.is_empty());
    // Keyframes set by hand are the framing, and stay.
    let part = p.multicam_at(4 * SECOND).unwrap().id;
    p.set_keys(part, vec![key]);
    assert!(p.set_angle(part, 0));
    assert_eq!(p.clip(part).unwrap().keys.len(), 1);
}

#[test]
fn every_angle_of_a_moment_is_listed_with_the_time_in_its_file() {
    let mut p = made();
    let at = |p: &Project, t| {
        p.angle_views(t)
            .iter()
            .map(|v| (v.media, v.source, v.shown))
            .collect::<Vec<_>>()
    };
    // `b` started 0.7 s after `a`.
    assert_eq!(at(&p, SECOND / 2), [(1, Some(SECOND / 2), true), (2, None, false)]);
    p.switch_angle(3 * SECOND, 1);
    assert_eq!(
        at(&p, 4 * SECOND),
        [(1, Some(4 * SECOND), false), (2, Some(33 * SECOND / 10), true)]
    );
    assert!(at(&p, 100 * SECOND).is_empty());
}

#[test]
fn a_recording_without_sound_or_off_speed_is_refused_with_the_reason() {
    let (p, picked, heard) = two_cameras();
    let peaks = |media, _| Some(if media == 1 { &heard[..] } else { &heard[70..] });
    let mut silent = p.clone();
    silent.tracks[3].clips.clear();
    let mut fast = p;
    let group = fast.tracks[0].clips[0].group;
    fast.set_speed(group, 200);
    for (mut p, why) in [
        (silent, "소리가 없는 녹화는 맞출 수 없습니다"),
        (fast, "속도가 100%인 녹화만 쓸 수 있습니다"),
    ] {
        let before = p.clone();
        assert_eq!(p.make_multicam(&picked, peaks), Err(why));
        assert_eq!(p, before);
    }
}

/// Nothing lists it, but the files in it would be collected and held back.
#[test]
fn a_sequence_linked_to_a_camera_that_goes_leaves_nothing_behind() {
    let (mut p, picked, heard) = two_cameras();
    let title = p.add_title(20 * SECOND, SECOND, Default::default());
    let group = p.nest(&[title]).unwrap();
    let nested = p.group(group).next().unwrap().id;
    p.link(&[picked[1], nested]);
    p.make_multicam(&picked, |media, _| {
        Some(if media == 1 { &heard[..] } else { &heard[70..] })
    })
    .unwrap();
    assert!(p.clip(nested).is_none());
    assert!(p.media.iter().all(|m| m.generated.is_none()));
}

#[test]
fn a_recording_in_pieces_is_refused_and_every_piece_stays() {
    let (p, picked, heard) = two_cameras();
    let peaks = |media, _| Some(if media == 1 { &heard[..] } else { &heard[70..] });
    let mut apart = p;
    apart.split(20 * SECOND, None);
    let piece = apart.tracks[2].clips[1].id;
    let mut linked = apart.clone();
    linked.link(&[picked[1], piece]);
    for (mut p, clips) in [
        (apart.clone(), vec![picked[0], picked[1], piece]),
        (linked, picked.to_vec()),
    ] {
        let before = p.clone();
        assert!(p.make_multicam(&clips, peaks).unwrap_err().contains("조각"));
        assert_eq!(p, before);
    }
    // One piece of it is a recording like any other, and the piece not picked stays.
    apart.make_multicam(&picked, peaks).unwrap();
    assert!(apart.clip(piece).is_some());
}

#[test]
fn only_a_multicam_is_switched_graded_or_listed() {
    let (mut p, picked, _) = two_cameras();
    let before = p.clone();
    assert!(!p.switch_angle(SECOND, 1));
    assert!(!p.set_angle(picked[0], 1));
    assert_eq!(p.grade_camera(picked[0]), 0);
    assert!(p.angle_views(SECOND).is_empty());
    assert_eq!(p, before);
}
