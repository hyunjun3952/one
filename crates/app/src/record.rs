//! Narration: records the default microphone while the timeline plays.
use crate::App;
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
    _stream: cpal::Stream,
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
}

/// What the microphone stream reports while it runs.
fn failed(errors: &crate::playback::Errors, e: cpal::Error) {
    if !crate::playback::plays_on(e.kind()) {
        *errors.lock().unwrap() = Some(format!("녹음이 끊겼습니다: {e}"));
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
    fn open(path: PathBuf, start: Time, errors: crate::playback::Errors) -> Result<Self> {
        let device = cpal::default_host().default_input_device().context("no microphone")?;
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
        let wav = Wav::create(&path, rate, 1)?;
        stream.play()?;
        Ok(Self {
            _stream: stream,
            sound,
            wav,
            path,
            start,
            rate,
            captured,
            pending: Vec::new(),
            lead: None,
        })
    }

    /// Writes what has arrived. `heard` is when the timeline began to sound, Some(None) when it
    /// will not sound at all; until it is known the sound is held back.
    fn drain(&mut self, heard: Option<Option<Instant>>) -> Result<()> {
        while let Ok(block) = self.sound.try_recv() {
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
        if let Some(mut running) = self.recording.take() {
            let heard = self.heard();
            self.pause();
            // Stopped before anything was heard: kept as it is.
            let drained = running.drain(Some(heard.flatten()));
            // Even after a failed write the take is closed, or what was recorded cannot be read.
            match running.wav.finish() {
                Ok(()) => self.place_recording(running.path, running.start),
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
mod tests {
    use super::*;

    #[test]
    fn a_glitch_does_not_report_the_recording_as_cut_off() {
        let errors = crate::playback::Errors::default();
        failed(&errors, cpal::Error::new(cpal::ErrorKind::Xrun));
        assert_eq!(*errors.lock().unwrap(), None);
        failed(&errors, cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        assert!(errors.lock().unwrap().is_some());
    }

    /// What was picked up before the timeline was heard is dropped, a late start is filled with silence.
    #[test]
    fn a_take_is_named_after_the_whole_project_name() {
        let take = take_path(Path::new("/nowhere/v1.2 final.one.json"));
        assert_eq!(take, Path::new("/nowhere/v1.2 final-녹음-1.wav"));
    }

    #[test]
    fn a_take_is_lined_up_with_what_was_heard() {
        let blocks = [vec![1.0, 2.0], vec![3.0, 4.0, 5.0]];
        for (lead, want) in [
            (3, vec![4.0, 5.0]),
            (0, vec![1.0, 2.0, 3.0, 4.0, 5.0]),
            (-2, vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0]),
        ] {
            let mut lead = lead;
            let written: Vec<f32> = blocks.iter().flat_map(|b| lined_up(b.clone(), &mut lead)).collect();
            assert_eq!(written, want);
        }
    }

    #[test]
    #[ignore = "needs a microphone"]
    fn a_second_of_the_microphone_is_a_second_of_sound() {
        one_media::init().unwrap();
        let path = std::env::temp_dir().join(format!("one-mic-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let errors = crate::playback::Errors::default();
        let mut recording = Recording::open(path.clone(), 0, errors.clone()).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        recording.drain(Some(None)).unwrap();
        recording.wav.finish().unwrap();
        let seconds = one_media::probe(&path).unwrap().duration as f64 / one_core::SECOND as f64;
        println!("recorded {seconds:.2} s, error: {:?}", errors.lock().unwrap());
        assert!((seconds - 1.0).abs() < 0.3, "{seconds}");
        std::fs::remove_file(path).unwrap();
    }
}
