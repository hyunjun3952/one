use crate::dsp::{Ducker, Limiter, Strip};
use crate::{Demux, open};
use anyhow::{Context as _, Result};
use ff::{decoder, filter, frame, media::Type, software, util::channel_layout::ChannelLayout, util::format::sample};
use ffmpeg_next as ff;
use one_core::{Clip, Generated, Project, SECOND, Time, TrackKind};
use one_core::{tick_time, ticks_in};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

const CHANNELS: usize = 2;

/// One audio stream of a file as stereo f32 at a chosen rate, starting at a chosen time.
struct Source {
    demux: Demux,
    decoder: decoder::Audio,
    resampler: Option<software::resampling::Context>,
    /// Noise reduction between the resampler and the queue.
    denoise: Option<filter::Graph>,
    /// Samples handed to the filter, its clock; and the file time of the first of them.
    filtered: (i64, Option<Time>),
    /// Output samples per second of file time: the output rate, fewer for a faster clip.
    rate: u32,
    /// The output rate and the clip's speed in percent, which the resampler needs exactly.
    exact: (u32, u32),
    /// Where the next block read must begin; samples before it are dropped, a late start is padded.
    start: Option<Time>,
    /// File time of the first block and the samples handed on since, which say when the next block is due.
    clock: Option<(Time, i64)>,
    fifo: VecDeque<f32>,
}

impl Source {
    /// At a `speed` other than 100 the sound is resampled and played at `base`: the pitch follows.
    fn open(path: &Path, stream: u32, (base, speed): (u32, u32), start: Time, denoise: bool) -> Result<Self> {
        let rate = (base as u64 * 100 / speed.max(1) as u64) as u32;
        let input = open(path)?;
        let index = input
            .streams()
            .filter(|s| s.parameters().medium() == Type::Audio)
            .nth(stream as usize)
            .context("audio stream is gone")?
            .index();
        let mut demux = Demux::new(input, index);
        let decoder = demux.decoder()?.audio()?;
        if start > 0 {
            demux.seek(start)?;
        }
        Ok(Self {
            demux,
            decoder,
            resampler: None,
            denoise: denoise.then(|| noise_filter(rate)).transpose()?,
            filtered: (0, None),
            rate,
            exact: (base, speed.max(1)),
            start: Some(start),
            clock: None,
            fifo: VecDeque::new(),
        })
    }

    /// Fills the queue with one more decoded block. False at the end of the stream.
    fn decode(&mut self) -> Result<bool> {
        let mut raw = frame::Audio::empty();
        let mut errors = 0;
        loop {
            if self.decoder.receive_frame(&mut raw).is_ok() {
                break;
            }
            let fed = match self.demux.feed(&mut self.decoder) {
                Ok(fed) => fed,
                // A damaged packet in a long recording is skipped. Nothing but errors is a failure.
                Err(e) => {
                    errors += 1;
                    if errors > 50 {
                        return Err(e);
                    }
                    continue;
                }
            };
            if !fed {
                // What the filter still holds.
                if let Some(graph) = &mut self.denoise
                    && self.filtered.1.is_some()
                {
                    graph.get("in").context("filter")?.source().flush()?;
                    self.drain_filter()?;
                    self.denoise = None;
                    return Ok(true);
                }
                return Ok(false);
            }
        }
        if raw.channel_layout().is_empty() {
            raw.set_channel_layout(ChannelLayout::default(raw.channels() as i32));
        }
        let format = ff::format::Sample::F32(sample::Type::Packed);
        let resampler = match &mut self.resampler {
            Some(r) => r,
            None => self.resampler.insert(software::resampling::Context::get(
                raw.format(),
                raw.channel_layout(),
                raw.rate() * self.exact.1,
                format,
                ChannelLayout::STEREO,
                self.exact.0 * 100,
            )?),
        };
        let capacity = raw.samples() * self.rate as usize / raw.rate().max(1) as usize + 256;
        let mut out = frame::Audio::new(format, capacity, ChannelLayout::STEREO);
        // The resampler is told the clip's speed through these two rates.
        raw.set_rate(raw.rate() * self.exact.1);
        out.set_rate(self.exact.0 * 100);
        resampler.run(&raw, &mut out)?;
        let (mut out, pts) = self.realign(out, raw.timestamp().map(|t| self.demux.time(t)));
        let Some(graph) = &mut self.denoise else {
            self.queue(&out, pts);
            return Ok(true);
        };
        if out.samples() > 0 {
            self.filtered.1.get_or_insert(pts);
            out.set_rate(self.rate);
            out.set_pts(Some(self.filtered.0));
            self.filtered.0 += out.samples() as i64;
            graph.get("in").context("filter")?.source().add(&out)?;
            self.drain_filter()?;
        }
        Ok(true)
    }

    /// Keeps blocks back to back with the file's time stamps: a jump forward (sound the recorder lost) becomes
    /// silence and sound stamped before the end of the last block is dropped, so what follows plays when the
    /// file says. Returns the block and its time.
    fn realign(&mut self, block: frame::Audio, stamp: Option<Time>) -> (frame::Audio, Time) {
        let Some((first, count)) = self.clock else {
            let pts = stamp.or(self.start).unwrap_or(0);
            self.clock = Some((pts, block.samples() as i64));
            return (block, pts);
        };
        let rate = self.rate as i64;
        let due = first + tick_time(count, rate);
        let off = stamp.map_or(0, |pts| ticks_in(pts - due, rate));
        // Stamps a little off are rounding or jitter; a jump of over a minute is a broken stamp, not lost sound.
        let block = if off.abs() <= rate / 50 || off.abs() > rate * 60 {
            block
        } else {
            let width = CHANNELS * 4;
            let samples = (block.samples() as i64 + off).max(0) as usize;
            let mut out = frame::Audio::new(block.format(), samples.max(1), ChannelLayout::STEREO);
            out.set_rate(block.rate());
            let (from, to) = (
                &block.data(0)[..block.samples() * width],
                &mut out.data_mut(0)[..samples * width],
            );
            if off > 0 {
                let (silence, rest) = to.split_at_mut(off as usize * width);
                silence.fill(0);
                rest.copy_from_slice(from);
            } else {
                to.copy_from_slice(&from[from.len() - samples * width..]);
            }
            out.set_samples(samples);
            out
        };
        self.clock = Some((first, count + block.samples() as i64));
        (block, due)
    }

    fn drain_filter(&mut self) -> Result<()> {
        let mut out = frame::Audio::empty();
        while let Some(graph) = &mut self.denoise
            && graph.get("out").context("filter")?.sink().frame(&mut out).is_ok()
        {
            let at = out.pts().unwrap_or(0);
            let pts = self.filtered.1.unwrap_or(0) + tick_time(at, self.rate) - DENOISE_DELAY;
            self.queue(&out, pts);
        }
        Ok(())
    }

    /// Appends a block of packed stereo that begins at file time `pts`, honouring the start position.
    fn queue(&mut self, block: &frame::Audio, pts: Time) {
        let bytes = &block.data(0)[..block.samples() * CHANNELS * 4];
        let mut samples = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b));
        if let Some(start) = self.start {
            let offset = (pts - start) as i128 * self.rate as i128 / SECOND as i128;
            if offset < 0 {
                let skip = (-offset) as usize * CHANNELS;
                if skip >= block.samples() * CHANNELS {
                    return; // entirely before the start, keep looking
                }
                samples.nth(skip - 1);
            } else {
                self.fifo.extend(std::iter::repeat_n(
                    0.0,
                    (offset as usize).min(self.rate as usize * 3600) * CHANNELS,
                ));
            }
            self.start = None;
        }
        self.fifo.extend(samples);
    }

    /// Exactly `frames` stereo frames, silence after the end.
    fn read(&mut self, frames: usize) -> Result<std::collections::vec_deque::Drain<'_, f32>> {
        let wanted = frames * CHANNELS;
        while self.fifo.len() < wanted && self.decode()? {}
        if self.fifo.len() < wanted {
            self.fifo.resize(wanted, 0.0);
        }
        Ok(self.fifo.drain(..wanted))
    }
}

/// Sound read at a speed that changes, or from a nested sequence: samples are picked from their source
/// by position, in between the two nearest.
struct Warp {
    feed: Feed,
    /// The clip plays in reverse: the positions asked for only go down.
    backwards: bool,
    /// Stereo samples of the source from sample `first` on.
    held: VecDeque<f32>,
    first: i64,
}

enum Feed {
    File(Box<Source>),
    /// A file read backwards, opened anew for every block: path, stream, rate and noise reduction.
    Reread(PathBuf, u32, u32, bool),
    Nest(Box<Mixer>),
}

/// Samples asked of the feed at a time.
const FEED: usize = 1024;
/// Samples kept when reading backwards, and those decoded ahead of them so that a decoder starts cleanly.
const BLOCK: i64 = 1 << 16;
const LEAD: i64 = 4800;

impl Warp {
    /// The two samples around source position `at` (in samples), mixed.
    fn sample(&mut self, inner: Option<&Project>, at: f64) -> Result<[f32; 2]> {
        let low = at as i64;
        // Reading backwards: fetch the block that ends here.
        let reread = matches!(self.feed, Feed::Reread(..)) || matches!(self.feed, Feed::Nest(_)) && self.backwards;
        if reread && (low < self.first || self.first + (self.held.len() / CHANNELS) as i64 <= low + 1) {
            self.first = (low + 2 - BLOCK).max(0);
            self.held.clear();
            let lead = self.first.min(LEAD);
            let (from, frames) = (self.first - lead, (BLOCK + lead) as usize);
            match &mut self.feed {
                Feed::Reread(path, stream, rate, denoise) => {
                    let start = tick_time(from, *rate);
                    let mut source = Source::open(path, *stream, (*rate, 100), start, *denoise)?;
                    self.held.extend(source.read(frames)?.skip(lead as usize * CHANNELS));
                }
                Feed::Nest(mixer) => {
                    let inner = inner.context("nested sequence is gone")?;
                    let mixed = mixer.whole(inner, from, frames)?;
                    self.held.extend(&mixed[lead as usize * CHANNELS..]);
                }
                Feed::File(_) => unreachable!("a file read forwards keeps its place"),
            }
        }
        while self.first + (self.held.len() / CHANNELS) as i64 <= low + 1 {
            let next = self.first + (self.held.len() / CHANNELS) as i64;
            match &mut self.feed {
                Feed::File(source) => self.held.extend(source.read(FEED)?),
                Feed::Reread(..) => unreachable!("fetched above"),
                Feed::Nest(mixer) => {
                    let inner = inner.context("nested sequence is gone")?;
                    self.held.extend(mixer.whole(inner, next, FEED)?);
                }
            }
        }
        // Going forwards, what is behind is done with.
        let behind = if reread {
            0
        } else {
            (low - self.first).max(0) as usize * CHANNELS
        };
        self.held.drain(..behind);
        self.first += (behind / CHANNELS) as i64;
        let near = (low - self.first).max(0) as usize * CHANNELS;
        let f = (at - low as f64) as f32;
        Ok(std::array::from_fn(|c| {
            let here = self.held[near + c];
            here + (self.held[near + c + CHANNELS] - here) * f.clamp(0.0, 1.0)
        }))
    }
}

/// afftdn hands its input back this much late, under unchanged time stamps.
const DENOISE_DELAY: Time = SECOND / 40;

fn noise_filter(rate: u32) -> Result<filter::Graph> {
    let mut graph = filter::Graph::new();
    let input = format!("sample_rate={rate}:sample_fmt=flt:channel_layout=stereo:time_base=1/{rate}");
    graph.add(&filter::find("abuffer").context("abuffer")?, "in", &input)?;
    graph.add(&filter::find("abuffersink").context("abuffersink")?, "out", "")?;
    graph
        .output("in", 0)?
        .input("out", 0)?
        .parse("afftdn=nr=20:nf=-35,aformat=sample_fmts=flt:channel_layouts=stereo")?;
    graph.validate()?;
    Ok(graph)
}

/// The key of the whole mix among `Mixer::levels`; the others are track indices.
pub const MASTER: usize = usize::MAX;

/// Sums the audio clips of a project. Playback and export use the same mix.
pub struct Mixer {
    rate: u32,
    /// Stores each clip's decoder and next output sample index by clip ID.
    sources: HashMap<u32, (Source, i64)>,
    /// The same for clips whose speed changes and for nested sequences.
    warps: HashMap<u32, (Warp, i64)>,
    /// Clips whose file could not be read. They stay silent instead of stopping everything.
    broken: HashSet<u32>,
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
    /// Voice, background and one track, kept from block to block so that each block does not ask for memory.
    buffers: [Vec<f32>; 3],
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            buffers: Default::default(),
            rate,
            sources: HashMap::new(),
            warps: HashMap::new(),
            broken: HashSet::new(),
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
        clip: &Clip,
        denoise: bool,
        (begin, end): (i64, i64),
        out: &mut [f32],
    ) -> Result<()> {
        let media = project.media(clip.media).context("clip without media")?;
        let inner = match &media.generated {
            Some(Generated::Sequence(inner)) => Some(inner.as_ref()),
            // Titles and adjustments have no sound.
            Some(_) => return Ok(()),
            None => None,
        };
        if inner.is_some() || clip.ramp.is_some() || clip.speed < 0 {
            return self.add_warped(project, clip, inner, denoise, (begin, end), out);
        }
        if self.sources.get(&clip.id).is_none_or(|(_, next)| *next != begin) {
            let offset = tick_time(begin, self.rate) - clip.start;
            // Resampled for a faster or slower clip and played at the usual rate: the pitch follows the speed.
            self.sources.insert(
                clip.id,
                (
                    Source::open(
                        &media.path,
                        clip.stream,
                        (self.rate, clip.speed as u32),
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
            out[i] += sample * clip.gain(t);
        }
        *next = end;
        Ok(())
    }

    fn add_warped(
        &mut self,
        project: &Project,
        clip: &Clip,
        inner: Option<&Project>,
        denoise: bool,
        (begin, end): (i64, i64),
        out: &mut [f32],
    ) -> Result<()> {
        let rate = self.rate;
        // Where output sample `n` comes from, in samples of the source at the output rate.
        let at = |n: i64| {
            let offset = tick_time(n, rate) - clip.start;
            clip.source_at(offset) as f64 * rate as f64 / SECOND as f64
        };
        if self.warps.get(&clip.id).is_none_or(|(_, next)| *next != begin) {
            let first = at(begin) as i64;
            let feed = match inner {
                // No ceiling inside: the limiter of the mix outside sees the sum, as if nothing were nested.
                Some(_) => {
                    let source = |sample| {
                        let offset = (tick_time(sample, rate) - clip.start).clamp(0, clip.duration);
                        clip.source_at(offset)
                    };
                    let first = self.source_window.0.max(self.sample_of(clip.start));
                    let last = self.source_window.1.min(self.sample_of(clip.end()));
                    let a = source(first);
                    let b = source(last);
                    let mut mixer = Mixer::with_master(rate, 1.0, f32::MAX);
                    mixer.source_window = (self.sample_of(a.min(b)), self.sample_of(a.max(b)));
                    Feed::Nest(Box::new(mixer))
                }
                None => {
                    let media = project.media(clip.media).context("clip without media")?;
                    if clip.speed < 0 {
                        Feed::Reread(media.path.clone(), clip.stream, rate, denoise)
                    } else {
                        let from = tick_time(first, rate);
                        let source = Source::open(&media.path, clip.stream, (rate, 100), from, denoise)?;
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
            self.warps.insert(clip.id, (warp, begin));
        }
        let (warp, next) = self.warps.get_mut(&clip.id).unwrap();
        for (i, n) in (begin..end).enumerate() {
            let t = tick_time(n, rate);
            let gain = clip.gain(t);
            for (c, sample) in warp.sample(inner, at(n))?.into_iter().enumerate() {
                out[i * CHANNELS + c] += sample * gain;
            }
        }
        *next = end;
        Ok(())
    }

    /// The first read error since the last call.
    /// `mix` that fails on what it could not read, for who must not leave anything out.
    pub(crate) fn whole(&mut self, project: &Project, from: i64, frames: usize) -> Result<Vec<f32>> {
        let mixed = self.mix(project, from, frames)?;
        if let Some(failure) = self.take_failure() {
            anyhow::bail!("{failure}");
        }
        Ok(mixed)
    }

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
        let [mut voice, mut background, mut sound] = std::mem::take(&mut self.buffers);
        for buffer in [&mut voice, &mut background, &mut sound] {
            buffer.clear();
            buffer.resize(frames * CHANNELS, 0.0);
        }
        let mut used = Vec::new();
        self.levels.clear();
        // The clips near the block, a sample's rounding either way: a long film has many more.
        let (near_from, near_to) = (tick_time(from - 2, self.rate), tick_time(to + 2, self.rate));
        let tracks = project.tracks.iter().enumerate();
        let solo = project.tracks.iter().any(|t| t.kind == TrackKind::Audio && t.solo);
        for (index, track) in tracks.filter(|(_, t)| t.kind == TrackKind::Audio && !t.muted && (t.solo || !solo)) {
            sound.fill(0.0);
            for clip in track.between(near_from, near_to) {
                let (first, last) = (self.sample_of(clip.start), self.sample_of(clip.end()));
                let begin = first.max(from).max(self.source_window.0);
                let end = last.min(to).min(self.source_window.1);
                if begin >= end || !clip.audible() || self.broken.contains(&clip.id) {
                    continue;
                }
                used.push(clip.id);
                // A straight cut in a continuous recording can keep the decoder and its queued samples.
                if begin == first
                    && clip.speed == 100
                    && clip.ramp.is_none()
                    && let Some(prev) = track.clip_at(clip.start - 1)
                    && prev.end() == clip.start
                    && prev.media == clip.media
                    && prev.stream == clip.stream
                    && prev.speed == 100
                    && prev.ramp.is_none()
                    && prev.source_at(prev.duration) == clip.source_in
                    && let Some(source) = self.sources.remove(&prev.id)
                {
                    self.sources.insert(clip.id, source);
                }
                let offset = (begin - from) as usize * CHANNELS;
                if let Err(e) = self.add(project, clip, track.mix.denoise, (begin, end), &mut sound[offset..]) {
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
            let bus = if track.mix.duck { &mut background } else { &mut voice };
            for (sum, s) in bus.iter_mut().zip(&sound) {
                *sum += s;
            }
        }
        self.sources.retain(|id, _| used.contains(id));
        self.warps.retain(|id, _| used.contains(id));
        self.ducker.run(&voice, &mut background);
        let mixed = voice
            .iter()
            .zip(&background)
            .map(|(v, b)| (v + b) * self.master)
            .collect();
        self.buffers = [voice, background, sound];
        mixed
    }
}

/// Loudest sample of every 10 ms, 0..=255, for drawing waveforms.
pub fn peaks(path: &Path, stream: u32) -> Result<Vec<u8>> {
    const RATE: u32 = 8000;
    let mut source = Source::open(path, stream, (RATE, 100), 0, false)?;
    let step = (RATE / 100) as usize * CHANNELS;
    let mut peaks = Vec::new();
    let mut more = true;
    while more {
        more = source.decode()?;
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
