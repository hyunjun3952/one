use super::*;
use std::path::PathBuf;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("one-fontinfo-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_font_is_named_by_its_family_and_style() {
    let facts = facts_of_bytes(BUNDLED[2].1).unwrap();
    assert!(
        facts.label.contains("Pretendard") && facts.label.contains("Bold"),
        "{}",
        facts.label
    );
    assert!(facts.letters);
    // The regular style is not written out.
    let regular = facts_of_bytes(BUNDLED[0].1).unwrap();
    assert!(!regular.label.contains("Regular"), "{}", regular.label);
}

#[test]
fn something_that_is_no_font_has_no_facts() {
    assert!(facts_of_bytes(b"").is_none());
    assert!(facts_of_bytes(b"not a font at all, only some text").is_none());
    // A real font cut short: its tables are not all there.
    assert!(facts_of_bytes(&BUNDLED[0].1[..200]).is_none());
}

#[test]
fn only_the_fonts_that_can_be_read_are_listed_after_the_programs_own() {
    let dir = folder("list");
    std::fs::write(dir.join("Broken.otf"), b"x").unwrap();
    std::fs::write(dir.join("Copy.otf"), BUNDLED[2].1).unwrap();
    let list = list(&[dir.join("Broken.otf"), dir.join("Copy.otf")]);
    let files: Vec<&str> = list.iter().map(|f| f.file.as_str()).collect();
    assert_eq!(files[..4], BUNDLED.map(|b| b.0));
    assert_eq!(files[4..], ["Copy.otf"]);
    assert_eq!(list[4].size, BUNDLED[2].1.len() as u64);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_name_that_two_folders_have_is_listed_once() {
    let (one, two) = (folder("dup-a"), folder("dup-b"));
    for dir in [&one, &two] {
        std::fs::write(dir.join("Same.otf"), BUNDLED[2].1).unwrap();
    }
    let list = list(&[one.join("Same.otf"), two.join("SAME.OTF")]);
    assert_eq!(list.len(), BUNDLED.len() + 1);
    std::fs::remove_dir_all(one).unwrap();
    std::fs::remove_dir_all(two).unwrap();
}

#[test]
fn the_others_are_sorted_by_their_names_without_regard_to_case() {
    let dir = folder("sort");
    let make = |file: &str| {
        std::fs::write(dir.join(file), BUNDLED[0].1).unwrap();
        dir.join(file)
    };
    // All three carry the same name inside, so the order is the file names'.
    let list = list(&[make("b.otf"), make("A.otf"), make("c.otf")]);
    let files: Vec<&str> = list[BUNDLED.len()..].iter().map(|f| f.file.as_str()).collect();
    assert_eq!(files, ["A.otf", "b.otf", "c.otf"]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Windows has these fonts; on another system the checks are skipped.
#[test]
fn a_symbol_font_is_left_out_and_a_korean_one_has_its_korean_name() {
    let fonts = std::path::Path::new("C:/Windows/Fonts");
    let (symbols, korean) = (fonts.join("wingding.ttf"), fonts.join("malgun.ttf"));
    if !symbols.is_file() || !korean.is_file() {
        eprintln!("skipped: no Windows fonts");
        return;
    }
    let list = list(&[symbols, korean]);
    assert!(
        !list.iter().any(|f| f.file == "wingding.ttf"),
        "Wingdings draws no letters"
    );
    let malgun = list.iter().find(|f| f.file == "malgun.ttf").unwrap();
    assert!(malgun.label.contains("맑은 고딕"), "{}", malgun.label);
}

#[test]
fn the_list_is_made_again_only_when_the_folders_are_read_again() {
    let dir = folder("cached");
    std::fs::write(dir.join("A.otf"), BUNDLED[0].1).unwrap();
    let cache = Mutex::new(None);
    let before = Arc::new(vec![dir.join("A.otf")]);
    let first = listed(&cache, &before);
    // The same reading of the folders: the very same list, not a new one.
    assert!(Arc::ptr_eq(&first, &listed(&cache, &before)));
    // A new reading of the folders, which has one more file: a new list.
    std::fs::write(dir.join("B.otf"), BUNDLED[0].1).unwrap();
    let after = Arc::new(vec![dir.join("A.otf"), dir.join("B.otf")]);
    let second = listed(&cache, &after);
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(second.len(), first.len() + 1);
    std::fs::remove_dir_all(dir).unwrap();
}
