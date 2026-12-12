use crate::{Canvas, rgb};
use crate::{Demux, is_picture, open, picture_stream, quarter_turns, square_width};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{codec, color, decoder, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{SECOND, Time};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A decoded picture in NV12.
pub struct Frame {
    pub pts: Time,
    pub nv12: frame::Video,
    pub bt709: bool,
    pub full_range: bool,
    /// Quarter turns clockwise needed to show it upright.
    pub turn: u8,
    /// Opacity of every pixel, `width` bytes a row. None is opaque.
    pub alpha: Option<Vec<u8>>,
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
    demux: Demux,
    decoder: decoder::Video,
    pub hardware: bool,
    turn: u8,
    scaler: Option<software::scaling::Context>,
    picture: bool,
    /// The width with square pixels, from the width the file stores.
    wide: u32,
    current: Option<Arc<Frame>>,
    next: Option<Arc<Frame>>,
    /// `current` is the right answer from here up to `next`.
    from: Time,
    /// The pictures just before `current`, oldest first. Filled only while reading backwards, where each
    /// step would otherwise decode from a keyframe again.
    behind: VecDeque<Arc<Frame>>,
    backwards: bool,
    pub seeks: u32,
}

/// The longest side a picture file is read at.
/// shortcut: a bigger one is scaled down to fit a GPU texture; raise it with a zoom that needs the pixels.
const PICTURE_MAX: u32 = 4096;

/// A picture file as a frame: converted to NV12 (BT.601, limited range, as swscale writes it) at an even
/// size, with its transparency if it has any.
fn still_frame(raw: &frame::Video, pts: Time, turn: u8) -> Result<Frame> {
    let (w, h) = (raw.width(), raw.height());
    let shrink = (w.max(h) as f64 / PICTURE_MAX as f64).max(1.0);
    let side = |v: u32| ((v as f64 / shrink) as u32 & !1).max(2);
    let size = (side(w), side(h));
    let convert = |format| -> Result<frame::Video> {
        let flags = software::scaling::Flags::BILINEAR;
        let mut scaler = software::scaling::Context::get(raw.format(), w, h, format, size.0, size.1, flags)?;
        let mut out = frame::Video::empty();
        scaler.run(raw, &mut out)?;
        Ok(out)
    };
    let rgba = convert(Pixel::RGBA)?;
    let alpha: Vec<u8> = rgba
        .data(0)
        .chunks(rgba.stride(0))
        .take(size.1 as usize)
        .flat_map(|row| row[..size.0 as usize * 4].iter().skip(3).step_by(4).copied())
        .collect();
    Ok(Frame {
        pts,
        nv12: convert(Pixel::NV12)?,
        bt709: false,
        full_range: false,
        turn,
        // An opaque picture can go straight to the screen.
        alpha: alpha.iter().any(|&a| a < 255).then_some(alpha),
    })
}

/// An interlaced frame holds two moments, which comb when shown together. Keeps the first and fills the
/// lines of the other from the ones around them.
/// shortcut: half the vertical detail; a motion adaptive filter (bwdif) if such footage matters.
fn keep_one_field(nv12: &mut frame::Video, top_first: bool) -> Result<()> {
    // The decoder may still be predicting other pictures from this one.
    ensure!(
        unsafe { ff::ffi::av_frame_make_writable(nv12.as_mut_ptr()) } >= 0,
        "out of memory"
    );
    for plane in 0..2 {
        let stride = nv12.stride(plane);
        let height = nv12.plane_height(plane) as usize;
        let data = nv12.data_mut(plane);
        for y in (usize::from(top_first)..height).step_by(2) {
            let above = if y > 0 { y - 1 } else { y + 1 };
            let below = if y + 1 < height { y + 1 } else { above };
            for x in 0..stride {
                data[y * stride + x] =
                    (data[above * stride + x] as u16 + data[below * stride + x] as u16).div_ceil(2) as u8;
            }
        }
    }
    Ok(())
}

/// Memory for `behind`: some 80 pictures of 1080p, 20 of 4K.
const BEHIND: usize = 256 << 20;

// The scaler is a raw pointer that this struct alone owns.
unsafe impl Send for Cursor {}

impl Cursor {
    /// A proxy keeps the source's frame times, so its container start must not count as zero.
    pub fn open_proxy(path: &Path) -> Result<Self> {
        let mut cursor = Self::open(path)?;
        cursor.demux.origin = 0;
        cursor.restart(0)?;
        Ok(cursor)
    }

    pub fn open(path: &Path) -> Result<Self> {
        // NVDEC rejects some formats (10-bit H.264) only once it sees data: try, then fall back.
        let mut hardware = Self::with(path, true)?;
        match hardware.restart(0) {
            Ok(()) => Ok(hardware),
            Err(_) => {
                let mut software = Self::with(path, false)?;
                software.restart(0)?;
                Ok(software)
            }
        }
    }

    fn with(path: &Path, hardware: bool) -> Result<Self> {
        let input = open(path)?;
        let stream = picture_stream(&input).context("no video stream")?;
        let (index, id) = (stream.index(), stream.parameters().id());
        let turn = quarter_turns(&stream);
        let picture = is_picture(&input);
        let stored = unsafe { (*stream.parameters().as_ptr()).width as u32 };
        let wide = square_width(&input, &stream, stored);
        let demux = Demux::new(input, index);
        let nvdec = match id {
            codec::Id::H264 => Some("h264_cuvid"),
            codec::Id::HEVC => Some("hevc_cuvid"),
            codec::Id::VP9 => Some("vp9_cuvid"),
            codec::Id::AV1 => Some("av1_cuvid"),
            _ => None,
        };
        if hardware
            && let Some(codec) = nvdec.and_then(decoder::find_by_name)
            && let Ok(decoder) = demux.context()?.decoder().open_as(codec).and_then(|o| o.video())
        {
            return Ok(Self::new(demux, decoder, true, turn, picture, wide));
        }
        let mut context = demux.context()?;
        context.set_threading(codec::threading::Config {
            kind: codec::threading::Type::Frame,
            count: 0,
        });
        let decoder = context.decoder().video()?;
        Ok(Self::new(demux, decoder, false, turn, picture, wide))
    }

    fn new(demux: Demux, decoder: decoder::Video, hardware: bool, turn: u8, picture: bool, wide: u32) -> Self {
        Self {
            demux,
            decoder,
            hardware,
            turn,
            scaler: None,
            picture,
            wide,
            current: None,
            next: None,
            from: 0,
            behind: VecDeque::new(),
            backwards: false,
            seeks: 0,
        }
    }

    fn decode(&mut self) -> Result<Option<Arc<Frame>>> {
        let mut raw = frame::Video::empty();
        let mut errors = 0;
        loop {
            if self.decoder.receive_frame(&mut raw).is_ok() {
                break;
            }
            match self.demux.feed(&mut self.decoder) {
                Ok(true) => {}
                Ok(false) => return Ok(None),
                // A damaged packet in a long recording is skipped. Nothing but errors is a failure.
                Err(e) => {
                    errors += 1;
                    if errors > 50 || self.current.is_none() {
                        return Err(e);
                    }
                }
            }
        }
        let pts = self.demux.time(raw.timestamp().context("frame without a time")?);
        if self.picture {
            return Ok(Some(Arc::new(still_frame(&raw, pts, self.turn)?)));
        }
        let bt709 = match raw.color_space() {
            color::Space::BT709 | color::Space::BT2020NCL => true,
            color::Space::BT470BG | color::Space::SMPTE170M => false,
            _ => raw.height() >= 720,
        };
        let mut full_range = raw.color_range() == color::Range::JPEG;
        let fields = raw.is_interlaced().then(|| raw.is_top_first());
        // A file that stores no width until it is decoded has square pixels.
        let width = if self.wide >= 2 { self.wide } else { raw.width() };
        let mut nv12 = if raw.format() == Pixel::NV12 && raw.width() == width {
            raw
        } else {
            // swscale turns the J formats into limited range while converting.
            if matches!(raw.format(), Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P) {
                full_range = false;
            }
            let (w, h) = (raw.width(), raw.height());
            let scaler = match &mut self.scaler {
                Some(s) => s,
                None => self.scaler.insert(software::scaling::Context::get(
                    raw.format(),
                    w,
                    h,
                    Pixel::NV12,
                    width,
                    h,
                    software::scaling::Flags::BILINEAR,
                )?),
            };
            let mut out = frame::Video::empty();
            scaler.run(&raw, &mut out)?;
            out
        };
        if let Some(top) = fields {
            keep_one_field(&mut nv12, top)?;
        }
        Ok(Some(Arc::new(Frame {
            pts,
            nv12,
            bt709,
            full_range,
            turn: self.turn,
            alpha: None,
        })))
    }

    fn restart(&mut self, t: Time) -> Result<()> {
        // A fresh file is already at its start, and some containers cannot seek to before their first packet.
        self.behind.clear();
        if self.current.is_some() || t > 0 {
            self.seeks += 1;
            self.demux.seek(t)?;
            self.decoder.flush();
        }
        self.current = self.decode()?;
        let Some(first) = &self.current else {
            bail!("no frame at {:.2}s", t as f64 / SECOND as f64)
        };
        self.from = first.pts.min(t);
        self.next = self.decode()?;
        Ok(())
    }

    /// Pictures left undecoded because a jump passed them.
    pub fn skipped(&self) -> u32 {
        self.demux.skipped
    }

    /// The picture after the current one, for reading a file from start to end.
    pub fn advance(&mut self) -> Result<Option<Arc<Frame>>> {
        let Some(next) = self.next.take() else {
            return Ok(None);
        };
        self.behind.clear();
        (self.from, self.current) = (next.pts, Some(next.clone()));
        self.next = self.decode()?;
        Ok(Some(next))
    }

    /// The earliest time answered without seeking.
    fn oldest(&self) -> Time {
        self.behind.front().map_or(self.from, |f| f.pts)
    }

    /// True when `t` is reachable without seeking.
    pub fn is_near(&self, t: Time) -> bool {
        self.current.is_some() && t >= self.oldest() && self.next.as_ref().is_none_or(|n| t < n.pts + 2 * SECOND)
    }

    /// Time of the current picture.
    pub fn position(&self) -> Time {
        self.current.as_ref().map_or(0, |f| f.pts)
    }

    /// The last frame whose time is not after `t`. Variable frame rate needs no special case.
    pub fn frame_at(&mut self, t: Time) -> Result<Arc<Frame>> {
        if !self.is_near(t) {
            // A step back, not a jump to somewhere earlier: only then are the pictures before `t` wanted.
            let oldest = self.oldest();
            self.backwards = self.current.is_some() && t < oldest && oldest - t < SECOND;
            self.restart(t)?;
        } else if t < self.from {
            let before = self.behind.partition_point(|f| f.pts <= t);
            return Ok(self.behind[before - 1].clone());
        }
        // Pictures well before `t` are never shown. Reading backwards, those that fit in `behind` are.
        let margin = match (&self.current, &self.next) {
            (Some(c), Some(n)) if self.backwards => (n.pts - c.pts) * kept(c) as Time,
            _ => SECOND / 10,
        };
        self.demux.skip_before = t - margin;
        self.read_to(t)?;
        // A gap longer than the margin: the picture for `t` may be one that was left out.
        let current = self.position();
        if self.demux.dropped.is_some_and(|d| d > current && d <= t) {
            self.restart(t)?;
            self.read_to(t)?;
        }
        Ok(self.current.clone().expect("restart leaves a frame"))
    }

    fn read_to(&mut self, t: Time) -> Result<()> {
        while self.next.as_ref().is_some_and(|n| n.pts <= t) {
            if self.backwards
                && let Some(passed) = self.current.take()
            {
                // Pictures kept must follow each other with none left out.
                if passed.pts < self.demux.skip_before {
                    self.behind.clear();
                } else {
                    if self.behind.len() >= kept(&passed) {
                        self.behind.pop_front();
                    }
                    self.behind.push_back(passed);
                }
            }
            self.current = self.next.take();
            self.from = self.current.as_ref().unwrap().pts;
            self.next = self.decode()?;
        }
        Ok(())
    }
}

/// One picture of a file from the decoders of the last picture, the most recently used last. The last
/// `taken` already serve other layers of this one. Kept by file, not by layer, so that a layer coming or
/// going does not reopen the others.
pub fn pooled(
    pool: &mut Vec<(PathBuf, Cursor)>,
    path: PathBuf,
    open: impl FnOnce(&Path) -> Result<Cursor>,
    source: Time,
    taken: usize,
) -> Result<Arc<Frame>> {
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
    pool.last_mut().unwrap().1.frame_at(source)
}

/// How many pictures like this one `behind` holds.
fn kept(frame: &Frame) -> usize {
    BEHIND / (frame.nv12.width() as usize * frame.nv12.height() as usize * 3 / 2).max(1)
}

/// Small RGB pictures (width, height, pixels) of a file at `times`, in order, for the media list and
/// the timeline. Stops when `each` returns false.
pub fn thumbnails(path: &Path, times: &[Time], mut each: impl FnMut(u32, u32, Vec<u8>) -> bool) -> Result<()> {
    let mut cursor = Cursor::open(path)?;
    for &t in times {
        let frame = cursor.frame_at(t)?;
        let (mut w, mut h) = (frame.nv12.width(), frame.nv12.height());
        if frame.turn % 2 == 1 {
            (w, h) = (h, w);
        }
        let (_, _, tw, th) = fit((w, h), (160, 90));
        let mut canvas = Canvas::new((tw, th), frame.bt709, frame.full_range);
        let small = canvas.compose(&[(&frame, Default::default(), 1.0)])?;
        if !each(tw, th, rgb(&small, frame.bt709, frame.full_range)) {
            break;
        }
    }
    Ok(())
}
