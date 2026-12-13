//! Speech recognition with the `whisper-cli` program of whisper.cpp, which the user puts next to the editor.
use crate::{Mixer, Wav};
use anyhow::{Context as _, Result, bail, ensure};
use one_core::{Cue, Project, SECOND, TrackMix, srt, whisper};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

const RATE: u32 = 16_000;

pub struct Whisper {
    pub program: PathBuf,
    pub model: PathBuf,
    /// What is spoken, as whisper names it ("ko", "en", "ja"), or "auto".
    pub language: String,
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
            let language = "ko".to_owned();
            program.is_file().then_some(Self {
                program,
                model,
                language,
            })
        })
    }

    /// Subtitles of what is said on the timeline. Background tracks (those that duck) are left out.
    /// `cancelled` is asked while waiting.
    pub fn transcribe(&self, project: &Project, work: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<Cue>> {
        self.run(project, work, &[], cancelled)
    }

    /// One cue for every word, with hesitations ("음", "어") kept, which whisper otherwise leaves out.
    pub fn words(&self, project: &Project, work: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<Cue>> {
        let mut extra = vec!["-ml", "1", "-sow"];
        if self.language == "ko" {
            extra.extend(["--prompt", "음... 어, 그러니까 음 어... 아 네, 음."]);
        }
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
            let _ = std::fs::remove_file(out.with_extension("json"));
            let mut command = Command::new(&self.program);
            command
                .arg("-m")
                .arg(&self.model)
                .arg("-f")
                .arg(&wav)
                // The full JSON also has when each word begins, from the same run.
                .args(["-l", &self.language, "-osrt", "-ojf"])
                .args(extra)
                .arg("-of")
                .arg(&out)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // A console program started from a window opens a console window of its own on Windows.
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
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
            if text.trim().is_empty() {
                return Ok(Vec::new());
            }
            let mut cues = srt::parse(&text)?;
            // Without it the words are timed by their letters, as typed ones are.
            if let Ok(json) = std::fs::read(out.with_extension("json")) {
                whisper::add_word_times(&mut cues, &json);
            }
            Ok(cues)
        });
        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_file(out.with_extension("srt"));
        let _ = std::fs::remove_file(out.with_extension("json"));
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
    // A run that crashed may have left one behind.
    let _ = std::fs::remove_file(path);
    let mut wav = Wav::create(path, RATE, 1)?;
    let mut mixer = Mixer::new(RATE);
    let mut done = 0;
    while done < total {
        if cancelled() {
            bail!("cancelled");
        }
        let count = (total - done).min(RATE as i64) as usize;
        let mixed = mixer.mix(&voice, done, count)?;
        let mono: Vec<f32> = mixed.as_chunks::<2>().0.iter().map(|p| (p[0] + p[1]) * 0.5).collect();
        wav.push(&mono)?;
        if let Some(failure) = mixer.take_failure() {
            bail!("{failure}");
        }
        done += count as i64;
    }
    wav.finish()
}
