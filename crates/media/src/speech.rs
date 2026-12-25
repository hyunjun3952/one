//! Speech recognition with the `whisper-cli` program of whisper.cpp, which the user puts next to the editor.
use crate::{Mixer, Wav};
use anyhow::{Context as _, Result, bail, ensure};
use one_core::{Cue, Project, TrackMix, srt, ticks_in, whisper};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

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
        roots.iter().find_map(|root| {
            let dir = root.join("whisper");
            let program = dir.join(crate::setup::PROGRAM);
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

    /// Subtitles of what is said on the timeline. Background tracks (those that duck) are left out. With `words`
    /// one cue for every word, with hesitations ("음", "어") kept, which whisper otherwise leaves out.
    /// `cancelled` is asked while waiting. `report` gets the percent done once whisper says one.
    pub fn recognise(
        &self,
        project: &Project,
        work: &Path,
        words: bool,
        cancelled: impl Fn() -> bool,
        mut report: impl FnMut(u8),
    ) -> Result<Vec<Cue>> {
        std::fs::create_dir_all(work)?;
        // The program runs in the model's folder.
        let work = std::path::absolute(work)?;
        // Its own files for every run: a cancelled one may still be cleaning up.
        static RUN: AtomicU64 = AtomicU64::new(0);
        let name = format!("speech-{}-{}", std::process::id(), RUN.fetch_add(1, Relaxed));
        let wav = work.join(format!("{name}.wav"));
        let out = work.join(name);
        let log = out.with_extension("log");
        // The hesitations of the prompt keep the "음" and "어" whisper leaves out, but on some speech they make it
        // write nothing at all (large-v3-turbo, a 12 s Korean sentence): then once more without it.
        let prompt = (words && self.language == "ko").then_some(HESITATIONS);
        let result = write_wav(project, &wav, &cancelled).and_then(|()| {
            let heard = self.run(&wav, &out, &log, words, prompt, &cancelled, &mut report)?;
            if heard.is_empty() && prompt.is_some() {
                return self.run(&wav, &out, &log, words, None, &cancelled, &mut report);
            }
            Ok(heard)
        });
        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_file(out.with_extension("srt"));
        let _ = std::fs::remove_file(out.with_extension("json"));
        let _ = std::fs::remove_file(log);
        result
    }

    /// One run of the program on `wav`, writing next to `out`.
    #[expect(clippy::too_many_arguments, reason = "`recognise` cut in two, for its two tries")]
    fn run(
        &self,
        wav: &Path,
        out: &Path,
        log: &Path,
        words: bool,
        prompt: Option<&str>,
        cancelled: &impl Fn() -> bool,
        report: &mut impl FnMut(u8),
    ) -> Result<Vec<Cue>> {
        let srt_file = out.with_extension("srt");
        let _ = std::fs::remove_file(&srt_file);
        let _ = std::fs::remove_file(out.with_extension("json"));
        #[expect(clippy::disallowed_methods, reason = "a log")]
        let errors = File::create(log).context("create whisper error log")?;
        let program = std::path::absolute(&self.program)?;
        let model = std::path::absolute(&self.model)?;
        let mut command = Command::new(&program);
        command
            // On Windows whisper crashes at a model path with letters outside ASCII, such as a Korean user name:
            // it reads the path as UTF-8 and gets it in the code page. The name alone, from its folder, is safe.
            .current_dir(model.parent().context("no model folder")?)
            .arg("-m")
            .arg(model.file_name().context("no model name")?)
            .arg("-f")
            .arg(wav)
            // The full JSON also has when each word begins, from the same run.
            .args(["-l", &self.language, "-osrt", "-ojf", "-pp"])
            .arg("-of")
            .arg(out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(errors);
        if words {
            command.args(["-ml", "1", "-sow"]);
        }
        if let Some(prompt) = prompt {
            command.args(["--prompt", prompt]);
        }
        // A console program started from a window opens a console window of its own on Windows.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
        // The Linux build does not look for its libraries beside itself.
        #[cfg(unix)]
        if let Some(dir) = program.parent() {
            let old = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
            let paths = std::iter::once(dir.to_owned()).chain(std::env::split_paths(&old));
            command.env("LD_LIBRARY_PATH", std::env::join_paths(paths)?);
        }
        let mut last = 0;
        let status = crate::child::run(&mut command, || {
            if let Some(percent) = progress(&log_tail(log)).filter(|&percent| percent > last) {
                last = percent;
                report(percent);
            }
            !cancelled()
        })
        .with_context(|| format!("run {}", self.program.display()))?;
        let Some(status) = status else { bail!("cancelled") };
        if !status.success() {
            let tail = log_tail(log);
            let details = tail.trim();
            if details.is_empty() {
                bail!("whisper failed: {status}");
            }
            bail!("whisper failed: {status}\n{details}");
        }
        // Whisper can cut a letter in two between cues: only that letter is lost.
        let read = |path: &Path| std::fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let text = read(&srt_file).context("whisper wrote no subtitles")?;
        // Silence gives an empty file.
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let mut cues = srt::parse(&text)?;
        // Without it the words are timed by their letters, as typed ones are.
        if let Ok(json) = read(&out.with_extension("json")) {
            whisper::add_word_times(&mut cues, json.as_bytes());
        }
        // Split into words, the first is often an empty line at 0.
        cues.retain(|c| !c.text.trim().is_empty());
        Ok(cues)
    }
}

/// What whisper is told was said before, so that it writes the hesitations it would otherwise leave out.
/// On Windows it arrives in the PC's code page rather than in UTF-8, and changed nothing in the speech tried.
const HESITATIONS: &str = "음... 어, 그러니까 음 어... 아 네, 음.";

fn log_tail(path: &Path) -> String {
    const LIMIT: u64 = 4096;
    let mut tail = Vec::new();
    if let Ok(mut file) = File::open(path) {
        let len = file.metadata().map_or(0, |metadata| metadata.len());
        if file.seek(SeekFrom::Start(len.saturating_sub(LIMIT))).is_ok() {
            let _ = file.take(LIMIT).read_to_end(&mut tail);
        }
    }
    String::from_utf8_lossy(&tail).into_owned()
}

fn progress(tail: &str) -> Option<u8> {
    tail.lines().rev().find_map(|line| {
        let value = line.strip_prefix("whisper_print_progress_callback: progress =")?;
        let percent = value.trim().strip_suffix('%')?.parse::<u8>().ok()?;
        (percent <= 100).then_some(percent)
    })
}

/// The voice of the timeline as 16 kHz mono 16-bit, which is what whisper reads.
fn write_wav(project: &Project, path: &Path, cancelled: &impl Fn() -> bool) -> Result<()> {
    let mut voice = project.clone();
    for track in &mut voice.tracks {
        track.muted |= track.mix.duck || track.mix.volume == 0.0;
        track.mix = TrackMix {
            denoise: track.mix.denoise,
            ..Default::default()
        };
    }
    let total = ticks_in(voice.duration(), RATE);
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
        let mixed = mixer.whole(&voice, done, count)?;
        let mono: Vec<f32> = mixed.as_chunks::<2>().0.iter().map(|p| (p[0] + p[1]) * 0.5).collect();
        wav.push(&mono)?;
        done += count as i64;
    }
    wav.finish()
}
