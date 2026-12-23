//! What a file is: its length, the size and rate of its picture, its sound streams.
use crate::demux::{Demux, container_start, open, read_packet};
use anyhow::{Context, Result, bail};
use ff::{codec, format, media::Type, util::mathematics::rescale::Rescale as _};
use ffmpeg_next as ff;
use one_core::{Rate, SECOND, Time, VideoInfo};
use std::path::Path;

pub struct Info {
    pub duration: Time,
    pub video: Option<VideoInfo>,
    pub audio_streams: u32,
}

pub fn probe(path: &Path) -> Result<Info> {
    let input = open(path)?;
    let duration = input.duration();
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
            let (width, height) = stored_size(&params);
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
    let start = container_start(&input);
    let matroska = input.format().name().starts_with("matroska");
    let tail = if matroska { header_and_tail(path) } else { None };
    let end = tail.and_then(|url| last_packet_end(&mut format::input(&url).ok()?).ok()?);
    let end = match end {
        Some(end) => Some(end),
        None => last_packet_end(&mut input)?,
    };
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

fn last_packet_end(input: &mut format::context::Input) -> Result<Option<i64>> {
    let mut end = None;
    while let Some(packet) = read_packet(input)? {
        if let (Some(pts), Some(stream)) = (packet.pts(), input.stream(packet.stream())) {
            let last = pts + packet.duration().max(0);
            let at = last.rescale(stream.time_base(), ff::util::mathematics::rescale::TIME_BASE);
            end = end.max(Some(at));
        }
    }
    Ok(end)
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

/// A still picture file. FFmpeg reads each kind with a demuxer of its own, or as a sequence of one.
pub(crate) fn is_picture(input: &format::context::Input) -> bool {
    let format = input.format();
    format.name() == "image2" || format.name().ends_with("_pipe")
}

/// The real video stream, not the cover picture of a music file.
pub(crate) fn picture_stream(input: &format::context::Input) -> Option<ff::format::stream::Stream<'_>> {
    input
        .streams()
        .best(Type::Video)
        .filter(|s| !s.disposition().contains(format::stream::Disposition::ATTACHED_PIC))
}

/// How wide the stream's pictures are once their pixels are square: DVD and some camcorder files store
/// them narrower or wider than they are shown.
pub(crate) fn square_width(input: &format::context::Input, stream: &ff::format::stream::Stream, width: u32) -> u32 {
    // SAFETY: the context and the stream are open and alive; the function only reads them, and the cast to
    // `mut` is for its C signature. No frame is given.
    let sar = unsafe {
        ff::ffi::av_guess_sample_aspect_ratio(
            input.as_ptr().cast_mut(),
            stream.as_ptr().cast_mut(),
            std::ptr::null_mut(),
        )
    };
    if is_picture(input) {
        width
    } else {
        squared(width, sar.into())
    }
}

/// `width` with square pixels, where each is `sar` times as wide as it is high.
pub(crate) fn squared(width: u32, sar: ff::Rational) -> u32 {
    let (num, den) = (sar.numerator(), sar.denominator());
    if num <= 0 || den <= 0 || num == den {
        return width;
    }
    // To the nearest even width, which NV12 needs.
    let half = (width as u64 * num as u64 + den as u64) / (2 * den as u64);
    (half.clamp(1, 8192) * 2) as u32
}

/// How a picture is turned and mirrored to be shown, from its display matrix, where FFmpeg puts a photo's
/// EXIF orientation: entries (a, b, c, d), each -1, 0 or 1. With y pointing down, the pixel at (x, y) from
/// the centre is shown at (a x + c y, b x + d y). None when it is shown as stored.
pub(crate) fn orientation(raw: &ff::frame::Video) -> Option<[i32; 4]> {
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
    let mut decoder = demux.decoder()?.video()?;
    let mut raw = ff::frame::Video::empty();
    Ok(demux.decode(&mut decoder, &mut raw)?.then_some(raw))
}

/// The width and height a stream stores its pictures at, as its parameters say: zero where they do not.
pub(crate) fn stored_size(params: &codec::Parameters) -> (u32, u32) {
    // SAFETY: `as_ptr` points at the parameters this reference keeps alive, and two integers are read from it.
    let (width, height) = unsafe { ((*params.as_ptr()).width, (*params.as_ptr()).height) };
    (width.max(0) as u32, height.max(0) as u32)
}

/// Quarter turns clockwise needed to show the stream upright.
pub(crate) fn quarter_turns(stream: &ff::format::stream::Stream) -> u8 {
    let Some(side) = stream
        .side_data()
        .find(|d| matches!(d.kind(), ff::codec::packet::side_data::Type::DisplayMatrix))
    else {
        return 0;
    };
    let bytes = side.data();
    if bytes.len() < 36 {
        return 0;
    }
    // The 3 x 3 matrix of 16.16 numbers, row by row.
    let m: [f64; 9] = std::array::from_fn(|i| i32::from_ne_bytes(bytes[i * 4..][..4].try_into().unwrap()) as f64);
    // As `av_display_rotation_get`: the angle of the first row, in degrees counterclockwise. NaN for a matrix
    // that is not a rotation, which comes out as no turn.
    let (across, down) = (m[0].hypot(m[3]), m[1].hypot(m[4]));
    let angle = if across == 0.0 || down == 0.0 {
        f64::NAN
    } else {
        -(m[1] / down).atan2(m[0] / across).to_degrees()
    };
    ((-angle / 90.0).round() as i32).rem_euclid(4) as u8
}

#[cfg(test)]
#[path = "tests/rate.rs"]
mod rate_tests;

#[cfg(test)]
#[path = "tests/length.rs"]
mod length_tests;
