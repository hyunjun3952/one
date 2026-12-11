//! Narration: records the default microphone while the timeline plays.
use crate::App;
use anyhow::{Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use one_core::Time;
use one_media::Wav;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

pub struct Recording {
    _stream: cpal::Stream,
    sound: Receiver<Vec<f32>>,
    wav: Wav,
    path: PathBuf,
    /// Where on the timeline it began.
    start: Time,
}

impl Recording {
    // shortcut: the microphone's own delay is not measured; nudge the clip if narration comes late.
    fn open(path: PathBuf, start: Time, errors: crate::playback::Errors) -> Result<Self> {
        let device = cpal::default_host().default_input_device().context("no microphone")?;
        let config = device.default_input_config()?;
        let (rate, channels) = (config.sample_rate(), config.channels().max(1) as usize);
        let (tx, sound) = channel();
        let failed = move |e| *errors.lock().unwrap() = Some(format!("녹음이 끊겼습니다: {e}"));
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
                move |data: &[f32], _: &cpal::InputCallbackInfo| send(&mut data.iter().copied()),
                failed,
                None,
            )?,
            cpal::SampleFormat::I16 => device.build_input_stream(
                config.config(),
                move |data: &[i16], _: &cpal::InputCallbackInfo| send(&mut data.iter().map(|&v| v as f32 / 32768.0)),
                failed,
                None,
            )?,
            cpal::SampleFormat::I32 => device.build_input_stream(
                config.config(),
                move |data: &[i32], _: &cpal::InputCallbackInfo| {
                    send(&mut data.iter().map(|&v| v as f32 / 2_147_483_648.0))
                },
                failed,
                None,
            )?,
            other => anyhow::bail!("microphone format {other} is not supported"),
        };
        let wav = Wav::create(&path, rate, 1)?;
        stream.play()?;
        Ok(Self {
            _stream: stream,
            sound,
            wav,
            path,
            start,
        })
    }

    /// Writes what has arrived.
    fn drain(&mut self) -> Result<()> {
        while let Ok(block) = self.sound.try_recv() {
            self.wav.push(&block)?;
        }
        Ok(())
    }
}

/// The first file name for a take next to the project that is not taken.
fn take_path(project: &Path) -> PathBuf {
    let stem = project.file_name().unwrap_or_default().to_string_lossy();
    let stem = stem.split('.').next().unwrap_or_default();
    (1..)
        .map(|n| project.with_file_name(format!("{stem}-녹음-{n}.wav")))
        .find(|p| !p.exists())
        .expect("a free number")
}

impl App {
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn toggle_recording(&mut self) {
        if let Some(mut running) = self.recording.take() {
            self.pause();
            let written = running.drain().and_then(|()| running.wav.finish());
            return match written {
                Ok(()) => self.place_recording(running.path, running.start),
                Err(e) => self.fail(format!("녹음을 저장하지 못했습니다: {e:#}")),
            };
        }
        self.pause();
        let path = take_path(&self.editor.path);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match Recording::open(path, self.playhead, self.errors.clone()) {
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
        let Some(running) = &mut self.recording else { return };
        if let Err(e) = running.drain() {
            self.fail(format!("녹음을 저장하지 못했습니다: {e:#}"));
            return self.toggle_recording();
        }
        // The microphone keeps going when playback has stopped.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a microphone"]
    fn a_second_of_the_microphone_is_a_second_of_sound() {
        one_media::init().unwrap();
        let path = std::env::temp_dir().join(format!("one-mic-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let errors = crate::playback::Errors::default();
        let mut recording = Recording::open(path.clone(), 0, errors.clone()).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        recording.drain().unwrap();
        recording.wav.finish().unwrap();
        let seconds = one_media::probe(&path).unwrap().duration as f64 / one_core::SECOND as f64;
        println!("recorded {seconds:.2} s, error: {:?}", errors.lock().unwrap());
        assert!((seconds - 1.0).abs() < 0.3, "{seconds}");
        std::fs::remove_file(path).unwrap();
    }
}
