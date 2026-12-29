use super::support::one_recording;
use crate::{History, Project, load, save};

/// A project with several kinds of thing in it, so that damage lands on many fields.
fn busy() -> Project {
    let (mut p, group, _) = one_recording();
    p.split(3 * crate::SECOND, None);
    p.set_speed(group, 200);
    p.add_title(
        crate::SECOND,
        crate::SECOND,
        crate::Title {
            text: "title".into(),
            ..Default::default()
        },
    );
    p.subtitles.push(crate::Cue {
        start: 0,
        duration: crate::SECOND,
        text: "cue".into(),
        words: Vec::new(),
        style: Default::default(),
    });
    p
}

fn saved() -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("one-damaged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.one");
    save(&busy(), &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    bytes
}

/// What a loaded project is asked for by the app at once: none of it may panic.
fn used(p: &mut Project) {
    let _ = p.duration();
    for t in [0, crate::SECOND, 5 * crate::SECOND, p.duration()] {
        let _ = p.layers(t);
    }
    let mut history = History::default();
    history.record(p.clone());
    let _ = history.undo(p);
}

/// Loads `bytes` as a file, the way the app does.
fn load_bytes(bytes: &[u8], name: &str) -> Option<Project> {
    let dir = std::env::temp_dir().join(format!("one-damaged-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.one");
    std::fs::write(&path, bytes).unwrap();
    let loaded = load(&path).ok();
    std::fs::remove_dir_all(dir).unwrap();
    loaded
}

#[test]
fn a_damaged_project_file_is_refused_or_works_but_never_panics() {
    let bytes = saved();
    // Undamaged it loads: otherwise every case below could be refused for that alone.
    assert!(load_bytes(&bytes, "one").is_some());
    let step = (bytes.len() / 100).max(1);
    for at in (0..bytes.len()).step_by(step) {
        // Cut short, a byte changed to each of a few others, and a byte missing.
        let mut cases = vec![bytes[..at].to_vec()];
        for with in [b'0', b'9', b'-', b'"', b'{', b'}', b'[', b'n', 0xff] {
            let mut copy = bytes.clone();
            copy[at] = with;
            cases.push(copy);
        }
        let mut copy = bytes.clone();
        copy.remove(at);
        cases.push(copy);
        for case in cases {
            if let Some(mut p) = load_bytes(&case, "one") {
                used(&mut p);
            }
        }
    }
}
