mod source;
mod warp;

use crate::dsp::{Ducker, Limiter, Strip, ducked};
use anyhow::{Context as _, Result};
use one_core::{Clip, Generated, Heard, NORMAL, Project, SECOND, Time, percent, tick_time, ticks_in};
use source::Source;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use warp::{Feed, Pace, Warp};

const CHANNELS: usize = 2;

/// The key of the whole mix among `Mixer::levels`; the others are track indices.
pub const MASTER: usize = usize::MAX;

/// Whether the clip is heard faster or slower at the pitch it was recorded at.
fn paced(clip: &Clip) -> bool {
    clip.keep_pitch && clip.ramp.is_none() && clip.speed.abs() != NORMAL
}

/// Sums the audio clips of a project. Playback and export use the same mix.
pub struct Mixer {
    rate: u32,
    /// Stores each clip's decoder and next output sample index by clip ID.
    sources: HashMap<u32, (Source, i64)>,
    /// The same for clips whose speed changes, those that keep their pitch and nested sequences.
    warps: HashMap<u32, (Warp, Option<Pace>, i64)>,
    /// Clips whose file could not be read. They stay silent instead of stopping everything.
    broken: HashSet<u32>,
    /// Nested sequences that had such a clip: told once, although a jump reads them anew.
    told: HashSet<u32>,
    failure: Option<String>,
    /// Equalizer and compressor memory, by track.
    strips: HashMap<usize, Strip>,
    ducker: Ducker,
    limiter: Limiter,
    master: f32,
    /// The source samples allowed in a nested mix. Read-ahead outside them mixes silence.
    source_window: (i64, i64),
    /// Track index and peak of the last block, after the track's own volume and filters.
    levels: Vec<(usize, f32)>,
    /// Where the memory above stops being valid.
    next: i64,
    /// Voice, background, what ducking takes from that and one track, kept from block to block so that each block does not ask for memory.
    buffers: [Vec<f32>; 4],
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            buffers: Default::default(),
            rate,
            sources: HashMap::new(),
            warps: HashMap::new(),
            broken: HashSet::new(),
            told: HashSet::new(),
            failure: None,
            strips: HashMap::new(),
            ducker: Ducker::new(rate),
            limiter: Limiter::new(rate, 1.0),
            master: 1.0,
            source_window: (i64::MIN, i64::MAX),
            levels: Vec::new(),
            next: -1,
        }
    }

    /// The peak of each sound track in the last `mix`, and of the whole mix under `MASTER`, for level meters.
    pub fn levels(&self) -> &[(usize, f32)] {
        &self.levels
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// A gain on the whole mix, with peaks held under `ceiling`.
    pub fn with_master(rate: u32, gain: f32, ceiling: f32) -> Self {
        Self {
            master: gain,
            limiter: Limiter::new(rate, ceiling),
            ..Self::new(rate)
        }
    }

    /// Adds output samples `begin .. end` of one clip.
    fn add(
        &mut self,
        project: &Project,
        heard: &Heard,
        denoise: f32,
        (begin, end): (i64, i64),
        out: &mut [f32],
    ) -> Result<()> {
        let clip = heard.clip;
        let media = project.media(clip.media).context("clip without media")?;
        let inner = match &media.generated {
            Some(Generated::Sequence(inner)) => Some(inner.as_ref()),
            // Titles and adjustments have no sound.
            Some(_) => return Ok(()),
            None => None,
        };
        // The resampler takes whole percents.
        let between = clip.speed % (NORMAL / 100) != 0;
        if inner.is_some() || clip.ramp.is_some() || clip.speed < 0 || between || paced(clip) {
            return self.add_warped(project, heard, inner, denoise, (begin, end), out);
        }
        if self.sources.get(&clip.id).is_none_or(|(_, next)| *next != begin) {
            let offset = tick_time(begin, self.rate) - clip.start;
            // Resampled for a faster or slower clip and played at the usual rate: the pitch follows the speed.
            self.sources.insert(
                clip.id,
                (
                    Source::open(
                        &media.path,
                        (clip.stream, media.audio_streams),
                        (self.rate, percent(clip.speed) as u32),
                        clip.source_at(offset),
                        denoise,
                    )?,
                    begin,
                ),
            );
        }
        let (source, next) = self.sources.get_mut(&clip.id).unwrap();
        for (i, sample) in source.read((end - begin) as usize)?.enumerate() {
            let n = begin + (i / CHANNELS) as i64;
            let t = tick_time(n, self.rate);
            out[i] += sample * heard.gain(t);
        }
        *next = end;
        Ok(())
    }

    fn add_warped(
        &mut self,
        project: &Project,
        heard: &Heard,
        inner: Option<&Project>,
        denoise: f32,
        (begin, end): (i64, i64),
        out: &mut [f32],
    ) -> Result<()> {
        let (clip, rate) = (heard.clip, self.rate);
        // Where output sample `n` comes from, in samples of the source at the output rate.
        let at = |n: i64| {
            let offset = tick_time(n, rate) - clip.start;
            clip.source_at(offset) as f64 * rate as f64 / SECOND as f64
        };
        if self.warps.get(&clip.id).is_none_or(|(.., next)| *next != begin) {
            let first = at(begin) as i64;
            let feed = match inner {
                // No ceiling inside: the limiter of the mix outside sees the sum, as if nothing were nested.
                Some(_) => {
                    let source = |sample| {
                        let offset = (tick_time(sample, rate) - clip.start).clamp(0, heard.end - clip.start);
                        clip.source_at(offset)
                    };
                    let first = self.source_window.0.max(self.sample_of(clip.start));
                    let last = self.source_window.1.min(self.sample_of(heard.end));
                    let a = source(first);
                    let b = source(last);
                    let mut mixer = Mixer::with_master(rate, 1.0, f32::MAX);
                    mixer.source_window = (self.sample_of(a.min(b)), self.sample_of(a.max(b)));
                    Feed::Nest(Box::new(mixer))
                }
                None => {
                    let media = project.media(clip.media).context("clip without media")?;
                    let stream = (clip.stream, media.audio_streams);
                    if clip.speed < 0 {
                        Feed::Reread(media.path.clone(), stream, rate, denoise)
                    } else {
                        let from = tick_time(first, rate);
                        let source = Source::open(&media.path, stream, (rate, 100), from, denoise)?;
                        Feed::File(Box::new(source))
                    }
                }
            };
            let warp = Warp {
                feed,
                backwards: clip.speed < 0,
                held: VecDeque::new(),
                first,
            };
            let pace = paced(clip).then(|| Pace::new(rate, clip.speed, first)).transpose()?;
            self.warps.insert(clip.id, (warp, pace, begin));
        }
        let (warp, pace, next) = self.warps.get_mut(&clip.id).unwrap();
        for (i, n) in (begin..end).enumerate() {
            let t = tick_time(n, rate);
            let gain = heard.gain(t);
            let pair = match pace {
                Some(pace) => pace.sample(warp, inner)?,
                None => warp.sample(inner, at(n))?,
            };
            for (c, sample) in pair.into_iter().enumerate() {
                out[i * CHANNELS + c] += sample * gain;
            }
        }
        *next = end;
        // The rest of the sequence is heard: who must not leave anything out fails on this one.
        if let Feed::Nest(mixer) = &mut warp.feed
            && let Some(failure) = mixer.take_failure()
            && self.told.insert(clip.id)
        {
            self.failure.get_or_insert(failure);
        }
        Ok(())
    }

    /// `mix` that fails on what it could not read, for who must not leave anything out.
    pub(crate) fn whole(&mut self, project: &Project, from: i64, frames: usize) -> Result<Vec<f32>> {
        let mixed = self.mix(project, from, frames)?;
        if let Some(failure) = self.take_failure() {
            anyhow::bail!("{failure}");
        }
        Ok(mixed)
    }

    /// The first read error since the last call.
    pub fn take_failure(&mut self) -> Option<String> {
        self.failure.take()
    }

    fn sample_of(&self, t: Time) -> i64 {
        ticks_in(t, self.rate)
    }

    /// Interleaved stereo for output samples `from .. from + frames`.
    pub fn mix(&mut self, project: &Project, from: i64, frames: usize) -> Result<Vec<f32>> {
        // The limiter hands sound back late, so the sources are read that far ahead of what comes out.
        let ahead = self.limiter.lookahead();
        let (mut start, mut count) = (from + ahead as i64, frames);
        // A jump: filters and levels start over.
        if from != self.next {
            self.strips.clear();
            self.ducker = Ducker::new(self.rate);
            self.limiter = Limiter::new(self.rate, self.limiter.ceiling());
            (start, count) = (from, frames + ahead);
        }
        self.next = from + frames as i64;
        let mixed = self.sum(project, start, count);
        let out = self.limiter.run(&mixed);
        self.levels
            .push((MASTER, out.iter().fold(0.0, |m, s| f32::max(m, s.abs()))));
        Ok(out)
    }

    /// The mix before the limiter.
    fn sum(&mut self, project: &Project, from: i64, frames: usize) -> Vec<f32> {
        let to = from + frames as i64;
        let [mut voice, mut background, mut cut, mut sound] = std::mem::take(&mut self.buffers);
        for buffer in [&mut voice, &mut background, &mut cut, &mut sound] {
            buffer.clear();
            buffer.resize(frames * CHANNELS, 0.0);
        }
        let mut used = Vec::new();
        self.levels.clear();
        // The clips near the block, a sample's rounding either way: a long film has many more.
        let (near_from, near_to) = (tick_time(from - 2, self.rate), tick_time(to + 2, self.rate));
        for (index, track) in project.heard_tracks() {
            sound.fill(0.0);
            for heard in track.heard(project.rate, near_from, near_to) {
                let clip = heard.clip;
                let (first, last) = (self.sample_of(clip.start), self.sample_of(heard.end));
                let begin = first.max(from).max(self.source_window.0);
                let end = last.min(to).min(self.source_window.1);
                if begin >= end || !clip.audible() || self.broken.contains(&clip.id) {
                    continue;
                }
                used.push(clip.id);
                // A straight cut in a continuous recording can keep the decoder and its queued samples.
                if begin == first
                    && let Some(prev) = heard.follows
                {
                    if let Some(source) = self.sources.remove(&prev.id) {
                        self.sources.insert(clip.id, source);
                    }
                    // What a sequence reads ends with its clip.
                    if let Some(warp) = self.warps.remove(&prev.id)
                        && !matches!(warp.0.feed, Feed::Nest(_))
                    {
                        self.warps.insert(clip.id, warp);
                    }
                }
                let offset = (begin - from) as usize * CHANNELS;
                if let Err(e) = self.add(project, &heard, track.mix.denoise, (begin, end), &mut sound[offset..]) {
                    self.broken.insert(clip.id);
                    self.sources.remove(&clip.id);
                    self.warps.remove(&clip.id);
                    self.failure.get_or_insert(format!("{e:#}"));
                }
            }
            // Run on silence too, so the memory fades out as it would.
            let rate = self.rate;
            self.strips
                .entry(index)
                .or_insert_with(|| Strip::new(rate, track.mix))
                .run(&mut sound);
            self.levels
                .push((index, sound.iter().fold(0.0, |m, s| f32::max(m, s.abs()))));
            let duck = track.mix.duck;
            let bus = if duck > 0.0 { &mut background } else { &mut voice };
            for (sum, s) in bus.iter_mut().zip(&sound) {
                *sum += s;
            }
            if duck > 0.0 {
                let depth = ducked(duck);
                for (sum, s) in cut.iter_mut().zip(&sound) {
                    *sum += s * depth;
                }
            }
        }
        self.sources.retain(|id, _| used.contains(id));
        self.warps.retain(|id, _| used.contains(id));
        self.ducker.run(&voice, &mut background, &cut);
        let mixed = voice
            .iter()
            .zip(&background)
            .map(|(v, b)| (v + b) * self.master)
            .collect();
        self.buffers = [voice, background, cut, sound];
        mixed
    }
}

/// Loudest sample of every 10 ms, 0..=255, for drawing waveforms. `stream` is its number and how many the media has.
pub fn peaks(path: &Path, stream: (u32, u32)) -> Result<Vec<u8>> {
    const RATE: u32 = 8000;
    let mut source = Source::open(path, stream, (RATE, 100), 0, 0.0)?;
    let step = ticks_in(one_core::PEAK, RATE) as usize * CHANNELS;
    let mut peaks = Vec::new();
    let mut more = true;
    while more {
        more = source.decode()?;
        let silent = std::mem::take(&mut source.silence);
        peaks.resize(peaks.len() + silent / step, 0);
        (0..silent % step).for_each(|_| source.fifo.push_front(0.0));
        while source.fifo.len() >= step || (!more && !source.fifo.is_empty()) {
            let n = step.min(source.fifo.len());
            let loudest = source.fifo.drain(..n).fold(0.0f32, |m, s| m.max(s.abs()));
            peaks.push((loudest.min(1.0) * 255.0) as u8);
        }
    }
    Ok(peaks)
}

#[cfg(test)]
#[path = "tests/audio.rs"]
mod tests;
