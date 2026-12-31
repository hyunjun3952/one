#![allow(clippy::disallowed_methods, reason = "files in a scratch folder")]
use one_core::{Direction, Generated, MarkerColor, Project, SECOND, TrackMix, TransitionKind, load, percent, save};

/// Written by the builds of their time. v0.19.0 is version 8 of the format, v0.23.0 version 9. No tagged
/// release wrote the formats 2 to 6 and 10 to 12: those come from commits of their time.
const FIXTURES: [(u32, &[u8]); 10] = [
    (2, include_bytes!("fixtures/version2.json")),
    (3, include_bytes!("fixtures/version3.json")),
    (4, include_bytes!("fixtures/version4.json")),
    (5, include_bytes!("fixtures/version5.json")),
    (6, include_bytes!("fixtures/version6.json")),
    (8, include_bytes!("fixtures/v0.19.0.json")),
    (9, include_bytes!("fixtures/v0.23.0.json")),
    (10, include_bytes!("fixtures/version10.json")),
    (11, include_bytes!("fixtures/version11.json")),
    (12, include_bytes!("fixtures/version12.json")),
];

/// The project in a file, after a save and a load by this build, with the file untouched.
fn opened(name: &str, fixture: &[u8], edit: impl Fn(&mut Project)) -> Project {
    let dir = std::env::temp_dir().join(format!("one-compat-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (original, edited) = (dir.join("original.one"), dir.join("edited.one"));
    std::fs::write(&original, fixture).unwrap();
    let mut project = load(&original).unwrap();
    edit(&mut project);
    save(&project, &edited).unwrap();
    assert_eq!(load(&edited).unwrap(), project, "{name}");
    assert_eq!(std::fs::read(original).unwrap(), fixture, "{name}");
    std::fs::remove_dir_all(dir).unwrap();
    project
}

#[test]
fn released_projects_can_be_edited_without_losing_tracks_clips_or_effects() {
    let project = opened("v0.12.0", include_bytes!("fixtures/v0.12.0.json"), |project| {
        assert_eq!(project.tracks.len(), 2);
        assert_eq!(project.tracks[0].clips.len(), 2);
        project.split(3 * SECOND, None);
    });
    assert_eq!(project.tracks[0].clips.len(), 3);
    assert_eq!(project.tracks[0].clips[0].look.exposure, 0.5);
}

/// What each version of the format added is there after opening, editing and saving a file of that version.
#[test]
fn a_project_of_every_version_keeps_what_that_version_could_hold() {
    for (version, fixture) in FIXTURES {
        // The last clip, whatever its speed, starts at a cut of its own.
        let p = opened(&format!("version-{version}"), fixture, |p| {
            let clips = p.clips().count();
            assert!(p.split(p.duration() - SECOND, None), "{version}");
            assert!(p.clips().count() > clips, "{version}");
        });
        let v1 = &p.tracks[0].clips;
        assert_eq!((v1.len(), p.size, p.rate.num), (4, (1280, 720), 30), "{version}");
        assert_eq!(p.markers.len(), 1, "{version}");
        assert_eq!(p.markers[0].at, 5 * SECOND, "{version}");
        if version >= 3 {
            let texts: Vec<&str> = p.subtitles.iter().map(|c| c.text.as_str()).collect();
            assert_eq!((texts, p.style.size), (vec!["첫 자막", "둘째 자막"], 0.1), "{version}");
        }
        if version >= 4 {
            let c = &v1[1];
            assert_eq!(
                (percent(c.speed), c.keys.len(), c.look.exposure),
                (200, 2, 0.5),
                "{version}"
            );
            // Halfway from the first keyframe to the second, and nothing new is animated.
            assert_eq!(c.transform_at(SECOND / 2).scale, 1.5, "{version}");
            assert_eq!((c.opacity_at(0), c.volume_at(0)), (1.0, c.volume), "{version}");
            assert_eq!(c.look.lut.as_deref(), Some("luts/warm.cube".as_ref()), "{version}");
            assert_eq!(c.transition.unwrap().kind, TransitionKind::Dissolve, "{version}");
        }
        if version >= 5 {
            // Cut in two a second before its end, which ran at three times the speed.
            assert!(
                v1[2].ramp.is_some() && v1[3].ramp.map(percent) == Some(300),
                "{version}"
            );
            let made = |is: fn(&Generated) -> bool| p.media.iter().filter_map(|m| m.generated.as_ref()).any(is);
            assert!(
                made(|g| matches!(g, Generated::Title(t) if t.text == "제목")),
                "{version}"
            );
            assert!(made(|g| matches!(g, Generated::Adjustment)), "{version}");
            let inner = p.sequence(v1[0].media).unwrap();
            assert_eq!(inner.duration(), 8 * SECOND, "{version}");
        }
        if version >= 8 {
            assert_eq!(
                (p.markers[0].color, p.markers[0].note.as_str()),
                (MarkerColor::Red, "여기")
            );
            assert!(p.multicams[0].iter().any(|a| a.style.is_some()), "{version}");
            assert_eq!(p.subtitles[0].words.len(), 2, "{version}");
            assert!(p.tracks[1].locked && !p.tracks[0].locked, "{version}");
        }
        if version >= 10 {
            assert!(v1[1].keep_pitch);
            let inner = p.sequence(v1[0].media).unwrap();
            assert_eq!(percent(inner.tracks[0].clips[0].speed), 50, "{version}");
        }
        if version >= 11 {
            // On is the usual strength, off none, and a wipe went to the right.
            let usual = TrackMix {
                compress: 1.0,
                denoise: 1.0,
                duck: 1.0,
                ..Default::default()
            };
            assert_eq!((p.tracks[1].mix, p.tracks[0].mix), (usual, TrackMix::default()));
            let wipe = TransitionKind::Wipe(Direction::Right);
            assert_eq!(v1[2].transition.unwrap().kind, wipe);
            let inner = p.sequence(v1[0].media).unwrap();
            assert_eq!(inner.tracks[0].clips[0].transition.unwrap().kind, wipe);
            assert_eq!(inner.tracks[1].mix.duck, 1.0);
        }
        if version >= 9 {
            assert_eq!(p.media[0].tags, ["보스", "하이라이트"]);
        }
    }
}
