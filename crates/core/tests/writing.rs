//! Files are written aside, synced and moved into place, and no part file outlives the writer.
mod common;
use common::*;
use one_core::{write_aside, write_whole};

/// S1-18, X1-24: a panic in the writer leaves no part behind either.
#[test]
fn a_writer_that_panics_leaves_the_target_as_it_was_and_no_part() {
    let dir = Folder::new("panic");
    let target = dir.0.join("a.txt");
    write_whole(&target, "old").unwrap();
    let writer = std::panic::AssertUnwindSafe(|| {
        write_aside::<std::io::Error>(&target, |part| {
            std::fs::copy(&target, part)?;
            panic!("in the middle");
        })
    });
    assert!(std::panic::catch_unwind(writer).is_err());
    let left: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["a.txt"]);
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
}

/// S1-17: a part that cannot be synced, here because the writer made none, never takes the target's place.
#[test]
fn a_writer_that_makes_no_file_is_an_error_and_keeps_the_target() {
    let dir = Folder::new("none");
    let target = dir.0.join("a.txt");
    write_whole(&target, "old").unwrap();
    assert!(write_aside::<std::io::Error>(&target, |_| Ok(())).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
}
