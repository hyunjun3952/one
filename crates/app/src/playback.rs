//! Audio output (the master clock) and the preview decode thread.
use crate::job::caught;
use crate::sync::Locked;
use anyhow::{Context as _, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use eframe::egui;
use one_core::{Blend, Media, Project, SECOND, Time, TrackKind, Transform, tick_time, ticks_in};
use one_media::{Canvas, Colour, Cursor, Frame, Item, Mixer, Reader, Renderer, Server, pick, plain, smaller};
use ringbuf::{HeapCons, HeapRb, traits::*};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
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
        .map_or_default(|b| b.2.clone())
}

#[derive(Clone, Default)]
struct Position {
    frames: u64, // handed to the device before the last callback
    last: u64,
    at: Option<Instant>,
    latency: Duration,
}

impl Position {
    /// The device has taken `frames` more at `now`, to be heard `latency` later.
    fn took(&mut self, frames: u64, latency: Duration, now: Instant) {
        // Nothing left, as after the end: the clock runs on from when that began, over what was still on its
        // way. Started again with every empty buffer it would stay that far short of the end for good.
        if frames == 0 && self.last == 0 {
            return;
        }
        self.latency = latency;
        self.frames += self.last;
        self.last = frames;
        self.at = Some(now);
    }

    /// How much had been heard at `now`, at `rate` samples a second.
    fn seconds(&self, rate: u32, now: Instant) -> f64 {
        let in_block = self.last as f64 / rate as f64;
        let since = self.at.map_or(0.0, |at| {
            (now.saturating_duration_since(at).as_secs_f64() - self.latency.as_secs_f64()).min(in_block)
        });
        (self.frames as f64 / rate as f64 + since).max(0.0)
    }
}

/// Playing from `start` until dropped. `speed` is 1, 2 or 4, negative for backwards.
pub struct Player {
    /// What is heard, as it was when playing began.
    project: Arc<Project>,
    /// Plays until dropped.
    _stream: Option<Box<dyn std::any::Any>>,
    /// The thread that mixes for the device, once the device has started. It ends with the player.
    mixing: Option<JoinHandle<()>>,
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
        Self::start_on(project, start, speed, cycle, errors, Speaker::default_output())
    }

    /// Playing on `speaker`, or on the system clock without one.
    fn start_on(
        project: Arc<Project>,
        start: Time,
        speed: i32,
        cycle: Option<(Time, Time)>,
        errors: Errors,
        speaker: Result<Speaker>,
    ) -> Self {
        let mut player = Self {
            project: project.clone(),
            _stream: None,
            mixing: None,
            position: Default::default(),
            start,
            cycle,
            speed,
            started: Instant::now(),
            rate: 0,
            stop: Default::default(),
            blocks: Default::default(),
            errors: errors.clone(),
            lost: Default::default(),
        };
        if let Err(e) = speaker.and_then(|speaker| player.open_audio(project, errors.clone(), speaker)) {
            *errors.locked() = Some(format!("소리 재생 실패: {e:#}"));
        }
        player
    }

    /// Starts the device, then the thread that mixes for it: a device that does not start leaves no thread.
    fn open_audio(&mut self, project: Arc<Project>, errors: Errors, speaker: Speaker) -> Result<()> {
        let (rate, channels) = (speaker.rate, speaker.channels);
        let (mut tx, rx) = HeapRb::<f32>::new(rate as usize / 2 * channels).split();
        let (lost_errors, lost) = (self.errors.clone(), self.lost.clone());
        let failed = Box::new(move |e: cpal::Error| lose_device(&lost_errors, &lost, e));
        self._stream = Some((speaker.open)(rx, self.position.clone(), failed)?);
        self.rate = rate;
        let (stop, speed) = (self.stop.clone(), self.speed);
        let from = if speed > 0 {
            ticks_in(self.start, rate)
        } else {
            past(self.start, rate)
        };
        let to_sample = |t: Time| ticks_in(t, rate);
        let cycle = self.cycle.map(|(a, b)| (to_sample(a), to_sample(b)));
        let blocks = self.blocks.clone();
        let (reported, ended) = (errors.clone(), self.lost.clone());
        // Neither a job nor a server: it runs until the player is dropped and gives no result.
        self.mixing = Some(std::thread::spawn(move || {
            // Without this the sound would stop with nothing said while the picture goes on.
            if let Err(problem) = caught(move || {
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
                        let mut blocks = blocks.locked();
                        blocks.push_back((first.min(sample), first.max(sample), mixer.levels().to_vec()));
                        // The ring holds half a second; this is more than that at any speed.
                        while blocks.len() > 128 {
                            blocks.pop_front();
                        }
                    }
                    let stereo = mixed.unwrap_or_else(|e| {
                        *errors.locked() = Some(format!("소리 읽기 실패: {e:#}"));
                        vec![0.0; 2048]
                    });
                    if let Some(failure) = mixer.take_failure() {
                        *errors.locked() = Some(format!("소리 읽기 실패: {failure}"));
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
            }) {
                sound_died(&reported, &ended, problem);
            }
        }));
        Ok(())
    }

    /// When it was started, which tells one player from the next.
    #[cfg(test)]
    pub fn begun(&self) -> Instant {
        self.started
    }

    /// As if all of it had been heard.
    #[cfg(test)]
    pub fn finish(&mut self) {
        (self.rate, self.start) = (0, self.end());
    }

    /// What the device says when it stops for good.
    #[cfg(test)]
    pub fn lose_device(&self, e: cpal::Error) {
        lose_device(&self.errors, &self.lost, e);
    }

    pub fn device_lost(&self) -> bool {
        self.lost.load(Relaxed)
    }

    /// Where playing ends going forwards: the timeline may have been made longer since.
    pub fn end(&self) -> Time {
        self.project.duration()
    }

    /// Whether `project` sounds as the one that is playing does. An edit of the picture alone leaves it playing.
    pub fn sounds_like(&self, project: &Project) -> bool {
        fn sound(p: &Project) -> impl Iterator<Item = (usize, &one_core::Track)> {
            p.tracks.iter().enumerate().filter(|(_, t)| t.kind == TrackKind::Audio)
        }
        self.end() == project.duration()
            && self.project.media == project.media
            && sound(&self.project).eq(sound(project))
    }

    /// When the first sample was heard, once the device has taken some. Without sound it is the start.
    pub fn heard_start(&self) -> Option<Instant> {
        if self.rate == 0 {
            return Some(self.started);
        }
        let p = self.position.locked();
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
        let heard = ticks_in(self.now(), self.rate);
        heard_peaks(&self.blocks.locked(), heard)
    }

    /// The timeline time being heard now.
    pub fn now(&self) -> Time {
        let seconds = if self.rate == 0 {
            self.started.elapsed().as_secs_f64()
        } else {
            self.position.locked().seconds(self.rate, Instant::now())
        };
        // Rounded: a sum of samples that comes to the end must not fall a flick short of it.
        let played = (seconds * self.speed as f64 * SECOND as f64).round() as Time;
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

/// The sound thread stopped: the clock is the count of samples the device took, so it stands still too. Like
/// a lost device, that pauses playback instead of leaving it frozen as playing.
fn sound_died(errors: &Errors, lost: &AtomicBool, problem: String) {
    *errors.locked() = Some(problem);
    lost.store(true, Relaxed);
}

fn lose_device(errors: &Errors, lost: &AtomicBool, e: cpal::Error) {
    if plays_on(e.kind()) {
        return;
    }
    *errors.locked() = Some(format!("소리 장치 연결 끊김: {e}"));
    lost.store(true, Relaxed);
}

/// Starts playing a ring of samples and keeping the clock, giving what plays until dropped.
type Open = Box<
    dyn FnOnce(
        HeapCons<f32>,
        Arc<Mutex<Position>>,
        Box<dyn FnMut(cpal::Error) + Send>,
    ) -> Result<Box<dyn std::any::Any>>,
>;

/// What the sound is played on: its sample rate and channels, and how to start it.
pub(crate) struct Speaker {
    rate: u32,
    channels: usize,
    open: Open,
}

impl Speaker {
    /// The system's default output.
    fn default_output() -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .context("no audio device")?;
        let config = device.default_output_config()?;
        let (rate, channels) = (config.sample_rate(), config.channels() as usize);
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
        let open: Open = Box::new(move |rx, position, failed| {
            let stream = build(&device, config.config(), rx, position, channels, failed)?;
            stream.play()?;
            Ok(Box::new(stream))
        });
        Ok(Self { rate, channels, open })
    }
}

/// The device took `frames` more at `now`. Counted in `own`, the callback's, and handed to `shared` unless the
/// window holds it: a callback that waited could miss its deadline and be heard. The window then sees it next
/// time, a block late at most.
fn took(own: &mut Position, shared: &Mutex<Position>, frames: u64, latency: Duration, now: Instant) {
    own.took(frames, latency, now);
    if let Ok(mut shared) = shared.try_lock() {
        *shared = own.clone();
    }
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
    let mut own = Position::default();
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let n = fill(&mut rx, data);
            let t = info.timestamp();
            let latency = t.playback.checked_duration_since(t.callback).unwrap_or_default();
            took(&mut own, &position, (n / channels) as u64, latency, Instant::now());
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

/// The first sample at or after `t`. A length is seldom whole samples: played to the one before its end, the clock
/// would never get there.
fn past(t: Time, rate: u32) -> i64 {
    let n = ticks_in(t, rate);
    n + i64::from(tick_time(n, rate) < t)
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
    let end = past(project.duration(), mixer.rate());
    // Backwards a second at a time: each block is mixed forwards, and every one is a jump for the files.
    let (from, frames, lead) = if speed > 0 {
        let frames = limit
            .map_or(i64::MAX, |l| (l.1 - *sample).max(1))
            .min(1024 * step as i64)
            .min(end - *sample);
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
            Quality::Full => u32::MAX,
            Quality::Auto | Quality::Medium => 960,
            Quality::Fast => 480,
        }
    }
}

#[derive(Clone)]
struct Request {
    project: Arc<Project>,
    proxies: Proxies,
    t: Time,
    playing: bool,
    /// Dragged through: a picture near `t` now, the exact one after it unless something newer is asked first.
    scrubbing: bool,
    /// The count of `reopen` calls when it was asked: one from before a reopen is for files or a project gone.
    generation: u64,
    /// The count of requests up to this one: a still picture is given up once there is a newer one.
    number: u64,
}

/// Decodes the picture for the newest requested time on its own thread.
pub struct Preview {
    shared: Shared,
    decoder: Server<Request>,
    latest: Arc<Mutex<Layers>>,
}

/// What the preview thread shares with the app.
#[derive(Clone, Default)]
struct Shared {
    quality: Arc<AtomicU8>,
    /// Counts the calls to `reopen`.
    stale: Arc<AtomicU64>,
    /// Counts the requests.
    asked: Arc<AtomicU64>,
    /// No picture is wanted any more: the thread ends at the next one decoded.
    quit: Arc<AtomicBool>,
    /// Counts the pictures given up for a newer request, which tests look at.
    given_up: Arc<AtomicU64>,
    /// Counts the pictures started on, so that a test can tell when one is being made.
    begun: Arc<AtomicU64>,
}

impl Drop for Preview {
    /// Before the thread is waited for.
    fn drop(&mut self) {
        self.quit();
    }
}

impl Preview {
    pub fn new(ctx: egui::Context, errors: Errors) -> Self {
        let latest = Arc::new(Mutex::new(Layers::new()));
        let out = latest.clone();
        let shared = Shared::default();
        let theirs = shared.clone();
        Self {
            shared,
            decoder: Server::new(move |inbox| Worker::new(theirs).run(inbox, out, ctx, errors)),
            latest,
        }
    }

    /// Pictures given up so far because a newer one was asked for first.
    #[cfg(test)]
    pub fn given_up(&self) -> u64 {
        self.shared.given_up.load(Relaxed)
    }

    /// Pictures started on so far.
    #[cfg(test)]
    pub fn begun(&self) -> u64 {
        self.shared.begun.load(Relaxed)
    }

    /// Tells the thread to end, without waiting for it: dropping the preview does.
    pub fn quit(&self) {
        self.shared.quit.store(true, Relaxed);
    }

    /// Drops the open decoders before the next picture: a file changed under its name.
    pub fn reopen(&self) {
        self.shared.stale.fetch_add(1, Relaxed);
    }

    /// For another project: the picture shown goes as well as the decoders, and a picture being made for the
    /// last project is not shown. Black until the first picture of the new one.
    pub fn clear(&self) {
        self.reopen();
        *self.latest.locked() = Layers::new();
    }

    pub fn set_quality(&self, quality: Quality) {
        let n = Quality::ALL.iter().position(|&q| q == quality).unwrap_or(0);
        self.shared.quality.store(n as u8, Relaxed);
    }

    pub fn request(&self, project: Arc<Project>, proxies: Proxies, t: Time, playing: bool) {
        self.send(project, proxies, t, playing, false);
    }

    /// For a playhead being dragged: a picture near `t` at once, then the exact one.
    pub fn scrub(&self, project: Arc<Project>, proxies: Proxies, t: Time) {
        self.send(project, proxies, t, false, true);
    }

    fn send(&self, project: Arc<Project>, proxies: Proxies, t: Time, playing: bool, scrubbing: bool) {
        self.decoder.send(Request {
            project,
            proxies,
            t,
            playing,
            scrubbing,
            generation: self.shared.stale.load(Relaxed),
            number: self.shared.asked.fetch_add(1, Relaxed) + 1,
        });
    }

    /// Empty means black.
    pub fn layers(&self) -> Layers {
        self.latest.locked().clone()
    }
}

/// How far ahead the decoder for the next cut is prepared.
const AHEAD: Time = 2 * SECOND;

/// How long after the last picture the decoders that show nothing are let go: one of 4K holds 200 to 500 MB.
const REST: Duration = Duration::from_secs(5);

/// A decoder and the file it reads, or None if preparing it failed.
type Prepared = (PathBuf, Option<Cursor>);

/// A canvas with the size and colours it was made for.
struct Flat {
    size: (u32, u32),
    colour: Colour,
    canvas: Canvas,
}

struct Worker {
    shared: Shared,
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

pub(crate) fn open(path: &Path, proxy: bool) -> Result<Cursor> {
    if proxy {
        Cursor::open_proxy(path)
    } else {
        Cursor::open(path)
    }
}

/// Shows `layers`, made for `request`, unless it was asked to start over meanwhile: they may be from a file or project
/// that is gone. Looked at while holding `out`: `clear` counts first, then empties it, so it comes before this look
/// or after what this puts in.
fn show(out: &Mutex<Layers>, stale: &AtomicU64, request: &Request, layers: Layers) -> bool {
    let mut out = out.locked();
    let current = stale.load(Relaxed) == request.generation;
    if current {
        *out = layers;
    }
    current
}

/// What `read` reads with the decoder `pick` finds. One that failed is let go: FFmpeg gives the error of a drive that
/// went away again for as long as the file is open, also once the drive is back.
fn read_from<R: Reader, T>(
    pool: &mut Vec<(PathBuf, R)>,
    path: PathBuf,
    open: impl FnOnce(&Path) -> Result<R>,
    source: Time,
    taken: usize,
    read: impl FnOnce(&mut R) -> Result<T>,
) -> Result<T> {
    let got = read(pick(pool, path, open, source, taken)?);
    if got.is_err() {
        // `pick` put it last.
        pool.pop();
    }
    got
}

impl Worker {
    fn new(shared: Shared) -> Self {
        Self {
            shared,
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
        let stale = self.shared.stale.clone();
        let mut seen = 0;
        // The exact picture of the last scrub, made when nothing newer is waiting.
        let mut exact: Option<Request> = None;
        loop {
            let next = match exact.take() {
                Some(exact) => match inbox.try_recv() {
                    Err(TryRecvError::Empty) => Ok(exact),
                    other => other.map_err(|_| ()),
                },
                None => match inbox.recv_timeout(REST) {
                    Err(RecvTimeoutError::Timeout) => {
                        self.rest();
                        inbox.recv().map_err(|_| ())
                    }
                    other => other.map_err(|_| ()),
                },
            };
            let Ok(mut request) = next else { break };
            if self.shared.quit.load(Relaxed) {
                break;
            }
            while let Ok(newer) = inbox.try_recv() {
                request = newer;
            }
            let now = stale.load(Relaxed);
            if request.generation != now {
                continue; // Asked before a reopen: the app asks again.
            }
            if now != seen {
                seen = now;
                // The one being prepared reads the old file too.
                self.await_preparation();
                while self.prepared.1.try_recv().is_ok() {}
                self.preparing = None;
                self.pool.clear();
                self.showing = 0;
                self.renderer = Renderer::default();
            }
            while let Ok((path, cursor)) = self.prepared.1.try_recv() {
                self.pool.extend(cursor.map(|c| (path, c)));
            }
            self.shared.begun.fetch_add(1, Relaxed);
            match self.survive(&errors, |w| w.picture(&request, &errors)) {
                // Given up for a newer one, which comes next.
                Some(None) => {
                    self.shared.given_up.fetch_add(1, Relaxed);
                }
                layers => {
                    let shown = show(&out, &stale, &request, layers.flatten().unwrap_or_default());
                    if shown && request.scrubbing {
                        exact = Some(Request {
                            scrubbing: false,
                            ..request.clone()
                        });
                    }
                }
            }
            ctx.request_repaint();
            // Going back, or stopping, leaves the prepared decoder behind: the cut needs one again.
            if !request.playing || request.t < self.last {
                self.preparing = None;
            }
            self.last = request.t;
            if request.playing {
                self.survive(&errors, |w| w.prepare(&request));
            }
            // Each holds hundreds of megabytes in 4K. Playing needs the one for the next cut, which takes over that of the
            // last where it can.
            let spare = if request.playing { 1 } else { 2 };
            while self.pool.len() > self.showing + spare {
                self.pool.remove(0);
            }
        }
        self.await_preparation();
    }

    /// Lets go of the decoders that show nothing. Playing towards a cut makes the one for it again.
    fn rest(&mut self) {
        self.pool.drain(..self.pool.len().saturating_sub(self.showing));
        if self.preparation.as_ref().is_none_or(JoinHandle::is_finished) {
            while self.prepared.1.try_recv().is_ok() {}
            self.preparing = None;
        }
    }

    /// Does `work`; if it panics, the thread goes on with the next request. What it was in the middle of may be
    /// half done, so the decoders and pictures kept are let go, and the error is reported.
    fn survive<T>(&mut self, errors: &Errors, work: impl FnOnce(&mut Self) -> T) -> Option<T> {
        match caught(|| work(self)) {
            Ok(done) => Some(done),
            Err(problem) => {
                *errors.locked() = Some(problem);
                self.pool.clear();
                self.showing = 0;
                self.preparing = None;
                self.renderer = Renderer::default();
                self.canvas = None;
                None
            }
        }
    }

    fn await_preparation(&mut self) {
        if let Some(thread) = self.preparation.take() {
            let _ = thread.join();
        }
    }

    /// A layer that cannot be read is left out and reported; the others still show. None when a still picture
    /// was given up because a newer one was asked for: its decoders stay where they got to, for that one.
    fn picture(&mut self, r: &Request, errors: &Errors) -> Option<Layers> {
        let mut taken = 0;
        let (w, h) = r.project.size;
        // A blend mode costs about 5 ms of a 1080p frame at 960 pixels wide with the base under it, too much beside
        // the decoding at 60 Hz, so while playing it is put together smaller still.
        let blended = r.project.layers(r.t).iter().any(|l| l.blend != Blend::Normal);
        let quality = Quality::ALL[self.shared.quality.load(Relaxed) as usize % Quality::ALL.len()];
        let width = quality.width(blended);
        self.renderer.divide = if r.playing { (w.max(h) / width).max(1) } else { 1 };
        let (pool, asked, quit) = (&mut self.pool, &self.shared.asked, &self.shared.quit);
        // Playing asks for pictures in turn and each one is needed: none is given up but on quitting.
        let newer = || quit.load(Relaxed) || !r.playing && asked.load(Relaxed) != r.number;
        let mut given_up = false;
        let items = self.renderer.items(&r.project, r.t, &mut |_, media, source| {
            let (path, proxy) = file(r, media);
            let open = |p: &Path| open(p, proxy);
            let read = |cursor: &mut Cursor| match r.scrubbing {
                true => cursor.glimpse(source).map(Some),
                false => cursor.frame_until(source, &newer),
            };
            match read_from(pool, path, open, source, taken, read) {
                Ok(Some(frame)) => {
                    taken += 1;
                    Ok(Some(frame))
                }
                Ok(None) => {
                    given_up = true;
                    bail!("given up for a newer picture")
                }
                Err(e) => {
                    *errors.locked() = Some(format!("영상 읽기 실패: {e:#}"));
                    Ok(None)
                }
            }
        });
        self.showing = taken;
        if given_up {
            return None;
        }
        if let Some(problem) = self.renderer.problems.pop() {
            self.renderer.problems.clear();
            *errors.locked() = Some(format!("색 보정 실패: {problem}"));
        }
        let shown = items.and_then(|items| match plain(&items) {
            Some(layers) => Ok(layers),
            None => self.flatten(r, &items),
        });
        Some(shown.unwrap_or_else(|e| {
            *errors.locked() = Some(format!("화면 표시 실패: {e:#}"));
            Layers::new()
        }))
    }

    /// Titles, keying, blend modes and adjustments need the pixels below: draw as the export does.
    /// While playing they are put together at about 960 pixels wide, a quarter of the work of 1080p.
    fn flatten(&mut self, r: &Request, items: &[Item]) -> Result<Layers> {
        let size = smaller(r.project.size, self.renderer.divide);
        let colours = one_media::colours(items, r.project.size.1);
        if self
            .canvas
            .as_ref()
            .is_none_or(|c| (c.size, c.colour) != (size, colours))
        {
            self.canvas = Some(Flat {
                size,
                colour: colours,
                canvas: Canvas::new(size, colours),
            });
        }
        let canvas = &mut self.canvas.as_mut().unwrap().canvas;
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
            colour: colours,
            turn: 0,
            alpha: None,
        };
        Ok(vec![(Arc::new(frame), Transform::default(), 1.0)])
    }

    /// Seeking at a cut would stall playback, so a second decoder gets there first.
    fn prepare(&mut self, r: &Request) {
        let next = r.project.cuts_between(r.t, r.t + AHEAD).into_iter().min();
        let Some(at) = next else { return };
        let now = r.project.file_layers(r.t);
        // The first picture after the cut that no decoder showing now simply plays into.
        // Titles and the like need no decoder.
        let Some(next) = r.project.file_layers(at).into_iter().find(|next| {
            !now.iter().any(|n| {
                let played = n.source + one_core::sped(at - r.t, n.speed);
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
        let (done, quit) = (self.prepared.0.clone(), self.shared.quit.clone());
        // Not a job: a decoder is handed over, and this thread is waited for before the pool is let go.
        self.preparation = Some(std::thread::spawn(move || {
            // A panic is a decoder that could not be made: the cut then seeks, as it does without one.
            let cursor = caught(|| {
                spare
                    .map_or_else(|| open(&path, proxy), Ok)
                    .and_then(|mut c| {
                        c.frame_until(source, &|| quit.load(Relaxed))?;
                        Ok(c)
                    })
                    .ok()
            });
            let _ = done.send((path, cursor.ok().flatten()));
        }));
    }
}

#[cfg(test)]
#[path = "tests/playback.rs"]
mod tests;
