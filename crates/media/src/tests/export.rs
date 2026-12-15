use super::*;
use one_core::SECOND;
use one_core::{Transition, TransitionKind, VideoInfo};

#[test]
fn a_dissolve_below_does_not_reopen_the_layer_above() {
    crate::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-pool-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut p = Project::default();
    let info = VideoInfo {
        width: 320,
        height: 180,
        rate: p.rate,
    };
    let files = ["below.mkv", "above.mkv"].map(|name| {
        let path = dir.join(name);
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:r=30:d=2"])
            .args(["-pix_fmt", "yuv420p"])
            .arg(&path)
            .status()
            .expect("ffmpeg command");
        assert!(status.success());
        p.add_media(path, 2 * SECOND, Some(info.clone()), 0)
    });
    p.append(files[0]);
    p.split(SECOND, None);
    let second = p.tracks[0].clips[1].id;
    let transition = Transition {
        kind: TransitionKind::Dissolve,
        duration: SECOND / 2,
    };
    p.set_transition(second, Some(transition));
    p.overlay(files[1], 0);
    let mut picture = Picture::default();
    for n in 0..p.rate.frame_at(2 * SECOND) {
        picture.items(&p, n).unwrap();
    }
    // One for each file, and a second one for the file below while its two clips mix.
    assert_eq!(picture.opened, 3);
    drop(picture);
    std::fs::remove_dir_all(dir).unwrap();
}
