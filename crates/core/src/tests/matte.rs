use super::*;
use crate::{Look, SECOND};

#[test]
fn ranges_merge_and_cover() {
    let m = Matte::default().with((10, 20)).with((30, 40)).with((15, 32));
    assert_eq!(m.done, vec![(10, 40)]);
    assert!(m.covers((12, 40)) && !m.covers((5, 12)));
    let apart = Matte::default().with((30, 40)).with((0, 5));
    assert_eq!(apart.done, vec![(0, 5), (30, 40)]);
    assert!(!apart.covers((4, 31)));
}

#[test]
fn mattes_stay_with_a_moved_file_and_go_with_a_changed_one() {
    let mut p = Project::default();
    let video = |width| {
        Some(crate::VideoInfo {
            width,
            height: 1080,
            rate: crate::Rate { num: 30, den: 1 },
        })
    };
    let media = p.add_media("a.mp4".into(), 10 * SECOND, video(1920), 0);
    p.set_matte(media, Matte::default().with((0, 10 * SECOND)));
    p.relink(media, "moved/a.mp4".into(), 10 * SECOND, video(1920), 0)
        .unwrap();
    assert!(p.media(media).unwrap().matte.is_some());
    for (duration, width) in [(12 * SECOND, 1920), (12 * SECOND, 1280)] {
        p.set_matte(media, Matte::default().with((0, SECOND)));
        p.relink(media, "moved/a.mp4".into(), duration, video(width), 0)
            .unwrap();
        assert!(p.media(media).unwrap().matte.is_none(), "{duration} {width}");
    }
}

#[test]
fn a_clip_is_analysed_once_its_source_range_is_covered() {
    let mut p = Project::default();
    let video = crate::VideoInfo {
        width: 1920,
        height: 1080,
        rate: crate::Rate { num: 30, den: 1 },
    };
    let media = p.add_media("a.mp4".into(), 10 * SECOND, Some(video), 0);
    p.append(media);
    let clip = p.clips().next().unwrap().id;
    p.set_look(
        clip,
        Look {
            matte: true,
            ..Look::default()
        },
    );
    assert!(!p.matte_analysed(clip));
    p.set_matte(media, Matte::default().with((0, 4 * SECOND)));
    assert!(!p.matte_analysed(clip));
    p.set_matte(
        media,
        p.media(media)
            .unwrap()
            .matte
            .clone()
            .unwrap()
            .with((4 * SECOND, 10 * SECOND)),
    );
    assert!(p.matte_analysed(clip));
    // Saved and read back.
    let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.media(media).unwrap().matte, p.media(media).unwrap().matte);
    assert!(back.clip(clip).unwrap().look.matte);
}
