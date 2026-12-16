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

#[test]
fn a_file_written_aside_takes_the_place_of_the_target_when_whole() {
    let dir = folder("whole");
    let (target, part) = (dir.join("a.bin"), dir.join("a.bin.mine.part"));
    std::fs::write(&target, b"old").unwrap();
    write_aside_via::<std::io::Error>(&target, &part, |p| std::fs::write(p, b"new")).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert!(!part.exists());

    let failed = write_aside_via::<std::io::Error>(&target, &part, |p| {
        std::fs::write(p, b"half")?;
        Err(std::io::Error::other("stopped"))
    });
    assert!(failed.is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert!(!part.exists());
}
