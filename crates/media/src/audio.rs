use crate::{Demux, open};
use anyhow::{Context as _, Result};
use ff::{decoder, frame, media::Type, software, util::channel_layout::ChannelLayout, util::format::sample};
use ffmpeg_next as ff;
use one_core::{Clip, Project, SECOND, Time, TrackKind};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

const CHANNELS: usize = 2;

/// One audio stream of a file as stereo f32 at a chosen rate, starting at a chosen time.
struct Source {
    demux: Demux,
    decoder: decoder::Audio,
    resampler: Option<software::resampling::Context>,
    rate: u32,
    /// Where the next block read must begin; samples before it are dropped, a late start is padded.
    start: Option<Time>,
    fifo: VecDeque<f32>,
}

impl Source {
    fn open(path: &Path, stream: u32, rate: u32, start: Time) -> Result<Self> {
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
        let bytes = &out.data(0)[..out.samples() * CHANNELS * 4];
        let mut samples = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b));
        if let Some(start) = self.start {
            let pts = raw.timestamp().map_or(start, |t| self.demux.time(t));
            let offset = (pts - start) as i128 * self.rate as i128 / SECOND as i128;
            if offset < 0 {
                let skip = (-offset) as usize * CHANNELS;
                if skip >= out.samples() * CHANNELS {
                    return Ok(true); // entirely before the start, keep looking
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
        Ok(true)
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

/// Sums the audio clips of a project. Playback and export use the same mix.
pub struct Mixer {
    rate: u32,
    /// clip id -> (decoder, next output sample it will produce)
    sources: HashMap<u32, (Source, i64)>,
    /// Clips whose file could not be read. They stay silent instead of stopping everything.
    broken: HashSet<u32>,
    failure: Option<String>,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            sources: HashMap::new(),
            broken: HashSet::new(),
            failure: None,
        }
    }

    /// Adds output samples `begin .. end` of one clip.
    fn add(&mut self, project: &Project, clip: &Clip, begin: i64, end: i64, out: &mut [f32]) -> Result<()> {
        if self.sources.get(&clip.id).is_none_or(|(_, next)| *next != begin) {
            let media = project.media(clip.media).context("clip without media")?;
            let at = (begin as i128 * SECOND as i128 / self.rate as i128) as Time - clip.start + clip.source_in;
            self.sources
                .insert(clip.id, (Source::open(&media.path, clip.stream, self.rate, at)?, begin));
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
        let mut out = vec![0.0f32; frames * CHANNELS];
        let mut used = Vec::new();
        let tracks = project.tracks.iter().filter(|t| t.kind == TrackKind::Audio && !t.muted);
        for clip in tracks.flat_map(|t| &t.clips) {
            let (first, last) = (self.sample_of(clip.start), self.sample_of(clip.end()));
            let (begin, end) = (first.max(from), last.min(to));
            if begin >= end {
                continue;
            }
            if self.broken.contains(&clip.id) {
                continue;
            }
            used.push(clip.id);
            let offset = (begin - from) as usize * CHANNELS;
            if let Err(e) = self.add(project, clip, begin, end, &mut out[offset..]) {
                self.broken.insert(clip.id);
                self.sources.remove(&clip.id);
                self.failure.get_or_insert(format!("{e:#}"));
            }
        }
        self.sources.retain(|id, _| used.contains(id));
        for sample in &mut out {
            *sample = sample.clamp(-1.0, 1.0);
        }
        Ok(out)
    }
}

/// Loudest sample of every 10 ms, 0..=255, for drawing waveforms.
pub fn peaks(path: &Path, stream: u32) -> Result<Vec<u8>> {
    const RATE: u32 = 8000;
    let mut source = Source::open(path, stream, RATE, 0)?;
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
