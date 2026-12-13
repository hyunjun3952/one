//! Audio output (the master clock) and the preview decode thread.
use anyhow::{Context as _, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use eframe::egui;
use one_core::{Blend, Media, Project, SECOND, Time, Transform};
use one_media::{Canvas, Cursor, Frame, Item, Mixer, Renderer, plain, pooled, smaller};
use ringbuf::{HeapRb, traits::*};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub type Errors = Arc<Mutex<Option<String>>>;

/// Per block the mixer made: the samples it covers (first, past the last) and the peak of each
/// sound track. Oldest first. Backwards the blocks still cover their samples forwards.
type Blocks = VecDeque<(i64, i64, Vec<(usize, f32)>)>;

/// The peaks of the block that is being heard at sample `heard`.
fn heard_peaks(blocks: &Blocks, heard: i64) -> Vec<(usize, f32)> {
    blocks
        .iter()
        .find(|b| b.0 <= heard && heard < b.1)
        .map(|b| b.2.clone())
        .unwrap_or_default()
}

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
    /// Playing forwards between these two times, round and round.
    cycle: Option<(Time, Time)>,
    pub speed: i32,
    started: Instant,
    rate: u32,
    stop: Arc<AtomicBool>,
    blocks: Arc<Mutex<Blocks>>,
    errors: Errors,
    /// The device went away (headphones pulled out): its clock no longer runs.
    lost: Arc<AtomicBool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Player {
    /// Without a usable audio device the picture still plays, timed by the system clock.
    pub fn start(project: Arc<Project>, start: Time, speed: i32, cycle: Option<(Time, Time)>, errors: Errors) -> Self {
        let mut player = Self {
            _stream: None,
            position: Default::default(),
            start,
            cycle: cycle.filter(|_| speed != 0),
            speed,
            started: Instant::now(),
            rate: 0,
            stop: Default::default(),
            blocks: Default::default(),
            errors: errors.clone(),
            lost: Default::default(),
        };
        if speed != 0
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
        let (mut tx, rx) = HeapRb::<f32>::new(rate as usize / 2 * channels).split();
        let (stop, from) = (
            self.stop.clone(),
            (self.start as i128 * rate as i128 / SECOND as i128) as i64,
        );
        let speed = self.speed;
        let to_sample = |t: Time| (t as i128 * rate as i128 / SECOND as i128) as i64;
        let cycle = self.cycle.map(|(a, b)| (to_sample(a), to_sample(b)));
        let blocks = self.blocks.clone();
        std::thread::spawn(move || {
            let mut mixer = Mixer::new(rate);
            let mut sample = from;
            let mut block = Vec::new();
            while !stop.load(Relaxed) {
                // Round at the end of the cycle, inside the audio thread, so that the sound has no gap.
                if let Some((a, b)) = cycle {
                    if speed > 0 && sample >= b {
                        sample = a;
                    } else if speed < 0 && sample <= a {
                        sample = b;
                    }
                }
                let first = sample;
                let Some(mixed) = next_block(&mut mixer, &project, &mut sample, speed, cycle) else {
                    break;
                };
                {
                    let mut blocks = blocks.lock().unwrap();
                    blocks.push_back((first.min(sample), first.max(sample), mixer.levels().to_vec()));
                    // The ring holds half a second; this is more than that at any speed.
                    while blocks.len() > 128 {
                        blocks.pop_front();
                    }
                }
                let stereo = mixed.unwrap_or_else(|e| {
                    *errors.lock().unwrap() = Some(format!("소리를 읽을 수 없습니다: {e:#}"));
                    vec![0.0; 2048]
                });
                if let Some(failure) = mixer.take_failure() {
                    *errors.lock().unwrap() = Some(format!("소리를 읽을 수 없습니다: {failure}"));
                }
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
        use cpal::SampleFormat as F;
        let build = match config.sample_format() {
            F::F32 => output::<f32>,
            F::F64 => output::<f64>,
            F::I16 => output::<i16>,
            F::I32 => output::<i32>,
            F::U8 => output::<u8>,
            F::U16 => output::<u16>,
            other => anyhow::bail!("device format {other}"),
        };
        let (errors, lost) = (self.errors.clone(), self.lost.clone());
        let failed = move |e: cpal::Error| lose_device(&errors, &lost, e);
        let stream = build(&device, config.config(), rx, position, channels, failed)?;
        stream.play()?;
        self._stream = Some(stream);
        self.rate = rate;
        Ok(())
    }

    /// What the device says when it stops for good.
    #[cfg(test)]
    pub fn lose_device(&self, e: cpal::Error) {
        lose_device(&self.errors, &self.lost, e);
    }

    pub fn device_lost(&self) -> bool {
        self.lost.load(Relaxed)
    }

    /// When the first sample was heard, once the device has taken some. Without sound it is the start.
    pub fn heard_start(&self) -> Option<Instant> {
        if self.rate == 0 {
            return Some(self.started);
        }
        let p = self.position.lock().unwrap();
        let at = p.at.filter(|_| p.frames > 0)?;
        let before = Duration::from_secs_f64(p.frames as f64 / self.rate as f64);
        (at + p.latency).checked_sub(before)
    }

    /// The peak of each sound track (track index, linear) in what is being heard now, and of the whole
    /// mix under `MASTER`.
    pub fn peaks(&self) -> Vec<(usize, f32)> {
        if self.rate == 0 {
            return Vec::new();
        }
        let heard = (self.now() as i128 * self.rate as i128 / SECOND as i128) as i64;
        heard_peaks(&self.blocks.lock().unwrap(), heard)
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
        let played = (seconds * self.speed as f64 * SECOND as f64) as Time;
        match self.cycle {
            Some(cycle) => looped(self.start, cycle, played),
            None => self.start + played,
        }
    }
}

/// Where the timeline is after playing for `played` from `start` and going round `cycle` = (in, out): on to
/// the end it is going towards once (`played` is negative backwards), then round from the other end.
fn looped(start: Time, (a, b): (Time, Time), played: Time) -> Time {
    // Nothing heard yet. Without this, backwards from past the out point reads as the in point.
    if b <= a || played == 0 {
        return start + played;
    }
    if played >= 0 {
        let first = b - start;
        if played < first {
            start + played
        } else {
            a + (played - first) % (b - a)
        }
    } else {
        let first = start - a;
        if -played < first {
            start + played
        } else {
            b - (-played - first) % (b - a)
        }
    }
}

/// A glitch, or a stream that follows the new default device: it carries on.
pub(crate) fn plays_on(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind as K;
    matches!(kind, K::Xrun | K::DeviceChanged | K::RealtimeDenied)
}

fn lose_device(errors: &Errors, lost: &AtomicBool, e: cpal::Error) {
    if plays_on(e.kind()) {
        return;
    }
    *errors.lock().unwrap() = Some(format!("소리 장치가 끊겨 재생을 멈췄습니다: {e}"));
    lost.store(true, Relaxed);
}

/// A stream in the device's sample format that plays the ring and keeps the clock.
fn output<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut rx: impl Consumer<Item = f32> + Send + 'static,
    position: Arc<Mutex<Position>>,
    channels: usize,
    failed: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream> {
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let n = fill(&mut rx, data);
            let t = info.timestamp();
            let mut p = position.lock().unwrap();
            p.latency = t.playback.checked_duration_since(t.callback).unwrap_or_default();
            p.frames += p.last;
            p.last = (n / channels) as u64;
            p.at = Some(Instant::now());
        },
        failed,
        None,
    )?)
}

/// Fills a device buffer from the ring, silence past its end. Returns how many samples it had.
fn fill<T: FromSample<f32>>(rx: &mut impl Consumer<Item = f32>, data: &mut [T]) -> usize {
    let mut had = 0;
    for out in data {
        let sample = rx.try_pop();
        had += sample.is_some() as usize;
        *out = T::from_sample_(sample.unwrap_or(0.0));
    }
    had
}

/// The next stereo samples to play from `sample`, at 1, 2 or 4 times the speed in either direction.
/// None at the end of the timeline, or at its start going backwards.
/// With `limit` (in and out samples), a block does not run past the end it is going towards.
fn next_block(
    mixer: &mut Mixer,
    project: &Project,
    sample: &mut i64,
    speed: i32,
    limit: Option<(i64, i64)>,
) -> Option<Result<Vec<f32>>> {
    let rate = mixer.rate() as i64;
    let step = speed.unsigned_abs() as usize;
    let end = (project.duration() as i128 * rate as i128 / SECOND as i128) as i64;
    // Backwards a second at a time: each block is mixed forwards, and every one is a jump for the files.
    let (from, frames, lead) = if speed > 0 {
        let frames = limit
            .map_or(i64::MAX, |l| (l.1 - *sample).max(1))
            .min(1024 * step as i64);
        (*sample < end).then_some((*sample, frames, 0))?
    } else {
        let frames = limit
            .map_or(i64::MAX, |l| (*sample - l.0).max(1))
            .min(rate.min(*sample));
        // Mixed a little early, so that filters and decoders have settled.
        let lead = (rate / 10).min(*sample - frames);
        (*sample > 0).then_some((*sample - frames, frames, lead))?
    };
    *sample = if speed > 0 { from + frames } else { from };
    Some(mixer.mix(project, from - lead, (frames + lead) as usize).map(|mixed| {
        // Faster than real time: keep every `step`th sample (the pitch rises).
        let mut pairs = mixed[lead as usize * 2..].as_chunks::<2>().0.to_vec();
        if speed < 0 {
            pairs.reverse();
        }
        pairs.into_iter().step_by(step).flatten().collect()
    }))
}

/// Media id to the proxy file shown in its place.
pub type Proxies = Arc<HashMap<u32, PathBuf>>;

/// The pictures of one moment, bottom first: frame with its look applied, transform, opacity.
pub type Layers = Vec<(Arc<Frame>, Transform, f32)>;

/// How sharp scenes that the CPU puts together (titles, blends, adjustments) are while playing.
/// Plain footage is always drawn from the decoded frame, so this does not change it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Quality {
    /// 960 pixels wide, 640 with a blend mode.
    #[default]
    Auto,
    /// The full size, even while playing.
    Full,
    Medium,
    Fast,
}

impl Quality {
    pub const ALL: [Quality; 4] = [Quality::Auto, Quality::Full, Quality::Medium, Quality::Fast];

    pub fn label(self) -> &'static str {
        match self {
            Quality::Auto => "자동",
            Quality::Full => "원본 크기",
            Quality::Medium => "중간 (960px)",
            Quality::Fast => "빠름 (480px)",
        }
    }

    /// The width a scene is put together at while playing.
    fn width(self, blended: bool) -> u32 {
        match self {
            Quality::Auto if blended => 640,
            Quality::Auto => 960,
            Quality::Full => u32::MAX,
            Quality::Medium => 960,
            Quality::Fast => 480,
        }
    }
}

struct Request {
    project: Arc<Project>,
    proxies: Proxies,
    t: Time,
    playing: bool,
}

/// Decodes the picture for the newest requested time on its own thread.
pub struct Preview {
    quality: Arc<AtomicU8>,
    /// Counts the calls to `reopen`.
    stale: Arc<AtomicU64>,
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
        let quality = Arc::new(AtomicU8::new(0));
        let stale = Arc::new(AtomicU64::new(0));
        let shared = (quality.clone(), stale.clone());
        let thread = std::thread::spawn(move || Worker::new(shared.0).run(shared.1, inbox, out, ctx, errors));
        Self {
            quality,
            stale,
            requests: Some(requests),
            thread: Some(thread),
            latest,
        }
    }

    /// Drops the open decoders before the next picture: a file changed under its name.
    pub fn reopen(&self) {
        self.stale.fetch_add(1, Relaxed);
    }

    pub fn set_quality(&self, quality: Quality) {
        let n = Quality::ALL.iter().position(|&q| q == quality).unwrap_or(0);
        self.quality.store(n as u8, Relaxed);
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
    quality: Arc<AtomicU8>,
    /// Decoders by file, most recently used last.
    pool: Vec<(PathBuf, Cursor)>,
    prepared: (Sender<Prepared>, Receiver<Prepared>),
    /// File and source time of the decoder being prepared or prepared last.
    preparing: Option<(PathBuf, Time)>,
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

fn open(path: &Path, proxy: bool) -> Result<Cursor> {
    if proxy {
        Cursor::open_proxy(path)
    } else {
        Cursor::open(path)
    }
}

impl Worker {
    fn new(quality: Arc<AtomicU8>) -> Self {
        Self {
            quality,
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

    fn run(
        mut self,
        stale: Arc<AtomicU64>,
        inbox: Receiver<Request>,
        out: Arc<Mutex<Layers>>,
        ctx: egui::Context,
        errors: Errors,
    ) {
        let mut seen = 0;
        while let Ok(mut request) = inbox.recv() {
            while let Ok(newer) = inbox.try_recv() {
                request = newer;
            }
            let now = stale.load(Relaxed);
            if now != seen {
                seen = now;
                // The one being prepared reads the old file too.
                if let Some(thread) = self.preparation.take() {
                    let _ = thread.join();
                }
                while self.prepared.1.try_recv().is_ok() {}
                self.preparing = None;
                self.pool.clear();
                self.showing = 0;
                self.renderer = Renderer::default();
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
        let (w, h) = r.project.size;
        // A blend mode costs about 5 ms of a 1080p frame at 960 pixels wide with the base under it, too much beside
        // the decoding at 60 Hz, so while playing it is put together smaller still.
        let blended = r.project.layers(r.t).iter().any(|l| l.blend != Blend::Normal);
        let quality = Quality::ALL[self.quality.load(Relaxed) as usize % Quality::ALL.len()];
        let width = quality.width(blended);
        self.renderer.divide = if r.playing { (w.max(h) / width).max(1) } else { 1 };
        let pool = &mut self.pool;
        let items = self.renderer.items(&r.project, r.t, &mut |_, media, source| {
            let (path, proxy) = file(r, media);
            let open = |p: &Path| open(p, proxy);
            Ok(match pooled(pool, path, open, source, taken) {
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
    /// While playing they are put together at about 960 pixels wide, a quarter of the work of 1080p.
    fn flatten(&mut self, r: &Request, items: &[Item]) -> Result<Layers> {
        let size = smaller(r.project.size, self.renderer.divide);
        let colours = items
            .iter()
            .find_map(|i| match i {
                Item::Picture { frame, .. } => Some((frame.bt709, frame.full_range)),
                Item::Adjust { .. } => None,
            })
            .unwrap_or((r.project.size.1 >= 720, false));
        if self.canvas.as_ref().is_none_or(|c| (c.0, c.1) != (size, colours)) {
            self.canvas = Some((size, colours, Canvas::new(size, colours.0, colours.1)));
        }
        let canvas = &mut self.canvas.as_mut().unwrap().2;
        canvas.draft = r.playing;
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
            .cuts()
            .into_iter()
            .filter(|&at| at > r.t && at <= r.t + AHEAD)
            .min();
        let Some(at) = next else { return };
        let now = r.project.file_layers(r.t);
        // The first picture after the cut that no decoder showing now simply plays into.
        // Titles and the like need no decoder.
        let Some(next) = r.project.file_layers(at).into_iter().find(|next| {
            !now.iter().any(|n| {
                let played = n.source + (at - r.t) * n.speed as Time / 100;
                n.media.path == next.media.path && (next.source - played).abs() < SECOND / 10
            })
        }) else {
            return;
        };
        let (path, proxy) = file(r, next.media);
        let source = next.source;
        // One at a time: the next request tries again.
        if self.preparing.as_ref() == Some(&(path.clone(), source))
            || self.preparation.as_ref().is_some_and(|t| !t.is_finished())
        {
            return;
        }
        self.preparing = Some((path.clone(), source));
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
    #[test]
    fn backwards_from_past_the_out_point_starts_where_it_was_started() {
        let s = SECOND;
        assert_eq!(looped(8 * s, (2 * s, 5 * s), 0), 8 * s);
    }

    #[test]
    fn going_round_plays_on_to_the_out_point_once_and_then_from_the_in_point() {
        let (s, cycle) = (SECOND, (2 * SECOND, 5 * SECOND));
        assert_eq!(looped(s, cycle, s / 2), s * 3 / 2);
        assert_eq!(looped(s, cycle, 3 * s), 4 * s);
        // The out point is the in point.
        assert_eq!(looped(s, cycle, 4 * s), 2 * s);
        assert_eq!(looped(s, cycle, 4 * s + s / 2), 2 * s + s / 2);
        // Seven seconds in: four to the out point, then one whole round.
        assert_eq!(looped(s, cycle, 7 * s), 2 * s);
        assert_eq!(looped(s, cycle, 9 * s), 4 * s);
    }

    #[test]
    fn going_round_backwards_runs_down_to_the_in_point_and_on_from_the_out_point() {
        let (s, cycle) = (SECOND, (2 * SECOND, 5 * SECOND));
        assert_eq!(looped(4 * s, cycle, -s), 3 * s);
        // The in point is the out point.
        assert_eq!(looped(4 * s, cycle, -2 * s), 5 * s);
        assert_eq!(looped(4 * s, cycle, -3 * s), 4 * s);
        // One whole round after reaching the in point.
        assert_eq!(looped(4 * s, cycle, -5 * s), 5 * s);
    }

    #[test]
    fn the_meter_shows_the_block_being_heard_not_the_ones_queued_ahead() {
        let mut blocks: super::Blocks = [
            (0, 1024, vec![(1, 0.1)]),
            (1024, 2048, vec![(1, 0.5)]),
            (2048, 3072, vec![(1, 0.9)]),
        ]
        .into();
        assert!(super::heard_peaks(&blocks, -5).is_empty(), "nothing heard yet");
        assert_eq!(super::heard_peaks(&blocks, 1000), [(1, 0.1)]);
        assert_eq!(super::heard_peaks(&blocks, 1500), [(1, 0.5)]);
        assert_eq!(super::heard_peaks(&blocks, 3071), [(1, 0.9)]);
        assert!(super::heard_peaks(&blocks, 3072).is_empty(), "past the last block");
        // Played backwards the blocks are visited from the last one, and the same lookup finds them.
        assert_eq!(super::heard_peaks(&blocks, 1024), [(1, 0.5)]);
        blocks.clear();
        assert!(super::heard_peaks(&blocks, 0).is_empty());
    }

    use super::Quality;

    #[test]
    fn the_quality_decides_how_wide_a_playing_scene_is_put_together() {
        assert_eq!((Quality::Auto.width(false), Quality::Auto.width(true)), (960, 640));
        assert_eq!(Quality::Fast.width(true), 480);
        // Full leaves a 4K canvas undivided.
        assert_eq!((3840u32 / Quality::Full.width(false)).max(1), 1);
    }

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
        drop(preview);
        std::fs::remove_file(path).unwrap();
        assert!(worst <= 3, "the picture stalled");
    }

    /// Plays a 1080p60 clip with a blended copy over it and reports how far the picture fell behind.
    /// cargo test --release -p one -- --ignored --nocapture
    #[test]
    #[ignore = "timing; needs an NVIDIA GPU and the ffmpeg command"]
    fn playing_a_blended_layer_keeps_up() {
        one_media::init().unwrap();
        let path = std::env::temp_dir().join(format!("one-blend-{}.mp4", std::process::id()));
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=1920x1080:r=60:d=10",
            ])
            .args(["-c:v", "h264_nvenc", "-g", "250", "-b:v", "12M", "-pix_fmt", "yuv420p"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let mut project = Project::default();
        let info = one_media::probe(&path).unwrap();
        let id = project.add_media(path.clone(), info.duration, info.video, 0);
        project.append(id);
        let over = project.overlay(id, SECOND).unwrap();
        let top = project.group(over).next().unwrap().id;
        project.set_blend(top, one_core::Blend::Screen);
        let project = Arc::new(project);

        let preview = Preview::new(egui::Context::default(), Default::default());
        preview.request(project.clone(), Default::default(), SECOND, false);
        // The first picture takes longer on a busy machine; what is timed starts once there is one.
        let waiting = Instant::now();
        while preview.layers().is_empty() && waiting.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let frame = project.rate.frame_time(1);
        let (mut worst, mut late) = (0, 0);
        let mut tick = Instant::now();
        for n in 60..420 {
            let t = project.rate.frame_time(n);
            preview.request(project.clone(), Default::default(), t, true);
            tick += Duration::from_micros(16_667);
            std::thread::sleep(tick.saturating_duration_since(Instant::now()));
            let behind = (t - preview.layers().first().expect("a picture").0.pts) / frame;
            worst = worst.max(behind.abs());
            late += (behind.abs() > 1) as u32;
        }
        println!("blend: worst {worst} frames off, {late} of 360 ticks more than one frame off");
        drop(preview);
        std::fs::remove_file(path).unwrap();
        assert!(late < 18, "the blended picture dropped frames");
    }

    /// Not every device takes f32.
    #[test]
    fn sound_is_converted_to_what_the_device_takes() {
        let (mut tx, mut rx) = HeapRb::<f32>::new(8).split();
        tx.push_slice(&[1.0, -1.0, 0.5]);
        let mut out = [7i16; 4];
        assert_eq!(fill(&mut rx, &mut out), 3);
        assert_eq!(out, [i16::MAX, i16::MIN, 16384, 0]);
    }

    #[test]
    fn playing_backwards_hears_the_timeline_from_the_end() {
        one_media::init().unwrap();
        let path = std::env::temp_dir().join(format!("one-j-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut wav = one_media::Wav::create(&path, 48_000, 1).unwrap();
        let samples: Vec<f32> = (0..3 * 48_000).map(|i| (i / 48_000 + 1) as f32 * 0.2).collect();
        wav.push(&samples).unwrap();
        wav.finish().unwrap();
        let mut project = Project::default();
        let info = one_media::probe(&path).unwrap();
        let id = project.add_media(path.clone(), info.duration, None, 1);
        project.append(id);

        let (mut mixer, mut sample) = (Mixer::new(48_000), 3 * 48_000);
        let mut heard = Vec::new();
        while let Some(block) = next_block(&mut mixer, &project, &mut sample, -2, None) {
            heard.extend(block.unwrap());
        }
        // Twice as fast: three seconds in one and a half.
        assert_eq!(heard.len(), 3 * 48_000 / 2 * 2);
        for (half, level) in [(0, 0.6), (1, 0.4), (2, 0.2)] {
            let got = heard[(half * 24_000 + 12_000) * 2];
            assert!((got - level * 0.707).abs() < 0.02, "{half}: {got}");
        }
        drop(mixer);
        std::fs::remove_file(path).unwrap();
    }

    /// Composing on the CPU at full size is too slow for playback.
    #[test]
    fn a_composed_picture_is_smaller_while_playing_and_whole_when_stopped() {
        let mut project = Project::default();
        project.size = (1920, 1080);
        project.add_title(0, SECOND, Default::default()).unwrap();
        let project = Arc::new(project);
        let preview = Preview::new(egui::Context::default(), Default::default());
        for (playing, size) in [(true, (960, 540)), (false, (1920, 1080))] {
            preview.request(project.clone(), Default::default(), 0, playing);
            let end = Instant::now() + Duration::from_secs(5);
            let shown = || preview.layers().first().map(|l| (l.0.nv12.width(), l.0.nv12.height()));
            while shown() != Some(size) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(shown(), Some(size), "playing {playing}");
        }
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

    /// A file rendered again under the same name must not be shown through the old decoder.
    #[test]
    fn reopening_shows_the_file_as_it_is_now() {
        one_media::init().unwrap();
        let dir = std::env::temp_dir().join(format!("one-reopen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.mkv");
        let write = |colour: &str| {
            let next = dir.join("next.mkv");
            let status = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c={colour}:s=320x180:r=30:d=1"))
                .args(["-pix_fmt", "yuv420p"])
                .arg(&next)
                .status()
                .expect("ffmpeg command");
            assert!(status.success());
            // Written over in place: Windows does not let an open file be replaced by renaming.
            std::fs::copy(next, &file).unwrap();
        };
        write("black");
        let mut project = Project::default();
        let info = one_core::VideoInfo {
            width: 320,
            height: 180,
            rate: project.rate,
        };
        let id = project.add_media(file.clone(), SECOND, Some(info), 0);
        project.append(id);
        let project = Arc::new(project);
        let preview = Preview::new(egui::Context::default(), Default::default());
        let luma = |want: fn(u8) -> bool| {
            preview.request(project.clone(), Default::default(), 0, false);
            let end = Instant::now() + Duration::from_secs(5);
            while !preview.layers().first().is_some_and(|l| want(l.0.nv12.data(0)[0])) {
                assert!(Instant::now() < end, "the picture did not arrive");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        luma(|y| y < 60);
        write("white");
        preview.reopen();
        luma(|y| y > 200);
        drop(preview);
        std::fs::remove_dir_all(dir).unwrap();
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
        let player = Player::start(long, 0, 1, None, errors.clone());
        assert_eq!(*errors.lock().unwrap(), None);
        std::thread::sleep(Duration::from_secs(1));
        let first = player.now();
        std::thread::sleep(Duration::from_secs(3));
        let advanced = (player.now() - first) as f64 / SECOND as f64;
        println!("advanced {advanced:.3} s in 3 s");
        assert!((advanced - 3.0).abs() < 0.05);
    }
}
