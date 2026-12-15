//! Everything that touches FFmpeg: probing, decoding, mixing, export.

mod audio;
mod compose;
mod dsp;
mod export;
mod hdr;
mod look;
mod matte;
mod motion;
mod proxy;
mod render;
mod scope;
mod setup;
mod speech;
mod still;
mod text;
mod video;
mod wav;

pub use audio::{MASTER, Mixer, peaks};
pub use compose::{Canvas, Item, Placement, colours, place, rgb, shrunk};
pub use dsp::Loudness;
pub use export::{Codec, Export, YOUTUBE_LOUDNESS, export};
pub use look::{Grader, Lut};
pub use matte::{Infer, MATTE_MODEL_SHA256, MATTE_MODEL_URL, Modnet, find_person};
pub use motion::{stabilize, track};
pub use proxy::make_proxy;
pub use render::{Fetch, Renderer, plain, smaller};
pub use scope::{VECTOR, WAVE, vectorscope, waveform};
pub use setup::{MODEL_SHA256, MODEL_URL, PROGRAM_SHA256, PROGRAM_URL, install_matting, install_whisper};
pub use speech::Whisper;
pub use still::{still, thumbnail};
pub use text::{Bitmap, Subtitles, font_bytes, font_file, fonts, set_font_dirs, system_font};
pub use video::{Colour, Cursor, Frame, fit, pooled, set_picture_max, thumbnails};
pub use wav::Wav;

use anyhow::{Context, Result, bail, ensure};
use ff::{codec, decoder, format, media::Type};
use ffmpeg_next as ff;
use one_core::{Rate, SECOND, Time, VideoInfo};
use std::path::Path;

pub fn init() -> Result<()> {
    ff::init()?;
    ff::log::set_level(ff::log::Level::Error);
    Ok(())
}

pub struct Info {
    pub duration: Time,
    pub video: Option<VideoInfo>,
    pub audio_streams: u32,
}

pub fn probe(path: &Path) -> Result<Info> {
    let input = open(path)?;
    let duration = unsafe { (*input.as_ptr()).duration };
    // A picture file has no length: zero says so.
    let duration = if is_picture(&input) {
        0
    } else if duration == ff::ffi::AV_NOPTS_VALUE || duration <= 0 {
        measure(path)?
    } else {
        duration
    };
    if !is_picture(&input) && duration <= 0 {
        bail!("{}: unknown length", path.display());
    }
    let video = match picture_stream(&input) {
        Some(s) => {
            let params = s.parameters();
            let (width, height) = unsafe { ((*params.as_ptr()).width as u32, (*params.as_ptr()).height as u32) };
            let width = square_width(&input, &s, width);
            let average = s.avg_frame_rate();
            let rate = standard_rate(average.numerator() as f64 / average.denominator().max(1) as f64);
            // A phone held upright records sideways and says so, a camera in a photo's EXIF.
            let sideways = quarter_turns(&s) % 2 == 1
                || is_picture(&input)
                    && first_picture(path)?
                        .as_ref()
                        .and_then(orientation)
                        .is_some_and(|m| m[0] == 0);
            let (width, height) = if sideways { (height, width) } else { (width, height) };
            (width >= 2 && height >= 2).then_some(VideoInfo { width, height, rate })
        }
        None => None,
    };
    let audio_streams = input
        .streams()
        .filter(|s| s.parameters().medium() == Type::Audio)
        .count() as u32;
    if video.is_none() && audio_streams == 0 {
        bail!("{}: no picture and no sound", path.display());
    }
    let duration = (duration as i128 * SECOND as i128 / ff::ffi::AV_TIME_BASE as i128) as Time;
    Ok(Info {
        duration,
        video,
        audio_streams,
    })
}

/// How much of the end of a file is read for its length: several seconds even at a camera's bit rate.
const TAIL: u64 = 32 << 20;

/// The length of a file whose header does not give it (a Matroska file written as a stream, by a live or
/// crashed recorder), in AV_TIME_BASE units: where its last packet ends. Reading every packet of hours of
/// recording took seconds, so of a Matroska file only the header and the end are read.
fn measure(path: &Path) -> Result<i64> {
    let mut input = open(path)?;
    let start = unsafe { (*input.as_ptr()).start_time };
    let start = if start == ff::ffi::AV_NOPTS_VALUE { 0 } else { start };
    let matroska = input.format().name().starts_with("matroska");
    let tail = if matroska { header_and_tail(path) } else { None };
    let end = tail.and_then(|url| last_packet_end(&mut format::input(&url).ok()?));
    let end = end.or_else(|| last_packet_end(&mut input));
    Ok(end.map_or(0, |end| end.saturating_sub(start)))
}

/// A Matroska file without its middle, as a URL: what comes before the first cluster, then the clusters of
/// the last `TAIL` bytes. The demuxer cannot be sent into the middle itself: lost there, it goes back and
/// reads everything.
fn header_and_tail(path: &Path) -> Option<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    const CLUSTER: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
    let name = path.to_str().filter(|p| !p.contains('|'))?;
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let from = size.checked_sub(TAIL).filter(|&from| from > TAIL)?;
    let mut find = |at: u64, within: u64| -> Option<u64> {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(at)).ok()?;
        (&mut file).take(within).read_to_end(&mut bytes).ok()?;
        let found = bytes.windows(4).position(|w| w == CLUSTER)?;
        Some(at + found as u64)
    };
    let header = find(0, TAIL)?;
    let last = find(from, TAIL)?;
    Some(format!(
        "concat:subfile,,start,0,end,{header},,:{name}|subfile,,start,{last},end,{size},,:{name}"
    ))
}

fn last_packet_end(input: &mut format::context::Input) -> Option<i64> {
    let mut end = None;
    for (stream, packet) in input.packets() {
        if let Some(pts) = packet.pts() {
            let last = pts + packet.duration().max(0);
            let at = unsafe { ff::ffi::av_rescale_q(last, stream.time_base().into(), ff::ffi::AV_TIME_BASE_Q) };
            end = end.max(Some(at));
        }
    }
    end
}
/// Variable frame rate recordings report odd averages: take the nearest usual rate.
fn standard_rate(fps: f64) -> Rate {
    // Some files do not say, and one frame a second would be the worst guess.
    let fps = if fps >= 1.0 { fps } else { 30.0 };
    const USUAL: [(u32, u32); 11] = [
        (24000, 1001),
        (24, 1),
        (25, 1),
        (30000, 1001),
        (30, 1),
        (48, 1),
        (50, 1),
        (60000, 1001),
        (60, 1),
        (120, 1),
        (144, 1),
    ];
    let value = |(n, d): (u32, u32)| n as f64 / d as f64;
    let (num, den) = USUAL
        .into_iter()
        .min_by(|a, b| (value(*a) - fps).abs().total_cmp(&(value(*b) - fps).abs()))
        .filter(|&r| (value(r) - fps).abs() / value(r) < 0.0005)
        .unwrap_or((fps.round().min(240.0) as u32, 1));
    Rate { num, den }
}

fn open(path: &Path) -> Result<format::context::Input> {
    format::input(path).with_context(|| format!("open {}", path.display()))
}

/// A still picture file. FFmpeg reads each kind with a demuxer of its own, or as a sequence of one.
fn is_picture(input: &format::context::Input) -> bool {
    let format = input.format();
    format.name() == "image2" || format.name().ends_with("_pipe")
}

/// The real video stream, not the cover picture of a music file.
fn picture_stream(input: &format::context::Input) -> Option<ff::format::stream::Stream<'_>> {
    input
        .streams()
        .best(Type::Video)
        .filter(|s| !s.disposition().contains(format::stream::Disposition::ATTACHED_PIC))
}

/// How wide the stream's pictures are once their pixels are square: DVD and some camcorder files store
/// them narrower or wider than they are shown.
fn square_width(input: &format::context::Input, stream: &ff::format::stream::Stream, width: u32) -> u32 {
    let sar = unsafe {
        ff::ffi::av_guess_sample_aspect_ratio(
            input.as_ptr().cast_mut(),
            stream.as_ptr().cast_mut(),
            std::ptr::null_mut(),
        )
    };
    if sar.num <= 0 || sar.den <= 0 || sar.num == sar.den || is_picture(input) {
        return width;
    }
    // To the nearest even width, which NV12 needs.
    let half = (width as u64 * sar.num as u64 + sar.den as u64) / (2 * sar.den as u64);
    (half.clamp(1, 8192) * 2) as u32
}

/// How a picture is turned and mirrored to be shown, from its display matrix, where FFmpeg puts a photo's
/// EXIF orientation: entries (a, b, c, d), each -1, 0 or 1. With y pointing down, the pixel at (x, y) from
/// the centre is shown at (a x + c y, b x + d y). None when it is shown as stored.
fn orientation(raw: &ff::frame::Video) -> Option<[i32; 4]> {
    let side = raw.side_data(ff::frame::side_data::Type::DisplayMatrix)?;
    let entry = |i: usize| Some(i32::from_ne_bytes(side.data().get(i * 4..i * 4 + 4)?.try_into().ok()?).signum());
    let matrix = [entry(0)?, entry(1)?, entry(3)?, entry(4)?];
    (matrix != [1, 0, 0, 1]).then_some(matrix)
}

/// The first picture of a file, decoded.
fn first_picture(path: &Path) -> Result<Option<ff::frame::Video>> {
    let input = open(path)?;
    let index = picture_stream(&input).context("no video stream")?.index();
    let mut demux = Demux::new(input, index);
    let mut decoder = demux.context()?.decoder().video()?;
    let mut raw = ff::frame::Video::empty();
    loop {
        if decoder.receive_frame(&mut raw).is_ok() {
            return Ok(Some(raw));
        }
        if !demux.feed(&mut decoder)? {
            return Ok(None);
        }
    }
}

/// Quarter turns clockwise needed to show the stream upright.
fn quarter_turns(stream: &ff::format::stream::Stream) -> u8 {
    unsafe {
        let par = stream.parameters().as_ptr();
        let data = ff::ffi::av_packet_side_data_get(
            (*par).coded_side_data,
            (*par).nb_coded_side_data,
            ff::ffi::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
        );
        if data.is_null() || (*data).size < 36 {
            return 0;
        }
        // Degrees counterclockwise, NaN for a matrix that is not a rotation.
        let angle = ff::ffi::av_display_rotation_get((*data).data.cast());
        ((-angle / 90.0).round() as i32).rem_euclid(4) as u8
    }
}

/// One demuxer for one stream.
struct Demux {
    input: format::context::Input,
    index: usize,
    time_base: ff::Rational,
    /// Container start, so that all streams of a file share one zero.
    origin: i64,
    eof: bool,
    /// Pictures before this time that nothing else is built from are not sent to the decoder.
    skip_before: Time,
    /// The latest time among those left out since the last seek.
    dropped: Option<Time>,
    skipped: u32,
    /// How slices are told apart in this stream, when unreferenced pictures can be: see `slice_framing`.
    framing: Option<Framing>,
    /// A seek in a stream without an index (MPEG-TS) lands anywhere: pictures before the next keyframe
    /// would decode as garbage. True from a seek in a video stream until a keyframe is sent.
    wait_key: bool,
}

impl Demux {
    fn new(input: format::context::Input, index: usize) -> Self {
        let stream = input.stream(index).unwrap();
        let (time_base, framing) = (stream.time_base(), slice_framing(stream.parameters()));
        let origin = unsafe { (*input.as_ptr()).start_time };
        let origin = if origin == ff::ffi::AV_NOPTS_VALUE { 0 } else { origin };
        Self {
            input,
            index,
            time_base,
            origin,
            eof: false,
            skip_before: Time::MIN,
            dropped: None,
            skipped: 0,
            framing,
            wait_key: false,
        }
    }

    fn time(&self, ts: i64) -> Time {
        let absolute =
            ts as i128 * self.time_base.numerator() as i128 * SECOND as i128 / self.time_base.denominator() as i128;
        let origin = self.origin as i128 * SECOND as i128 / ff::ffi::AV_TIME_BASE as i128;
        (absolute - origin) as Time
    }

    fn seek(&mut self, to: Time) -> Result<()> {
        let ts = (to as i128 * ff::ffi::AV_TIME_BASE as i128 / SECOND as i128) as i64 + self.origin;
        if to <= 0 && self.input.format().name() == "mpegts" {
            // Without an index a seek by time is a guess, which can land past the first keyframe even for 0.
            let done = unsafe { ff::ffi::av_seek_frame(self.input.as_mut_ptr(), -1, 0, ff::ffi::AVSEEK_FLAG_BYTE) };
            ensure!(done >= 0, "seek to the start failed");
        } else {
            self.input.seek(ts, ..ts + 1)?;
        }
        self.eof = false;
        (self.skip_before, self.dropped) = (Time::MIN, None);
        self.wait_key = self.input.stream(self.index).unwrap().parameters().medium() == Type::Video;
        Ok(())
    }

    /// A decoder context for this stream that knows the packet time base.
    fn context(&self) -> Result<codec::context::Context> {
        let stream = self.input.stream(self.index).unwrap();
        let mut context = codec::context::Context::from_parameters(stream.parameters())?;
        unsafe { (*context.as_mut_ptr()).pkt_timebase = self.time_base.into() };
        Ok(context)
    }

    /// Sends the next packet, or end of stream. False once there is nothing left to send.
    fn feed(&mut self, decoder: &mut decoder::Opened) -> Result<bool> {
        if self.eof {
            return Ok(false);
        }
        loop {
            let found = self.input.packets().next().map(|(s, packet)| (s.index(), packet));
            match found {
                Some((index, packet)) if index == self.index => {
                    if self.wait_key && !packet.is_key() {
                        continue;
                    }
                    self.wait_key = false;
                    if let Some(t) = packet.pts().map(|ts| self.time(ts))
                        && t < self.skip_before
                        && let Some(framing) = self.framing
                        && packet.data().is_some_and(|data| unreferenced(data, framing))
                    {
                        self.dropped = self.dropped.max(Some(t));
                        self.skipped += 1;
                        continue;
                    }
                    decoder.send_packet(&packet)?;
                    return Ok(true);
                }
                Some(_) => continue,
                None => {
                    decoder.send_eof()?;
                    self.eof = true;
                    return Ok(true);
                }
            }
        }
    }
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
mod skip_tests {
    use super::*;

    fn packet(units: &[&[u8]]) -> Vec<u8> {
        units
            .iter()
            .flat_map(|u| [&[0, 0, 0, u.len() as u8][..], u].concat())
            .collect()
    }

    #[test]
    fn hevc_pictures_go_only_when_nothing_in_a_higher_layer_can_use_them() {
        let hevc = |top| Framing {
            length: Some(4),
            top_layer: Some(top),
        };
        // TRAIL_N (type 0) and TRAIL_R (type 1) in temporal layer 0, then TRAIL_N in layer 1.
        let trail_n0 = packet(&[&[0x00, 0x01, 0xaa]]);
        let trail_r0 = packet(&[&[0x02, 0x01, 0xaa]]);
        let trail_n1 = packet(&[&[0x00, 0x02, 0xaa]]);
        assert!(unreferenced(&trail_n0, hevc(0)));
        assert!(!unreferenced(&trail_r0, hevc(0)));
        assert!(!unreferenced(&trail_n0, hevc(1)), "layer 1 may use a layer 0 picture");
        assert!(unreferenced(&trail_n1, hevc(1)));
        // A parameter set next to the slice does not matter; a packet with no slice is kept.
        assert!(unreferenced(
            &packet(&[&[0x44, 0x01, 0x01], &[0x00, 0x01, 0xaa]]),
            hevc(0)
        ));
        assert!(!unreferenced(&packet(&[&[0x44, 0x01, 0x01]]), hevc(0)));
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;

    #[test]
    fn a_file_that_gives_no_frame_rate_is_taken_as_thirty() {
        assert_eq!(standard_rate(0.0), Rate { num: 30, den: 1 });
        assert_eq!(standard_rate(29.97), Rate { num: 30000, den: 1001 });
    }
}

#[cfg(test)]
mod length_tests {
    use super::*;

    #[test]
    fn a_long_streamed_file_gives_its_length_from_its_end() {
        init().unwrap();
        let path = std::env::temp_dir().join(format!("one-length-{}.mkv", std::process::id()));
        // Raw pictures, so that a short recording is larger than what is read of its end.
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=30"])
            .args([
                "-c:v", "rawvideo", "-pix_fmt", "yuv420p", "-f", "matroska", "-live", "1",
            ])
            .arg(&path)
            .status()
            .expect("ffmpeg command");
        assert!(status.success());
        let url = header_and_tail(&path).expect("header and tail");
        let mut shortened = format::input(&url).unwrap();
        assert!(shortened.packets().count() < 600, "the middle was read too");
        drop(shortened);
        assert_eq!(probe(&path).unwrap().duration, 30 * one_core::SECOND);
        std::fs::remove_file(path).unwrap();
    }
}
