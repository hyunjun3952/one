//! Speech recognition with the `whisper-cli` program of whisper.cpp, which the user puts next to the editor.
use crate::Mixer;
use anyhow::{Context as _, Result, bail, ensure};
use one_core::{Cue, Project, SECOND, TrackMix, srt};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

const RATE: u32 = 16_000;

pub struct Whisper {
    pub program: PathBuf,
    pub model: PathBuf,
}

impl Whisper {
    /// The program and the largest model (`*.bin`) in a `whisper` folder under one of `roots`.
    pub fn find(roots: &[PathBuf]) -> Option<Self> {
        let name = if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        };
        roots.iter().find_map(|root| {
            let dir = root.join("whisper");
            let program = dir.join(name);
            let model = std::fs::read_dir(&dir)
                .ok()?
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "bin"))
                .max_by_key(|p| p.metadata().map_or(0, |m| m.len()))?;
            program.is_file().then_some(Self { program, model })
        })
    }

    /// Subtitles of what is said on the timeline. Background tracks (those that duck) are left out.
    /// `cancelled` is asked while waiting.
    pub fn transcribe(&self, project: &Project, work: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<Cue>> {
        self.run(project, work, &[], cancelled)
    }

    /// One cue for every word, with hesitations ("음", "어") kept, which whisper otherwise leaves out.
    pub fn words(&self, project: &Project, work: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<Cue>> {
        let extra = ["-ml", "1", "-sow", "--prompt", "음... 어, 그러니까 음 어... 아 네, 음."];
        self.run(project, work, &extra, cancelled)
    }

    fn run(&self, project: &Project, work: &Path, extra: &[&str], cancelled: impl Fn() -> bool) -> Result<Vec<Cue>> {
        std::fs::create_dir_all(work)?;
        // Its own files for every run: a cancelled one may still be cleaning up.
        static RUN: AtomicU64 = AtomicU64::new(0);
        let name = format!("speech-{}-{}", std::process::id(), RUN.fetch_add(1, Relaxed));
        let wav = work.join(format!("{name}.wav"));
        let out = work.join(name);
        let result = write_wav(project, &wav, &cancelled).and_then(|()| {
            let srt_file = out.with_extension("srt");
            let _ = std::fs::remove_file(&srt_file);
            let mut command = Command::new(&self.program);
            command
                .arg("-m")
                .arg(&self.model)
                .arg("-f")
                .arg(&wav)
                .args(["-l", "ko", "-osrt"])
                .args(extra)
                .arg("-of")
                .arg(&out)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let mut child = command
                .spawn()
                .with_context(|| format!("run {}", self.program.display()))?;
            let status = loop {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if cancelled() {
                    child.kill()?;
                    child.wait()?;
                    bail!("cancelled");
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            ensure!(status.success(), "whisper failed: {status}");
            let text = std::fs::read_to_string(&srt_file).context("whisper wrote no subtitles")?;
            // Silence gives an empty file.
            Ok(if text.trim().is_empty() {
                Vec::new()
            } else {
                srt::parse(&text)?
            })
        });
        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_file(out.with_extension("srt"));
        result
    }
}

/// The voice of the timeline as 16 kHz mono 16-bit, which is what whisper reads.
fn write_wav(project: &Project, path: &Path, cancelled: &impl Fn() -> bool) -> Result<()> {
    let mut voice = project.clone();
    for track in &mut voice.tracks {
        track.muted |= track.mix.duck;
        track.mix = TrackMix {
            denoise: track.mix.denoise,
            ..Default::default()
        };
    }
    let total = (voice.duration() as i128 * RATE as i128 / SECOND as i128) as i64;
    ensure!(total > 0, "the timeline is empty");
    ensure!(total < i32::MAX as i64, "too long");
    let data = total as u32 * 2;
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    for v in [16u32, 0x0001_0001, RATE, RATE * 2, 0x0010_0002] {
        file.write_all(&v.to_le_bytes())?;
    }
    file.write_all(b"data")?;
    file.write_all(&data.to_le_bytes())?;
    let mut mixer = Mixer::new(RATE);
    let mut done = 0;
    while done < total {
        if cancelled() {
            bail!("cancelled");
        }
        let count = (total - done).min(RATE as i64) as usize;
        for pair in mixer.mix(&voice, done, count)?.as_chunks::<2>().0 {
            let mono = ((pair[0] + pair[1]) * 0.5 * 32767.0) as i16;
            file.write_all(&mono.to_le_bytes())?;
        }
        if let Some(failure) = mixer.take_failure() {
            bail!("{failure}");
        }
        done += count as i64;
    }
    file.flush()?;
    Ok(())
}
