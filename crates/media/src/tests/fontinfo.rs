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

fn be(words: &[u32], wide: &[bool]) -> Vec<u8> {
    words
        .iter()
        .zip(wide)
        .flat_map(|(w, wide)| match wide {
            true => w.to_be_bytes().to_vec(),
            false => (*w as u16).to_be_bytes().to_vec(),
        })
        .collect()
}

fn short(words: &[u32]) -> Vec<u8> {
    be(words, &vec![false; words.len()])
}

#[test]
fn every_format_that_maps_characters_one_by_one_is_read() {
    // Format 0: a byte for each of the first 256 characters.
    let mut zero = short(&[0, 262, 0]);
    zero.extend((0..=255u8).map(|c| c / 2));
    assert_eq!(glyph(&zero, 0x41), Some(0x20));
    assert_eq!(glyph(&zero, 0x100), None);
    // Format 4: 'A'..'C' by a delta, '가'..'각' through the glyph array, and the closing 0xFFFF segment.
    let ends = [0x43, 0xAC01, 0xFFFF];
    let starts = [0x41, 0xAC00, 0xFFFF];
    let deltas = [10u32.wrapping_sub(0x41) & 0xFFFF, 100, 1];
    // The second segment's range offset counts from its own place to the glyph array after the third's.
    let ranges = [0, 4, 0];
    let mut four = short(&[4, 0, 0, 6, 0, 0, 0]);
    four.extend(short(&ends));
    four.extend(short(&[0]));
    four.extend(short(&starts));
    four.extend(short(&deltas));
    four.extend(short(&ranges));
    four.extend(short(&[5, 0]));
    assert_eq!(glyph(&four, 'B' as u32), Some(11));
    assert_eq!(glyph(&four, '가' as u32), Some(105));
    // A zero in the glyph array is the missing glyph, delta or not.
    assert_eq!(glyph(&four, '각' as u32), Some(0));
    assert_eq!(glyph(&four, '@' as u32), None);
    assert_eq!(glyph(&four, 0x1F600), None);
    // Format 6: a run of glyphs from a first character.
    let six = short(&[6, 0, 0, 0x41, 2, 7, 8]);
    assert_eq!(glyph(&six, 'B' as u32), Some(8));
    assert_eq!(glyph(&six, 'C' as u32), None);
    // Formats 12 and 13: groups of characters, beyond the first 65536 as well.
    let group = |format| {
        be(
            &[format, 0, 28, 0, 1, 0x1F600, 0x1F60F, 40],
            &[false, false, true, true, true, true, true, true],
        )
    };
    assert_eq!(glyph(&group(12), 0x1F602), Some(42));
    assert_eq!(glyph(&group(13), 0x1F602), Some(40));
    assert_eq!(glyph(&group(12), 0x1F610), None);
}

#[test]
fn a_cmap_counts_only_unicode_subtables_and_real_glyphs() {
    let six = |glyph| short(&[6, 0, 0, 0x41, 1, glyph]);
    let cmap = |platform, encoding, glyph| {
        let mut table = short(&[0, 1, platform, encoding]);
        table.extend(be(&[12], &[true]));
        table.extend(six(glyph));
        table
    };
    assert!(draws(&cmap(3, 1, 5), 'A'));
    assert!(draws(&cmap(0, 3, 5), 'A'));
    // A symbol font's Windows table maps its own codes, not letters.
    assert!(!draws(&cmap(3, 0, 5), 'A'));
    // Glyph 0 is the box drawn for a missing letter.
    assert!(!draws(&cmap(3, 1, 0), 'A'));
    // A record that points past the end of the table.
    let mut broken = cmap(3, 1, 5);
    broken[11] = 200;
    assert!(!draws(&broken, 'A'));
}

#[test]
fn a_name_table_is_decoded_by_its_platform() {
    let text = "맑은".encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    let mut table = short(&[0, 3, 6 + 12 * 3]);
    // Windows Unicode in Korean, Mac Roman, and a Windows record whose text runs past the end.
    table.extend(short(&[3, 1, 0x412, 1, text.len() as u32, 0]));
    table.extend(short(&[1, 0, 0, 2, 4, text.len() as u32]));
    table.extend(short(&[3, 1, 0x409, 1, 200, 0]));
    table.extend(&text);
    table.extend(b"Bold");
    let names = names(&table).unwrap();
    let texts: Vec<_> = names.iter().map(|n| n.text.as_deref()).collect();
    assert_eq!(texts, [Some("맑은"), Some("Bold"), None]);
    assert_eq!((names[0].platform, names[0].language, names[0].id), (3, 0x412, 1));
    // A table that claims more records than it holds.
    assert!(super::names(&short(&[0, 9, 0])).is_none());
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
