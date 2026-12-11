//! A 16-bit WAV file written as the sound arrives, for narration.
use anyhow::{Context as _, Result};
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::Path;

pub struct Wav {
    file: std::io::BufWriter<std::fs::File>,
    rate: u32,
    channels: u16,
    bytes: u64,
}

/// The size fields are 32 bit: a little under 4 GB, some six hours of stereo.
const LIMIT: u64 = u32::MAX as u64 - 64;

impl Wav {
    /// Never replaces a file that is there.
    pub fn create(path: &Path, rate: u32, channels: u16) -> Result<Self> {
        let file = std::fs::File::create_new(path).with_context(|| format!("create {}", path.display()))?;
        let mut wav = Self {
            file: std::io::BufWriter::new(file),
            rate,
            channels,
            bytes: 0,
        };
        wav.header()?;
        Ok(wav)
    }

    fn header(&mut self) -> Result<()> {
        let size = self.bytes as u32;
        let block = self.channels * 2;
        let f = &mut self.file;
        f.write_all(b"RIFF")?;
        f.write_all(&(size + 36).to_le_bytes())?;
        f.write_all(b"WAVEfmt ")?;
        f.write_all(&16u32.to_le_bytes())?;
        f.write_all(&1u16.to_le_bytes())?;
        f.write_all(&self.channels.to_le_bytes())?;
        f.write_all(&self.rate.to_le_bytes())?;
        f.write_all(&(self.rate * block as u32).to_le_bytes())?;
        f.write_all(&block.to_le_bytes())?;
        f.write_all(&16u16.to_le_bytes())?;
        f.write_all(b"data")?;
        f.write_all(&size.to_le_bytes())?;
        Ok(())
    }

    /// Interleaved samples in -1 .. 1.
    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        anyhow::ensure!(
            self.bytes + samples.len() as u64 * 2 <= LIMIT,
            "the recording is too long"
        );
        for s in samples {
            self.file
                .write_all(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())?;
        }
        self.bytes += samples.len() as u64 * 2;
        Ok(())
    }

    /// Writes the lengths, which are only known now.
    pub fn finish(mut self) -> Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.header()?;
        self.file.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
}
