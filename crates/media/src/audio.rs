use crate::dsp::{Ducker, Limiter, Strip};
use crate::{Demux, open};
use anyhow::{Context as _, Result};
use ff::{decoder, filter, frame, media::Type, software, util::channel_layout::ChannelLayout, util::format::sample};
use ffmpeg_next as ff;
use one_core::{Clip, Generated, Project, SECOND, Time, TrackKind};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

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
    rate: u32,
    /// Where the next block read must begin; samples before it are dropped, a late start is padded.
    start: Option<Time>,
    fifo: VecDeque<f32>,
}

impl Source {
    fn open(path: &Path, stream: u32, rate: u32, start: Time, denoise: bool) -> Result<Self> {
        let input = open(path)?;
        let index = input
            .streams()
            .filter(|s| s.parameters().medium() == Type::Audio)
            .nth(stream as usize)
            .context("audio stream is gone")?
            .index();
        let mut demux = Demux::new(input, index);
        let decoder = demux.context()?.decoder().audio()?;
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
            start: Some(start),
            fifo: VecDeque::new(),
        })
    }

    /// Fills the queue with one more decoded block. False at the end of the stream.
    fn decode(&mut self) -> Result<bool> {
        let mut raw = frame::Audio::empty();
        loop {
            if self.decoder.receive_frame(&mut raw).is_ok() {
                break;
            }
            if !self.demux.feed(&mut self.decoder)? {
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
                raw.rate(),
                format,
                ChannelLayout::STEREO,
                self.rate,
            )?),
        };
        let capacity = raw.samples() * self.rate as usize / raw.rate().max(1) as usize + 256;
        let mut out = frame::Audio::new(format, capacity, ChannelLayout::STEREO);
        resampler.run(&raw, &mut out)?;
        let pts = raw.timestamp().map(|t| self.demux.time(t)).or(self.start).unwrap_or(0);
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

    fn drain_filter(&mut self) -> Result<()> {
        let mut out = frame::Audio::empty();
        while let Some(graph) = &mut self.denoise
            && graph.get("out").context("filter")?.sink().frame(&mut out).is_ok()
        {
            let at = out.pts().unwrap_or(0);
            let pts = self.filtered.1.unwrap_or(0) + (at as i128 * SECOND as i128 / self.rate as i128) as Time
                - DENOISE_DELAY;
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
    /// Stereo samples of the source from sample `first` on.
    held: VecDeque<f32>,
    first: i64,
}

enum Feed {
    File(Box<Source>),
    Nest(Box<Mixer>),
}

/// Samples asked of the feed at a time.
const FEED: usize = 1024;

impl Warp {
    /// The two samples around source position `at` (in samples), mixed.
    fn sample(&mut self, inner: Option<&Project>, at: f64) -> Result<[f32; 2]> {
        let low = at as i64;
        while self.first + (self.held.len() / CHANNELS) as i64 <= low + 1 {
            let next = self.first + (self.held.len() / CHANNELS) as i64;
            match &mut self.feed {
                Feed::File(source) => self.held.extend(source.read(FEED)?),
                Feed::Nest(mixer) => {
                    let inner = inner.context("nested sequence is gone")?;
                    self.held.extend(mixer.mix(inner, next, FEED)?);
                    if let Some(failure) = mixer.take_failure() {
                        anyhow::bail!("{failure}");
                    }
                }
            }
        }
        // Positions only grow: what is behind is done with.
        let behind = ((low - self.first).max(0) as usize) * CHANNELS;
        self.held.drain(..behind);
        self.first += (behind / CHANNELS) as i64;
        let f = (at - self.first as f64) as f32;
        Ok(std::array::from_fn(|c| {
            self.held[c] + (self.held[c + CHANNELS] - self.held[c]) * f.clamp(0.0, 1.0)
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

/// Sums the audio clips of a project. Playback and export use the same mix.
pub struct Mixer {
    rate: u32,
    /// clip id -> (decoder, next output sample it will produce)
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
    /// Where the memory above stops being valid.
    next: i64,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            sources: HashMap::new(),
            warps: HashMap::new(),
            broken: HashSet::new(),
            failure: None,
            strips: HashMap::new(),
            ducker: Ducker::new(rate),
            limiter: Limiter::new(rate, 1.0),
            master: 1.0,
            next: 0,
        }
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
        if inner.is_some() || clip.ramp.is_some() {
            return self.add_warped(project, clip, inner, denoise, (begin, end), out);
        }
        if self.sources.get(&clip.id).is_none_or(|(_, next)| *next != begin) {
            let offset = (begin as i128 * SECOND as i128 / self.rate as i128) as Time - clip.start;
            // Resampled for a faster or slower clip and played at the usual rate: the pitch follows the speed.
            // shortcut: the rate is a whole number, off by up to 0.01% (700%); keep the exact ratio if a
            // long clip at an odd speed drifts audibly.
            let rate = (self.rate as u64 * 100 / clip.speed.max(1) as u64) as u32;
            self.sources.insert(
                clip.id,
                (
                    Source::open(&media.path, clip.stream, rate, clip.source_at(offset), denoise)?,
                    begin,
                ),
            );
        }
        let (source, next) = self.sources.get_mut(&clip.id).unwrap();
        for (i, sample) in source.read((end - begin) as usize)?.enumerate() {
            let n = begin + (i / CHANNELS) as i64;
            let t = (n as i128 * SECOND as i128 / self.rate as i128) as Time;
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
            let offset = (n as i128 * SECOND as i128 / rate as i128) as Time - clip.start;
            clip.source_at(offset) as f64 * rate as f64 / SECOND as f64
        };
        if self.warps.get(&clip.id).is_none_or(|(_, next)| *next != begin) {
            let first = at(begin) as i64;
            let feed = match inner {
                Some(_) => Feed::Nest(Box::new(Mixer::new(rate))),
                None => {
                    let media = project.media(clip.media).context("clip without media")?;
                    let from = (first as i128 * SECOND as i128 / rate as i128) as Time;
                    Feed::File(Box::new(Source::open(&media.path, clip.stream, rate, from, denoise)?))
                }
            };
            let warp = Warp {
                feed,
                held: VecDeque::new(),
                first,
            };
            self.warps.insert(clip.id, (warp, begin));
        }
        let (warp, next) = self.warps.get_mut(&clip.id).unwrap();
        for (i, n) in (begin..end).enumerate() {
            let t = (n as i128 * SECOND as i128 / rate as i128) as Time;
            let gain = clip.gain(t);
            for (c, sample) in warp.sample(inner, at(n))?.into_iter().enumerate() {
                out[i * CHANNELS + c] += sample * gain;
            }
        }
        *next = end;
        Ok(())
    }

    /// The first read error since the last call.
    pub fn take_failure(&mut self) -> Option<String> {
        self.failure.take()
    }

    fn sample_of(&self, t: Time) -> i64 {
        (t as i128 * self.rate as i128 / SECOND as i128) as i64
    }

    /// Interleaved stereo for output samples `from .. from + frames`.
    pub fn mix(&mut self, project: &Project, from: i64, frames: usize) -> Result<Vec<f32>> {
        let to = from + frames as i64;
        // A jump: filters and levels start over.
        if from != self.next {
            self.strips.clear();
            self.ducker = Ducker::new(self.rate);
        }
        self.next = to;
        let mut voice = vec![0.0f32; frames * CHANNELS];
        let mut background = voice.clone();
        let mut sound = voice.clone();
        let mut used = Vec::new();
        let tracks = project.tracks.iter().enumerate();
        for (index, track) in tracks.filter(|(_, t)| t.kind == TrackKind::Audio && !t.muted) {
            sound.fill(0.0);
            for clip in &track.clips {
                let (first, last) = (self.sample_of(clip.start), self.sample_of(clip.end()));
                let (begin, end) = (first.max(from), last.min(to));
                if begin >= end || !clip.audible() || self.broken.contains(&clip.id) {
                    continue;
                }
                used.push(clip.id);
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
            let bus = if track.mix.duck { &mut background } else { &mut voice };
            for (sum, s) in bus.iter_mut().zip(&sound) {
                *sum += s;
            }
        }
        self.sources.retain(|id, _| used.contains(id));
        self.warps.retain(|id, _| used.contains(id));
        self.ducker.run(&voice, &mut background);
        let mut out: Vec<f32> = voice
            .iter()
            .zip(&background)
            .map(|(v, b)| (v + b) * self.master)
            .collect();
        self.limiter.run(&mut out);
        Ok(out)
    }
}

/// Loudest sample of every 10 ms, 0..=255, for drawing waveforms.
pub fn peaks(path: &Path, stream: u32) -> Result<Vec<u8>> {
    const RATE: u32 = 8000;
    let mut source = Source::open(path, stream, RATE, 0, false)?;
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
