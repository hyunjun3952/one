//! A 16-bit WAV file written as the sound arrives, for narration.
use anyhow::{Context as _, Result};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// The file can be read at any time: each `push` ends with the lengths of what is in it. The lengths are written over
/// those before, so a full disk does not stop them.
pub struct Wav<F = File> {
    file: F,
    rate: u32,
    channels: u16,
    bytes: u64,
}

/// The size fields are 32 bit: a little under 4 GB, some six hours of stereo.
const LIMIT: u64 = u32::MAX as u64 - 64;

/// The bytes before the sound.
const HEADER: u64 = 44;

impl Wav {
    /// Never replaces a file that is there.
    pub fn create(path: &Path, rate: u32, channels: u16) -> Result<Self> {
        let file = File::create_new(path).with_context(|| format!("create {}", path.display()))?;
        Self::over(file, rate, channels)
    }

    /// Waits until all of it is on the disk.
    pub fn finish(self) -> Result<()> {
        Ok(self.file.sync_all()?)
    }
}

impl<F: Write + Seek> Wav<F> {
    fn over(file: F, rate: u32, channels: u16) -> Result<Self> {
        let mut wav = Self {
            file,
            rate,
            channels,
            bytes: 0,
        };
        wav.header()?;
        Ok(wav)
    }

    /// Writes the header for the sound so far and goes on to where more of it is written.
    fn header(&mut self) -> std::io::Result<()> {
        let size = self.bytes as u32;
        let block = self.channels * 2;
        let mut header = Vec::with_capacity(HEADER as usize);
        header.extend(b"RIFF");
        header.extend((size + 36).to_le_bytes());
        header.extend(b"WAVEfmt ");
        header.extend(16u32.to_le_bytes());
        header.extend(1u16.to_le_bytes());
        header.extend(self.channels.to_le_bytes());
        header.extend(self.rate.to_le_bytes());
        header.extend((self.rate * block as u32).to_le_bytes());
        header.extend(block.to_le_bytes());
        header.extend(16u16.to_le_bytes());
        header.extend(b"data");
        header.extend(size.to_le_bytes());
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.seek(SeekFrom::Start(HEADER + self.bytes))?;
        Ok(())
    }

    /// Interleaved samples in -1 .. 1. After an error the file still holds what was written.
    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        anyhow::ensure!(
            self.bytes + samples.len() as u64 * 2 <= LIMIT,
            "the recording is too long"
        );
        let sound: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect();
        let written = self.file.write_all(&sound);
        // A full disk takes the front of it: whole samples of that count.
        let block = self.channels as u64 * 2;
        self.bytes = (self.file.seek(SeekFrom::End(0))? - HEADER) / block * block;
        self.header()?;
        Ok(written?)
    }
}

#[cfg(test)]
#[path = "tests/wav.rs"]
mod tests;
