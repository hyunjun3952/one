use super::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("one-fonts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn fonts_are_found_in_a_folder_and_below_it() {
    let dir = folder("walk");
    std::fs::create_dir_all(dir.join("sub/deep")).unwrap();
    std::fs::write(dir.join("A.otf"), b"x").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    std::fs::write(dir.join("sub/B.TTF"), b"x").unwrap();
    std::fs::write(dir.join("sub/deep/C.ttc"), b"x").unwrap();
    let files = font_files(&[dir.join("missing"), dir.clone()]);
    let mut found: Vec<String> = files
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    found.sort();
    assert_eq!(found, ["A.otf", "B.TTF", "C.ttc"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_font_is_found_by_name_even_after_the_project_moved() {
    let dir = folder("resolve");
    std::fs::write(dir.join("A.otf"), b"x").unwrap();
    let files = font_files(std::slice::from_ref(&dir));
    assert_eq!(resolve(&files, "A.otf"), Some(dir.join("A.otf")));
    assert_eq!(resolve(&files, "C:/other/pc/A.otf"), Some(dir.join("A.otf")));
    assert_eq!(resolve(&files, r"C:\other\pc\A.otf"), Some(dir.join("A.otf")));
    assert_eq!(resolve(&files, "B.otf"), None);
    assert_eq!(resolve(&files, ""), None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// No folder is set in the tests, so these come from the program alone.
#[test]
fn the_fonts_of_the_program_need_no_folder() {
    for name in [
        "Pretendard-Regular.otf",
        "Pretendard-SemiBold.otf",
        "Pretendard-Bold.otf",
        "Pretendard-ExtraBold.otf",
    ] {
        assert!(font_available(name), "{name}");
        assert!(font_bytes(name).is_some(), "{name}");
        // A project made on another PC names a path: the file name still finds it.
        assert!(font_bytes(&format!("C:\\other\\pc\\{name}")).is_some(), "{name}");
    }
    assert!(!font_available("Nope.otf"));
    assert_eq!(font_bytes("").as_deref(), Some(default_font()));
}

#[test]
fn every_font_of_the_program_draws_korean_and_latin() {
    for (name, bytes) in BUNDLED
        .iter()
        .map(|b| (b.0, b.1))
        .chain([("ui", ui_font()), ("default", default_font())])
    {
        let font = Face::new(bytes, 100.0).unwrap_or_else(|| panic!("{name}"));
        for c in "Ab1글".chars() {
            let mut drawn = false;
            font.draw(font.glyph(c), point(0.0, 100.0), |_, _, coverage| {
                drawn |= coverage > 0.5;
            });
            assert!(drawn, "{name} {c}");
        }
        // Two different syllables look different: neither is the box of a missing letter.
        let style = SubtitleStyle {
            font: name.to_owned(),
            ..SubtitleStyle::default()
        };
        let draw = |text| Subtitles::default().bitmap(text, &style, (640, 360)).unwrap().unwrap();
        assert!(draw("글").rgba != draw("뷁").rgba, "{name}");
    }
}

#[test]
fn the_folders_are_read_again_after_a_while() {
    let dir = folder("fresh");
    std::fs::write(dir.join("A.otf"), b"x").unwrap();
    let cache = Mutex::new(None);
    let t0 = Instant::now();
    assert_eq!(indexed(&cache, t0, std::slice::from_ref(&dir)).len(), 1);
    std::fs::write(dir.join("B.otf"), b"x").unwrap();
    // Soon after, the reading is reused: the program does not walk the folders on every frame.
    assert_eq!(
        indexed(&cache, t0 + Duration::from_secs(1), std::slice::from_ref(&dir)).len(),
        1
    );
    assert_eq!(
        indexed(&cache, t0 + Duration::from_secs(10), std::slice::from_ref(&dir)).len(),
        2
    );
    std::fs::remove_dir_all(dir).unwrap();
}
