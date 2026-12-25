//! Sound read at a speed that changes, backwards, or from a nested sequence.
use super::{CHANNELS, Mixer, Source};
use anyhow::{Context as _, Result};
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

impl Warp {
    /// The two samples around source position `at` (in samples), mixed.
    pub(super) fn sample(&mut self, inner: Option<&Project>, at: f64) -> Result<[f32; 2]> {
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
