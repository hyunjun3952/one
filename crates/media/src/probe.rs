//! What a file is: its length, the size and rate of its picture, its sound streams.
use crate::demux::{Demux, alone, container_start, open, open_by, read_packet};
use anyhow::{Context, Result, bail, ensure};
use ff::{codec, format, media::Type, util::mathematics::rescale::Rescale as _};
use ffmpeg_next as ff;
use one_core::{Rate, Time, VideoInfo, tick_time};
use std::path::Path;

pub struct Info {
    pub duration: Time,
    pub video: Option<VideoInfo>,
    pub audio_streams: u32,
}

pub fn probe(path: &Path) -> Result<Info> {
    let mut input = open(path)?;
    ensure!(
        !in_tiles(&input),
        "여러 조각으로 저장된 HEIC 사진은 읽을 수 없으니 JPEG로 변환하세요: {}",
        path.display()
    );
    let picture = is_picture(&input);
    let still = picture || is_photo(&input);
    // A picture file has no length: zero says so.
    let duration = if still { 0 } else { length(path, &mut input)? };
    if !still && duration <= 0 {
        bail!("{}: unknown length", path.display());
    }
    let shown = picture_stream(&input).map(|s| {
        let (width, height) = stored_size(&s.parameters());
        let [average, steps] =
            [s.avg_frame_rate(), s.rate()].map(|r| r.numerator() as f64 / r.denominator().max(1) as f64);
        let rate = standard_rate(average, steps);
        // A phone held upright records sideways and says so.
        let sideways = upright(&s).0 % 2 == 1;
        ((square_width(&input, &s, width), height), rate, sideways)
    });
    let audio_streams = audio_streams(&input, false).len() as u32;
    let video = match shown {
        Some(((width, height), rate, sideways)) => {
            // Of a picture file only the decoder knows the size, and how it is turned a camera says in its EXIF.
            let ((width, height), sideways) = if picture {
                let raw = first_picture(input)?.context("사진을 읽을 수 없습니다")?;
                let sideways = orientation(&raw).is_some_and(|m| m[0] == 0);
                ((raw.width(), raw.height()), sideways)
            } else {
                ((width, height), sideways)
            };
            let (width, height) = if sideways { (height, width) } else { (width, height) };
            (width >= 2 && height >= 2).then_some(VideoInfo { width, height, rate })
        }
        None => None,
    };
    if video.is_none() && audio_streams == 0 {
        bail!("{}: no picture and no sound", path.display());
    }
    Ok(Info {
        duration: tick_time(duration, ff::ffi::AV_TIME_BASE),
        video,
        audio_streams,
    })
}

/// The length the header gives, in AV_TIME_BASE units, else a measured one. One that FFmpeg worked out from the bit
/// rate is a guess, but for sound whose every sample takes the same room.
fn length(path: &Path, input: &mut format::context::Input) -> Result<i64> {
    let given = input.duration().max(0);
    // SAFETY: reads one field of the open context.
    let method = unsafe { (*input.as_ptr()).duration_estimation_method };
    let guessed = method == ff::ffi::AVDurationEstimationMethod::AVFMT_DURATION_FROM_BITRATE
        && input.streams().any(|s| {
            // SAFETY: looks a codec's number up in a table.
            unsafe { ff::ffi::av_get_exact_bits_per_sample(s.parameters().id().into()) == 0 }
        });
    // Matroska may count its length from zero in a recording whose first time is later.
    let late = input.format().name().starts_with("matroska") && container_start(input) > ff::ffi::AV_TIME_BASE as i64;
    if given > 0 && !guessed && !late {
        return Ok(given);
    }
    Ok(match measure(path, input)? {
        0 => given,
        measured => measured,
    })
}

/// How much of the end of a file is read for its length: several seconds even at a camera's bit rate.
const TAIL: u64 = 32 << 20;

/// The length of a file whose header does not give it (a Matroska file written as a stream, by a live or
/// crashed recorder), in AV_TIME_BASE units: where its last packet ends. Reading every packet of hours of
/// recording took seconds, so of a Matroska file only the header and the end are read.
fn measure(path: &Path, input: &mut format::context::Input) -> Result<i64> {
    let start = container_start(input);
    let matroska = input.format().name().starts_with("matroska");
    let tail = if matroska { header_and_tail(path) } else { None };
    let end = tail.and_then(|url| last_packet_end(&mut open_by("concat,subfile,file", url.as_ref()).ok()?).ok()?);
    let end = match end {
        Some(end) => Some(end),
        None => last_packet_end(input)?,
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
            let last = pts.saturating_add(packet.duration().max(0));
            let at = last.rescale(stream.time_base(), ff::util::mathematics::rescale::TIME_BASE);
            end = end.max(Some(at));
        }
    }
    Ok(end)
}

/// Variable frame rate recordings report odd averages, and so do files with times rounded to milliseconds: take the
/// nearest usual rate, or the usual one of the `steps` between pictures if that is about the average.
fn standard_rate(fps: f64, steps: f64) -> Rate {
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
    let usual = |fps: f64| {
        USUAL
            .into_iter()
            .min_by(|a, b| (value(*a) - fps).abs().total_cmp(&(value(*b) - fps).abs()))
            .filter(|&r| (value(r) - fps).abs() / value(r) < 0.0005)
    };
    let (num, den) = usual(fps)
        .or_else(|| usual(steps).filter(|&r| (value(r) - fps).abs() / fps < 0.05))
        .unwrap_or((fps.round().min(240.0) as u32, 1));
    Rate { num, den }
}

/// A still picture file. FFmpeg reads each kind with a demuxer of its own, or as a sequence of one.
pub(crate) fn is_picture(input: &format::context::Input) -> bool {
    let format = input.format();
    format.name() == "image2" || format.name().ends_with("_pipe")
}

/// A HEIF or AVIF photo: FFmpeg reads it with the demuxer of MP4, as a video that has no length.
fn is_photo(input: &format::context::Input) -> bool {
    let metadata = input.metadata();
    let photo = ["mif1", "mif2", "heic", "heix", "heim", "heis", "avif"];
    input.duration() <= 0 && metadata.get("major_brand").is_some_and(|brand| photo.contains(&brand))
}

/// Whether the picture is cut in tiles, as an iPhone writes its photos: each is a stream, and one alone would be shown.
fn in_tiles(input: &format::context::Input) -> bool {
    // SAFETY: the context is open and alive; its list of groups holds `nb_stream_groups` pointers to live groups, of
    // which one field is read. Without groups the list is not read.
    unsafe {
        let context = &*input.as_ptr();
        (0..context.nb_stream_groups as usize).any(|i| {
            (**context.stream_groups.add(i)).type_ == ff::ffi::AVStreamGroupParamsType::AV_STREAM_GROUP_PARAMS_TILE_GRID
        })
    }
}

/// The indices of the audio streams with a decoder here, which `Info::audio_streams` counts and `Clip::stream`
/// numbers: an iPhone writes one that only Apple reads beside its AAC. With `all` the others too.
pub(crate) fn audio_streams(input: &format::context::Input, all: bool) -> Vec<usize> {
    let sound = input.streams().filter(|s| {
        let stream = s.parameters();
        stream.medium() == Type::Audio && (all || ff::decoder::find(stream.id()).is_some())
    });
    sound.map(|s| s.index()).collect()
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
fn first_picture(input: format::context::Input) -> Result<Option<ff::frame::Video>> {
    let index = picture_stream(&input).context("no video stream")?.index();
    let mut demux = Demux::new(input, index);
    let mut decoder = demux.decoder()?.video()?;
    let _alone = alone();
    let mut raw = ff::frame::Video::empty();
    Ok(demux.decode(&mut decoder, &mut raw)?.then_some(raw))
}

/// The width and height a stream stores its pictures at, as its parameters say: zero where they do not.
pub(crate) fn stored_size(params: &codec::Parameters) -> (u32, u32) {
    // SAFETY: `as_ptr` points at the parameters this reference keeps alive, and two integers are read from it.
    let (width, height) = unsafe { ((*params.as_ptr()).width, (*params.as_ptr()).height) };
    (width.max(0) as u32, height.max(0) as u32)
}

/// How the stream is shown upright: mirrored left to right first if the second is true, then turned by this many
/// quarter turns clockwise.
pub(crate) fn upright(stream: &ff::format::stream::Stream) -> (u8, bool) {
    let Some(side) = stream
        .side_data()
        .find(|d| matches!(d.kind(), ff::codec::packet::side_data::Type::DisplayMatrix))
    else {
        return (0, false);
    };
    let bytes = side.data();
    if bytes.len() < 36 {
        return (0, false);
    }
    // The 3 x 3 matrix of 16.16 numbers, row by row.
    let mut m: [f64; 9] = std::array::from_fn(|i| i32::from_ne_bytes(bytes[i * 4..][..4].try_into().unwrap()) as f64);
    let mirrored = m[0] * m[4] - m[1] * m[3] < 0.0;
    if mirrored {
        (m[0], m[1]) = (-m[0], -m[1]);
    }
    // As `av_display_rotation_get`: the angle of the first row, in degrees counterclockwise. NaN for a matrix
    // that is not a rotation, which comes out as no turn.
    let (across, down) = (m[0].hypot(m[3]), m[1].hypot(m[4]));
    let angle = if across == 0.0 || down == 0.0 {
        f64::NAN
    } else {
        -(m[1] / down).atan2(m[0] / across).to_degrees()
    };
    (((-angle / 90.0).round() as i32).rem_euclid(4) as u8, mirrored)
}

#[cfg(test)]
#[path = "tests/rate.rs"]
mod rate_tests;

#[cfg(test)]
#[path = "tests/length.rs"]
mod length_tests;
