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
    let peaks = crate::peaks(&path, (0, 1)).unwrap();
    assert!(peaks[50] > 80, "{}", peaks[50]);
    std::fs::remove_file(path).unwrap();
}

/// The lengths the header gives (the whole file without its first 8 bytes, the sound) and the bytes of sound there.
fn lengths(file: &[u8]) -> (usize, usize, usize) {
    let at = |n: usize| u32::from_le_bytes(file[n..n + 4].try_into().unwrap()) as usize;
    (at(4), at(40), file.len() - 44)
}

/// A crash or a kill closes nothing: what was written until then must read as sound.
#[test]
fn a_recording_can_be_read_while_it_is_being_written() {
    let path = std::env::temp_dir().join(format!("one-rec-open-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut wav = Wav::create(&path, 48_000, 1).unwrap();
    for n in 1..=3 {
        wav.push(&[0.5; 100]).unwrap();
        assert_eq!(
            lengths(&std::fs::read(&path).unwrap()),
            (n * 200 + 36, n * 200, n * 200)
        );
    }
    drop(wav);
    std::fs::remove_file(path).unwrap();
}

/// A disk with `room` bytes left for growing; writing over what is there always works.
struct Full {
    file: std::io::Cursor<Vec<u8>>,
    room: usize,
}

impl Write for Full {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let at = self.file.position() as usize;
        let fits = data.len().min(self.room.saturating_sub(at));
        if fits == 0 {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        self.file.write(&data[..fits])
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for Full {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

#[test]
fn a_recording_cut_off_by_a_full_disk_keeps_what_fitted() {
    // Room for 150 stereo samples and three bytes of the next.
    let disk = Full {
        file: Default::default(),
        room: 44 + 150 * 4 + 3,
    };
    let mut wav = Wav::over(disk, 48_000, 2).unwrap();
    wav.push(&[0.5; 200]).unwrap();
    for _ in 0..2 {
        assert!(wav.push(&[0.5; 200]).is_err());
        assert_eq!(lengths(wav.file.file.get_ref()), (636, 600, 603));
    }
}
