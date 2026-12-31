mod deinterlace;
mod gpu;
mod still;

use crate::compose::{Scaler, cores};
use crate::demux::alone;
use crate::pool::{Pool, in_step, is_top_down, make_room};
use crate::{Demux, hdr, is_picture, open, picture_stream, shrunk, square_width, squared, upright};
use anyhow::{Context as _, Result, bail, ensure};
use deinterlace::{keep_one_field, own};
use ff::{codec, color, decoder, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use gpu::{cuda, download, only_cuda};
pub(crate) use gpu::{cuda_refused, share_cuda};
use one_core::{SECOND, Time, to_seconds};
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
pub use still::set_picture_max;
use still::still_frame;

/// How Y'CbCr values stand for light.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Colour {
    /// BT.709 rather than BT.601.
    pub bt709: bool,
    pub full_range: bool,
}

impl Colour {
    /// What is taken of a picture `height` tall that says nothing about itself.
    pub fn usual(height: u32) -> Self {
        Self {
            bt709: height >= 720,
            full_range: false,
        }
    }
}

/// A decoded picture in NV12.
pub struct Frame {
    pub pts: Time,
    pub nv12: frame::Video,
    pub colour: Colour,
    /// Quarter turns clockwise needed to show it upright.
    pub turn: u8,
    /// Opacity of every pixel, `width` bytes a row. None is opaque.
    pub alpha: Option<Arc<Vec<u8>>>,
}

impl Frame {
    /// The width and height of the decoded picture, before `turn`.
    pub fn size(&self) -> (u32, u32) {
        (self.nv12.width(), self.nv12.height())
    }

    /// The bytes of a plane, 0 for Y and 1 for UV, and how many there are from one row to the next.
    pub fn plane(&self, plane: usize) -> (&[u8], usize) {
        (self.nv12.data(plane), self.nv12.stride(plane))
    }
}

/// Where a `src` picture goes inside a `dst` canvas keeping its shape: (x, y, width, height), all even.
pub fn fit(src: (u32, u32), dst: (u32, u32)) -> (u32, u32, u32, u32) {
    let scale = (dst.0 as f64 / src.0 as f64).min(dst.1 as f64 / src.1 as f64);
    let even = |v: f64, max: u32| ((v.round() as u32) & !1).clamp(2, max & !1);
    let (w, h) = (even(src.0 as f64 * scale, dst.0), even(src.1 as f64 * scale, dst.1));
    (((dst.0 - w) / 2) & !1, ((dst.1 - h) / 2) & !1, w, h)
}

/// Decodes one video file and answers "which picture shows at time t".
/// Preview and export both read through this, so they pick the same frames.
pub struct Cursor {
    source: Source,
    maker: Maker,
    pub hardware: bool,
    /// What comes after `next`, if it was decoded while a picture was made ready.
    early: Option<Result<Option<Picture>>>,
    current: Option<Picture>,
    next: Option<Picture>,
    /// `current` is the right answer from here up to `next`.
    from: Time,
    /// The pictures just before `current`, oldest first: the one shown last, and while reading backwards as many as
    /// there is room for, where each step would otherwise decode from a keyframe again.
    behind: VecDeque<Arc<Frame>>,
    /// Held while reading backwards.
    backwards: Option<Backwards>,
    /// Where the last seek started reading and the time it was for: a seek to any time between starts there too.
    landed: Option<(Time, Time)>,
    pub seeks: u32,
    /// Nothing was read yet: the file is at its start.
    fresh: bool,
}

/// The half of a `Cursor` that decodes.
struct Source {
    demux: Demux,
    decoder: decoder::Video,
    hardware: bool,
    picture: bool,
    turn: u8,
    /// The packet time of the next picture since the last seek, in a file that says only when pictures are decoded.
    due: Option<Time>,
}

/// The half of a `Cursor` that makes a `Frame` of what was decoded.
struct Maker {
    hardware: bool,
    turn: u8,
    /// The stored picture is mirrored left to right before it is turned.
    mirrored: bool,
    scaler: Option<Scaler>,
    /// Reads the opacity out of footage that has one.
    alpha_scaler: Option<Scaler>,
    downloads: Option<Pool>,
    /// The width the file says it stores, and that width with square pixels.
    wide: (u32, u32),
}

/// Threads that never end, for NVDEC: apart from those that change pixels, as these mostly wait for the GPU.
/// They make every decoder, since NVIDIA's driver (610.88) keeps two handles of each thread that made one, even after
/// the thread ends. FFmpeg's own threads would end with the decoder, so it gets none.
static WAITING: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .thread_name(|i| format!("nvdec {i}"))
        .build()
        .expect("threads")
});

/// The most pixels a side that any NVDEC decodes. Asked for more, the driver takes gigabytes before it refuses.
const NVDEC_MAX: u32 = 8192;

/// Memory for the pictures that the threads of a decoder on the processor work on, 3 bytes for each pixel, less on a PC
/// with less memory.
const THREADS: usize = 2 << 30;

/// How many H.264 pictures are held back besides those that their order asks for. With more each jump takes longer,
/// with fewer reading on is slower.
const LATE: i32 = 2;

/// Matroska, WebM and FLV round a picture's time to a millisecond: a time this close before a picture means it.
const ROUNDING: Time = SECOND / 1000;

/// How long a glimpse reads on before it shows what it has.
const GLIMPSE: Duration = Duration::from_millis(20);

/// A picture as the decoder gave it, or once handed out, as a `Frame`. Most pictures read after a jump
/// are passed over, and copying them off the GPU and converting them was most of the jump's cost.
enum Picture {
    Decoded { pts: Time, raw: frame::Video },
    Ready(Arc<Frame>),
}

impl Picture {
    fn pts(&self) -> Time {
        match self {
            Self::Decoded { pts, .. } => *pts,
            Self::Ready(f) => f.pts,
        }
    }

    /// How many pictures like this one `behind` holds.
    fn kept(&self) -> usize {
        let (w, h) = match self {
            Self::Decoded { raw, .. } => (raw.width(), raw.height()),
            Self::Ready(f) => f.size(),
        };
        in_step(BEHIND) / Backwards::readers() / (w as usize * h as usize * 3 / 2).max(1)
    }
}

/// Memory for the `behind` of all files together: some 80 pictures of 1080p, 20 of 4K. Less on a PC with less memory.
const BEHIND: usize = 256 << 20;

/// One for each file being read backwards, which share `BEHIND`.
struct Backwards;

static READERS: AtomicUsize = AtomicUsize::new(0);

impl Backwards {
    fn begin() -> Self {
        READERS.fetch_add(1, Relaxed);
        Self
    }

    fn readers() -> usize {
        READERS.load(Relaxed).max(1)
    }
}

impl Drop for Backwards {
    fn drop(&mut self) {
        READERS.fetch_sub(1, Relaxed);
    }
}

// SAFETY: the scalers are raw pointers that this struct alone owns.
unsafe impl Send for Maker {}

impl Cursor {
    /// A proxy keeps the source's frame times, so its container start must not count as zero.
    pub fn open_proxy(path: &Path) -> Result<Self> {
        let mut cursor = Self::open(path)?;
        cursor.source.demux.origin = 0;
        cursor.restart(0)?;
        Ok(cursor)
    }

    pub fn open(path: &Path) -> Result<Self> {
        // NVDEC rejects some formats (10-bit H.264) only once it sees data: try, then fall back.
        let started = |hardware| {
            let mut cursor = Self::with(path, hardware)?;
            if cursor.hardware {
                WAITING.install(|| cursor.restart(0))?;
            } else {
                cursor.restart(0)?;
            }
            Ok(cursor)
        };
        started(true).or_else(|_: anyhow::Error| started(false))
    }

    fn with(path: &Path, hardware: bool) -> Result<Self> {
        let input = open(path)?;
        let stream = picture_stream(&input).context("no video stream")?;
        let (index, id) = (stream.index(), stream.parameters().id());
        let turn = upright(&stream);
        let picture = is_picture(&input);
        let size = crate::stored_size(&stream.parameters());
        let wide = (size.0, square_width(&input, &stream, size.0));
        let demux = Demux::new(input, index);
        let nvdec = matches!(id, codec::Id::H264 | codec::Id::HEVC | codec::Id::VP9 | codec::Id::AV1);
        if hardware
            && nvdec
            && size.0.max(size.1) <= NVDEC_MAX
            && let Some(device) = cuda()
        {
            let mut context = demux.decoder()?;
            // SAFETY: `device` is a live buffer that is never freed; the decoder, not open yet, takes a reference of its
            // own.
            unsafe {
                let context = context.as_mut_ptr();
                (*context).hw_device_ctx = ff::ffi::av_buffer_ref(device.0);
                (*context).get_format = Some(only_cuda);
            }
            let decoder = match id {
                // Its pictures wait to be handed out in order. Waiting longer, more of them are in flight on the GPU,
                // which needs room for them.
                codec::Id::H264 => {
                    // SAFETY: changes two integers of a context that is not open yet.
                    unsafe {
                        let context = context.as_mut_ptr();
                        (*context).has_b_frames += LATE;
                        (*context).extra_hw_frames = LATE;
                    }
                    context.video()?
                }
                // The first AV1 decoder in the list, the one a codec's number gives, runs on the processor only.
                codec::Id::AV1 => context.open_as("av1")?.video()?,
                _ => context.video()?,
            };
            return Ok(Self::new(demux, decoder, true, turn, picture, wide));
        }
        let mut context = demux.decoder()?;
        // Each thread decodes a picture of its own. Past 8K one for each core, as FFmpeg takes, is gigabytes.
        let usual = (cores() + 1).min(16);
        let most = in_step(THREADS) / (size.0 as usize * size.1 as usize * 3).max(1);
        context.set_threading(codec::threading::Config {
            kind: codec::threading::Type::Frame,
            count: usual.min(most).max(1),
        });
        let decoder = context.video()?;
        Ok(Self::new(demux, decoder, false, turn, picture, wide))
    }

    fn new(
        demux: Demux,
        decoder: decoder::Video,
        hardware: bool,
        (turn, mirrored): (u8, bool),
        picture: bool,
        wide: (u32, u32),
    ) -> Self {
        Self {
            source: Source {
                demux,
                decoder,
                hardware,
                picture,
                turn,
                due: None,
            },
            maker: Maker {
                hardware,
                turn,
                mirrored,
                scaler: None,
                alpha_scaler: None,
                downloads: None,
                wide,
            },
            hardware,
            early: None,
            current: None,
            next: None,
            from: 0,
            behind: VecDeque::new(),
            backwards: None,
            landed: None,
            seeks: 0,
            fresh: true,
        }
    }

    /// The next picture in the file, None after the last. After an error where the file was read to is unknown:
    /// the pictures around it are let go, so that the next call seeks. A last picture without a next one would
    /// stand for the rest of the file.
    fn decode(&mut self) -> Result<Option<Picture>> {
        let picture = self.early.take().unwrap_or_else(|| self.source.next_picture());
        self.checked(picture)
    }

    fn checked(&mut self, picture: Result<Option<Picture>>) -> Result<Option<Picture>> {
        if picture.is_err() {
            (self.current, self.next) = (None, None);
            self.behind.clear();
        }
        picture
    }

    /// Whether the next picture is worth asking for while one is made ready: in H.264 it is mostly decoded already.
    fn overlaps(&self) -> bool {
        self.hardware && self.source.decoder.id() != codec::Id::H264
    }

    /// `picture` as a `Frame`, and what the file has next, which the GPU decodes while it hands `picture` over.
    fn finish_and_decode(&mut self, picture: Picture) -> (Result<Arc<Frame>>, Result<Option<Picture>>) {
        let overlaps = self.overlaps();
        let (source, maker) = (&mut self.source, &mut self.maker);
        match self.early.take() {
            Some(early) => (maker.finish(picture), early),
            None if overlaps => {
                let mut next = Ok(None);
                let frame = WAITING.in_place_scope(|scope| {
                    scope.spawn(|_| next = source.next_picture());
                    maker.finish(picture)
                });
                (frame, next)
            }
            None => (maker.finish(picture), source.next_picture()),
        }
    }

    /// The current picture, ready to show.
    fn shown(&mut self) -> Result<Arc<Frame>> {
        let current = self.current.take().expect("restart leaves a frame");
        // Only when reading on from where the last seek led: after a jump the next is seldom asked for.
        let reads_on = self.landed.is_none_or(|(_, to)| current.pts() > to);
        let ahead = self.overlaps() && reads_on && self.next.is_some() && matches!(current, Picture::Decoded { .. });
        let frame = if ahead {
            let (frame, early) = self.finish_and_decode(current);
            self.early = Some(early);
            frame?
        } else {
            self.maker.finish(current)?
        };
        self.current = Some(Picture::Ready(frame.clone()));
        Ok(frame)
    }

    fn restart(&mut self, t: Time) -> Result<()> {
        // A fresh file is already at its start, and some containers cannot seek to before their first packet.
        self.behind.clear();
        (self.current, self.next, self.early, self.source.due) = (None, None, None, None);
        let _alone = self.source.picture.then(alone);
        // A seek may land on a keyframe shown after `t`: in a broadcast stream, which has no index, or in an
        // open GOP, whose first pictures come after its keyframe and need the GOP before. Then start earlier, each
        // time twice as far back: how far apart the keyframes are is not known.
        let mut back = 0;
        loop {
            if !std::mem::take(&mut self.fresh) || t > 0 {
                self.seeks += 1;
                self.source.demux.seek((t - back).max(0))?;
                self.source.decoder.flush();
            }
            self.current = self.decode()?;
            let late = self.current.as_ref().is_none_or(|first| first.pts() > t);
            if !late || t - back <= 0 {
                break;
            }
            back = (back * 2).max(SECOND);
        }
        let Some(first) = &self.current else {
            bail!("no frame at {:.2}s", to_seconds(t))
        };
        // Where reading for `t` starts, even when that took seeks further back: the next seek for it goes the same way.
        self.landed = (first.pts() <= t).then(|| (first.pts(), t));
        self.from = first.pts().min(t);
        self.next = self.decode()?;
        if self.source.picture {
            // The used one holds on to the picture as it was stored.
            self.source.decoder = self.source.demux.decoder()?.video()?;
        }
        Ok(())
    }

    /// Whether the file can have clear parts, though the pictures read so far may have none.
    pub(crate) fn see_through(&self) -> bool {
        see_through(self.source.decoder.format())
    }

    /// Pictures left undecoded because a jump passed them.
    pub fn skipped(&self) -> u32 {
        self.source.demux.skipped
    }

    /// The picture after the current one, for reading a file from start to end.
    pub fn advance(&mut self) -> Result<Option<Arc<Frame>>> {
        let Some(next) = self.next.take() else {
            return Ok(None);
        };
        self.behind.clear();
        // Left out while the next is made ready: were that to fail, this one would stand for the rest of the file.
        self.current = None;
        let (next, after) = self.finish_and_decode(next);
        let next = next?;
        (self.from, self.current) = (next.pts, Some(Picture::Ready(next.clone())));
        self.next = self.checked(after)?;
        Ok(Some(next))
    }

    /// The earliest time answered without seeking.
    fn oldest(&self) -> Time {
        self.behind.front().map_or(self.from, |f| f.pts)
    }

    /// True when reading on reaches `t` sooner than a seek: it is not before what is kept, and either close
    /// ahead or no further than the keyframe a seek would land on, which reading on has already passed.
    pub fn is_near(&self, t: Time) -> bool {
        self.current.is_some()
            && t >= self.oldest()
            && (self.next.as_ref().is_none_or(|n| t < n.pts() + 2 * SECOND)
                || self.key_before(t).is_some_and(|key| key <= self.position()))
    }

    /// The keyframe a seek to `t` lands on, where known: from the file's index, else from the last seek.
    fn key_before(&self, t: Time) -> Option<Time> {
        self.source.demux.indexed_key(t).or_else(|| {
            self.landed
                .filter(|&(key, to)| (key..=to).contains(&t))
                .map(|(key, _)| key)
        })
    }

    /// Time of the current picture.
    pub fn position(&self) -> Time {
        self.current.as_ref().map_or(0, Picture::pts)
    }

    /// The last frame whose time is not after `t`. Variable frame rate needs no special case.
    pub fn frame_at(&mut self, t: Time) -> Result<Arc<Frame>> {
        let frame = self.frame_until(t, &|| false)?;
        Ok(frame.expect("never given up"))
    }

    /// `frame_at(t)`, unless `give_up` says so before one of the pictures on the way: then None, and the cursor
    /// stays where it got to, so that the next call for a time near `t` goes on from there.
    pub fn frame_until(&mut self, t: Time, give_up: &dyn Fn() -> bool) -> Result<Option<Arc<Frame>>> {
        let t = t.saturating_add(ROUNDING);
        // Its share is smaller once other files are read backwards too.
        let kept = self.current.as_ref().map_or(0, Picture::kept);
        self.behind.drain(..self.behind.len().saturating_sub(kept));
        // A forward jump can skip most of a GOP even inside the usual read-ahead window.
        let crosses_key = self.next.as_ref().is_some_and(|next| {
            let worthwhile = next.pts() + SECOND / 4;
            t > worthwhile && self.source.demux.indexed_key(t).is_some_and(|key| key > worthwhile)
        });
        if crosses_key || !self.is_near(t) {
            // A step back, not a jump to somewhere earlier: only then are the pictures before `t` wanted.
            let oldest = self.oldest();
            let back = self.current.is_some() && t < oldest && oldest - t < SECOND;
            self.backwards = back.then(|| self.backwards.take().unwrap_or_else(Backwards::begin));
            self.restart(t)?;
        } else if t < self.from {
            let before = self.behind.partition_point(|f| f.pts <= t);
            return Ok(Some(self.behind[before - 1].clone()));
        } else if self.landed.is_some_and(|(_, to)| t > to + SECOND) {
            // Played on, not one step back and one on: the memory is needed for other files.
            self.backwards = None;
            self.behind.clear();
        }
        // Pictures before the one for `t` are never shown. Reading backwards, those that fit in `behind` are.
        let kept = match (&self.current, &self.next) {
            (Some(c), Some(n)) if self.backwards.is_some() => (n.pts() - c.pts()) * c.kept() as Time,
            _ => 0,
        };
        self.source.demux.skip_before = t - kept;
        if !self.read_to(t, give_up)? {
            return Ok(None);
        }
        // The picture for `t` may be one that was left out: before a gap longer than those around it, or on the way to
        // a later time that was given up.
        let current = self.position();
        if self.source.demux.dropped.is_some_and(|d| d > current) {
            self.restart(t)?;
            if !self.read_to(t, give_up)? {
                return Ok(None);
            }
        }
        self.shown().map(Some)
    }

    /// A picture for `t` at little cost, for dragging through a file. Exact if reading on gets there within a
    /// moment; else as far as that moment got, never before what shows now; else, if a seek is the shorter
    /// way, the keyframe it lands on. `frame_at(t)` afterwards reads on from what this read.
    pub fn glimpse(&mut self, t: Time) -> Result<Arc<Frame>> {
        let past_a_key = self.key_before(t).is_some_and(|key| key > self.position());
        if !self.is_near(t) || past_a_key {
            self.backwards = None;
            self.restart(t.saturating_add(ROUNDING))?;
            return self.shown();
        }
        let (began, pictures) = (Instant::now(), Cell::new(0));
        // At least one picture, so that each glimpse gets further.
        let give_up = || {
            pictures.set(pictures.get() + 1);
            pictures.get() > 1 && began.elapsed() >= GLIMPSE
        };
        self.source.demux.all_come_out = true;
        let frame = self.frame_until(t, &give_up);
        self.source.demux.all_come_out = false;
        match frame? {
            Some(frame) => Ok(frame),
            None => self.shown(),
        }
    }

    /// `frame_at(t)`, and the time from which the picture after it shows: until then it is the answer for any
    /// time after its own.
    pub(crate) fn frame_span(&mut self, t: Time) -> Result<(Arc<Frame>, Time)> {
        let frame = self.frame_at(t)?;
        let end = if frame.pts >= self.from {
            self.next.as_ref().map_or(Time::MAX, |n| n.pts() - ROUNDING)
        } else {
            // One of those kept for reading backwards: the one after it is in `behind` or is the current.
            self.behind
                .iter()
                .map(|f| f.pts)
                .find(|&p| p > frame.pts)
                .unwrap_or(self.from)
                - ROUNDING
        };
        Ok((frame, end))
    }

    /// False when `give_up` stopped it before `t`.
    fn read_to(&mut self, t: Time, give_up: &dyn Fn() -> bool) -> Result<bool> {
        while self.next.as_ref().is_some_and(|n| n.pts() <= t) {
            if give_up() {
                return Ok(false);
            }
            let passed = self.current.take();
            self.current = self.next.take();
            self.from = self.current.as_ref().unwrap().pts();
            self.next = match passed {
                // Pictures kept must follow each other with none left out.
                Some(passed) if self.backwards.is_some() && passed.pts() >= self.source.demux.skip_before => {
                    if self.behind.len() >= passed.kept() {
                        self.behind.pop_front();
                    }
                    let (passed, next) = self.finish_and_decode(passed);
                    // Without the next one, the current would stand for the rest of the file.
                    self.behind.push_back(passed.inspect_err(|_| self.current = None)?);
                    self.checked(next)?
                }
                passed => {
                    self.behind.clear();
                    // The one shown last: playback is a picture ahead, and goes back to this one when it stops.
                    if let Some(Picture::Ready(last)) = passed
                        && self.source.demux.dropped.is_none_or(|d| d < last.pts)
                    {
                        self.behind.push_back(last);
                    }
                    self.decode()?
                }
            };
        }
        Ok(true)
    }
}

impl Source {
    /// The next picture in the file, None after the last.
    fn next_picture(&mut self) -> Result<Option<Picture>> {
        let mut raw = frame::Video::empty();
        if !self.demux.decode(&mut self.decoder, &mut raw)? {
            return Ok(None);
        }
        forget_unknown_colours(&mut raw);
        if self.hardware {
            // `only_cuda` saw to it, and `download` relies on it.
            ensure!(raw.format() == Pixel::CUDA, "not decoded on the GPU");
        }
        let stamp = raw.timestamp().map(|ts| self.demux.time(ts));
        let pts = if self.demux.unordered {
            // The time is that of the packet that brought this picture out. The last ones come out after all packets.
            let length = self.demux.time(raw.packet().duration) - self.demux.time(0);
            let out = stamp.or(self.due).or(self.demux.sent.map(|t| t + length));
            self.due = out.map(|t| t + length);
            // SAFETY: reads one integer of the open decoder.
            let held = unsafe { (*self.decoder.as_ptr()).has_b_frames };
            out.map(|t| t - Time::from(held) * length)
        } else {
            stamp
        };
        let pts = pts.context("frame without a time")?;
        if self.picture {
            return Ok(Some(Picture::Ready(Arc::new(still_frame(&raw, pts, self.turn)?))));
        }
        Ok(Some(Picture::Decoded { pts, raw }))
    }
}

/// A file gives its colours in numbers of its own choice, and FFmpeg passes on those that stand for nothing. An enum
/// must never hold one, so they are taken out before anything asks for the colours.
fn forget_unknown_colours(picture: &mut frame::Video) {
    use ff::ffi::{AVColorRange::*, AVColorSpace::*, AVColorTransferCharacteristic::*};
    // SAFETY: the fields of a frame of our own, each an enum of the size of an `i32`, and read as that.
    unsafe {
        let picture = picture.as_mut_ptr();
        if !(0..AVCOL_SPC_NB as i32).contains(&(&raw const (*picture).colorspace).cast::<i32>().read()) {
            (*picture).colorspace = AVCOL_SPC_UNSPECIFIED;
        }
        if !(0..AVCOL_RANGE_NB as i32).contains(&(&raw const (*picture).color_range).cast::<i32>().read()) {
            (*picture).color_range = AVCOL_RANGE_UNSPECIFIED;
        }
        if !(0..AVCOL_TRC_NB as i32).contains(&(&raw const (*picture).color_trc).cast::<i32>().read()) {
            (*picture).color_trc = AVCOL_TRC_UNSPECIFIED;
        }
    }
}

impl Maker {
    /// The `Frame` of a picture, converting it if this is the first time it is handed out.
    fn finish(&mut self, picture: Picture) -> Result<Arc<Frame>> {
        let (pts, mut raw) = match picture {
            Picture::Ready(frame) => return Ok(frame),
            Picture::Decoded { pts, raw } => (pts, raw),
        };
        if self.hardware {
            raw = download(&mut self.downloads, &raw)?;
        }
        let mut bt709 = match raw.color_space() {
            color::Space::BT709 | color::Space::BT2020NCL => true,
            color::Space::BT470BG | color::Space::SMPTE170M => false,
            _ => Colour::usual(raw.height()).bt709,
        };
        let mut full_range = raw.color_range() == color::Range::JPEG;
        let fields = raw.is_interlaced().then(|| raw.is_top_first());
        // A broadcast may change its size on the way, and some files say none until they are decoded.
        let width = match self.wide {
            (stored, wide) if stored == raw.width() => wide,
            _ => squared(raw.width(), raw.aspect_ratio()),
        };
        let hdr = matches!(
            raw.color_transfer_characteristic(),
            color::TransferCharacteristic::SMPTE2084 | color::TransferCharacteristic::ARIB_STD_B67
        );
        let mut alpha = see_through(raw.format())
            .then(|| opacity(&mut self.alpha_scaler, &raw, (width, raw.height())))
            .transpose()?;
        let mut nv12 = if hdr {
            (bt709, full_range) = (true, false);
            hdr::to_sdr(&raw, width)?
        } else if raw.format() == Pixel::NV12 && raw.width() == width && is_top_down(&raw) {
            raw
        } else {
            // swscale makes limited range of RGB, of grey and of the J formats, and BT.601 of RGB.
            if let Some(format) = raw.format().descriptor() {
                let name = format.name();
                let rgb = ["rgb", "bgr", "gbr", "pal8"].iter().any(|n| name.contains(n));
                bt709 &= !rgb;
                full_range &= !(rgb || name.starts_with("yuvj") || format.nb_components() < 3);
            }
            scaled(&mut self.scaler, &raw, (Pixel::NV12, (width, raw.height())))?
        };
        if let Some(top) = fields {
            keep_one_field(&mut nv12, top)?;
        }
        if self.mirrored {
            mirror(&mut nv12)?;
            if let Some(alpha) = &mut alpha {
                alpha.chunks_mut(width as usize).for_each(<[u8]>::reverse);
            }
        }
        Ok(Arc::new(Frame {
            pts,
            nv12,
            colour: Colour { bt709, full_range },
            turn: self.turn,
            // An opaque picture can go straight to the screen.
            alpha: alpha.filter(|alpha| alpha.iter().any(|&a| a < 255)).map(Arc::new),
        }))
    }
}

/// Whether pictures of this format have an opacity: two components are grey and alpha, four are colours and alpha, and
/// a palette may have clear entries.
fn see_through(format: Pixel) -> bool {
    format == Pixel::PAL8 || format.descriptor().is_some_and(|d| matches!(d.nb_components(), 2 | 4))
}

/// `raw` in the format and size `to`, by the scaler in `kept` if it was made for the same.
fn scaled(kept: &mut Option<Scaler>, raw: &frame::Video, to: (Pixel, (u32, u32))) -> Result<frame::Video> {
    let from = (raw.format(), (raw.width(), raw.height()));
    let scaler = match kept {
        Some(scaler) if scaler.is_for(from, to) => scaler,
        other => other.insert(Scaler::between(from, to, software::scaling::Flags::BILINEAR)?),
    };
    scaler.run(raw)
}

/// The opacity of every pixel of `raw` made `size` large, as in [`Frame::alpha`].
fn opacity(kept: &mut Option<Scaler>, raw: &frame::Video, size: (u32, u32)) -> Result<Vec<u8>> {
    let planes = scaled(kept, raw, (Pixel::YUVA420P, size))?;
    let (width, height) = (size.0 as usize, size.1 as usize);
    let mut alpha = Vec::new();
    make_room(&mut alpha, width * height)?;
    for row in planes.data(3).chunks(planes.stride(3)).take(height) {
        alpha.extend_from_slice(&row[..width]);
    }
    Ok(alpha)
}

/// Turns an NV12 picture around left to right.
fn mirror(nv12: &mut frame::Video) -> Result<()> {
    own(nv12)?;
    let width = nv12.width() as usize;
    let (luma, chroma) = (nv12.stride(0), nv12.stride(1));
    for row in nv12.data_mut(0).chunks_mut(luma) {
        row[..width].reverse();
    }
    for row in nv12.data_mut(1).chunks_mut(chroma) {
        row[..width.next_multiple_of(2)].as_chunks_mut::<2>().0.reverse();
    }
    Ok(())
}

/// Reads frames from a file by source timestamp.
pub trait Reader {
    /// True when `t` is reachable without seeking.
    fn is_near(&self, t: Time) -> bool;
    /// Time of the picture it shows.
    fn position(&self) -> Time;
    /// The last picture whose time is not after `t`.
    fn frame_at(&mut self, t: Time) -> Result<Arc<Frame>>;
}

impl Reader for Cursor {
    fn is_near(&self, t: Time) -> bool {
        Cursor::is_near(self, t)
    }

    fn position(&self) -> Time {
        Cursor::position(self)
    }

    fn frame_at(&mut self, t: Time) -> Result<Arc<Frame>> {
        Cursor::frame_at(self, t)
    }
}

/// One picture of a file from the decoders of the last picture, the most recently used last. The last
/// `taken` already serve other layers of this one. Kept by file, not by layer, so that a layer coming or
/// going does not reopen the others.
pub(crate) fn pooled<R: Reader>(
    pool: &mut Vec<(PathBuf, R)>,
    path: PathBuf,
    open: impl FnOnce(&Path) -> Result<R>,
    source: Time,
    taken: usize,
) -> Result<Arc<Frame>> {
    pick(pool, path, open, source, taken)?.frame_at(source)
}

/// The decoder `pooled` reads `source` with, moved to the end of the pool, for a caller that reads it otherwise.
pub fn pick<R: Reader>(
    pool: &mut Vec<(PathBuf, R)>,
    path: PathBuf,
    open: impl FnOnce(&Path) -> Result<R>,
    source: Time,
    taken: usize,
) -> Result<&mut R> {
    let idle = pool.len() - taken;
    // The decoder that reaches `source` soonest without seeking, else any of this file.
    let found = (0..idle)
        .filter(|&i| pool[i].0 == path && pool[i].1.is_near(source))
        .min_by_key(|&i| (source - pool[i].1.position()).abs())
        .or_else(|| (0..idle).find(|&i| pool[i].0 == path));
    let entry = match found {
        Some(i) => pool.remove(i),
        None => {
            let cursor = open(&path)?;
            (path, cursor)
        }
    };
    pool.push(entry);
    Ok(&mut pool.last_mut().unwrap().1)
}

/// Small RGB pictures (width, height, pixels) of a file at `times`, in order, for the media list and
/// the timeline. A moment that cannot be read is black: what a picture shows is told by its place in the order.
/// Stops when `each` returns false.
pub fn thumbnails(path: &Path, times: &[Time], mut each: impl FnMut(u32, u32, Vec<u8>) -> bool) -> Result<()> {
    let mut cursor = Cursor::open(path)?;
    let mut size = (160, 90);
    for &t in times {
        let (width, height, pixels) = match cursor.frame_at(t) {
            Ok(frame) => shrunk(&frame, (160, 90), false)?,
            Err(_) => (size.0, size.1, vec![0; (size.0 * size.1 * 3) as usize]),
        };
        size = (width, height);
        if !each(width, height, pixels) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/video.rs"]
mod tests;
