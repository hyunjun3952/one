//! Audio output (the master clock) and the preview decode thread.
use anyhow::{Context as _, Result, ensure};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use one_core::{Clip, Media, Project, SECOND, Time, Transform};
use one_media::{Canvas, Cursor, Frame, Item, Mixer, Renderer, plain};
use ringbuf::{HeapRb, traits::*};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub type Errors = Arc<Mutex<Option<String>>>;

#[derive(Default)]
struct Position {
    frames: u64, // handed to the device before the last callback
    last: u64,
    at: Option<Instant>,
    latency: Duration,
}

/// Playing from `start` until dropped. `speed` is 1, 2 or 4, negative for backwards.
pub struct Player {
    _stream: Option<cpal::Stream>,
    position: Arc<Mutex<Position>>,
    start: Time,
    pub speed: i32,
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
    pub fn start(project: Arc<Project>, start: Time, speed: i32, errors: Errors) -> Self {
        let mut player = Self {
            _stream: None,
            position: Default::default(),
            start,
            speed,
            started: Instant::now(),
            rate: 0,
            stop: Default::default(),
        };
        // shortcut: backwards is silent, reading sound in reverse needs a block cache in the mixer.
        if speed > 0
            && let Err(e) = player.open_audio(project, errors.clone())
        {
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
        let speed = self.speed as usize;
        let end = (project.duration() as i128 * rate as i128 / SECOND as i128) as i64;
        std::thread::spawn(move || {
            let mut mixer = Mixer::new(rate);
            let mut sample = from;
            let mut block = Vec::new();
            while sample < end && !stop.load(Relaxed) {
                // Faster than real time: mix that much more and keep every `speed`th sample (the pitch rises).
                let stereo = mixer.mix(&project, sample, 1024 * speed).unwrap_or_else(|e| {
                    *errors.lock().unwrap() = Some(format!("소리를 읽을 수 없습니다: {e:#}"));
                    vec![0.0; 2048 * speed]
                });
                if let Some(failure) = mixer.take_failure() {
                    *errors.lock().unwrap() = Some(format!("소리를 읽을 수 없습니다: {failure}"));
                }
                sample += 1024 * speed as i64;
                block.clear();
                for pair in stereo.chunks(2).step_by(speed) {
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
        self.start + (seconds * self.speed as f64 * SECOND as f64) as Time
    }
}

/// Media id to the proxy file shown in its place.
pub type Proxies = Arc<HashMap<u32, PathBuf>>;

/// The pictures of one moment, bottom first: frame with its look applied, transform, opacity.
pub type Layers = Vec<(Arc<Frame>, Transform, f32)>;

struct Request {
    project: Arc<Project>,
    proxies: Proxies,
    t: Time,
    playing: bool,
}

/// Decodes the picture for the newest requested time on its own thread.
pub struct Preview {
    /// None once the thread was told to end.
    requests: Option<Sender<Request>>,
    thread: Option<JoinHandle<()>>,
    latest: Arc<Mutex<Layers>>,
}

impl Preview {
    pub fn new(ctx: egui::Context, errors: Errors) -> Self {
        let (requests, inbox) = channel();
        let latest = Arc::new(Mutex::new(Layers::new()));
        let out = latest.clone();
        let thread = std::thread::spawn(move || Worker::new().run(inbox, out, ctx, errors));
        Self {
            requests: Some(requests),
            thread: Some(thread),
            latest,
        }
    }

    pub fn request(&self, project: Arc<Project>, proxies: Proxies, t: Time, playing: bool) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(Request {
                project,
                proxies,
                t,
                playing,
            });
        }
    }

    /// Empty means black.
    pub fn layers(&self) -> Layers {
        self.latest.lock().unwrap().clone()
    }
}

/// A decoder still being torn down when the process exits crashes it, so wait for the thread.
impl Drop for Preview {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How far ahead the decoder for the next cut is prepared.
const AHEAD: Time = 2 * SECOND;

/// A decoder and the file it reads, or None if preparing it failed.
type Prepared = (PathBuf, Option<Cursor>);

/// A canvas with the size and colours it was made for.
type Flat = ((u32, u32), (bool, bool), Canvas);

struct Worker {
    /// Decoders by file, most recently used last.
    pool: Vec<(PathBuf, Cursor)>,
    prepared: (Sender<Prepared>, Receiver<Prepared>),
    /// Clip and source time whose decoder is being prepared or was prepared last.
    preparing: Option<(u32, Time)>,
    /// Time of the last request, to notice going back.
    last: Time,
    preparation: Option<JoinHandle<()>>,
    /// Decoders the last picture used, the last ones of the pool.
    showing: usize,
    /// Keeps processed pictures, so a still frame is not computed twice.
    renderer: Renderer,
    /// For pictures that need the CPU to be put together, with the size and colours it is for.
    canvas: Option<Flat>,
}

/// The file to decode for a media, and whether it is a proxy.
fn file(r: &Request, media: &Media) -> (PathBuf, bool) {
    match r.proxies.get(&media.id) {
        Some(proxy) => (proxy.clone(), true),
        None => (media.path.clone(), false),
    }
}

/// The file behind a clip, if it is one.
// shortcut: the decoders inside a nested sequence are not prepared ahead of its cuts.
fn file_of(r: &Request, clip: &Clip) -> Option<(PathBuf, bool)> {
    let media = r.project.media(clip.media)?;
    media.generated.is_none().then(|| file(r, media))
}

/// One picture of a file. The last `taken` decoders already serve other layers of this picture.
fn decode(
    pool: &mut Vec<(PathBuf, Cursor)>,
    path: PathBuf,
    proxy: bool,
    source: Time,
    taken: usize,
) -> Result<Arc<Frame>> {
    let idle = pool.len() - taken;
    // The decoder that reaches `source` soonest without seeking, else any of this file.
    let found = (0..idle)
        .filter(|&i| pool[i].0 == path && pool[i].1.is_near(source))
        .min_by_key(|&i| (source - pool[i].1.position()).abs())
        .or_else(|| (0..idle).find(|&i| pool[i].0 == path));
    let entry = match found {
        Some(i) => pool.remove(i),
        None => {
            let cursor = open(&path, proxy)?;
            (path, cursor)
        }
    };
    pool.push(entry);
    pool.last_mut().unwrap().1.frame_at(source)
}

fn open(path: &Path, proxy: bool) -> Result<Cursor> {
    if proxy {
        Cursor::open_proxy(path)
    } else {
        Cursor::open(path)
    }
}

impl Worker {
    fn new() -> Self {
        Self {
            pool: Vec::new(),
            prepared: channel(),
            preparing: None,
            last: 0,
            preparation: None,
            showing: 0,
            renderer: Renderer::default(),
            canvas: None,
        }
    }

    fn run(mut self, inbox: Receiver<Request>, out: Arc<Mutex<Layers>>, ctx: egui::Context, errors: Errors) {
        while let Ok(mut request) = inbox.recv() {
            while let Ok(newer) = inbox.try_recv() {
                request = newer;
            }
            while let Ok((path, cursor)) = self.prepared.1.try_recv() {
                self.pool.extend(cursor.map(|c| (path, c)));
            }
            let layers = self.picture(&request, &errors);
            *out.lock().unwrap() = layers;
            ctx.request_repaint();
            // Going back, or stopping, leaves the prepared decoder behind: the cut needs one again.
            if !request.playing || request.t < self.last {
                self.preparing = None;
            }
            self.last = request.t;
            if request.playing {
                self.prepare(&request);
            }
            // Each NVDEC session holds video memory.
            while self.pool.len() > (self.showing + 2).max(4) {
                self.pool.remove(0);
            }
        }
        if let Some(thread) = self.preparation.take() {
            let _ = thread.join();
        }
    }

    /// A layer that cannot be read is left out and reported; the others still show.
    fn picture(&mut self, r: &Request, errors: &Errors) -> Layers {
        let mut taken = 0;
        let pool = &mut self.pool;
        let items = self.renderer.items(&r.project, r.t, &mut |_, media, source| {
            let (path, proxy) = file(r, media);
            Ok(match decode(pool, path, proxy, source, taken) {
                Ok(frame) => {
                    taken += 1;
                    Some(frame)
                }
                Err(e) => {
                    *errors.lock().unwrap() = Some(format!("영상을 읽을 수 없습니다: {e:#}"));
                    None
                }
            })
        });
        self.showing = taken;
        if let Some(problem) = self.renderer.problems.pop() {
            self.renderer.problems.clear();
            *errors.lock().unwrap() = Some(format!("색 보정을 적용할 수 없습니다: {problem}"));
        }
        let shown = items.and_then(|items| match plain(&items) {
            Some(layers) => Ok(layers),
            None => self.flatten(r, &items),
        });
        shown.unwrap_or_else(|e| {
            *errors.lock().unwrap() = Some(format!("화면을 그릴 수 없습니다: {e:#}"));
            Layers::new()
        })
    }

    /// Titles, keying, blend modes and adjustments need the pixels below: draw as the export does.
    // shortcut: on the CPU at full size, which may drop frames while playing; draw at preview size
    // if it does on the target PC.
    fn flatten(&mut self, r: &Request, items: &[Item]) -> Result<Layers> {
        let size = r.project.size;
        let colours = items
            .iter()
            .find_map(|i| match i {
                Item::Picture { frame, .. } => Some((frame.bt709, frame.full_range)),
                Item::Adjust { .. } => None,
            })
            .unwrap_or((size.1 >= 720, false));
        if self.canvas.as_ref().is_none_or(|c| (c.0, c.1) != (size, colours)) {
            self.canvas = Some((size, colours, Canvas::new(size, colours.0, colours.1)));
        }
        let canvas = &mut self.canvas.as_mut().unwrap().2;
        let frame = Frame {
            // The time of the bottom picture, which tells how far playback is behind.
            pts: items
                .iter()
                .find_map(|i| match i {
                    Item::Picture { frame, .. } => Some(frame.pts),
                    Item::Adjust { .. } => None,
                })
                .unwrap_or(r.t),
            nv12: self.renderer.compose(canvas, items)?,
            bt709: colours.0,
            full_range: colours.1,
            turn: 0,
            alpha: None,
        };
        Ok(vec![(Arc::new(frame), Transform::default(), 1.0)])
    }

    /// Seeking at a cut would stall playback, so a second decoder gets there first.
    fn prepare(&mut self, r: &Request) {
        let next = r
            .project
            .clips()
            .flat_map(|c| [c.start, c.end()])
            .filter(|&at| at > r.t && at <= r.t + AHEAD)
            .min();
        let Some(at) = next else { return };
        let now = r.project.layers(r.t);
        // The first layer after the cut that no decoder showing now simply plays into.
        // Titles and the like need no decoder.
        let files = r
            .project
            .layers(at)
            .into_iter()
            .filter(|l| file_of(r, l.clip).is_some());
        let Some(layer) = files.into_iter().find(|next| {
            !now.iter().any(|n| {
                let played = n.source + (at - r.t) * n.clip.speed as Time / 100;
                n.clip.media == next.clip.media && (next.source - played).abs() < SECOND / 10
            })
        }) else {
            return;
        };
        let (clip, source) = (layer.clip, layer.source);
        // One at a time: the next request tries again.
        if self.preparing == Some((clip.id, source)) || self.preparation.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let Some((path, proxy)) = file_of(r, clip) else {
            return;
        };
        self.preparing = Some((clip.id, source));
        // Reuse an idle decoder of this file, never one showing now (they are last).
        let idle = self.pool.len().saturating_sub(self.showing);
        let spare = (0..idle)
            .find(|&i| self.pool[i].0 == path)
            .map(|i| self.pool.remove(i).1);
        let done = self.prepared.0.clone();
        self.preparation = Some(std::thread::spawn(move || {
            let cursor = spare.map_or_else(|| open(&path, proxy), Ok).and_then(|mut c| {
                c.frame_at(source)?;
                Ok(c)
            });
            let _ = done.send((path, cursor.ok()));
        }));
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
        preview.request(project.clone(), Default::default(), 0, false);
        std::thread::sleep(Duration::from_millis(500));

        let frame = project.rate.frame_time(1);
        let (mut worst, mut late) = (0, 0);
        let mut tick = Instant::now();
        for n in 0..360 {
            let t = project.rate.frame_time(n);
            preview.request(project.clone(), Default::default(), t, true);
            tick += Duration::from_micros(16_667);
            std::thread::sleep(tick.saturating_duration_since(Instant::now()));
            let want = if n < 180 { t } else { t + 8 * SECOND };
            let behind = (want - preview.layers().first().expect("a picture").0.pts) / frame;
            worst = worst.max(behind.abs());
            late += (behind.abs() > 1) as u32;
        }
        println!("worst {worst} frames off, {late} of 360 ticks more than one frame off");
        // Back to the start and over the same cut again.
        let mut again = 0;
        preview.request(project.clone(), Default::default(), 0, false);
        std::thread::sleep(Duration::from_millis(500));
        for n in 0..240 {
            let t = project.rate.frame_time(n);
            preview.request(project.clone(), Default::default(), t, true);
            tick = Instant::now() + Duration::from_micros(16_667);
            std::thread::sleep(tick.saturating_duration_since(Instant::now()));
            let want = if n < 180 { t } else { t + 8 * SECOND };
            let behind = (want - preview.layers().first().expect("a picture").0.pts) / frame;
            again = again.max(behind.abs());
        }
        println!("second pass: worst {again} frames off");
        assert!(again <= 3, "the picture stalled the second time");
        std::fs::remove_file(path).unwrap();
        assert!(worst <= 3, "the picture stalled");
    }

    /// No file is decoded here: a title is drawn, and goes to the screen as one finished picture.
    #[test]
    fn a_title_reaches_the_preview_composed() {
        let mut project = Project::default();
        project.size = (320, 180);
        project.add_title(0, SECOND, Default::default()).unwrap();
        let preview = Preview::new(egui::Context::default(), Default::default());
        preview.request(Arc::new(project), Default::default(), 0, false);
        let end = Instant::now() + Duration::from_secs(5);
        while preview.layers().is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        let layers = preview.layers();
        assert_eq!(layers.len(), 1);
        assert!(layers[0].0.alpha.is_none());
        assert!(layers[0].0.nv12.data(0).iter().any(|&y| y > 200), "white letters");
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
        let player = Player::start(long, 0, 1, errors.clone());
        assert_eq!(*errors.lock().unwrap(), None);
        std::thread::sleep(Duration::from_secs(1));
        let first = player.now();
        std::thread::sleep(Duration::from_secs(3));
        let advanced = (player.now() - first) as f64 / SECOND as f64;
        println!("advanced {advanced:.3} s in 3 s");
        assert!((advanced - 3.0).abs() < 0.05);
    }
}
