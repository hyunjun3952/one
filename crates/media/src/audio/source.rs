//! One audio stream of a file, resampled, and cleaned of noise when asked.
use super::CHANNELS;
use crate::audio_streams;
use crate::demux::{DAMAGED, Demux, open};
use crate::pool::leave_some;
use anyhow::{Context as _, Result, ensure};
use ff::{decoder, filter, frame, software, util::channel_layout::ChannelLayout, util::format::sample};
use ffmpeg_next as ff;
use one_core::{SECOND, Time, tick_time, ticks_in};
use std::collections::VecDeque;
use std::path::Path;

/// How far ahead of where it is wanted compressed sound is decoded: a packet builds on those before it (Opus asks for
/// 80 ms, a low-rate MP3 for up to 150 ms) and comes out silent or wrong without them.
const PREROLL: Time = SECOND / 5;

/// The samples a second that sound may have. Telephones use 8000, and DSD of the highest rate comes out as 2.8 million.
const RATES: std::ops::RangeInclusive<u32> = 1_000..=5_000_000;

/// The most samples one block may become: 23 minutes at 48000 a second. Raw sound says itself how long its blocks are, and
/// 2 MB of a low rate became 1.5 GB.
const LONGEST: usize = 1 << 26;

/// One audio stream of a file as stereo f32 at a chosen rate, starting at a chosen time.
pub(super) struct Source {
    pub(super) demux: Demux,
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
    pub(super) clock: Option<(Time, i64)>,
    /// The stamp the next block has if the last one was right.
    expected: Option<Time>,
    /// A block and its stamp, kept back until the long silence before it has been handed on.
    waiting: Option<(frame::Audio, Option<Time>)>,
    /// Samples of silence before those in the queue. Only counted: an hour of them takes gigabytes at a low speed.
    pub(super) silence: usize,
    /// Samples of silence put in where stamps jumped forward.
    pub(super) filled: i64,
    pub(super) fifo: VecDeque<f32>,
}

impl Source {
    /// Stream number `stream` of the `count` its media has. At a `speed` other than 100 percent the sound is resampled and
    /// played at `base`: the pitch follows.
    pub(super) fn open(
        path: &Path,
        (stream, count): (u32, u32),
        (base, speed): (u32, u32),
        start: Time,
        denoise: f32,
    ) -> Result<Self> {
        let rate = (base as u64 * 100 / speed.max(1) as u64) as u32;
        let input = open(path)?;
        // Projects of earlier versions also count the streams without a decoder.
        let every = audio_streams(&input, true);
        let streams = if every.len() == count as usize {
            every
        } else {
            audio_streams(&input, false)
        };
        let index = *streams.get(stream as usize).context("audio stream is gone")?;
        let mut demux = Demux::new(input, index);
        let decoder = demux.decoder()?.audio()?;
        if start > PREROLL {
            demux.seek(start - PREROLL)?;
        }
        Ok(Self {
            demux,
            decoder,
            resampler: None,
            denoise: (denoise > 0.0).then(|| noise_filter(rate, denoise)).transpose()?,
            filtered: (0, None),
            rate,
            exact: (base, speed.max(1)),
            start: Some(start),
            clock: None,
            expected: None,
            waiting: None,
            silence: 0,
            filled: 0,
            fifo: VecDeque::new(),
        })
    }

    /// Fills the queue with one more decoded block. False at the end of the stream.
    pub(super) fn decode(&mut self) -> Result<bool> {
        if let Some((block, stamp)) = self.waiting.take() {
            self.hand_on(block, stamp)?;
            return Ok(true);
        }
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
                    if errors > DAMAGED {
                        return Err(e);
                    }
                    continue;
                }
            };
            if !fed {
                // What the resampler still holds, a fraction of a millisecond.
                if let Some(mut resampler) = self.resampler.take() {
                    let format = ff::format::Sample::F32(sample::Type::Packed);
                    let mut out = frame::Audio::new(format, self.rate as usize / 10, ChannelLayout::STEREO);
                    resampler.flush(&mut out)?;
                    self.hand_on(out, None)?;
                    return Ok(true);
                }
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
        // At a few samples a second one block would become gigabytes, and too many overflow with the clip's speed.
        ensure!(RATES.contains(&raw.rate()), "읽을 수 없는 샘플레이트: {}Hz", raw.rate());
        if raw.channel_layout().is_empty() {
            raw.set_channel_layout(ChannelLayout::default(raw.channels() as i32));
        }
        let format = ff::format::Sample::F32(sample::Type::Packed);
        let input = software::resampling::context::Definition {
            format: raw.format(),
            channel_layout: raw.channel_layout(),
            rate: raw.rate() * self.exact.1,
        };
        // A broadcast may change its channels or rate on the way.
        let resampler = match &mut self.resampler {
            Some(r) if *r.input() == input => r,
            resampler => resampler.insert(software::resampling::Context::get(
                input.format,
                input.channel_layout,
                input.rate,
                format,
                ChannelLayout::STEREO,
                self.exact.0 * 100,
            )?),
        };
        let capacity = raw.samples() * self.rate as usize / raw.rate().max(1) as usize + 256;
        ensure!(capacity <= LONGEST, "소리 한 덩어리가 너무 깁니다");
        // Here and in the queue.
        leave_some(capacity * CHANNELS * 4 * 2)?;
        let mut out = frame::Audio::new(format, capacity, ChannelLayout::STEREO);
        // The resampler is told the clip's speed through these two rates.
        raw.set_rate(input.rate);
        out.set_rate(self.exact.0 * 100);
        resampler.run(&raw, &mut out)?;
        self.hand_on(out, raw.timestamp().map(|t| self.demux.time(t)))?;
        Ok(true)
    }

    /// Puts a resampled block stamped `stamp` in the queue, through the noise filter if there is one.
    fn hand_on(&mut self, mut block: frame::Audio, stamp: Option<Time>) -> Result<()> {
        // A damaged file of floats can hold what is no number. One would stay in every filter after it, and the
        // encoders refuse it. The bound is far above any sound, and what is summed stays a number.
        for bytes in block.data_mut(0).as_chunks_mut::<4>().0 {
            let loud = f32::from_ne_bytes(*bytes).abs();
            if loud.is_nan() || loud > 1e6 {
                *bytes = [0; 4];
            }
        }
        let (mut out, pts) = self.realign(block, stamp);
        let Some(graph) = &mut self.denoise else {
            self.queue(&out, pts);
            return Ok(());
        };
        if out.samples() > 0 {
            self.filtered.1.get_or_insert(pts);
            out.set_rate(self.rate);
            out.set_pts(Some(self.filtered.0));
            self.filtered.0 += out.samples() as i64;
            graph.get("in").context("filter")?.source().add(&out)?;
            self.drain_filter()?;
        }
        Ok(())
    }

    /// Keeps blocks back to back with the file's time stamps: a jump forward (sound the recorder lost) becomes
    /// silence and sound stamped before the end of the last block is dropped, so what follows plays when the
    /// file says. Returns the block and its time, or a second of a long silence while the block waits.
    pub(super) fn realign(&mut self, block: frame::Audio, stamp: Option<Time>) -> (frame::Audio, Time) {
        let expected = self.expected;
        self.expected = stamp.map(|t| t + tick_time(block.samples() as i64, self.rate));
        let Some((first, count)) = self.clock else {
            let pts = stamp.or(self.start).unwrap_or(0);
            self.clock = Some((pts, block.samples() as i64));
            return (block, pts);
        };
        let rate = self.rate as i64;
        let due = first + tick_time(count, rate);
        let off = stamp.map_or(0, |pts| ticks_in(pts - due, rate));
        // Each jump costs a file a few bytes: with no end to them, 4 KB became months of silence.
        let off = if self.filled + off > rate * 86_400 * 7 { 0 } else { off };
        // Two blocks in a row that agree on a long jump: the recorder paused. More than a day is no pause.
        let paused = (rate * 60..rate * 86_400).contains(&off)
            && stamp.zip(expected).is_some_and(|(a, b)| (a - b).abs() <= SECOND / 50);
        // Stamps a little off are rounding or jitter; one alone that jumps over a minute is broken.
        let block = if paused {
            let mut silence = frame::Audio::new(block.format(), rate as usize, ChannelLayout::STEREO);
            silence.set_rate(block.rate());
            silence.data_mut(0).fill(0);
            self.filled += rate;
            self.expected = stamp;
            self.waiting = Some((block, stamp));
            silence
        } else if off.abs() <= rate / 50 || off.abs() > rate * 60 {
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
                self.filled += off;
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
                self.silence = (offset as usize).min(self.rate as usize * 3600) * CHANNELS;
            }
            self.start = None;
        }
        self.fifo.extend(samples);
    }

    /// Exactly `frames` stereo frames, silence after the end.
    pub(super) fn read(&mut self, frames: usize) -> Result<std::collections::vec_deque::Drain<'_, f32>> {
        let wanted = frames * CHANNELS;
        while self.silence + self.fifo.len() < wanted && self.decode()? {}
        let silent = self.silence.min(wanted);
        self.silence -= silent;
        (0..silent).for_each(|_| self.fifo.push_front(0.0));
        if self.fifo.len() < wanted {
            self.fifo.resize(wanted, 0.0);
        }
        Ok(self.fifo.drain(..wanted))
    }
}

/// afftdn hands its input back this much late, under unchanged time stamps.
pub(super) const DENOISE_DELAY: Time = SECOND / 40;

/// Takes 20 dB off the noise at the `strength` 1.
pub(super) fn noise_filter(rate: u32, strength: f32) -> Result<filter::Graph> {
    let input = format!("sample_rate={rate}:sample_fmt=flt:channel_layout=stereo:time_base=1/{rate}");
    // The least the filter takes is 0.01.
    let reduction = (20.0 * strength).max(0.01);
    let chain = format!("afftdn=nr={reduction}:nf=-35,aformat=sample_fmts=flt:channel_layouts=stereo");
    crate::filter_graph(["abuffer", "abuffersink"], &input, &chain)
}
