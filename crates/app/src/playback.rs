//! Audio output (the master clock) and the preview decode thread.
use anyhow::{Context as _, Result, ensure};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use one_core::{Project, SECOND, Time};
use one_media::{Cursor, Frame, Mixer};
use ringbuf::{HeapRb, traits::*};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Errors = Arc<Mutex<Option<String>>>;

#[derive(Default)]
struct Position {
    frames: u64, // handed to the device before the last callback
    last: u64,
    at: Option<Instant>,
    latency: Duration,
}

/// Playing from `start` until dropped.
pub struct Player {
    _stream: Option<cpal::Stream>,
    position: Arc<Mutex<Position>>,
    start: Time,
    started: Instant,
    rate: u32,
    stop: Arc<AtomicBool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Player {
    /// Without a usable audio device the picture still plays, timed by the system clock.
    pub fn start(project: Arc<Project>, start: Time, errors: Errors) -> Self {
        let mut player = Self {
            _stream: None,
            position: Default::default(),
            start,
            started: Instant::now(),
            rate: 0,
            stop: Default::default(),
        };
        if let Err(e) = player.open_audio(project, errors.clone()) {
            *errors.lock().unwrap() = Some(format!("소리를 재생할 수 없습니다: {e:#}"));
        }
        player
    }

    fn open_audio(&mut self, project: Arc<Project>, errors: Errors) -> Result<()> {
        let device = cpal::default_host()
            .default_output_device()
            .context("no audio device")?;
        let config = device.default_output_config()?;
        let (rate, channels) = (config.sample_rate(), config.channels() as usize);
        // shortcut: WASAPI shared mode and PipeWire are f32. Convert when a device that is not shows up.
        ensure!(
            config.sample_format() == cpal::SampleFormat::F32,
            "device format {}",
            config.sample_format()
        );

        let (mut tx, mut rx) = HeapRb::<f32>::new(rate as usize / 2 * channels).split();
        let (stop, from) = (
            self.stop.clone(),
            (self.start as i128 * rate as i128 / SECOND as i128) as i64,
        );
        let end = (project.duration() as i128 * rate as i128 / SECOND as i128) as i64;
        std::thread::spawn(move || {
            let mut mixer = Mixer::new(rate);
            let mut sample = from;
            let mut block = Vec::new();
            while sample < end && !stop.load(Relaxed) {
                let stereo = mixer.mix(&project, sample, 1024).unwrap_or_else(|e| {
                    *errors.lock().unwrap() = Some(format!("소리를 읽을 수 없습니다: {e:#}"));
                    vec![0.0; 2048]
                });
                sample += 1024;
                block.clear();
                for pair in stereo.chunks(2) {
                    // Mono devices get the average, surround devices play the first two.
                    match channels {
                        1 => block.push((pair[0] + pair[1]) / 2.0),
                        n => block.extend((0..n).map(|i| if i < 2 { pair[i] } else { 0.0 })),
                    }
                }
                let mut rest = &block[..];
                while !rest.is_empty() && !stop.load(Relaxed) {
                    let n = tx.push_slice(rest);
                    rest = &rest[n..];
                    if n == 0 {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        });

        let position = self.position.clone();
        let stream = device.build_output_stream(
            config.config(),
            move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                let n = rx.pop_slice(data);
                data[n..].fill(0.0);
                let t = info.timestamp();
                let mut p = position.lock().unwrap();
                p.latency = t.playback.checked_duration_since(t.callback).unwrap_or_default();
                p.frames += p.last;
                p.last = (n / channels) as u64;
                p.at = Some(Instant::now());
            },
            |e| eprintln!("audio stream: {e}"),
            None,
        )?;
        stream.play()?;
        self._stream = Some(stream);
        self.rate = rate;
        Ok(())
    }

    /// The timeline time being heard now.
    pub fn now(&self) -> Time {
        let seconds = if self.rate == 0 {
            self.started.elapsed().as_secs_f64()
        } else {
            let p = self.position.lock().unwrap();
            let in_block = p.last as f64 / self.rate as f64;
            let since = p.at.map_or(0.0, |at| {
                (at.elapsed().as_secs_f64() - p.latency.as_secs_f64()).min(in_block)
            });
            (p.frames as f64 / self.rate as f64 + since).max(0.0)
        };
        self.start + (seconds * SECOND as f64) as Time
    }
}

struct Request {
    project: Arc<Project>,
    t: Time,
    playing: bool,
}

/// Decodes the picture for the newest requested time on its own thread.
pub struct Preview {
    requests: Sender<Request>,
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
}

impl Preview {
    pub fn new(ctx: egui::Context, errors: Errors) -> Self {
        let (requests, inbox) = channel();
        let latest = Arc::new(Mutex::new(None));
        let out = latest.clone();
        std::thread::spawn(move || Worker::new().run(inbox, out, ctx, errors));
        Self { requests, latest }
    }

    pub fn request(&self, project: Arc<Project>, t: Time, playing: bool) {
        let _ = self.requests.send(Request { project, t, playing });
    }

    /// None means black.
    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.latest.lock().unwrap().clone()
    }
}

/// How far ahead the decoder for the next cut is prepared.
const AHEAD: Time = 2 * SECOND;

/// Media id and its decoder, or None if preparing it failed.
type Prepared = (u32, Option<Cursor>);

struct Worker {
    /// (media id, decoder), most recently used last.
    pool: Vec<(u32, Cursor)>,
    prepared: (Sender<Prepared>, Receiver<Prepared>),
    /// Clip whose decoder is being prepared or was prepared last.
    preparing: Option<u32>,
}

impl Worker {
    fn new() -> Self {
        Self {
            pool: Vec::new(),
            prepared: channel(),
            preparing: None,
        }
    }

    fn run(
        mut self,
        inbox: Receiver<Request>,
        out: Arc<Mutex<Option<Arc<Frame>>>>,
        ctx: egui::Context,
        errors: Errors,
    ) {
        while let Ok(mut request) = inbox.recv() {
            while let Ok(newer) = inbox.try_recv() {
                request = newer;
            }
            while let Ok((media, cursor)) = self.prepared.1.try_recv() {
                self.pool.extend(cursor.map(|c| (media, c)));
            }
            let frame = self.picture(&request).unwrap_or_else(|e| {
                *errors.lock().unwrap() = Some(format!("영상을 읽을 수 없습니다: {e:#}"));
                None
            });
            *out.lock().unwrap() = frame;
            ctx.request_repaint();
            if request.playing {
                self.prepare(&request);
            }
            // Each NVDEC session holds video memory.
            while self.pool.len() > 4 {
                self.pool.remove(0);
            }
        }
    }

    /// The decoder that reaches `source` soonest without seeking, if any does.
    fn nearest(&self, media: u32, source: Time) -> Option<usize> {
        (0..self.pool.len())
            .filter(|&i| self.pool[i].0 == media && self.pool[i].1.is_near(source))
            .min_by_key(|&i| (source - self.pool[i].1.position()).abs())
    }

    fn picture(&mut self, r: &Request) -> Result<Option<Arc<Frame>>> {
        let Some(clip) = r.project.visible(r.t) else {
            return Ok(None);
        };
        let media = r.project.media(clip.media).context("clip without media")?;
        let source = r.t - clip.start + clip.source_in + r.project.rate.frame_time(1) / 2;
        let i = match self
            .nearest(media.id, source)
            .or_else(|| self.pool.iter().position(|p| p.0 == media.id))
        {
            Some(i) => i,
            None => {
                self.pool.push((media.id, Cursor::open(&media.path)?));
                self.pool.len() - 1
            }
        };
        let entry = self.pool.remove(i);
        self.pool.push(entry);
        Ok(Some(self.pool.last_mut().unwrap().1.frame_at(source)?))
    }

    /// Seeking at a cut would stall playback, so a second decoder gets there first.
    fn prepare(&mut self, r: &Request) {
        let next = r
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .map(|c| c.start)
            .chain(r.project.clips().map(|c| c.end()))
            .filter(|&at| at > r.t && at <= r.t + AHEAD)
            .min();
        let Some((at, clip)) = next.and_then(|at| Some((at, r.project.visible(at)?))) else {
            return;
        };
        if self.preparing == Some(clip.id) {
            return;
        }
        let source = at - clip.start + clip.source_in;
        let continues = r.project.visible(r.t).is_some_and(|now| {
            now.media == clip.media && (source - (at - now.start + now.source_in)).abs() < SECOND / 10
        });
        if continues {
            return;
        }
        let Some(path) = r.project.media(clip.media).map(|m| m.path.clone()) else {
            return;
        };
        self.preparing = Some(clip.id);
        // Reuse an idle decoder of this file, never the one showing now (it is last).
        let shown = self.pool.len().saturating_sub(1);
        let spare = (0..shown)
            .find(|&i| self.pool[i].0 == clip.media)
            .map(|i| self.pool.remove(i).1);
        let (media, done) = (clip.media, self.prepared.0.clone());
        std::thread::spawn(move || {
            let cursor = spare.map_or_else(|| Cursor::open(&path), Ok).and_then(|mut c| {
                c.frame_at(source)?;
                Ok(c)
            });
            let _ = done.send((media, cursor.ok()));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays across a cut at 60 Hz and reports how far the picture fell behind.
    /// A timing measurement, so it runs only on request: cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore = "timing; needs an NVIDIA GPU and the ffmpeg command"]
    fn playing_across_a_cut_keeps_up() {
        one_media::init().unwrap();
        let path = std::env::temp_dir().join(format!("one-cut-{}.mp4", std::process::id()));
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=1920x1080:r=60:d=20",
                "-c:v",
                "h264_nvenc",
            ])
            .args(["-g", "250", "-b:v", "12M", "-pix_fmt", "yuv420p"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());

        // Keep 0..3 s and 11..20 s: the cut jumps forward in the source, far from a keyframe.
        let mut project = Project::default();
        let info = one_media::probe(&path).unwrap();
        let id = project.add_media(path.clone(), info.duration, info.video, 0);
        project.append(id);
        project.split(3 * SECOND, None);
        project.split(11 * SECOND, None);
        let middle = project.tracks[0].clips[1].group;
        project.delete(middle, true);
        let project = Arc::new(project);

        let preview = Preview::new(egui::Context::default(), Default::default());
        preview.request(project.clone(), 0, false);
        std::thread::sleep(Duration::from_millis(500));

        let frame = project.rate.frame_time(1);
        let (mut worst, mut late) = (0, 0);
        let mut tick = Instant::now();
        for n in 0..360 {
            let t = project.rate.frame_time(n);
            preview.request(project.clone(), t, true);
            tick += Duration::from_micros(16_667);
            std::thread::sleep(tick.saturating_duration_since(Instant::now()));
            let want = if n < 180 { t } else { t + 8 * SECOND };
            let behind = (want - preview.frame().expect("a picture").pts) / frame;
            worst = worst.max(behind.abs());
            late += (behind.abs() > 1) as u32;
        }
        println!("worst {worst} frames off, {late} of 360 ticks more than one frame off");
        std::fs::remove_file(path).unwrap();
        assert!(worst <= 3, "the picture stalled");
    }

    #[test]
    #[ignore = "timing; needs an audio device"]
    fn the_audio_clock_advances_in_real_time() {
        let errors = Errors::default();
        let mut project = Project::default();
        // A muted clip gives the timeline a length without needing a file: the mixer produces silence.
        let id = project.add_media("silent".into(), 10 * SECOND, None, 1);
        project.append(id);
        project.tracks[1].muted = true;
        let long = Arc::new(project);
        let player = Player::start(long, 0, errors.clone());
        assert_eq!(*errors.lock().unwrap(), None);
        std::thread::sleep(Duration::from_secs(1));
        let first = player.now();
        std::thread::sleep(Duration::from_secs(3));
        let advanced = (player.now() - first) as f64 / SECOND as f64;
        println!("advanced {advanced:.3} s in 3 s");
        assert!((advanced - 3.0).abs() < 0.05);
    }
}
