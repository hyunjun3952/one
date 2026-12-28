//! Sound read at a speed that changes, backwards, or from a nested sequence.
use super::{CHANNELS, Mixer, Source};
use anyhow::{Context as _, Result};
use ff::{filter, frame, util::channel_layout::ChannelLayout, util::format::sample};
use ffmpeg_next as ff;
use one_core::{Project, tick_time};
use std::collections::VecDeque;
use std::path::PathBuf;

/// Sound read at a speed that changes, or from a nested sequence: samples are picked from their source
/// by position, in between the two nearest.
pub(super) struct Warp {
    pub(super) feed: Feed,
    /// The clip plays in reverse: the positions asked for only go down.
    pub(super) backwards: bool,
    /// Stereo samples of the source from sample `first` on.
    pub(super) held: VecDeque<f32>,
    pub(super) first: i64,
}

pub(super) enum Feed {
    File(Box<Source>),
    /// A file read backwards, opened anew for every block: path, stream and how many there are, rate and noise reduction.
    Reread(PathBuf, (u32, u32), u32, bool),
    Nest(Box<Mixer>),
}

/// Samples asked of the feed at a time.
pub(super) const FEED: usize = 1024;
/// Samples kept when reading backwards, and those decoded ahead of them so that a decoder starts cleanly.
pub(super) const BLOCK: i64 = 1 << 16;
pub(super) const LEAD: i64 = 4800;
/// Samples over which one block read backwards fades into the next. Each is decoded and resampled on its own, so they
/// can be a fraction of a sample apart, or half a millisecond where the file rounds its times.
const FADE: i64 = 480;

impl Warp {
    /// The two samples around source position `at` (in samples), mixed.
    pub(super) fn sample(&mut self, inner: Option<&Project>, at: f64) -> Result<[f32; 2]> {
        let low = at as i64;
        // Reading backwards: fetch the block that ends here.
        let reread = matches!(self.feed, Feed::Reread(..)) || matches!(self.feed, Feed::Nest(_)) && self.backwards;
        let last = self.first + (self.held.len() / CHANNELS) as i64;
        if reread && (low < self.first || self.first > 0 && low < self.first + FADE || last <= low + 1) {
            let shared = if last > low + 1 {
                (low + 2 - self.first).max(0)
            } else {
                0
            };
            let before: Vec<f32> = self.held.drain(..shared as usize * CHANNELS).collect();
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
                    let mixed = mixer.mix(inner, from, frames)?;
                    self.held.extend(&mixed[lead as usize * CHANNELS..]);
                }
                Feed::File(_) => unreachable!("a file read forwards keeps its place"),
            }
            let from = (low + 2 - shared - self.first) as usize * CHANNELS;
            for (i, (new, old)) in self.held.range_mut(from..).zip(before).enumerate() {
                *new += (old - *new) * (i / CHANNELS + 1) as f32 / shared as f32;
            }
        }
        while self.first + (self.held.len() / CHANNELS) as i64 <= low + 1 {
            let next = self.first + (self.held.len() / CHANNELS) as i64;
            match &mut self.feed {
                Feed::File(source) => self.held.extend(source.read(FEED)?),
                Feed::Reread(..) => unreachable!("fetched above"),
                Feed::Nest(mixer) => {
                    let inner = inner.context("nested sequence is gone")?;
                    self.held.extend(mixer.mix(inner, next, FEED)?);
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

/// Hands the samples of a `Warp` on one after the other, faster or slower at their own pitch.
pub(super) struct Pace {
    graph: filter::Graph,
    rate: u32,
    /// The next source sample to hand in, and how many were.
    next: i64,
    fed: i64,
    ready: VecDeque<f32>,
}

impl Pace {
    /// At `speed`, like `Clip::speed`, backwards when negative, from source sample `next`.
    pub(super) fn new(rate: u32, speed: i32, next: i64) -> Result<Self> {
        let tempo = f64::from(speed.abs()) / f64::from(one_core::NORMAL);
        // One atempo goes down to half the speed, and beyond double it leaves sound out instead of blending it.
        let stages = tempo.log2().abs().ceil() as usize;
        let stage = format!("atempo={}", tempo.powf(1.0 / stages as f64));
        let input = format!("sample_rate={rate}:sample_fmt=flt:channel_layout=stereo:time_base=1/{rate}");
        let graph = crate::filter_graph(["abuffer", "abuffersink"], &input, &vec![stage; stages].join(","))?;
        Ok(Self {
            graph,
            rate,
            next,
            fed: 0,
            ready: VecDeque::new(),
        })
    }

    pub(super) fn sample(&mut self, warp: &mut Warp, inner: Option<&Project>) -> Result<[f32; 2]> {
        while self.ready.len() < CHANNELS {
            let format = ff::format::Sample::F32(sample::Type::Packed);
            let mut block = frame::Audio::new(format, FEED, ChannelLayout::STEREO);
            block.set_rate(self.rate);
            block.set_pts(Some(self.fed));
            for to in block.data_mut(0)[..FEED * CHANNELS * 4]
                .as_chunks_mut::<{ CHANNELS * 4 }>()
                .0
            {
                let [left, right] = warp.sample(inner, self.next.max(0) as f64)?.map(f32::to_ne_bytes);
                to[..4].copy_from_slice(&left);
                to[4..].copy_from_slice(&right);
                self.next += if warp.backwards { -1 } else { 1 };
            }
            self.fed += FEED as i64;
            self.graph.get("in").context("filter")?.source().add(&block)?;
            let mut out = frame::Audio::empty();
            while self.graph.get("out").context("filter")?.sink().frame(&mut out).is_ok() {
                let bytes = &out.data(0)[..out.samples() * CHANNELS * 4];
                self.ready
                    .extend(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b)));
            }
        }
        Ok(std::array::from_fn(|_| self.ready.pop_front().unwrap_or_default()))
    }
}
