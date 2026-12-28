//! The picture side of a file being written: its encoder and what a composed picture goes through to reach it.
use super::{Codec, Export, write_packets};
use crate::compose::Scaler;
use crate::{Colour, encoders, vulkan};
use anyhow::{Context as _, Result, ensure};
use ff::{Dictionary, Rational, codec, color, encoder, filter, format, frame, software, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::Project;

/// The picture side of a file being written.
pub(super) struct Video {
    pub(super) encoder: encoder::video::Encoder,
    pub(super) stream: usize,
    /// Only every `step`th frame of the timeline is written.
    pub(super) step: i64,
    /// Made ready for the encoder on a thread of its own while the file is written; None once it was handed there.
    pub(super) prep: Option<Prep>,
    /// Why the encoders before this one were passed over, when they were asked for and did not start.
    pub(super) note: Option<String>,
    /// The encoder writing the pictures, for the retry that drops it.
    pub(super) name: &'static str,
    /// Whether the encoder is on a card, whose failures another encoder is tried after.
    pub(super) on_card: bool,
}

/// What a composed picture goes through before the encoder: it takes the processor's cores to change the
/// pixels, and the GPU's memory to copy them there.
pub(super) struct Prep {
    change: Change,
    /// Where the pictures go before the encoder, if it reads them from the GPU.
    pub(super) upload: Option<vulkan::Frames>,
}

impl Prep {
    pub(super) fn apply(&mut self, picture: frame::Video, pts: i64) -> Result<frame::Video> {
        let out = self.change.apply(picture, pts)?;
        match &self.upload {
            Some(frames) => frames.upload(&out).map_err(gpu_copy_failure),
            None => Ok(out),
        }
    }
}

/// How a composed picture, NV12 or with an opacity YUVA420P, becomes what the encoder takes.
pub(super) enum Change {
    None,
    Scale(Scaler),
    /// Scales and picks a palette for each picture, which is in these colours.
    Palette(Box<filter::Graph>, Colour),
}

impl Change {
    pub(super) fn apply(&mut self, picture: frame::Video, pts: i64) -> Result<frame::Video> {
        let mut out = frame::Video::empty();
        match self {
            Self::None => out = picture,
            Self::Scale(scaler) => out = scaler.run(&picture)?,
            Self::Palette(graph, colour) => {
                let mut picture = picture;
                picture.set_color_space(matrix(*colour));
                picture.set_color_range(range(*colour));
                picture.set_pts(Some(pts));
                graph.get("in").context("filter")?.source().add(&picture)?;
                graph.get("out").context("filter")?.sink().frame(&mut out)?;
            }
        }
        out.set_pts(Some(pts));
        Ok(out)
    }
}

pub(super) fn palette_graph(
    (source, from): (Pixel, (u32, u32)),
    to: (u32, u32),
    time: Rational,
    colour: Colour,
) -> Result<filter::Graph> {
    let input = format!(
        "video_size={}x{}:pix_fmt={}:time_base={}/{}:pixel_aspect=1/1:colorspace={}:range={}",
        from.0,
        from.1,
        source.descriptor().context("pixel format")?.name(),
        time.numerator(),
        time.denominator(),
        if colour.bt709 { "bt709" } else { "smpte170m" },
        if colour.full_range { "pc" } else { "tv" },
    );
    let chain = format!(
        "scale={}:{},split[a][b];[a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1",
        to.0, to.1
    );
    crate::filter_graph(["buffer", "buffersink"], &input, &chain)
}

pub(crate) const PRORES_ON_CPU: &str = "prores_aw";
pub(crate) const PRORES_ON_GPU: &str = "prores_ks_vulkan";

/// The ProRes encoder an export uses on this machine: the GPU's when it has Vulkan and this FFmpeg the encoder,
/// several times as quick as the processor's, which has the decoding and the picture composing to share its
/// cores with. A file of the size Apple's HQ is, where `prores_aw` spends about a third more bits.
pub fn prores_encoder() -> &'static str {
    if vulkan::available() && encoder::find_by_name(PRORES_ON_GPU).is_some() {
        PRORES_ON_GPU
    } else {
        PRORES_ON_CPU
    }
}

/// Why the GPU's ProRes encoder did not start, for the note of an export that fell to the processor.
///
/// Out of memory is all FFmpeg says. Its usual cause is the memory the processor and the GPU share (the BAR):
/// FFmpeg's encoder puts a table of 32 KB there and can put it nowhere else. Without Resizable BAR it is about
/// 214 MB for the whole PC, and a browser left open takes all of it in time (measured on the development PC). Any
/// other allocation of the GPU's can fail the same way, so the cause is said as likely, not as known.
pub(super) fn gpu_start_failure(e: ff::Error) -> anyhow::Error {
    match e {
        ff::Error::Other { errno } if errno == ff::util::error::ENOMEM => anyhow::Error::new(GpuShort),
        e => anyhow::Error::new(e).context(format!("{PRORES_ON_GPU} did not start")),
    }
}

/// Why a picture did not get to the GPU after its encoder had started.
pub(super) fn gpu_copy_failure(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref() {
        Some(ff::Error::Other { errno }) if *errno == ff::util::error::ENOMEM => e.context(GpuShort),
        _ => e.context(GpuLost),
    }
}

/// Marks the failure of an encoder on the card as one the processor's can take over from.
pub(crate) fn hardware_failure(on_card: bool, e: anyhow::Error) -> anyhow::Error {
    if on_card && e.is::<encoders::EncoderFailed>() {
        gpu_copy_failure(e)
    } else {
        e
    }
}

/// The GPU failed at a picture for another reason than its memory.
#[derive(Debug)]
pub(crate) struct GpuLost;

impl std::fmt::Display for GpuLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GPU가 화면을 처리하지 못했습니다")
    }
}

impl std::error::Error for GpuLost {}

/// The GPU had no memory to give the encoder: a state of the PC at the time, not a fault of the encoder, so a
/// test can tell the two apart.
#[derive(Debug)]
pub(crate) struct GpuShort;

impl std::fmt::Display for GpuShort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "GPU 메모리를 할당하지 못했습니다. 흔한 원인은 Resizable BAR가 꺼진 PC에서 프로세서와 GPU가 \
             함께 쓰는 메모리(BAR)를 브라우저 같은 다른 프로그램이 다 쓴 경우입니다. 그런 프로그램을 \
             닫거나 BIOS에서 Resizable BAR를 켜 보세요",
        )
    }
}

impl std::error::Error for GpuShort {}

pub(super) fn tune(name: &str, v: &mut encoder::video::Video, settings: &Export) -> Dictionary<'static> {
    // Among them the threads: FFmpeg encodes on one unless told otherwise, which made ProRes and VP9 take hours.
    let mut options = encoders::tune(name, v, encoders::EncoderUse::Export);
    match settings.codec {
        Codec::ProRes if settings.clear() => options.set("profile", "4"),
        Codec::ProRes => options.set("profile", settings.prores.option()),
        Codec::Vp9 => {
            // Five times as quick as "good" at 4, for 0.15 dB at the same size.
            options.set("deadline", "realtime");
            options.set("cpu-used", "7");
            options.set("row-mt", "1");
            options.set("tile-columns", "2");
        }
        _ => {}
    }
    options
}

pub(super) fn video_stream(
    project: &Project,
    settings: &Export,
    octx: &mut format::context::Output,
    size: (u32, u32),
    colour: Colour,
    list: &[&'static str],
) -> Result<Video> {
    ensure!(!list.is_empty(), "no picture in this format");
    let opened = encoders::first_that_opens(list, |name| open_video(project, settings, octx, size, colour, name))?;
    let mut video = opened.encoder;
    video.note = encoders::processor_note(opened.name, opened.earlier_failures);
    Ok(video)
}

pub(super) fn open_video(
    project: &Project,
    settings: &Export,
    octx: &mut format::context::Output,
    size: (u32, u32),
    colour: Colour,
    name: &'static str,
) -> Result<Video> {
    let rate = project.rate;
    let codec = settings.codec;
    // Two different things: only the Vulkan ProRes encoder reads its pictures from the GPU's memory, while
    // every encoder on a card is one another can take over from.
    let (on_vulkan, on_card) = (name == PRORES_ON_GPU, !encoders::on_processor(name));
    let (source, pixel) = match (settings.clear(), codec) {
        (false, _) => (Pixel::NV12, encoders::pixel(name)),
        (true, Codec::ProRes) => (Pixel::YUVA420P, Pixel::YUVA444P10LE),
        (true, _) => (Pixel::YUVA420P, encoders::pixel(name)),
    };
    let fps = rate.num as f64 / rate.den as f64;
    let step = if codec == Codec::Gif {
        (fps / 15.0).ceil().max(1.0) as i64
    } else {
        1
    };
    let time = Rational(rate.den as i32 * step as i32, rate.num as i32);
    let out_size = if codec == Codec::Gif && size.0 > 640 {
        (640, (size.1 * 640 / size.0).max(2) & !1)
    } else {
        size
    };
    let frame_rate = Rational(rate.num as i32, rate.den as i32 * step as i32);
    let (mut v, found) = encoders::unopened(name, out_size, time, frame_rate)?;
    v.set_format(pixel);
    // The pictures the encoder reads are in the GPU's memory; they are copied there from `pixel`.
    let upload = on_vulkan.then(|| vulkan::Frames::new(out_size, pixel)).transpose()?;
    if let Some(frames) = &upload {
        // SAFETY: the context is ours and not yet opened; `share` gives it a reference to the frames of its own.
        unsafe {
            let context = v.as_mut_ptr();
            (*context).pix_fmt = ff::ffi::AVPixelFormat::AV_PIX_FMT_VULKAN;
            (*context).hw_frames_ctx = frames.share();
        }
    }
    if codec.has_bit_rate() {
        v.set_bit_rate(settings.bit_rate);
        v.set_max_bit_rate(settings.bit_rate * 3 / 2);
        // NVENC wants more than its two B-frames and one: a timelapse of one frame a second would not start.
        v.set_gop((fps * 2.0).round().max(4.0) as u32);
    }
    // A GIF is RGB: nothing to tag.
    if codec != Codec::Gif {
        tag_colour(&mut v, colour);
    }
    if octx.format().flags().contains(format::Flags::GLOBAL_HEADER) {
        v.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    if matches!(codec, Codec::H264 | Codec::Hevc) {
        encoders::encodes(name, out_size, Rational(rate.num as i32, rate.den as i32))?;
    }
    let options = tune(name, &mut v, settings);
    let encoder = match v.open_with(options) {
        Ok(encoder) => encoder,
        Err(e) if on_vulkan => return Err(gpu_start_failure(e)),
        Err(e) => return Err(anyhow::Error::new(e).context(format!("{name} did not start"))),
    };
    let change = match codec {
        Codec::Gif => Change::Palette(Box::new(palette_graph((source, size), out_size, time, colour)?), colour),
        _ if pixel == Pixel::NV12 && out_size == size => Change::None,
        _ => Change::Scale(Scaler::between(
            (source, size),
            (pixel, out_size),
            software::scaling::Flags::BILINEAR,
        )?),
    };
    let mut stream = octx.add_stream(found)?;
    stream.set_parameters(&encoder);
    // Matroska rounds times to milliseconds: without this a reader takes 60 fps for 62.5.
    stream.set_avg_frame_rate(frame_rate);
    // The muxer's own choice, hev1, is one Apple's players do not open. Matroska has no such name.
    if codec == Codec::Hevc && matches!(settings.codec.muxer(&settings.path), "mp4" | "mov") {
        // SAFETY: the parameters belong to the new stream, which `stream` borrows; one integer is written.
        unsafe { (*(*stream.as_mut_ptr()).codecpar).codec_tag = u32::from_le_bytes(*b"hvc1") };
    }
    Ok(Video {
        stream: stream.index(),
        encoder,
        step,
        prep: Some(Prep { change, upload }),
        note: None,
        name,
        on_card,
    })
}

impl Video {
    pub(super) fn send(&mut self, picture: &frame::Video, octx: &mut format::context::Output) -> Result<()> {
        let sent = self.encoder.send_frame(picture).context(encoders::EncoderFailed);
        let sent = sent.context("send picture");
        sent.and_then(|()| self.write_out(octx).context("encode picture"))
            .map_err(|e| hardware_failure(self.on_card, e))
    }

    pub(super) fn finish(&mut self, octx: &mut format::context::Output) -> Result<()> {
        let ended = self.encoder.send_eof().context(encoders::EncoderFailed);
        let ended = ended.context("end pictures");
        ended
            .and_then(|()| self.write_out(octx).context("flush pictures"))
            .map_err(|e| hardware_failure(self.on_card, e))
    }

    fn write_out(&mut self, octx: &mut format::context::Output) -> Result<()> {
        let time = self.encoder.time_base();
        // A tick is one frame.
        write_packets(&mut self.encoder, octx, self.stream, time, 1)
    }
}

fn matrix(colour: Colour) -> color::Space {
    if colour.bt709 {
        color::Space::BT709
    } else {
        color::Space::SMPTE170M
    }
}

fn range(colour: Colour) -> color::Range {
    if colour.full_range {
        color::Range::JPEG
    } else {
        color::Range::MPEG
    }
}

/// Says in the stream which colour matrix and range its frames are in.
pub(crate) fn tag_colour(v: &mut ffmpeg_next::encoder::video::Video, colour: Colour) {
    let bt709 = colour.bt709;
    v.set_colorspace(matrix(colour));
    v.set_color_range(range(colour));
    v.set_color_primaries(if bt709 {
        color::Primaries::BT709
    } else {
        color::Primaries::SMPTE170M
    });
    v.set_color_transfer_characteristic(if bt709 {
        color::TransferCharacteristic::BT709
    } else {
        color::TransferCharacteristic::SMPTE170M
    });
}
