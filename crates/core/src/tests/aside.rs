use crate::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("one-aside-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Two writers of the same target at once must not write into one file.
#[test]
fn each_unique_part_is_a_file_of_its_own_beside_the_target() {
    let target = Path::new("some").join("proxy.mp4");
    let (a, b) = (unique_part_path(&target), unique_part_path(&target));
    assert_ne!(a, b);
    for part in [&a, &b] {
        assert_eq!(part.parent(), target.parent());
        let name = part.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("proxy.mp4.") && name.ends_with(".part"), "{name}");
        assert_ne!(*part, part_path(&target));
    }
}

/// A file already under the usual part name is someone else's: kept. And of two writers of one target, the one
/// that fails or is cancelled takes only its own part away; the other one still finishes.
#[test]
fn a_writer_leaves_parts_it_did_not_make() {
    let dir = folder("others");
    let target = dir.join("a.mp4");
    let theirs = part_path(&target);
    std::fs::write(&theirs, b"theirs").unwrap();
    write_aside::<std::io::Error>(&target, |first| {
        std::fs::write(first, b"first")?;
        let second = write_aside::<std::io::Error>(&target, |p| {
            assert_ne!(p, first);
            std::fs::write(p, b"half")?;
            Err(std::io::Error::other("cancelled"))
        });
        assert!(second.is_err());
        assert_eq!(std::fs::read(first)?, b"first");
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"first");
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    let failed = write_aside::<std::io::Error>(&target, |_| Err(std::io::Error::other("stopped")));
    assert!(failed.is_err());
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_written_aside_takes_the_place_of_the_target_when_whole() {
    let dir = folder("whole");
    let target = dir.join("a.bin");
    let alone = || std::fs::read_dir(&dir).unwrap().count() == 1;
    std::fs::write(&target, b"old").unwrap();
    write_aside::<std::io::Error>(&target, |p| std::fs::write(p, b"new")).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert!(alone());

    let failed = write_aside::<std::io::Error>(&target, |p| {
        std::fs::write(p, b"half")?;
        Err(std::io::Error::other("stopped"))
    });
    assert!(failed.is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert!(alone());
    std::fs::remove_dir_all(dir).unwrap();
}
