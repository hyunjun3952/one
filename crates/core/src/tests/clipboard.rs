use super::*;
use crate::{SECOND, Title};

/// One filmed clip of two seconds: picture on V1, sound on A1.
fn project() -> Project {
    crate::tests::support::tiny_recording(2, 1)
}

fn all(p: &Project) -> Vec<u32> {
    p.clips().map(|c| c.id).collect()
}

#[test]
fn a_copy_keeps_its_tracks_its_group_and_its_settings() {
    let mut p = project();
    p.tracks[0].clips[0].volume = 0.5;
    // One clip of a group stands for all of it.
    let copied = p.copy_clips(&all(&p)[..1]);
    let new = p.paste(&copied, 3 * SECOND);
    assert_eq!(new.len(), 2);
    assert_eq!(p.tracks.len(), 2);
    let [picture, sound] = [0, 1].map(|t| &p.tracks[t].clips[1]);
    assert_eq!(
        (picture.start, picture.duration, picture.volume),
        (3 * SECOND, 2 * SECOND, 0.5)
    );
    assert_eq!(picture.group, sound.group);
    assert_ne!(picture.group, p.tracks[0].clips[0].group);
}

#[test]
fn pasting_over_clips_goes_to_tracks_above() {
    let mut p = project();
    let copied = p.copy_clips(&all(&p));
    p.paste(&copied, SECOND);
    assert_eq!(p.tracks_of(TrackKind::Video).len(), 2);
    assert_eq!(p.tracks_of(TrackKind::Audio).len(), 2);
    let above = p.tracks_of(TrackKind::Video)[1];
    assert_eq!(p.tracks[above].clips[0].start, SECOND);
}

#[test]
fn a_pasted_title_has_its_own_text() {
    let mut p = Project::default();
    let id = p.add_title(0, SECOND, Title::templates()[0].1.clone()).unwrap();
    let copied = p.copy_clips(&[id]);
    let new = p.paste(&copied, 2 * SECOND);
    assert_ne!(p.clip(new[0]).unwrap().media, p.clip(id).unwrap().media);
}

#[test]
fn a_clip_pasted_elsewhere_brings_its_media() {
    let p = project();
    let copied = p.copy_clips(&all(&p));
    let mut other = Project::default();
    assert_eq!(other.paste(&copied, 0).len(), 2);
    assert_eq!(other.files_read(), p.files_read());
    assert!(p.copy_clips(&[9999]).is_empty());
}

#[test]
fn a_pasted_title_has_the_text_it_was_copied_with() {
    let mut p = Project::default();
    let id = p.add_title(0, SECOND, Title::templates()[0].1.clone()).unwrap();
    let media = p.clip(id).unwrap().media;
    let copied = p.copy_clips(&[id]);
    let copied_text = p.media(media).unwrap().generated.clone();
    p.media.iter_mut().find(|m| m.id == media).unwrap().generated = Some(crate::Generated::Title(Title {
        text: "고친 글".into(),
        ..Title::templates()[0].1.clone()
    }));
    let new = p.paste(&copied, 2 * SECOND);
    let pasted = p.clip(new[0]).unwrap().media;
    assert_eq!(p.media(pasted).unwrap().generated, copied_text);
}
