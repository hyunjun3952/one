use super::*;
use crate::{Look, SECOND};

/// Windows would write both to one file.
#[test]
fn names_that_differ_only_in_case_do_not_collide() {
    let mut p = Project::default();
    p.add_media("/x/Clip.mp4".into(), SECOND, None, 1);
    p.add_media("/y/clip.MP4".into(), SECOND, None, 1);
    let (_, copies) = p.bundle(Path::new("/out"));
    assert_eq!(copies[1].1, Path::new("/out/clip-2.MP4"));
}

#[test]
fn font_files_that_were_picked_go_too() {
    let mut p = Project::default();
    p.style.font = "/fonts/a.ttf".into();
    let mut title = crate::Title::templates()[0].1.clone();
    title.style.font = "/fonts/b.otf".into();
    p.add_title(0, SECOND, title.clone());
    // A font named from the list is found by that name anywhere.
    title.style.font = "Pretendard.ttf".into();
    p.add_title(2 * SECOND, SECOND, title);
    let (moved, copies) = p.bundle(Path::new("/out"));
    let from: Vec<&Path> = copies.iter().map(|c| c.0.as_path()).collect();
    assert_eq!(from, ["/fonts/b.otf", "/fonts/a.ttf"].map(Path::new));
    // As paths: Windows joins with its own separator.
    assert_eq!(Path::new(&moved.style.font), Path::new("/out/a.ttf"));
}

#[test]
fn every_file_goes_to_the_folder_and_equal_names_do_not_collide() {
    let mut p = Project::default();
    let a = p.add_media("/x/clip.mp4".into(), 5 * SECOND, None, 1);
    let b = p.add_media("/y/clip.mp4".into(), 5 * SECOND, None, 1);
    for m in [a, b] {
        p.append(m);
    }
    let id = p.tracks[1].clips[0].id;
    p.set_look(
        id,
        Look {
            lut: Some("/luts/warm.cube".into()),
            ..Look::default()
        },
    );
    let (moved, copies) = p.bundle(Path::new("/out"));
    assert_eq!(
        copies,
        [
            ("/x/clip.mp4", "/out/clip.mp4"),
            ("/y/clip.mp4", "/out/clip-2.mp4"),
            ("/luts/warm.cube", "/out/warm.cube"),
        ]
        .map(|(a, b): (&str, &str)| (PathBuf::from(a), PathBuf::from(b)))
    );
    let paths: Vec<&Path> = moved.media.iter().map(|m| m.path.as_path()).collect();
    assert_eq!(paths, ["/out/clip.mp4", "/out/clip-2.mp4"].map(Path::new));
    assert_eq!(
        moved.tracks[1].clips[0].look.lut.as_deref(),
        Some(Path::new("/out/warm.cube"))
    );
    // The project itself is untouched.
    assert_eq!(p.media[1].path, Path::new("/y/clip.mp4"));
}

#[test]
fn a_lut_kept_for_a_multicam_camera_goes_too() {
    let mut p = Project::default();
    let look = Look {
        lut: Some("/luts/camera.cube".into()),
        ..Look::default()
    };
    let style = crate::multicam::Style {
        look: look.into(),
        transform: Default::default(),
    };
    let media = p.add_media("/x/a.mp4".into(), SECOND, None, 1);
    p.multicams.push(vec![crate::multicam::Angle {
        media,
        lead: 0,
        style: Some(Box::new(style)),
    }]);
    let (moved, copies) = p.bundle(Path::new("/out"));
    assert!(
        copies.iter().any(|c| c.0 == Path::new("/luts/camera.cube")),
        "{copies:?}"
    );
    let kept = &moved.multicams[0][0].style.as_ref().unwrap().look;
    assert_eq!(
        kept.lut.as_deref(),
        Some(Path::new("/out").join("camera.cube").as_path())
    );
}

/// The alternate stream `C:warm.cube` is the last part of a path on Windows, and a place of its own when joined.
#[test]
#[cfg(windows)]
fn no_copy_lands_outside_the_folder() {
    let mut p = Project::default();
    for path in [
        r"X:\film\C:warm.cube",
        r"X:\film\C:D:warm.cube",
        r"\\?\C:\film\a/../../warm.cube",
        r"\\?\C:\film\..",
        r"\\?\C:\film\C:",
    ] {
        p.add_media(path.into(), SECOND, None, 1);
    }
    let (_, copies) = p.bundle(Path::new(r"C:\out"));
    let to: Vec<_> = copies.iter().map(|c| c.1.to_str().unwrap()).collect();
    let expected = ["warm.cube", "warm-2.cube", "warm-3.cube", "file", "file-2"].map(|n| format!(r"C:\out\{n}"));
    assert_eq!(to, expected);
}

/// The window waits for the names. Comparing every name with all the others took minutes.
#[test]
fn timing_thousands_of_equal_names_are_numbered_at_once() {
    let mut p = Project::default();
    for n in 0..5_000 {
        p.add_media(format!("/{n}/clip.mp4").into(), SECOND, None, 1);
    }
    let begun = std::time::Instant::now();
    let (_, copies) = p.bundle(Path::new("/out"));
    let took = begun.elapsed();
    assert_eq!(copies[4_999].1, Path::new("/out/clip-5000.mp4"));
    assert!(took.as_secs() < 2, "{took:?}");
}
