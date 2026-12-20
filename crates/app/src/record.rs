//! Narration: records the selected microphone while the timeline plays.
use crate::App;
use crate::sync::Locked;
use anyhow::{Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use one_core::Time;
use one_media::Wav;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

pub struct Recording {
    /// What picks up the sound (the microphone stream): dropping it stops it and waits for its callback.
    input: Option<Box<dyn std::any::Any>>,
    sound: Receiver<Vec<f32>>,
    wav: Wav,
    path: PathBuf,
    /// Where on the timeline it began.
    start: Time,
    rate: u32,
    /// When the first sample was picked up.
    captured: Arc<OnceLock<Instant>>,
    /// Sound waiting to learn when playback was first heard.
    pending: Vec<f32>,
    /// Samples still to drop from the front, or of silence to add (negative). None until known.
    lead: Option<i64>,
    peak: f32,
}

/// What the microphone stream reports while it runs.
fn failed(errors: &crate::playback::Errors, e: cpal::Error) {
    if !crate::playback::plays_on(e.kind()) {
        *errors.locked() = Some(format!("녹음이 끊겼습니다: {e}"));
    }
}

/// Whether there is a microphone to record.
pub(crate) fn microphone() -> bool {
    cpal::default_host().default_input_device().is_some()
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
        let failed = move |e| failed(&errors, e);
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
                    send(&mut data.iter().copied())
                },
                failed,
                None,
            )?,
            cpal::SampleFormat::I16 => device.build_input_stream(
                config.config(),
                move |data: &[i16], info: &cpal::InputCallbackInfo| {
                    note(info);
                    send(&mut data.iter().map(|&v| v as f32 / 32768.0))
                },
                failed,
                None,
            )?,
            cpal::SampleFormat::I32 => device.build_input_stream(
                config.config(),
                move |data: &[i32], info: &cpal::InputCallbackInfo| {
                    note(info);
                    send(&mut data.iter().map(|&v| v as f32 / 2_147_483_648.0))
                },
                failed,
                None,
            )?,
            other => anyhow::bail!("microphone format {other} is not supported"),
        };
        stream.play()?;
        let mut recording = Self::fed(path, rate, Box::new(stream), sound)?;
        recording.start = start;
        recording.captured = captured;
        Ok(recording)
    }

    /// A recording of what input sends through sound, written to path.
    fn fed(path: PathBuf, rate: u32, input: Box<dyn std::any::Any>, sound: Receiver<Vec<f32>>) -> Result<Self> {
        Ok(Self {
            input: Some(input),
            sound,
            wav: Wav::create(&path, rate, 1)?,
            path,
            start: 0,
            rate,
            captured: Default::default(),
            pending: Vec::new(),
            lead: None,
            peak: 0.0,
        })
    }

    /// Stops the input, writes all it picked up and closes the file: what was drained, and whether the file was
    /// closed. Even after a failed write the take is closed, or what was recorded cannot be read.
    fn end(mut self, heard: Option<Option<Instant>>) -> (Result<()>, Result<()>) {
        // Once the stream is gone its callback is over and nothing more comes; what it sent is all queued.
        drop(self.input.take());
        let drained = self.drain(heard);
        (drained, self.wav.finish())
    }

    /// Writes what has arrived. `heard` is when the timeline began to sound, Some(None) when it
    /// will not sound at all; until it is known the sound is held back.
    fn drain(&mut self, heard: Option<Option<Instant>>) -> Result<()> {
        self.peak *= 0.7;
        while let Ok(block) = self.sound.try_recv() {
            self.peak = block.iter().fold(self.peak, |peak, sample| peak.max(sample.abs()));
            self.pending.extend(block);
        }
        if self.lead.is_none() {
            self.lead = match (heard, self.captured.get()) {
                (Some(None), _) => Some(0),
                (Some(Some(heard)), Some(&captured)) => {
                    let seconds = match heard.checked_duration_since(captured) {
                        Some(early) => early.as_secs_f64(),
                        None => -captured.duration_since(heard).as_secs_f64(),
                    };
                    Some((seconds * self.rate as f64) as i64)
                }
                _ => None,
            };
        }
        if let Some(lead) = &mut self.lead {
            let block = std::mem::take(&mut self.pending);
            if !block.is_empty() {
                self.wav.push(&lined_up(block, lead))?;
            }
        }
        Ok(())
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
        ui.menu_button("입력", |ui| {
            if ui
                .selectable_label(self.recording_input.is_none(), "시스템 기본 마이크")
                .clicked()
            {
                self.recording_input = None;
                ui.close();
            }
            match cpal::default_host().input_devices() {
                Ok(devices) => {
                    for device in devices {
                        let (Ok(id), Ok(description)) = (device.id(), device.description()) else {
                            continue;
                        };
                        let selected = self.recording_input.as_ref() == Some(&id);
                        if ui.selectable_label(selected, description.name()).clicked() {
                            self.recording_input = Some(id);
                            ui.close();
                        }
                    }
                }
                Err(error) => {
                    ui.label(format!("입력 장치를 읽을 수 없습니다. {error}"));
                }
            }
        });
    }

    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    /// When the playback a recording runs with began to sound: see [`Recording::drain`].
    fn heard(&self) -> Option<Option<Instant>> {
        match &self.player {
            Some(player) => player.heard_start().map(Some),
            None => Some(None),
        }
    }

    pub fn toggle_recording(&mut self) {
        if let Some(running) = self.recording.take() {
            let heard = self.heard();
            self.pause();
            let (path, start) = (running.path.clone(), running.start);
            // Stopped before anything was heard: kept as it is.
            let (drained, finished) = running.end(Some(heard.flatten()));
            match finished {
                Ok(()) => self.place_recording(path, start),
                Err(e) => return self.fail(format!("녹음을 저장하지 못했습니다: {e:#}")),
            }
            if let Err(e) = drained {
                self.fail(format!("녹음 끝부분을 저장하지 못했습니다: {e:#}"));
            }
            return;
        }
        self.pause();
        let path = take_path(&self.editor.path);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match Recording::open(path, self.playhead, self.errors.clone(), self.recording_input.as_ref()) {
            Ok(running) => {
                self.recording = Some(running);
                // Playing from the end would jump back to the start.
                if self.playhead < self.editor.project.duration() - self.editor.project.rate.frame_time(1) {
                    self.play(1);
                }
            }
            Err(e) => self.fail(format!("녹음을 시작할 수 없습니다: {e:#}")),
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
        if let Some(clip) = group.and_then(|g| self.editor.project.group(g).next()) {
            self.timeline.selected = vec![clip.id];
        }
    }

    pub fn recording_tick(&mut self, ctx: &egui::Context) {
        let heard = self.heard();
        let Some(running) = &mut self.recording else { return };
        if let Err(e) = running.drain(heard) {
            self.fail(format!("녹음을 저장하지 못했습니다: {e:#}"));
            return self.toggle_recording();
        }
        // The microphone keeps going when playback has stopped.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
#[path = "tests/record.rs"]
mod tests;
