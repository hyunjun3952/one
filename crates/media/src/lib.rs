//! Everything that touches FFmpeg: probing, decoding, mixing, export.

mod audio;
mod compose;
mod dsp;
mod export;
mod look;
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
pub use compose::{Canvas, Item, Placement, place, rgb};
pub use dsp::Loudness;
pub use export::{Codec, Export, YOUTUBE_LOUDNESS, export};
pub use look::{Grader, Lut};
pub use proxy::make_proxy;
pub use render::{Fetch, Renderer, plain, smaller};
pub use scope::{VECTOR, WAVE, vectorscope, waveform};
pub use setup::{MODEL_SHA256, MODEL_URL, PROGRAM_SHA256, PROGRAM_URL, install_whisper};
pub use speech::Whisper;
pub use still::{still, thumbnail};
pub use text::{Bitmap, Subtitles, font_file, fonts, set_font_dirs, system_font};
pub use video::{Cursor, Frame, fit, pooled, thumbnails};
pub use wav::Wav;

use anyhow::{Context, Result, bail};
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
    let duration = if is_picture(&input) { 0 } else { duration };
    if !is_picture(&input) && (duration == ff::ffi::AV_NOPTS_VALUE || duration <= 0) {
        bail!("{}: unknown length", path.display());
    }
    let video = match picture_stream(&input) {
        Some(s) => {
            let params = s.parameters();
            let (width, height) = unsafe { ((*params.as_ptr()).width as u32, (*params.as_ptr()).height as u32) };
            let width = square_width(&input, &s, width);
            let average = s.avg_frame_rate();
            let rate = standard_rate(average.numerator() as f64 / average.denominator().max(1) as f64);
            // A phone held upright records sideways and says so.
            let (width, height) = if quarter_turns(&s) % 2 == 1 {
                (height, width)
            } else {
                (width, height)
            };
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
        self.input.seek(ts, ..ts + 1)?;
        self.eof = false;
        (self.skip_before, self.dropped) = (Time::MIN, None);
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
