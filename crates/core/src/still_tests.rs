use crate::*;

fn video() -> Option<VideoInfo> {
    let rate = Rate { num: 30, den: 1 };
    Some(VideoInfo {
        width: 64,
        height: 48,
        rate,
    })
}

/// A project with a still picture in the media list, which has no length of its own.
fn still() -> (Project, u32) {
    let mut p = Project::default();
    let id = p.add_media("logo.png".into(), 0, video(), 0);
    (p, id)
}

#[test]
fn a_still_goes_on_the_timeline_frozen_for_five_seconds() {
    for put in [
        |p: &mut Project, m| p.append(m),
        |p: &mut Project, m| p.overlay(m, SECOND),
    ] {
        let (mut p, id) = still();
        put(&mut p, id).unwrap();
        let c = p.clips().next().unwrap();
        assert_eq!((c.duration, c.speed, c.source_in), (STILL, 0, 0));
        // Either way as long as wanted, and it stays a still.
        let (clip, group) = (c.id, c.group);
        assert!(p.trim(clip, Edge::End, 60 * SECOND));
        assert!(p.clip(clip).unwrap().end() == 60 * SECOND);
        assert!(!p.set_speed(group, 100));
    }
}

#[test]
fn a_still_does_not_decide_the_format_of_the_project() {
    let (mut p, id) = still();
    let format = (p.size, p.rate);
    p.append(id);
    assert_eq!((p.size, p.rate), format);
    let film = VideoInfo {
        width: 1280,
        height: 720,
        rate: Rate { num: 25, den: 1 },
    };
    let film = p.add_media("a.mp4".into(), 10 * SECOND, Some(film), 0);
    p.append(film);
    assert_eq!((p.size, p.rate.num), ((1280, 720), 25));
}

#[test]
fn media_leaves_the_list_only_when_no_clip_uses_it() {
    let (mut p, id) = still();
    p.append(id);
    assert!(!p.remove_media(id));
    let clip = p.clips().next().unwrap().id;
    p.delete(p.clip(clip).unwrap().group, true);
    assert!(p.remove_media(id) && p.media.is_empty());
    assert!(!p.remove_media(id));
}

#[test]
fn a_chosen_format_stays_when_the_first_film_arrives() {
    let mut p = Project::default();
    let (size, rate) = ((1080, 1920), Rate { num: 30, den: 1 });
    p.set_format(size, rate);
    let film = VideoInfo {
        width: 1280,
        height: 720,
        rate: Rate { num: 25, den: 1 },
    };
    let id = p.add_media("a.mp4".into(), SECOND, Some(film), 0);
    p.append(id);
    assert_eq!((p.size, p.rate), (size, rate));
}
