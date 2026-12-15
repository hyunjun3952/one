use super::*;
use one_core::SECOND;

#[test]
fn a_recording_is_read_back_with_its_length_and_level() {
    crate::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-rec-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut wav = Wav::create(&path, 48_000, 1).unwrap();
    wav.push(&vec![0.5; 24_000]).unwrap();
    wav.push(&vec![0.5; 24_000]).unwrap();
    wav.finish().unwrap();
    assert!(Wav::create(&path, 48_000, 1).is_err(), "an old take is kept");
    let info = crate::probe(&path).unwrap();
    assert_eq!((info.duration, info.audio_streams), (SECOND, 1));
    let peaks = crate::peaks(&path, 0).unwrap();
    assert!(peaks[50] > 80, "{}", peaks[50]);
    std::fs::remove_file(path).unwrap();
}
