#![allow(clippy::disallowed_methods)]
use one_core::{SECOND, load, save};

#[test]
fn released_projects_can_be_edited_without_losing_tracks_clips_or_effects() {
    for (version, fixture) in [
        ("v0.12.0", include_bytes!("fixtures/v0.12.0.json").as_slice()),
        ("v0.19.0", include_bytes!("fixtures/v0.19.0.json").as_slice()),
    ] {
        let dir = std::env::temp_dir().join(format!("one-compat-{}-{version}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("original.one");
        let edited = dir.join("edited.one");
        std::fs::write(&original, fixture).unwrap();

        let mut project = load(&original).unwrap();
        assert_eq!(project.tracks.len(), 2, "{version}");
        assert_eq!(project.tracks[0].clips.len(), 2, "{version}");
        assert_eq!(project.tracks[0].clips[0].look.exposure, 0.5, "{version}");
        project.split(3 * SECOND, None);
        assert_eq!(project.tracks[0].clips.len(), 3, "{version}");
        save(&project, &edited).unwrap();
        assert_eq!(load(&edited).unwrap(), project, "{version}");
        assert_eq!(std::fs::read(original).unwrap(), fixture, "{version}");

        std::fs::remove_dir_all(dir).unwrap();
    }
}
