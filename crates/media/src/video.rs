use crate::{Canvas, rgb};
use crate::{Demux, open, picture_stream, quarter_turns};
use anyhow::{Context as _, Result, bail};
use ff::{codec, color, decoder, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{SECOND, Time};
use std::collections::VecDeque;
use std::path::Path;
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
            return Ok(Self::new(demux, decoder, true, turn));
        }
        let mut context = demux.context()?;
        context.set_threading(codec::threading::Config {
            kind: codec::threading::Type::Frame,
            count: 0,
        });
        let decoder = context.decoder().video()?;
        Ok(Self::new(demux, decoder, false, turn))
    }

    fn new(demux: Demux, decoder: decoder::Video, hardware: bool, turn: u8) -> Self {
        Self {
            demux,
            decoder,
            hardware,
            turn,
            scaler: None,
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
        let bt709 = match raw.color_space() {
            color::Space::BT709 | color::Space::BT2020NCL => true,
            color::Space::BT470BG | color::Space::SMPTE170M => false,
            _ => raw.height() >= 720,
        };
        let mut full_range = raw.color_range() == color::Range::JPEG;
        let nv12 = if raw.format() == Pixel::NV12 {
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
                    w,
                    h,
                    software::scaling::Flags::BILINEAR,
                )?),
            };
            let mut out = frame::Video::empty();
            scaler.run(&raw, &mut out)?;
            out
        };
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

    /// True when `t` is reachable without seeking.
    pub fn is_near(&self, t: Time) -> bool {
        let from = self.behind.front().map_or(self.from, |f| f.pts);
        self.current.is_some() && t >= from && self.next.as_ref().is_none_or(|n| t < n.pts + 2 * SECOND)
    }

    /// Time of the current picture.
    pub fn position(&self) -> Time {
        self.current.as_ref().map_or(0, |f| f.pts)
    }

    /// The last frame whose time is not after `t`. Variable frame rate needs no special case.
    pub fn frame_at(&mut self, t: Time) -> Result<Arc<Frame>> {
        if !self.is_near(t) {
            self.backwards = self.current.is_some() && t < self.from;
            self.restart(t)?;
        } else if t < self.from {
            let before = self.behind.partition_point(|f| f.pts <= t);
            return Ok(self.behind[before - 1].clone());
        }
        while self.next.as_ref().is_some_and(|n| n.pts <= t) {
            if self.backwards
                && let Some(passed) = self.current.take()
            {
                let size = passed.nv12.width() as usize * passed.nv12.height() as usize * 3 / 2;
                if self.behind.len() >= BEHIND / size.max(1) {
                    self.behind.pop_front();
                }
                self.behind.push_back(passed);
            }
            self.current = self.next.take();
            self.from = self.current.as_ref().unwrap().pts;
            self.next = self.decode()?;
        }
        Ok(self.current.clone().expect("restart leaves a frame"))
    }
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
