use super::*;

#[test]
fn the_layout_survives_a_restart_and_a_missing_file_gives_the_default() {
    let dir = crate::tests::support::data_dir("layout");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(Layout::load(&dir), Layout::default());
    let layout = Layout {
        media: false,
        mixer: true,
        quality: Quality::Fast,
        sizes: [210, 240, 0],
        ..Layout::default()
    };
    layout.save(&dir).unwrap();
    assert_eq!(Layout::load(&dir), layout);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sizes_line_that_is_not_three_numbers_is_ignored() {
    assert_eq!(Layout::parse("sizes=1,2").sizes, [0; 3]);
    assert_eq!(Layout::parse("sizes=1,x,3").sizes, [0; 3]);
    assert_eq!(Layout::parse("sizes=200,210,250").sizes, [200, 210, 250]);
}

#[test]
fn a_damaged_layout_file_does_not_stop_the_start() {
    let text = "media=maybe\nquality=99\ngarbage\nfuture=1\n";
    assert_eq!(
        Layout::parse(text),
        Layout {
            media: false,
            ..Layout::default()
        }
    );
}

#[test]
fn preferences_survive_a_restart_and_a_damaged_file_gives_the_defaults() {
    let dir = crate::tests::support::data_dir("prefs");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(Prefs::load(&dir), Prefs::default());
    let prefs = Prefs {
        row: 96,
        zoom: 130,
        language: "en".to_owned(),
        closed: vec!["소리".to_owned()],
        snap: false,
        guides: true,
        looping: true,
        recent: vec![Action::Undo, Action::Split],
    };
    prefs.save(&dir).unwrap();
    assert_eq!(Prefs::load(&dir), prefs);
    assert_eq!(Prefs::parse("recent=Gone,Undo\njunk").recent, [Action::Undo]);
    assert!(Prefs::parse("recent=").recent.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
