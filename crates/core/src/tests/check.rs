use super::*;
use crate::Time;

#[test]
fn a_file_with_impossible_video_or_fades_is_refused() {
    let p = crate::tests::support::tiny_recording(1, 0);
    assert!(check(&p).is_ok());
    let broken: [fn(&mut Project); 3] = [
        |p| p.media[0].video.as_mut().unwrap().rate.den = 0,
        |p| p.tracks[0].clips[0].fade_in = Time::MIN,
        |p| p.tracks[0].clips[0].fade_out = Time::MAX,
    ];
    for (i, broken) in broken.into_iter().enumerate() {
        let mut bad = p.clone();
        broken(&mut bad);
        assert!(check(&bad).is_err(), "{i}");
    }
}
