use super::*;
use crate::Time;

#[test]
fn a_file_with_impossible_video_or_fades_is_refused() {
    let p = crate::tests::support::tiny_recording(1, 0);
    assert!(check(&p).is_ok());
    let broken: [fn(&mut Project); 6] = [
        |p| p.media[0].video.as_mut().unwrap().rate.den = 0,
        // The project would take this rate from the film, and then not open.
        |p| p.media[0].video.as_mut().unwrap().rate.num = 60_000,
        // Each stream is a waveform to read and a track to lay.
        |p| p.media[0].audio_streams = u32::MAX,
        // Its loud parts would be infinite, and the limiter makes those no number at all.
        |p| p.tracks[0].clips[0].volume = f32::MAX,
        |p| p.tracks[0].clips[0].fade_in = Time::MIN,
        |p| p.tracks[0].clips[0].fade_out = Time::MAX,
    ];
    for (i, broken) in broken.into_iter().enumerate() {
        let mut bad = p.clone();
        broken(&mut bad);
        assert!(check(&bad).is_err(), "{i}");
    }
}

/// Each of ten sequences inside each other uses the next ten times at once: a file of some kilobytes that is ten
/// thousand million clips to show.
#[test]
fn a_small_file_that_unfolds_into_endless_clips_is_refused() {
    let dir = std::env::temp_dir().join(format!("one-unfolds-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut p = crate::tests::support::tiny_recording(1, 0);
    for depth in 0..10 {
        let all: Vec<u32> = p.clips().map(|c| c.id).collect();
        p.nest(&all).unwrap();
        p.tracks.retain(|t| !t.clips.is_empty());
        let first = p.tracks[0].clone();
        for _ in 1..10 {
            let mut track = first.clone();
            track.clips[0].id = p.id();
            p.tracks.push(track);
        }
        let path = dir.join("p.one");
        assert_eq!(save(&p, &path).is_ok(), depth < 5, "{depth}");
        // As someone else may write it.
        let file = serde_json::to_vec(&File {
            version: VERSION,
            project: &p,
        })
        .unwrap();
        assert!(file.len() < 100_000);
        fs::write(&path, file).unwrap();
        assert_eq!(load(&path).is_ok(), depth < 5, "{depth}");
    }
    fs::remove_dir_all(dir).unwrap();
}
