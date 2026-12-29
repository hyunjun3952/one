use super::*;
use crate::Colour;
use crate::compose::blank;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("one-mattes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A file of 2×2 mattes, all `value`, for the frame at 0 and at each of `more` seconds.
fn write(path: &Path, value: u8, more: &[i64]) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(SIZE, options).unwrap();
    zip.write_all(b"2 2").unwrap();
    for t in std::iter::once(0).chain(more.iter().map(|s| s * SECOND)) {
        zip.start_file(t.to_string(), options).unwrap();
        zip.write_all(&[value; 4]).unwrap();
    }
    zip.finish().unwrap();
}

/// A file with any size line and the frame at 0 holding `bytes`, compressed.
fn write_raw(path: &Path, size: &str, bytes: &[u8]) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file(SIZE, options).unwrap();
    zip.write_all(size.as_bytes()).unwrap();
    zip.start_file("0", options).unwrap();
    zip.write_all(bytes).unwrap();
    zip.finish().unwrap();
}

/// A damaged or made-up file is refused before anything is made of its numbers: no panic, and no memory taken
/// for a size it only claims.
#[test]
fn a_matte_file_of_impossible_size_or_length_is_refused() {
    let dir = folder("sizes");
    let path = dir.join("bad.zip");
    let picture = frame();
    // A good size read whole ("2 000…02"), but 64 MB long: refused without reading it all.
    let long = format!("2 {}2", "0".repeat(64 << 20));
    let sizes = [
        "0 2",
        "2 0",
        "-2 2",
        "99999 99999",
        "18446744073709551615 2",
        "2",
        &long,
    ];
    for size in sizes {
        write_raw(&path, size, &[0; 4]);
        let e = Mattes::default().apply(0, picture.clone(), &path).err();
        assert!(e.is_some(), "{}", &size[..size.len().min(30)]);
        // Refused for the size itself, before memory is taken for it, not later for the length.
        if ["0 2", "2 0", "99999 99999", "18446744073709551615 2"].contains(&size) {
            let e = format!("{:#}", e.unwrap());
            assert!(e.contains("damaged matte file: size"), "{size}: {e}");
        }
    }
    write_raw(&path, &long, &[0; 4]);
    let e = Mattes::default()
        .apply(0, picture.clone(), &path)
        .err()
        .expect("refused");
    assert!(format!("{e:#}").contains("too long"), "{e:#}");
    // Shorter than the size says, and far longer: 64 MB of zeros, a few KB in the file.
    for bytes in [vec![0; 3], vec![0; 64 << 20]] {
        write_raw(&path, "2 2", &bytes);
        assert!(
            Mattes::default().apply(0, picture.clone(), &path).is_err(),
            "{}",
            bytes.len()
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn frame() -> Arc<Frame> {
    Arc::new(Frame {
        pts: 0,
        nv12: blank(2, 2, false).unwrap(),
        colour: Colour {
            bt709: true,
            full_range: false,
        },
        turn: 0,
        alpha: None,
    })
}

fn opacity(mattes: &mut Mattes, slot: usize, frame: &Arc<Frame>, matte: &Path) -> u8 {
    let done = mattes.apply(slot, frame.clone(), matte).unwrap();
    done.alpha.as_ref().unwrap()[0]
}

/// The same picture of the same layer is cut again when its matte file is another one, or was written again.
#[test]
fn a_kept_result_is_for_its_matte_file_as_it_was() {
    let dir = folder("key");
    let (a, b) = (dir.join("a.zip"), dir.join("b.zip"));
    write(&a, 100, &[]);
    write(&b, 200, &[]);
    let (mut mattes, picture) = (Mattes::default(), frame());
    assert_eq!(opacity(&mut mattes, 0, &picture, &a), 100);
    assert_eq!(opacity(&mut mattes, 0, &picture, &b), 200);
    assert_eq!(opacity(&mut mattes, 0, &picture, &a), 100);
    // Written again under its name, longer so that the change shows.
    write(&a, 50, &[1]);
    assert_eq!(opacity(&mut mattes, 0, &picture, &a), 50);
    std::fs::remove_file(&a).unwrap();
    assert!(mattes.apply(0, picture.clone(), &a).is_err(), "a file that is gone");
    drop(mattes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_matte_kept_for_a_layer_past_the_last_one_is_let_go() {
    let dir = folder("slots");
    let a = dir.join("a.zip");
    write(&a, 100, &[]);
    let (mut mattes, picture) = (Mattes::default(), frame());
    for slot in 0..3 {
        opacity(&mut mattes, slot, &picture, &a);
    }
    mattes.keep(|slot| slot < 1);
    assert_eq!(mattes.last.keys().copied().collect::<Vec<_>>(), [0]);
    drop(mattes);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Each file opened stays open only while it is among the last used: a project that goes through many does not
/// keep them all. One let go is opened again when it is needed.
#[test]
fn only_the_files_used_last_are_kept_open() {
    let dir = folder("open");
    let files: Vec<PathBuf> = (0..MATTE_FILES + 5).map(|i| dir.join(format!("{i}.zip"))).collect();
    for (i, f) in files.iter().enumerate() {
        write(f, i as u8 + 1, &[]);
    }
    let (mut mattes, picture) = (Mattes::default(), frame());
    for (i, f) in files.iter().enumerate() {
        assert_eq!(opacity(&mut mattes, i, &picture, f), i as u8 + 1);
        assert!(mattes.open.len() <= MATTE_FILES);
    }
    assert_eq!(opacity(&mut mattes, 99, &picture, &files[0]), 1);
    assert!(mattes.open.len() <= MATTE_FILES);
    drop(mattes);
    std::fs::remove_dir_all(dir).unwrap();
}
