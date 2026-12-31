//! Reading the packets of one stream of a file.
use crate::is_picture;
use crate::pool::{FULL, leave_some};
use anyhow::{Context, Result, ensure};
use ff::codec::packet::Mut as _;
use ff::util::mathematics::rescale::{Rescale as _, TIME_BASE};
use ff::{Packet, codec, decoder, format, media::Type, util::error::EAGAIN, util::error::ENOMEM};
use ffmpeg_next as ff;
use one_core::{SECOND, Time, tick_time, ticks_in};
use std::ffi::CString;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Where the container starts, in AV_TIME_BASE units: zero when it does not say.
pub(crate) fn container_start(input: &format::context::Input) -> i64 {
    // SAFETY: reads one integer of the open context.
    let start = unsafe { (*input.as_ptr()).start_time };
    if start == ff::ffi::AV_NOPTS_VALUE { 0 } else { start }
}

/// FFmpeg takes names in UTF-8, and its wrapper panics at any other.
pub(crate) fn check_name(path: &Path) -> Result<()> {
    ensure!(
        path.to_str().is_some(),
        "파일 이름을 읽을 수 없습니다: {}",
        path.display()
    );
    Ok(())
}

/// The kinds of file that are read: films, sound and pictures. A path may come from a project someone else made, and a
/// file may be anything under any name. Left out is what only points at other files or servers (DASH, HLS, IMF, SDP,
/// concat): Windows would sign in to a server such a list names, and FFmpeg crashes when two threads open a DASH file.
const FORMATS: &str = "3g2,3gp,asf,avi,cine,dhav,dv,flv,gxf,ivf,ivr,kux,live_flv,lxf,m4a,matroska,mj2,mlv,mov,mp4,\
    mpeg,mpegts,mpegtsraw,mxf,mxg,nsv,nut,nuv,ogg,pva,r3d,rm,ser,swf,ty,webm,wtv,yuv4mpegpipe,\
    apv,av1,avs2,avs3,cavsvideo,dirac,dnxhd,evc,h261,h263,h264,hevc,m4v,mjpeg,mjpeg_2000,mpegvideo,obu,vc1,vc1test,vvc,\
    bink,flic,roq,smk,\
    aa,aac,aax,ac3,ac4,act,aiff,amr,amrnb,amrwb,apac,ape,aptx,aptx_hd,au,avr,bonk,caf,dsf,dss,dts,dtshd,eac3,flac,\
    g722,gsm,iamf,iff,ilbc,ircam,lc3,libgme,libopenmpt,loas,mlp,mmf,mp3,mpc,mpc8,nistsphere,oma,osq,pvf,qcp,qoa,rka,\
    sbc,shn,sox,spdif,tak,truehd,tta,voc,vqf,w64,wav,wavarc,wsd,wv,xwma,\
    alias_pix,apng,brender_pix,fits,gif,ico,image2,jpeg_mpf,jpegxl_anim,webp_anim,\
    bmp_pipe,cri_pipe,dds_pipe,dpx_pipe,exr_pipe,gem_pipe,gif_pipe,hdr_pipe,j2k_pipe,jpeg_pipe,jpegls_pipe,\
    jpegxl_pipe,jpegxs_pipe,pam_pipe,pbm_pipe,pcx_pipe,pfm_pipe,pgm_pipe,pgmyuv_pipe,pgx_pipe,phm_pipe,photocd_pipe,\
    pictor_pipe,png_pipe,ppm_pipe,psd_pipe,qdraw_pipe,qoi_pipe,rw2_pipe,sgi_pipe,sunrast_pipe,svg_pipe,tiff_pipe,\
    vbn_pipe,webp_pipe,xbm_pipe,xpm_pipe,xwd_pipe";

/// Opens what FFmpeg calls `url`, by none but these of its `protocols`.
pub(crate) fn open_by(protocols: &str, url: &Path) -> Result<format::context::Input, ff::Error> {
    let mut options = ff::Dictionary::new();
    options.set("format_whitelist", FORMATS);
    options.set("protocol_whitelist", protocols);
    let url = url.to_str().and_then(|url| CString::new(url).ok());
    let url = url.ok_or(ff::Error::InvalidData)?;
    // SAFETY: the name ends in a zero. FFmpeg takes the options and gives back those it did not know, which are freed.
    // What it opened belongs to `Input` alone.
    let mut input = unsafe {
        let (mut input, mut options) = (std::ptr::null_mut(), options.disown());
        let opened = ff::ffi::avformat_open_input(&mut input, url.as_ptr(), std::ptr::null(), &mut options);
        ff::Dictionary::own(options);
        if opened < 0 {
            return Err(opened.into());
        }
        format::context::Input::wrap(input)
    };
    // Of a picture file it would decode the whole picture, which is decoded again to be shown.
    if !is_picture(&input) {
        // SAFETY: the context is open and this is the only way to it.
        let found = unsafe { ff::ffi::avformat_find_stream_info(input.as_mut_ptr(), std::ptr::null_mut()) };
        if found < 0 {
            return Err(found.into());
        }
    }
    Ok(input)
}

/// About what a decoder of a 1080p film takes.
const DECODER: usize = 64 << 20;

/// A file on this computer or a shared folder: `http://...` and the like in a project are not asked for.
pub(crate) fn open(path: &Path) -> Result<format::context::Input> {
    // A project may have any number of layers at once, each with its file open and a decoder: past what fits, an error and
    // not the end of the program.
    leave_some(DECODER)?;
    check_name(path)?;
    // For the name of a numbered picture FFmpeg asks the server whatever the protocols are. One letter is a drive.
    let scheme = path.to_str().and_then(|p| p.split_once(':')).map_or("", |(s, _)| s);
    ensure!(
        scheme.len() < 2 || scheme.contains(['/', '\\']),
        "파일이 아닌 주소는 열 수 없습니다: {}",
        path.display()
    );
    open_by("file", path).with_context(|| format!("open {}", path.display()))
}

/// The next packet of any stream, or None at the end. A file that was cut off ends where it was cut; one that
/// cannot be read any more (a drive or a network that is gone) has not ended, and is an error.
pub(crate) fn read_packet(input: &mut format::context::Input) -> Result<Option<Packet>> {
    let mut packet = Packet::empty();
    loop {
        match packet.read(input) {
            Ok(()) => return Ok(Some(packet)),
            Err(ff::Error::Eof) => return Ok(None),
            // A damaged stretch: the demuxer goes on behind it.
            Err(ff::Error::InvalidData) => {}
            Err(e) => return Err(e).context("read the file"),
        }
    }
}

/// For as long as a picture file is decoded: the others wait, since a large one takes gigabytes on the way to what is
/// kept of it.
pub(crate) fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives a decoder memory as FFmpeg does by itself, unless that would leave next to nothing: a video of 100 KB may hold
/// pictures of 400 MB. Sound, and pictures on the GPU, have no size here and are not looked at.
unsafe extern "C" fn give(context: *mut ff::ffi::AVCodecContext, frame: *mut ff::ffi::AVFrame, flags: i32) -> i32 {
    // SAFETY: called by the decoder with its context and a frame whose size it has set; the first function only
    // calculates, the second is what is called without this one.
    unsafe {
        let size = ff::ffi::av_image_get_buffer_size((*context).pix_fmt, (*frame).width, (*frame).height, 1);
        match leave_some(size.max(0) as usize) {
            Ok(()) => ff::ffi::avcodec_default_get_buffer2(context, frame, flags),
            Err(_) => ff::ffi::AVERROR(ENOMEM),
        }
    }
}

/// How many packets in a row may fail to decode: a damaged spot in a long recording is skipped, a file or a
/// decoder that gives nothing but errors is a failure.
pub(crate) const DAMAGED: u32 = 50;

/// One demuxer for one stream.
pub(crate) struct Demux {
    input: format::context::Input,
    index: usize,
    time_base: ff::Rational,
    /// Container start, so that all streams of a file share one zero.
    pub(crate) origin: i64,
    eof: bool,
    /// Pictures before this time that nothing else is built from are not sent to the decoder.
    pub(crate) skip_before: Time,
    /// The latest time among those left out since the last seek.
    pub(crate) dropped: Option<Time>,
    pub(crate) skipped: u32,
    /// Every picture sent comes out of the decoder, also before `skip_before`: a glimpse stops at any of them.
    pub(crate) all_come_out: bool,
    /// How many before `skip_before` were sent.
    passed: u32,
    /// How slices are told apart in this stream, when unreferenced pictures can be: see `slice_framing`.
    framing: Option<Framing>,
    /// A seek in a stream without an index (MPEG-TS) lands anywhere: pictures before the next keyframe
    /// would decode as garbage. True from a seek in a video stream until a keyframe is sent.
    wait_key: bool,
    /// The container listed this stream's keyframes when it was opened. An index that a demuxer builds only
    /// as it reads holds what was read, and says nothing of the stretches between.
    indexed: bool,
    /// AVI: the times are those of decoding, not of showing.
    pub(crate) unordered: bool,
    /// The decoding time of the last packet read.
    pub(crate) sent: Option<Time>,
}

impl Demux {
    pub(crate) fn new(mut input: format::context::Input, index: usize) -> Self {
        // Matroska reads its index (cues, at the end of a recording) at the first seek. That lands on the first keyframe,
        // and sound may begin before it.
        let video = input.stream(index).unwrap().parameters().medium() == Type::Video;
        if video && input.format().name().contains("matroska") {
            let _ = input.seek(0, ..1);
        }
        let indexed = lists_keyframes(&input, index);
        let stream = input.stream(index).unwrap();
        let (time_base, framing) = (stream.time_base(), slice_framing(stream.parameters()));
        let origin = container_start(&input);
        Self {
            indexed,
            unordered: input.format().name() == "avi",
            sent: None,
            input,
            index,
            time_base,
            origin,
            eof: false,
            skip_before: Time::MIN,
            dropped: None,
            skipped: 0,
            all_come_out: false,
            passed: 0,
            framing,
            wait_key: false,
        }
    }

    pub(crate) fn time(&self, ts: i64) -> Time {
        let absolute =
            ts as i128 * self.time_base.numerator() as i128 * SECOND as i128 / self.time_base.denominator() as i128;
        absolute as Time - tick_time(self.origin, ff::ffi::AV_TIME_BASE)
    }

    /// The keyframe at or before `t` in the container's index, which a seek to `t` lands on. None without an index
    /// listed at opening (MPEG-TS) or before its first entry. A file that
    /// reorders pictures may list a keyframe by its decoding time, a few pictures before it shows.
    pub(crate) fn indexed_key(&self, t: Time) -> Option<Time> {
        if !self.indexed {
            return None;
        }
        let stream = self.input.stream(self.index)?;
        let ts = (t as i128 + tick_time(self.origin, ff::ffi::AV_TIME_BASE) as i128)
            * self.time_base.denominator() as i128
            / (self.time_base.numerator() as i128 * SECOND as i128).max(1);
        // SAFETY: the stream belongs to the open input, which `&self` keeps alive and nothing else changes
        // meanwhile. The lookup is a binary search that only reads the index (FFmpeg asks for a mutable pointer
        // without writing through it), and the entry it returns is read before the input is touched again.
        let found = unsafe {
            let entry = ff::ffi::avformat_index_get_entry_from_timestamp(
                stream.as_ptr().cast_mut(),
                ts.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
                ff::ffi::AVSEEK_FLAG_BACKWARD,
            );
            (!entry.is_null()).then(|| (*entry).timestamp)
        };
        found.map(|ts| self.time(ts))
    }

    pub(crate) fn seek(&mut self, to: Time) -> Result<()> {
        // FFmpeg keeps an error of the drive and gives it again at the end of the file, long after the drive is back.
        self.input.clear_eof();
        let ts = ticks_in(to, ff::ffi::AV_TIME_BASE) + self.origin;
        let video = self.input.stream(self.index).unwrap().parameters().medium() == Type::Video;
        if to <= 0 && self.input.format().name() == "mpegts" {
            // Without an index a seek by time is a guess, which can land past the first keyframe even for 0.
            // SAFETY: the context is open and `&mut self` is the only way to it.
            let done = unsafe { ff::ffi::av_seek_frame(self.input.as_mut_ptr(), -1, 0, ff::ffi::AVSEEK_FLAG_BYTE) };
            ensure!(done >= 0, "seek to the start failed");
        } else {
            self.input.seek(ts, ..ts + 1)?;
            // It went by the picture's keyframes. Where none comes before, sound from here to the first is behind it.
            if !video && !self.key_of_picture(ts) && !self.seek_own(ts) {
                self.input.seek(ts, ..ts + 1)?;
            }
        }
        self.eof = false;
        (self.skip_before, self.dropped) = (Time::MIN, None);
        self.wait_key = video;
        Ok(())
    }

    /// Whether the stream that a seek goes by lists a keyframe at or before `ts`, in AV_TIME_BASE units.
    fn key_of_picture(&mut self, ts: i64) -> bool {
        // SAFETY: the context is open and `&mut self` is the only way to it; the stream found belongs to it, and the
        // lookup only reads its index.
        unsafe {
            let context = self.input.as_mut_ptr();
            let Ok(main) = usize::try_from(ff::ffi::av_find_default_stream_index(context)) else {
                return false;
            };
            let stream = *(*context).streams.add(main);
            let ts = ts.rescale(TIME_BASE, ff::Rational::from((*stream).time_base));
            !ff::ffi::avformat_index_get_entry_from_timestamp(stream, ts, ff::ffi::AVSEEK_FLAG_BACKWARD).is_null()
        }
    }

    /// Goes to `ts`, in AV_TIME_BASE units, by this stream's own packets. False when the file cannot.
    fn seek_own(&mut self, ts: i64) -> bool {
        let ts = ts.rescale(TIME_BASE, self.time_base);
        // SAFETY: the context is open, `&mut self` is the only way to it and it has a stream of this index.
        unsafe {
            ff::ffi::av_seek_frame(
                self.input.as_mut_ptr(),
                self.index as i32,
                ts,
                ff::ffi::AVSEEK_FLAG_BACKWARD,
            ) >= 0
        }
    }

    /// A decoder for this stream, not yet opened, that knows the packet time base.
    pub(crate) fn decoder(&self) -> Result<decoder::Decoder> {
        let stream = self.input.stream(self.index).unwrap();
        let mut decoder = codec::context::Context::from_parameters(stream.parameters())?.decoder();
        decoder.set_packet_time_base(self.time_base);
        // SAFETY: sets one field of a context that is not open yet.
        unsafe { (*decoder.as_mut_ptr()).get_buffer2 = Some(give) };
        Ok(decoder)
    }

    /// Sends the next packet, or end of stream. False once there is nothing left to send.
    pub(crate) fn feed(&mut self, decoder: &mut decoder::Opened) -> Result<bool> {
        if self.eof {
            return Ok(false);
        }
        match self.packet()? {
            Some(packet) => decoder.send_packet(&packet)?,
            None => {
                self.eof = true;
                decoder.send_eof()?;
            }
        }
        Ok(true)
    }

    /// The decoder's next frame, reading on as far as it takes. False after the last one.
    pub(crate) fn decode(&mut self, decoder: &mut decoder::Opened, frame: &mut ff::Frame) -> Result<bool> {
        let mut damaged = 0;
        loop {
            let sent = match decoder.receive_frame(frame) {
                Ok(()) => return Ok(true),
                Err(ff::Error::Eof) => return Ok(false),
                Err(ff::Error::Other { errno: EAGAIN }) => match self.packet()? {
                    Some(packet) => decoder.send_packet(&packet),
                    None => decoder.send_eof(),
                },
                // The frames after a damaged one may be in the decoder already: they are asked for before more is sent.
                Err(e) => Err(e),
            };
            if let Err(e) = sent {
                // SAFETY: reads one pointer of the open decoder, which only `only_cuda` sets.
                let refused = unsafe { !(*decoder.as_ptr()).opaque.is_null() };
                ensure!(!refused, "not decoded on the GPU");
                ensure!(e != ff::Error::Other { errno: ENOMEM }, FULL);
                damaged += 1;
                if damaged > DAMAGED {
                    return Err(e).context("decode");
                }
            }
        }
    }

    /// The next packet of this stream that is worth decoding, or None at the end.
    fn packet(&mut self) -> Result<Option<Packet>> {
        while let Some(mut packet) = read_packet(&mut self.input)? {
            if packet.stream() != self.index || self.wait_key && !packet.is_key() {
                continue;
            }
            self.wait_key = false;
            self.sent = packet.dts().map(|ts| self.time(ts));
            // One before a long gap may be the answer.
            let length = match self.time(packet.duration()) - self.time(0) {
                length @ 1.. => 2 * length,
                _ => SECOND / 10,
            };
            if let Some(t) = packet.pts().map(|ts| self.time(ts))
                && t.saturating_add(length) < self.skip_before
            {
                let framing = self.framing;
                if packet
                    .data()
                    .is_some_and(|data| framing.is_some_and(|framing| unreferenced(data, framing)))
                {
                    self.dropped = self.dropped.max(Some(t));
                    self.skipped += 1;
                    continue;
                }
                // Others are built from the rest. Waiting for each to come out would leave the GPU idle, but some
                // have to: a caller may give up there.
                self.passed += 1;
                if !self.all_come_out && !self.passed.is_multiple_of(8) {
                    self.dropped = self.dropped.max(Some(t));
                    // SAFETY: sets one bit of a packet this function owns.
                    unsafe { (*packet.as_mut_ptr()).flags |= ff::ffi::AV_PKT_FLAG_DISCARD };
                }
            }
            return Ok(Some(packet));
        }
        Ok(None)
    }
}

/// Whether the container listed the stream's keyframes. A demuxer also lists those it reads (Matroska without
/// cues, from a recorder that crashed, and FLV), so entries only up to where the file was read are not a list.
fn lists_keyframes(input: &format::context::Input, index: usize) -> bool {
    let Some(stream) = input.stream(index) else {
        return false;
    };
    let format = input.format();
    // SAFETY: the stream and the reading context belong to the open input borrowed here, which nothing changes
    // meanwhile; the count, the last entry and the number of bytes read are only read.
    let (count, last, read) = unsafe {
        let count = ff::ffi::avformat_index_get_entries_count(stream.as_ptr());
        let last = ff::ffi::avformat_index_get_entry(stream.as_ptr().cast_mut(), count - 1);
        let io = (*input.as_ptr()).pb;
        if last.is_null() || io.is_null() {
            return false;
        }
        (count, (*last).pos, (*io).bytes_read)
    };
    // The seek at opening reads a Matroska file on to its second keyframe: a single one is all there are.
    let only = count == 1 && format.name().contains("matroska") && input.duration() > 0;
    // MPEG program streams list what they came across while guessing the length, at the start and at the end.
    format.name() != "mpeg" && (only || last > read)
}

/// How to find the slices of a stream whose packets say which pictures nothing else is built from.
#[derive(Clone, Copy)]
struct Framing {
    /// The size of the length before each unit (MP4, MKV), or None for start codes (MPEG-TS).
    length: Option<usize>,
    /// HEVC only: the highest temporal layer. Only pictures in it can go, since higher layers may use the rest.
    top_layer: Option<u8>,
}

/// `Some` for streams whose packets say which pictures are unreferenced.
fn slice_framing(stream: codec::Parameters) -> Option<Framing> {
    let id = stream.id();
    if !matches!(id, codec::Id::H264 | codec::Id::HEVC) {
        return None;
    }
    // SAFETY: `stream` keeps its parameters alive; the extradata is `extradata_size` bytes long when it is not
    // null, which a size of 5 or more shows, and nothing writes to it while it is read.
    let extra = unsafe {
        let p = &*stream.as_ptr();
        // The second field of an interlaced pair may be unreferenced while its first is not.
        use ff::ffi::AVFieldOrder::*;
        if !matches!(p.field_order, AV_FIELD_UNKNOWN | AV_FIELD_PROGRESSIVE) || p.extradata_size < 5 {
            return None;
        }
        std::slice::from_raw_parts(p.extradata, p.extradata_size as usize)
    };
    if id == codec::Id::H264 {
        return Some(Framing {
            length: (extra[0] == 1).then(|| (extra[4] & 3) as usize + 1),
            top_layer: None,
        });
    }
    // HEVC: the hvcC record. Start code streams have no record to read the layer count from.
    let layers = (*extra.get(21)? >> 3) & 7;
    (extra[0] == 1 && layers > 0).then(|| Framing {
        length: Some((extra[21] & 3) as usize + 1),
        top_layer: Some(layers - 1),
    })
}

/// True when the packet has slices and none of them is used by another picture.
fn unreferenced(mut data: &[u8], framing: Framing) -> bool {
    let mut slices = false;
    loop {
        let unit = match framing.length {
            Some(n) => {
                let Some((size, rest)) = data.split_at_checked(n) else {
                    break;
                };
                let size = size.iter().fold(0usize, |a, &b| a << 8 | b as usize);
                let Some((unit, rest)) = rest.split_at_checked(size) else {
                    return false;
                };
                data = rest;
                unit
            }
            None => {
                let Some(at) = data.windows(3).position(|w| w == [0, 0, 1]) else {
                    break;
                };
                data = &data[at + 3..];
                data
            }
        };
        let Some(&header) = unit.first() else { continue };
        let free = match framing.top_layer {
            // nal_ref_idc 0 on a slice (types 1 to 5).
            None => matches!(header & 0x1f, 1..=5).then_some(header & 0x60 == 0),
            // A slice (types 0 to 31) of the base layer, of a sub-layer non-reference type (even, up to 14),
            // in the top temporal layer.
            Some(top) => {
                let kind = (header >> 1) & 0x3f;
                let second = unit.get(1).copied().unwrap_or(0);
                (kind < 32).then(|| {
                    kind % 2 == 0 && kind <= 14 && (header & 1) << 5 | second >> 3 == 0 && (second & 7) == top + 1
                })
            }
        };
        match free {
            Some(true) => slices = true,
            Some(false) => return false,
            None => {}
        }
    }
    slices
}

#[cfg(test)]
#[path = "tests/skip.rs"]
mod skip_tests;
