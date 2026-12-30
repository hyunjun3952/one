//! Narration: records the selected microphone while the timeline plays.
use crate::App;
use crate::job::caught;
use crate::sync::Locked;
use anyhow::{Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use one_core::Time;
use one_media::Wav;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Instant;

pub struct Recording {
    /// What picks up the sound (the microphone stream): dropping it stops it and waits for its callback.
    input: Box<dyn std::any::Any>,
    /// Writes what is picked up until the input is gone. Not the window's work: a hidden window and one with a file
    /// dialog open do not run, and what was not written is lost in a crash.
    writer: JoinHandle<Result<()>>,
    path: PathBuf,
    /// Where on the timeline it began.
    start: Time,
    heard: Heard,
    /// The microphone went away.
    lost: Arc<AtomicBool>,
    /// The loudest sample since the meter last looked, as the bits of an f32: for positive ones the order is the same.
    loudest: Arc<AtomicU32>,
    peak: f32,
}

/// When the timeline began to sound, None when it does not sound at all. Until it is known the sound is held back.
type Heard = Arc<OnceLock<Option<Instant>>>;

/// What the microphone stream reports while it runs.
fn failed(errors: &crate::playback::Errors, lost: &AtomicBool, e: cpal::Error) {
    if !crate::playback::plays_on(e.kind()) {
        *errors.locked() = Some(format!("녹음 중단: {e}"));
        lost.store(true, Relaxed);
    }
}

/// What a take is recorded with.
pub(crate) struct Microphone {
    /// The one chosen by the user. None for the one of the system.
    pub chosen: Option<cpal::DeviceId>,
    /// Whether the system has one, and when that was last asked.
    pub there: bool,
    asked: Option<Instant>,
}

impl Default for Microphone {
    /// There is one until the system says otherwise.
    fn default() -> Self {
        Self {
            chosen: None,
            there: true,
            asked: None,
        }
    }
}

impl Microphone {
    /// Asks the system now and then: one may be plugged in while the editor is open.
    pub fn look(&mut self) {
        if self.asked.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            self.there = cpal::default_host().default_input_device().is_some();
            self.asked = Some(Instant::now());
        }
    }

    pub fn usable(&self) -> bool {
        self.there || self.chosen.is_some()
    }
}

/// `block` with the front taken off, or silence put before it, as far as `lead` still asks.
fn lined_up(mut block: Vec<f32>, lead: &mut i64) -> Vec<f32> {
    if *lead > 0 {
        let dropped = (*lead as usize).min(block.len());
        block.drain(..dropped);
        *lead -= dropped as i64;
    } else if *lead < 0 {
        block.splice(0..0, std::iter::repeat_n(0.0, -*lead as usize));
        *lead = 0;
    }
    block
}

/// Samples to drop from the front, or of silence to add (negative), for a take whose first sample was `captured`.
fn lead(heard: Option<Instant>, captured: Option<Instant>, rate: u32) -> i64 {
    let (Some(heard), Some(captured)) = (heard, captured) else {
        return 0;
    };
    let seconds = match heard.checked_duration_since(captured) {
        Some(early) => early.as_secs_f64(),
        None => -captured.duration_since(heard).as_secs_f64(),
    };
    (seconds * rate as f64) as i64
}

/// Writes what `sound` brings until its sender is gone, then closes the file. After an error the file still holds
/// what was written before it.
fn write(
    sound: Receiver<Vec<f32>>,
    mut wav: Wav,
    rate: u32,
    heard: Heard,
    captured: Arc<OnceLock<Instant>>,
    loudest: Arc<AtomicU32>,
) -> Result<()> {
    // Sound waiting to learn when playback was first heard, and how far it is still to be moved.
    let (mut pending, mut left) = (Vec::new(), None);
    for block in sound {
        let peak = block.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        loudest.fetch_max(peak.to_bits(), Relaxed);
        pending.extend(block);
        if left.is_none() {
            left = heard.get().map(|&heard| lead(heard, captured.get().copied(), rate));
        }
        if let Some(left) = &mut left {
            wav.push(&lined_up(std::mem::take(&mut pending), left))?;
        }
    }
    let known = || lead(heard.get().copied().flatten(), captured.get().copied(), rate);
    wav.push(&lined_up(pending, &mut left.unwrap_or_else(known)))?;
    wav.finish()
}

impl Recording {
    fn open(
        path: PathBuf,
        start: Time,
        errors: crate::playback::Errors,
        input: Option<&cpal::DeviceId>,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let device = match input {
            Some(id) => host
                .device_by_id(id)
                .context("선택한 마이크가 연결되어 있지 않습니다")?,
            None => host
                .default_input_device()
                .context("기본 마이크가 연결되어 있지 않습니다")?,
        };
        let config = device.default_input_config()?;
        let (rate, channels) = (config.sample_rate(), config.channels().max(1) as usize);
        let (tx, sound) = channel();
        let captured = Arc::new(OnceLock::new());
        // The device says how long before the callback its first sample was picked up.
        let first = captured.clone();
        let note = move |info: &cpal::InputCallbackInfo| {
            let t = info.timestamp();
            let age = t.callback.checked_duration_since(t.capture).unwrap_or_default();
            first.get_or_init(|| Instant::now().checked_sub(age).unwrap_or_else(Instant::now));
        };
        let lost = Arc::new(AtomicBool::new(false));
        let gone = lost.clone();
        let failed = move |e| failed(&errors, &gone, e);
        // One voice: the channels of the microphone averaged.
        let send = move |samples: &mut dyn Iterator<Item = f32>| {
            let mut mono = Vec::new();
            loop {
                let (sum, n) = (&mut *samples)
                    .take(channels)
                    .fold((0.0, 0), |(s, n), v| (s + v, n + 1));
                if n == 0 {
                    break;
                }
                mono.push(sum / n as f32);
            }
            let _ = tx.send(mono);
        };
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config.config(),
                move |data: &[f32], info: &cpal::InputCallbackInfo| {
                    note(info);
                    send(&mut data.iter().copied());
                },
                failed,
                None,
            )?,
            cpal::SampleFormat::I16 => device.build_input_stream(
                config.config(),
                move |data: &[i16], info: &cpal::InputCallbackInfo| {
                    note(info);
                    send(&mut data.iter().map(|&v| v as f32 / 32768.0));
                },
                failed,
                None,
            )?,
            cpal::SampleFormat::I32 => device.build_input_stream(
                config.config(),
                move |data: &[i32], info: &cpal::InputCallbackInfo| {
                    note(info);
                    send(&mut data.iter().map(|&v| v as f32 / 2_147_483_648.0));
                },
                failed,
                None,
            )?,
            other => anyhow::bail!("microphone format {other} is not supported"),
        };
        stream.play()?;
        let mut recording = Self::fed(path, rate, Box::new(stream), sound, captured)?;
        recording.start = start;
        recording.lost = lost;
        Ok(recording)
    }

    /// A recording of what `input` sends through `sound`, the first of it picked up when `captured` says, written to
    /// `path`.
    pub(crate) fn fed(
        path: PathBuf,
        rate: u32,
        input: Box<dyn std::any::Any>,
        sound: Receiver<Vec<f32>>,
        captured: Arc<OnceLock<Instant>>,
    ) -> Result<Self> {
        let wav = Wav::create(&path, rate, 1)?;
        let (heard, loudest) = (Heard::default(), Arc::new(AtomicU32::new(0)));
        let (known, meter, file) = (heard.clone(), loudest.clone(), path.clone());
        // Not a job: a take is never given up, and `end` waits until all of it is written.
        let writer = std::thread::spawn(move || {
            caught(|| write(sound, wav, rate, known, captured, meter))
                .unwrap_or_else(|said| Err(anyhow::anyhow!(said)))
                .with_context(|| file.display().to_string())
        });
        Ok(Self {
            input,
            writer,
            path,
            start: 0,
            heard,
            lost: Default::default(),
            loudest,
            peak: 0.0,
        })
    }

    /// Stops the input and waits until all it picked up is written.
    fn end(self) -> Result<()> {
        // Once the stream is gone its callback is over and nothing more comes, which ends the writer.
        drop(self.input);
        self.writer.join().unwrap_or_else(|_| anyhow::bail!("내부 오류"))
    }

    /// Nothing more is written: the microphone went away or the file could not be written.
    fn over(&self) -> bool {
        self.lost.load(Relaxed) || self.writer.is_finished()
    }
}

/// The first file name for a take next to the project that is not taken.
fn take_path(project: &Path) -> PathBuf {
    let stem = crate::bundle::stem(project);
    (1..)
        .map(|n| project.with_file_name(format!("{stem}-녹음-{n}.wav")))
        .find(|p| !p.exists())
        .expect("a free number")
}

impl App {
    pub(crate) fn recording_controls(&mut self, ui: &mut egui::Ui) {
        if let Some(recording) = &self.recording {
            let db = 20.0 * recording.peak.max(0.001).log10();
            ui.add(egui::ProgressBar::new((db + 60.0) / 60.0).desired_width(64.0))
                .on_hover_text(format!("마이크 입력 {db:.0} dBFS"));
            return;
        }
        ui.menu_button("마이크", |ui| {
            if ui
                .selectable_label(self.microphone.chosen.is_none(), "시스템 기본 마이크")
                .clicked()
            {
                self.microphone.chosen = None;
                ui.close();
            }
            match cpal::default_host().input_devices() {
                Ok(devices) => {
                    for device in devices {
                        let (Ok(id), Ok(description)) = (device.id(), device.description()) else {
                            continue;
                        };
                        let selected = self.microphone.chosen.as_ref() == Some(&id);
                        if ui.selectable_label(selected, description.name()).clicked() {
                            self.microphone.chosen = Some(id);
                            ui.close();
                        }
                    }
                }
                Err(error) => {
                    ui.label(format!("입력 장치 읽기 실패: {error}"));
                }
            }
        });
    }

    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    /// When the playback a recording runs with began to sound: see [`Heard`]. None until it is known.
    fn heard(&self) -> Option<Option<Instant>> {
        match &self.player {
            Some(player) => player.heard_start().map(Some),
            None => Some(None),
        }
    }

    pub fn toggle_recording(&mut self) {
        if let Some(running) = self.recording.take() {
            // Stopped before anything was heard: kept as it is.
            let _ = running.heard.set(self.heard().flatten());
            self.pause();
            let (path, start) = (running.path.clone(), running.start);
            let written = running.end();
            // Also after a failed write: what was written before it can be read.
            self.place_recording(path, start);
            if let Err(e) = written {
                self.fail(format!("녹음 끝부분 저장 실패: {e:#}"));
            }
            return;
        }
        self.pause();
        let path = take_path(&self.editor.path);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match Recording::open(
            path,
            self.playhead,
            self.errors.clone(),
            self.microphone.chosen.as_ref(),
        ) {
            Ok(running) => {
                self.recording = Some(running);
                // Playing from the end would jump back to the start.
                if self.playhead < self.editor.project().duration() - self.editor.project().rate.frame_time(1) {
                    self.play(1);
                }
            }
            Err(e) => self.fail(format!("녹음 시작 실패: {e:#}")),
        }
    }

    /// Puts a finished take on a sound track where it was spoken.
    pub(crate) fn place_recording(&mut self, path: PathBuf, start: Time) {
        let path = crate::stored_path(path);
        let info = match one_media::probe(&path) {
            Ok(info) => info,
            // Nothing was recorded, or nothing readable.
            Err(e) => return self.fail(format!("녹음한 소리가 없습니다: {e:#}")),
        };
        let mut group = None;
        self.editor.edit(|p| {
            let id = p.add_media(path, info.duration, None, info.audio_streams);
            group = p.overlay(id, start);
        });
        if let Some(clip) = group.and_then(|g| self.editor.project().group(g).next()) {
            self.timeline.selected = vec![clip.id];
        }
    }

    /// Tells the take when playback was first heard, moves the meter and ends a take that cannot go on.
    pub(crate) fn recording_tick(&mut self) {
        let heard = self.heard();
        let Some(running) = &mut self.recording else { return };
        if let Some(heard) = heard {
            let _ = running.heard.set(heard);
        }
        running.peak = (running.peak * 0.7).max(f32::from_bits(running.loudest.swap(0, Relaxed)));
        if running.over() {
            self.toggle_recording();
        }
    }
}

#[cfg(test)]
#[path = "tests/record.rs"]
mod tests;
