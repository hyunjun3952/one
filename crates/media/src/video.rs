use crate::{Demux, is_picture, open, orientation, picture_stream, quarter_turns, square_width};
use crate::{hdr, shrunk};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{codec, color, decoder, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::to_seconds;
use one_core::{SECOND, Time};
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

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
    downloads: Option<Pool>,
    picture: bool,
    /// The width with square pixels, from the width the file stores.
    wide: u32,
    current: Option<Picture>,
    next: Option<Picture>,
    /// `current` is the right answer from here up to `next`.
    from: Time,
    /// The pictures just before `current`, oldest first. Filled only while reading backwards, where each
    /// step would otherwise decode from a keyframe again.
    behind: VecDeque<Arc<Frame>>,
    backwards: bool,
    /// Where the last seek started reading and the time it was for: a seek to any time between starts there too.
    landed: Option<(Time, Time)>,
    pub seeks: u32,
}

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
            Self::Ready(f) => (f.nv12.width(), f.nv12.height()),
        };
        BEHIND / (w as usize * h as usize * 3 / 2).max(1)
    }
}

/// The longest side a picture file is read at, the largest texture the preview can take. A zoom on a 4K
/// timeline shows more than 4096 pixels of a camera photo, so less would blur it.
/// A bigger one is scaled down for the preview, so a zoom past 16384 pixels across is soft there; the export
/// composes on the processor and has no such limit.
static PICTURE_MAX: AtomicU32 = AtomicU32::new(8192);

/// The app says what its GPU takes; every GPU takes the 8192 that holds until then.
pub fn set_picture_max(side: u32) {
    PICTURE_MAX.store(side.clamp(8192, 16384), Relaxed);
}

/// A picture file as a frame: converted to NV12 (BT.601, limited range, as swscale writes it) at an even
/// size, turned and mirrored as its EXIF says, with its transparency if it has any.
fn still_frame(raw: &frame::Video, pts: Time, turn: u8) -> Result<Frame> {
    let (w, h) = (raw.width(), raw.height());
    let shrink = (w.max(h) as f64 / PICTURE_MAX.load(Relaxed) as f64).max(1.0);
    let side = |v: u32| ((v as f64 / shrink) as u32 & !1).max(2);
    let size = (side(w), side(h));
    let convert = |from: &frame::Video, format, (width, height): (u32, u32)| -> Result<frame::Video> {
        let flags = software::scaling::Flags::BILINEAR;
        let (fw, fh) = (from.width(), from.height());
        let mut scaler = software::scaling::Context::get(from.format(), fw, fh, format, width, height, flags)?;
        let mut out = frame::Video::empty();
        scaler.run(from, &mut out)?;
        Ok(out)
    };
    let mut rgba = convert(raw, Pixel::RGBA, size)?;
    let nv12 = match orientation(raw) {
        None => convert(raw, Pixel::NV12, size)?,
        Some(matrix) => {
            rgba = reorient(&rgba, matrix);
            convert(&rgba, Pixel::NV12, (rgba.width(), rgba.height()))?
        }
    };
    let width = rgba.width() as usize;
    let alpha: Vec<u8> = rgba
        .data(0)
        .chunks(rgba.stride(0))
        .take(rgba.height() as usize)
        .flat_map(|row| row[..width * 4].iter().skip(3).step_by(4).copied())
        .collect();
    Ok(Frame {
        pts,
        nv12,
        colour: Colour {
            bt709: false,
            full_range: false,
        },
        turn,
        // An opaque picture can go straight to the screen.
        alpha: alpha.iter().any(|&a| a < 255).then_some(alpha),
    })
}

/// `rgba` turned and mirrored as the display matrix entries from `orientation` say.
fn reorient(rgba: &frame::Video, [a, b, c, d]: [i32; 4]) -> frame::Video {
    let (w, h) = (rgba.width() as i32, rgba.height() as i32);
    let (ow, oh) = if a == 0 { (h, w) } else { (w, h) };
    let mut out = frame::Video::new(Pixel::RGBA, ow as u32, oh as u32);
    let (stride, out_stride) = (rgba.stride(0), out.stride(0));
    let (from, to) = (rgba.data(0), out.data_mut(0));
    for y in 0..oh {
        for x in 0..ow {
            // Twice the distance from the centre, so that pixel centres are whole numbers.
            let (p, q) = (2 * x + 1 - ow, 2 * y + 1 - oh);
            let (sx, sy) = ((a * p + b * q + w - 1) / 2, (c * p + d * q + h - 1) / 2);
            let at = sy as usize * stride + sx as usize * 4;
            to[y as usize * out_stride + x as usize * 4..][..4].copy_from_slice(&from[at..at + 4]);
        }
    }
    out
}

/// An interlaced frame holds two moments, which comb where something moved between them. There lines of the
/// second field are lighter or darker than both lines of the first around them, and are filled from them;
/// where the picture stood still both fields stay, with all their detail. Combing shows on one line of the
/// second field after another, so a line that stands out alone, like a hairline in a caption, is detail.
/// Only this frame is read, so a picture looks the same however it was reached, by playing or by a jump, in
/// the preview and in the export.
fn keep_one_field(nv12: &mut frame::Video, top_first: bool) -> Result<()> {
    // The decoder may still be predicting other pictures from this one.
    ensure!(
        // SAFETY: `nv12` is a frame of our own with its buffers.
        unsafe { ff::ffi::av_frame_make_writable(nv12.as_mut_ptr()) } >= 0,
        "out of memory"
    );
    for plane in 0..2 {
        let stride = nv12.stride(plane);
        let height = nv12.plane_height(plane) as usize;
        let data = nv12.data_mut(plane);
        // Which bytes of a second field line comb. Every one is read before its line is filled.
        let combing = |data: &[u8], y: usize, out: &mut [u8]| {
            let line = |y: usize| &data[y * stride..][..stride];
            let above = y.checked_sub(1);
            let below = Some(y + 1).filter(|&b| b < height);
            // An edge line has one neighbour, used for both.
            match (above.or(below), below.or(above)) {
                (Some(a), Some(b)) if y < height => comb(line(y), line(a), line(b), out),
                _ => out.fill(0),
            }
        };
        let first = usize::from(top_first);
        let (mut last, mut mine, mut next) = (vec![0; stride], vec![0; stride], vec![0; stride]);
        combing(data, first, &mut mine);
        for y in (first..height).step_by(2) {
            combing(data, y + 2, &mut next);
            let (before, from) = data.split_at_mut(y * stride);
            let (line, after) = from.split_at_mut(stride);
            let above = (y > 0).then(|| &before[(y - 1) * stride..]);
            let below = (y + 1 < height).then(|| &after[..stride]);
            if let (Some(above), Some(below)) = (above.or(below), below.or(above)) {
                for ((((v, &a), &b), &m), (&l, &n)) in line
                    .iter_mut()
                    .zip(above)
                    .zip(below)
                    .zip(&mine)
                    .zip(last.iter().zip(&next))
                {
                    let middle = ((a as u16 + b as u16 + 1) >> 1) as u8;
                    let mask = m & (l | n);
                    *v = (middle & mask) | (*v & !mask);
                }
            }
            (last, mine, next) = (mine, next, last);
        }
    }
    Ok(())
}

/// 255 where the byte of `line` is lighter or darker than both `above` and `below`, else 0. A function of its
/// own: inlined into the loop over lines it was not vectorised, and took 2.5 ms of a 1080p picture.
fn comb(line: &[u8], above: &[u8], below: &[u8], out: &mut [u8]) {
    // By more than this it is combing, not noise.
    const COMB: u8 = 12;
    for (((&v, &a), &b), out) in line.iter().zip(above).zip(below).zip(out) {
        // How far it stands out beyond both neighbours, either way.
        let beyond = a.min(b).saturating_sub(v) | v.saturating_sub(a.max(b));
        // A mask, not a branch, so that it runs on whole vectors.
        *out = 0u8.wrapping_sub(u8::from(beyond > COMB));
    }
}
/// One CUDA device for every decoder: each of its own would cost a context and its memory.
fn cuda() -> Option<Device> {
    static DEVICE: std::sync::OnceLock<Option<Device>> = std::sync::OnceLock::new();
    *DEVICE.get_or_init(|| {
        let mut device = std::ptr::null_mut();
        // SAFETY: `device` is an out parameter that the call fills, the other arguments are the defaults.
        let made = unsafe {
            ff::ffi::av_hwdevice_ctx_create(
                &mut device,
                ff::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            )
        };
        (made >= 0).then_some(Device(device))
    })
}

#[derive(Clone, Copy)]
struct Device(*mut ff::ffi::AVBufferRef);
// SAFETY: a reference counted FFmpeg buffer, never freed, whose counting is atomic.
unsafe impl Send for Device {}
// SAFETY: as above.
unsafe impl Sync for Device {}

/// Memory for pictures copied off the GPU, used again and again like a decoder's own. A fresh buffer
/// for every picture made the conversions that read it run at uneven speed: a 4K export at 1.2x to 1.9x.
struct Pool {
    pool: *mut ff::ffi::AVBufferPool,
    size: usize,
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Buffers still in use are freed when they come back.
        // SAFETY: the pool was made by `av_buffer_pool_init` and is uninitialised once, here.
        unsafe { ff::ffi::av_buffer_pool_uninit(&mut self.pool) }
    }
}

/// A picture in GPU memory copied into system memory, in the format it was decoded in (NV12 or P010).
fn download(pool: &mut Option<Pool>, gpu: &frame::Video) -> Result<frame::Video> {
    let mut out = frame::Video::empty();
    // SAFETY: `gpu` is a decoded picture in GPU memory, so its `hw_frames_ctx` is set and holds an
    // `AVHWFramesContext`. `out` is empty and owns what is put in it: a buffer from the pool, whose reference
    // `out` frees, filled with a layout of that size.
    unsafe {
        let frames = (*(*gpu.as_ptr()).hw_frames_ctx).data as *const ff::ffi::AVHWFramesContext;
        let format = (*frames).sw_format;
        let (w, h) = (gpu.width() as i32, gpu.height() as i32);
        let size = ff::ffi::av_image_get_buffer_size(format, w, h, 64);
        ensure!(size > 0, "GPU picture of unknown size");
        let size = size as usize;
        if pool.as_ref().is_none_or(|p| p.size != size) {
            *pool = Some(Pool {
                pool: ff::ffi::av_buffer_pool_init(size, None),
                size,
            });
        }
        let buffer = ff::ffi::av_buffer_pool_get(pool.as_ref().unwrap().pool);
        ensure!(!buffer.is_null(), "out of memory");
        let f = out.as_mut_ptr();
        (*f).buf[0] = buffer;
        let filled = ff::ffi::av_image_fill_arrays(
            (*f).data.as_mut_ptr(),
            (*f).linesize.as_mut_ptr(),
            (*buffer).data,
            format,
            w,
            h,
            64,
        );
        ensure!(filled >= 0, "GPU copy failed");
        ((*f).format, (*f).width, (*f).height) = (format as i32, w, h);
        ensure!(
            ff::ffi::av_hwframe_transfer_data(f, gpu.as_ptr(), 0) >= 0,
            "GPU copy failed"
        );
        ensure!(ff::ffi::av_frame_copy_props(f, gpu.as_ptr()) >= 0, "GPU copy failed");
    }
    Ok(out)
}

/// Memory for `behind`: some 80 pictures of 1080p, 20 of 4K.
const BEHIND: usize = 256 << 20;

// SAFETY: the scaler is a raw pointer that this struct alone owns.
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
        let stored = crate::stored_size(&stream.parameters()).0;
        let wide = square_width(&input, &stream, stored);
        let demux = Demux::new(input, index);
        let nvdec = matches!(id, codec::Id::H264 | codec::Id::HEVC | codec::Id::VP9 | codec::Id::AV1);
        if hardware
            && nvdec
            && let Some(device) = cuda()
        {
            let mut context = demux.decoder()?;
            // SAFETY: `device` is a live buffer that is never freed; the decoder takes a reference of its own.
            unsafe { (*context.as_mut_ptr()).hw_device_ctx = ff::ffi::av_buffer_ref(device.0) };
            // Pictures in flight on the GPU while the last is used. More threads make each jump wait longer.
            context.set_threading(codec::threading::Config {
                kind: codec::threading::Type::Frame,
                count: 3,
            });
            let decoder = context.video()?;
            return Ok(Self::new(demux, decoder, true, turn, picture, wide));
        }
        let mut context = demux.decoder()?;
        context.set_threading(codec::threading::Config {
            kind: codec::threading::Type::Frame,
            count: 0,
        });
        let decoder = context.video()?;
        Ok(Self::new(demux, decoder, false, turn, picture, wide))
    }

    fn new(demux: Demux, decoder: decoder::Video, hardware: bool, turn: u8, picture: bool, wide: u32) -> Self {
        Self {
            demux,
            decoder,
            hardware,
            turn,
            scaler: None,
            downloads: None,
            picture,
            wide,
            current: None,
            next: None,
            from: 0,
            behind: VecDeque::new(),
            backwards: false,
            landed: None,
            seeks: 0,
        }
    }

    fn decode(&mut self) -> Result<Option<Picture>> {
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
        if self.hardware {
            // FFmpeg falls back to the CPU on its own for a format NVDEC lacks, without threads: refuse it.
            ensure!(raw.format() == Pixel::CUDA, "not decoded on the GPU");
        }
        let pts = self.demux.time(raw.timestamp().context("frame without a time")?);
        if self.picture {
            return Ok(Some(Picture::Ready(Arc::new(still_frame(&raw, pts, self.turn)?))));
        }
        Ok(Some(Picture::Decoded { pts, raw }))
    }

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
        // A file that stores no width until it is decoded has square pixels.
        let width = if self.wide >= 2 { self.wide } else { raw.width() };
        let hdr = matches!(
            raw.color_transfer_characteristic(),
            color::TransferCharacteristic::SMPTE2084 | color::TransferCharacteristic::ARIB_STD_B67
        );
        let mut nv12 = if hdr {
            (bt709, full_range) = (true, false);
            hdr::to_sdr(&raw, width)?
        } else if raw.format() == Pixel::NV12 && raw.width() == width {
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
        Ok(Arc::new(Frame {
            pts,
            nv12,
            colour: Colour { bt709, full_range },
            turn: self.turn,
            alpha: None,
        }))
    }

    /// The current picture, ready to show.
    fn shown(&mut self) -> Result<Arc<Frame>> {
        let current = self.current.take().expect("restart leaves a frame");
        let frame = self.finish(current)?;
        self.current = Some(Picture::Ready(frame.clone()));
        Ok(frame)
    }

    fn restart(&mut self, t: Time) -> Result<()> {
        // A fresh file is already at its start, and some containers cannot seek to before their first packet.
        self.behind.clear();
        // A seek may land on a keyframe shown after `t`: in a broadcast stream, which has no index, or in an
        // open GOP, whose first pictures come after its keyframe and need the GOP before. Then start earlier.
        let mut back = 0;
        loop {
            if self.current.is_some() || t > 0 {
                self.seeks += 1;
                self.demux.seek((t - back).max(0))?;
                self.decoder.flush();
            }
            self.current = self.decode()?;
            let late = self.current.as_ref().is_none_or(|first| first.pts() > t);
            if !late || t - back <= 0 || back >= 16 * SECOND {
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
        let next = self.finish(next)?;
        (self.from, self.current) = (next.pts, Some(Picture::Ready(next.clone())));
        self.next = self.decode()?;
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
        self.demux.indexed_key(t).or_else(|| {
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
        // A forward jump can skip most of a GOP even inside the usual read-ahead window.
        let crosses_key = self.next.as_ref().is_some_and(|next| {
            let worthwhile = next.pts() + SECOND / 4;
            t > worthwhile && self.demux.indexed_key(t).is_some_and(|key| key > worthwhile)
        });
        if crosses_key || !self.is_near(t) {
            // A step back, not a jump to somewhere earlier: only then are the pictures before `t` wanted.
            let oldest = self.oldest();
            self.backwards = self.current.is_some() && t < oldest && oldest - t < SECOND;
            self.restart(t)?;
        } else if t < self.from {
            let before = self.behind.partition_point(|f| f.pts <= t);
            return Ok(Some(self.behind[before - 1].clone()));
        }
        // Pictures well before `t` are never shown. Reading backwards, those that fit in `behind` are.
        let margin = match (&self.current, &self.next) {
            (Some(c), Some(n)) if self.backwards => (n.pts() - c.pts()) * c.kept() as Time,
            _ => SECOND / 10,
        };
        self.demux.skip_before = t - margin;
        if !self.read_to(t, give_up)? {
            return Ok(None);
        }
        // A gap longer than the margin: the picture for `t` may be one that was left out.
        let current = self.position();
        if self.demux.dropped.is_some_and(|d| d > current && d <= t) {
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
            self.backwards = false;
            self.restart(t)?;
            return self.shown();
        }
        let (began, pictures) = (Instant::now(), Cell::new(0));
        // At least one picture, so that each glimpse gets further.
        let give_up = || {
            pictures.set(pictures.get() + 1);
            pictures.get() > 1 && began.elapsed() >= GLIMPSE
        };
        match self.frame_until(t, &give_up)? {
            Some(frame) => Ok(frame),
            None => self.shown(),
        }
    }

    /// `frame_at(t)`, and the time from which the picture after it shows: until then it is the answer for any
    /// time after its own.
    pub fn frame_span(&mut self, t: Time) -> Result<(Arc<Frame>, Time)> {
        let frame = self.frame_at(t)?;
        let end = if frame.pts >= self.from {
            self.next.as_ref().map_or(Time::MAX, Picture::pts)
        } else {
            // One of those kept for reading backwards: the one after it is in `behind` or is the current.
            self.behind
                .iter()
                .map(|f| f.pts)
                .find(|&p| p > frame.pts)
                .unwrap_or(self.from)
        };
        Ok((frame, end))
    }

    /// False when `give_up` stopped it before `t`.
    fn read_to(&mut self, t: Time, give_up: &dyn Fn() -> bool) -> Result<bool> {
        while self.next.as_ref().is_some_and(|n| n.pts() <= t) {
            if give_up() {
                return Ok(false);
            }
            if self.backwards
                && let Some(passed) = self.current.take()
            {
                // Pictures kept must follow each other with none left out.
                if passed.pts() < self.demux.skip_before {
                    self.behind.clear();
                } else {
                    if self.behind.len() >= passed.kept() {
                        self.behind.pop_front();
                    }
                    let passed = self.finish(passed)?;
                    self.behind.push_back(passed);
                }
            }
            self.current = self.next.take();
            self.from = self.current.as_ref().unwrap().pts();
            self.next = self.decode()?;
        }
        Ok(true)
    }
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
/// `taken` already serve other layers of this one. SettingsFile by file, not by layer, so that a layer coming or
/// going does not reopen the others.
pub fn pooled<R: Reader>(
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
/// the timeline. Stops when `each` returns false.
pub fn thumbnails(path: &Path, times: &[Time], mut each: impl FnMut(u32, u32, Vec<u8>) -> bool) -> Result<()> {
    let mut cursor = Cursor::open(path)?;
    for &t in times {
        let frame = cursor.frame_at(t)?;
        let (width, height, pixels) = shrunk(&frame, (160, 90), false)?;
        if !each(width, height, pixels) {
            break;
        }
    }
    Ok(())
}
