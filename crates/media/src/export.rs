//! Writes the timeline to a file: MP4 for YouTube by default, and the other formats of [`Codec`].
use crate::Colour;
use crate::ahead::Ahead;
use crate::compose::Scaler;
use crate::encoders;
use crate::vulkan;
use crate::{Canvas, Cursor, Item, Loudness, Mixer, Renderer, Subtitles, pooled};
use anyhow::{Context as _, Result, bail, ensure};
use ff::{
    Dictionary, Packet, Rational, codec, color, encoder, filter, format, frame, software,
    util::channel_layout::ChannelLayout, util::format::Pixel,
};
use ffmpeg_next as ff;
use one_core::{Project, Time, TrackKind};
use one_core::{ticks_in, write_aside};
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;

/// Composed pictures waiting for the encoder.
const AHEAD: usize = 3;
const AUDIO_RATE: u32 = 48_000;
/// One tick a sample.
const AUDIO_TIME: Rational = Rational(1, AUDIO_RATE as i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Codec {
    H264,
    Hevc,
    /// ProRes (HQ unless `Export::prores` says otherwise) and PCM, for handing on to another editor.
    ProRes,
    /// VP9 and Opus.
    Vp9,
    /// No sound, at most 640 wide and 15 pictures a second.
    Gif,
    /// Sound only, as is `Wav`.
    Mp3,
    Wav,
}

impl Codec {
    pub const ALL: [Self; 7] = [
        Self::H264,
        Self::Hevc,
        Self::ProRes,
        Self::Vp9,
        Self::Gif,
        Self::Mp3,
        Self::Wav,
    ];

    /// The file extensions it can go in, the usual one first.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::H264 | Self::Hevc => &["mp4", "mkv", "mov"],
            Self::ProRes => &["mov"],
            Self::Vp9 => &["webm"],
            Self::Gif => &["gif"],
            Self::Mp3 => &["mp3"],
            Self::Wav => &["wav"],
        }
    }

    /// Whether `Export::bit_rate` means anything.
    pub fn has_bit_rate(self) -> bool {
        matches!(self, Self::H264 | Self::Hevc | Self::Vp9)
    }

    pub fn has_picture(self) -> bool {
        !matches!(self, Self::Mp3 | Self::Wav)
    }

    pub fn has_sound(self) -> bool {
        self != Self::Gif
    }

    fn muxer(self, path: &Path) -> &'static str {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match self {
            Self::H264 | Self::Hevc => match ext.as_str() {
                "mkv" => "matroska",
                "mov" => "mov",
                _ => "mp4",
            },
            Self::ProRes => "mov",
            Self::Vp9 => "webm",
            Self::Gif => "gif",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }
}

/// How much of the picture a ProRes file keeps. The lighter ones are for a machine without the GPU's encoder:
/// on the processor, on grainy 1080p60, LT takes 3/4 of the time HQ does and Proxy 2/5.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProresProfile {
    Proxy,
    Lt,
    #[default]
    Hq,
}

impl ProresProfile {
    pub const ALL: [Self; 3] = [Self::Hq, Self::Lt, Self::Proxy];

    /// The encoder's `profile` option.
    fn option(self) -> &'static str {
        match self {
            Self::Proxy => "0",
            Self::Lt => "1",
            Self::Hq => "3",
        }
    }
}

pub struct Export {
    pub path: PathBuf,
    pub codec: Codec,
    /// Only for `Codec::ProRes`.
    pub prores: ProresProfile,
    /// Bits per second.
    pub bit_rate: usize,
    /// Integrated loudness to reach, in LUFS. None leaves the level as mixed.
    pub loudness: Option<f32>,
    /// The stretch of the timeline to write. None writes all of it.
    pub range: Option<(Time, Time)>,
}

impl Export {
    fn span(&self, project: &Project) -> (Time, Time) {
        let end = project.duration();
        self.range.map_or((0, end), |(from, to)| (from.max(0), to.min(end)))
    }
}

/// What YouTube plays videos at.
pub const YOUTUBE_LOUDNESS: f32 = -14.0;

impl Export {
    /// YouTube's recommended H.264 upload rates for this output.
    pub fn youtube(project: &Project, path: PathBuf) -> Self {
        let fast = project.rate.num / project.rate.den > 40;
        let mbps = match project.size.1.min(project.size.0) {
            0..=720 => [5.0, 7.5],
            721..=1080 => [8.0, 12.0],
            1081..=1440 => [16.0, 24.0],
            _ => [45.0, 68.0],
        };
        Self {
            path,
            codec: Codec::H264,
            prores: ProresProfile::default(),
            bit_rate: (mbps[fast as usize] * 1e6) as usize,
            loudness: Some(YOUTUBE_LOUDNESS),
            range: None,
        }
    }
}

/// `progress(done, total)` returns false to cancel. The target file only appears when everything worked.
/// What comes back is why the GPU's encoder was passed over for the processor's, if it was.
pub fn export(
    project: &Project,
    settings: &Export,
    mut progress: impl FnMut(i64, i64) -> bool,
) -> Result<Option<String>> {
    let (from, to) = settings.span(project);
    ensure!(to > from, "the timeline is empty");
    refuse_source(project, &settings.path)?;
    for (kind, enabled) in [
        (TrackKind::Video, settings.codec.has_picture()),
        (TrackKind::Audio, settings.codec.has_sound()),
    ] {
        if enabled {
            check_sources(project, from, to, kind)?;
        }
    }
    let mut note = None;
    write_aside(&settings.path, |part| {
        note = match write(project, settings, part, false, &mut progress) {
            // The GPU ran out of memory for a picture after its encoder had started: once more, without it.
            Err(e) if e.downcast_ref::<GpuShort>().is_some() => {
                write(project, settings, part, true, &mut progress)?;
                Some(format!("{PRORES_ON_GPU}: {e:#}"))
            }
            written => written?,
        };
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(note)
}

/// Writing over a source would destroy the original recording.
pub(crate) fn refuse_source(project: &Project, target: &Path) -> Result<()> {
    if let Ok(target) = target.canonicalize() {
        for path in project.files_read() {
            ensure!(
                path.canonicalize().ok() != Some(target.clone()),
                "{} is a source file",
                target.display()
            );
        }
    }
    Ok(())
}

/// The decoders of the timeline's pictures.
#[derive(Default)]
pub(crate) struct Picture {
    cursors: Vec<(PathBuf, Ahead)>,
    subtitles: Subtitles,
    renderer: Renderer,
    /// Files opened so far.
    opened: u32,
}

impl Picture {
    /// What shows at output frame `n`, bottom first.
    fn items(&mut self, project: &Project, n: i64) -> Result<Vec<Item>> {
        let mut taken = 0;
        let cursors = &mut self.cursors;
        let opened = &mut self.opened;
        let items = self
            .renderer
            .items(project, project.rate.frame_time(n), &mut |_, media, source| {
                let open = |path: &Path| {
                    *opened += 1;
                    Cursor::open(path).map(Ahead::new)
                };
                let frame = pooled(cursors, media.path.clone(), open, source, taken)?;
                taken += 1;
                Ok(Some(frame))
            })?;
        // A decoder holds video memory: keep only those of the clips showing.
        self.cursors.drain(..self.cursors.len() - taken);
        // An export that silently lacks an effect would look finished and is not.
        if let Some(problem) = self.renderer.problems.pop() {
            bail!("{problem}");
        }
        Ok(items)
    }

    /// Matrix and range of the output: those of the bottom picture at frame `n`.
    pub(crate) fn colour(&mut self, project: &Project, n: i64) -> Result<Colour> {
        Ok(crate::colours(&self.items(project, n)?, project.size.1))
    }

    pub(crate) fn at(&mut self, project: &Project, n: i64, canvas: &mut Canvas) -> Result<frame::Video> {
        let items = self.items(project, n)?;
        let mut out = self.renderer.compose(canvas, &items)?;
        let now = project.rate.frame_time(n);
        if let Some(cue) = project.subtitle_at(now) {
            let size = (out.width(), out.height());
            let word = cue.word_at(now - cue.start);
            if let Some(bitmap) = self.subtitles.bitmap_at(&cue.text, &project.style, size, Some(word))? {
                canvas.overlay(&mut out, &bitmap);
            }
        }
        Ok(out)
    }
}

/// Checks direct sources over `from .. to`. The renderer and mixer report missing files when
/// they read the used part of a nested sequence.
fn check_sources(project: &Project, from: Time, to: Time, kind: TrackKind) -> Result<()> {
    // A muted track is neither seen nor heard, and neither is a sound track that another's solo silences.
    let solo = kind == TrackKind::Audio && project.tracks.iter().any(|t| t.kind == kind && t.solo);
    let clips = project
        .tracks
        .iter()
        .filter(|t| t.kind == kind && !t.muted && (t.solo || !solo))
        .flat_map(|t| &t.clips);
    for c in clips.filter(|c| c.start < to && c.end() > from) {
        if let Some(media) = project.media(c.media).filter(|m| m.generated.is_none()) {
            ensure!(media.path.exists(), "{} is missing", media.path.display());
        }
    }
    Ok(())
}

/// The gain that brings the mix to `target`, and the mixer that applies it.
fn levelled(
    project: &Project,
    target: Option<f32>,
    (first, total): (i64, i64),
    mut go_on: impl FnMut(i64) -> bool,
) -> Result<Mixer> {
    let Some(target) = target else {
        return Ok(Mixer::new(AUDIO_RATE));
    };
    let mut mixer = Mixer::new(AUDIO_RATE);
    let mut meter = Loudness::new(AUDIO_RATE);
    let mut sample = 0;
    while sample < total {
        if !go_on(sample) {
            bail!("cancelled");
        }
        let count = (total - sample).min(AUDIO_RATE as i64) as usize;
        meter.add(&mixer.whole(project, first + sample, count)?);
        sample += count as i64;
    }
    // Never more than 30 dB up: near silence is meant to stay quiet.
    let gain = meter
        .integrated()
        .map_or(1.0, |l| 10f32.powf((target - l).min(30.0) / 20.0));
    // -1 dB true-peak headroom, as the upload guidelines ask.
    Ok(Mixer::with_master(AUDIO_RATE, gain, 0.89))
}

fn drain(
    encoder: &mut encoder::Encoder,
    octx: &mut format::context::Output,
    stream: usize,
    from: Rational,
) -> Result<()> {
    let to = octx.stream(stream).unwrap().time_base();
    let mut packet = Packet::empty();
    while encoder.receive_packet(&mut packet).is_ok() {
        packet.set_stream(stream);
        // NVENC leaves the length out. A video tick is one frame; without it the last packet has none, the
        // MP4 edit list ends a frame early and players drop the last picture.
        if packet.duration() == 0 && encoder.medium() == ff::media::Type::Video {
            packet.set_duration(1);
        }
        packet.rescale_ts(from, to);
        packet.write_interleaved(octx)?;
    }
    Ok(())
}

/// The picture side of a file being written.
struct Video {
    encoder: encoder::video::Encoder,
    stream: usize,
    /// Only every `step`th frame of the timeline is written.
    step: i64,
    /// Made ready for the encoder on a thread of its own while the file is written; None once it was handed there.
    prep: Option<Prep>,
    /// Why the GPU's encoder was passed over, when it was asked for and did not start.
    note: Option<String>,
}

/// What a composed picture goes through before the encoder: it takes the processor's cores to change the
/// pixels, and the GPU's memory to copy them there.
struct Prep {
    change: Change,
    /// Where the pictures go before the encoder, if it reads them from the GPU.
    upload: Option<vulkan::Frames>,
}

// SAFETY: moved to the thread that does the work and used by it alone. The palette's filter graph is an FFmpeg
// object with no one else holding it.
unsafe impl Send for Prep {}

impl Prep {
    fn apply(&mut self, picture: frame::Video, pts: i64) -> Result<frame::Video> {
        let out = self.change.apply(picture, pts)?;
        match &self.upload {
            Some(frames) => frames.upload(&out).context(GpuShort),
            None => Ok(out),
        }
    }
}

/// How a composed NV12 picture becomes what the encoder takes.
enum Change {
    None,
    Scale(Scaler),
    /// Scales and picks a palette for each picture.
    Palette(Box<filter::Graph>),
}

impl Change {
    fn apply(&mut self, picture: frame::Video, pts: i64) -> Result<frame::Video> {
        let mut out = frame::Video::empty();
        match self {
            Self::None => out = picture,
            Self::Scale(scaler) => out = scaler.run(&picture)?,
            Self::Palette(graph) => {
                let mut picture = picture;
                picture.set_pts(Some(pts));
                graph.get("in").context("filter")?.source().add(&picture)?;
                graph.get("out").context("filter")?.sink().frame(&mut out)?;
            }
        }
        out.set_pts(Some(pts));
        Ok(out)
    }
}

fn palette_graph(from: (u32, u32), to: (u32, u32), time: Rational) -> Result<filter::Graph> {
    let mut graph = filter::Graph::new();
    let input = format!(
        "video_size={}x{}:pix_fmt=nv12:time_base={}/{}:pixel_aspect=1/1",
        from.0,
        from.1,
        time.numerator(),
        time.denominator()
    );
    graph.add(&filter::find("buffer").context("buffer")?, "in", &input)?;
    graph.add(&filter::find("buffersink").context("buffersink")?, "out", "")?;
    let chain = format!(
        "scale={}:{},split[a][b];[a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1",
        to.0, to.1
    );
    graph.output("in", 0)?.input("out", 0)?.parse(&chain)?;
    graph.validate()?;
    Ok(graph)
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
fn gpu_start_failure(e: ff::Error) -> anyhow::Error {
    match e {
        ff::Error::Other { errno } if errno == ff::util::error::ENOMEM => anyhow::Error::new(GpuShort),
        e => anyhow::Error::new(e).context(format!("{PRORES_ON_GPU} did not start")),
    }
}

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

fn tune(name: &str, v: &mut encoder::video::Video, settings: &Export) -> Dictionary<'static> {
    let codec = settings.codec;
    let mut options = Dictionary::new();
    match codec {
        Codec::H264 | Codec::Hevc => return encoders::tune(name, v, encoders::EncoderUse::Export),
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
    // FFmpeg encodes on one thread unless told otherwise, which made ProRes and VP9 take hours.
    if encoders::on_processor(name) && matches!(codec, Codec::ProRes | Codec::Vp9) {
        // A count of zero, the default, is one thread a core.
        v.set_threading(codec::threading::Config::kind(codec::threading::Type::Frame));
    }
    options
}

fn video_stream(
    project: &Project,
    settings: &Export,
    octx: &mut format::context::Output,
    size: (u32, u32),
    colour: Colour,
    on_cpu: bool,
) -> Result<Video> {
    let mut list = encoders::encoders(settings.codec);
    if on_cpu && settings.codec == Codec::ProRes {
        list = &[PRORES_ON_CPU];
    }
    ensure!(!list.is_empty(), "no picture in this format");
    let opened = encoders::first_that_opens(list, |name| open_video(project, settings, octx, size, colour, name))?;
    let mut video = opened.encoder;
    video.note = encoders::processor_note(opened.name, opened.earlier_failures);
    Ok(video)
}

fn open_video(
    project: &Project,
    settings: &Export,
    octx: &mut format::context::Output,
    size: (u32, u32),
    colour: Colour,
    name: &'static str,
) -> Result<Video> {
    let rate = project.rate;
    let codec = settings.codec;
    let (on_gpu, pixel) = (name == PRORES_ON_GPU, encoders::pixel(name));
    let found = encoder::find_by_name(encoders::codec_name(name))
        .with_context(|| format!("{name} is not in this FFmpeg build"))?;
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
    let mut v = codec::context::Context::new_with_codec(found).encoder().video()?;
    v.set_width(out_size.0);
    v.set_height(out_size.1);
    // The pictures the encoder reads are in the GPU's memory; they are copied there from `pixel`.
    let upload = on_gpu.then(|| vulkan::Frames::new(out_size, pixel)).transpose()?;
    match &upload {
        // SAFETY: the context is ours and not yet opened; `share` gives it a reference to the frames of its own.
        Some(frames) => unsafe {
            let context = v.as_mut_ptr();
            (*context).pix_fmt = ff::ffi::AVPixelFormat::AV_PIX_FMT_VULKAN;
            (*context).hw_frames_ctx = frames.share();
        },
        None => v.set_format(pixel),
    }
    v.set_time_base(time);
    v.set_frame_rate(Some(Rational(rate.num as i32, rate.den as i32 * step as i32)));
    if codec.has_bit_rate() {
        v.set_bit_rate(settings.bit_rate);
        v.set_max_bit_rate(settings.bit_rate * 3 / 2);
        v.set_gop((fps * 2.0).round() as u32);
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
        Err(e) if on_gpu => return Err(gpu_start_failure(e)),
        Err(e) => return Err(anyhow::Error::new(e).context(format!("{name} did not start"))),
    };
    let change = match codec {
        Codec::Gif => Change::Palette(Box::new(palette_graph(size, out_size, time)?)),
        _ if pixel == Pixel::NV12 && out_size == size => Change::None,
        _ => Change::Scale(Scaler::to_format(
            size,
            out_size,
            pixel,
            software::scaling::Flags::BILINEAR,
        )?),
    };
    let mut stream = octx.add_stream(found)?;
    stream.set_parameters(&encoder);
    Ok(Video {
        stream: stream.index(),
        encoder,
        step,
        prep: Some(Prep { change, upload }),
        note: None,
    })
}

/// The sound side.
struct Audio {
    encoder: encoder::audio::Encoder,
    stream: usize,
    format: ff::format::Sample,
    /// Samples a frame must hold; the last may hold fewer.
    block: usize,
}

fn audio_stream(codec: Codec, octx: &mut format::context::Output) -> Result<Audio> {
    use ff::format::Sample;
    use ff::format::sample::Type;
    let (found, format) = match codec {
        Codec::H264 | Codec::Hevc => (encoder::find(codec::Id::AAC), Sample::F32(Type::Planar)),
        Codec::Mp3 => (encoder::find_by_name("libmp3lame"), Sample::F32(Type::Planar)),
        Codec::Vp9 => (encoder::find_by_name("libopus"), Sample::F32(Type::Packed)),
        Codec::ProRes | Codec::Wav => (encoder::find(codec::Id::PCM_S16LE), Sample::I16(Type::Packed)),
        Codec::Gif => bail!("no sound in this format"),
    };
    let found = found.context("the sound encoder is not in this FFmpeg build")?;
    let mut a = codec::context::Context::new_with_codec(found).encoder().audio()?;
    a.set_rate(AUDIO_RATE as i32);
    a.set_format(format);
    a.set_channel_layout(ChannelLayout::STEREO);
    a.set_bit_rate(if codec == Codec::Vp9 { 192_000 } else { 320_000 });
    a.set_time_base(AUDIO_TIME);
    if octx.format().flags().contains(format::Flags::GLOBAL_HEADER) {
        a.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let encoder = a.open_as(found)?;
    let mut stream = octx.add_stream(found)?;
    stream.set_parameters(&encoder);
    // PCM takes any number.
    let block = match encoder.frame_size() {
        0 => 1024,
        n => n as usize,
    };
    Ok(Audio {
        stream: stream.index(),
        encoder,
        format,
        block,
    })
}

/// A frame of the encoder's kind holding interleaved stereo.
fn sound(format: ff::format::Sample, mixed: &[f32]) -> frame::Audio {
    use ff::format::Sample;
    let count = mixed.len() / 2;
    let mut f = frame::Audio::new(format, count, ChannelLayout::STEREO);
    f.set_rate(AUDIO_RATE);
    match format {
        Sample::I16(_) => {
            let bytes = mixed
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_ne_bytes());
            f.data_mut(0).iter_mut().zip(bytes).for_each(|(out, b)| *out = b);
        }
        f32_format if f32_format.is_packed() => {
            let bytes = mixed.iter().flat_map(|s| s.to_ne_bytes());
            f.data_mut(0).iter_mut().zip(bytes).for_each(|(out, b)| *out = b);
        }
        _ => {
            for channel in 0..2 {
                for (i, s) in f.plane_mut::<f32>(channel).iter_mut().enumerate().take(count) {
                    *s = mixed[i * 2 + channel];
                }
            }
        }
    }
    f
}

impl Video {
    fn send(&mut self, picture: &frame::Video, octx: &mut format::context::Output) -> Result<()> {
        self.encoder.send_frame(picture)?;
        self.write_out(octx)
    }

    fn finish(&mut self, octx: &mut format::context::Output) -> Result<()> {
        self.encoder.send_eof()?;
        self.write_out(octx)
    }

    fn write_out(&mut self, octx: &mut format::context::Output) -> Result<()> {
        let time = self.encoder.time_base();
        drain(&mut self.encoder, octx, self.stream, time)
    }
}

impl Audio {
    /// `mixed` starts `at` samples into the file.
    fn encode(&mut self, mixed: &[f32], at: i64, octx: &mut format::context::Output) -> Result<()> {
        let mut f = sound(self.format, mixed);
        f.set_pts(Some(at));
        self.encoder.send_frame(&f)?;
        drain(&mut self.encoder, octx, self.stream, AUDIO_TIME)
    }

    fn finish(&mut self, octx: &mut format::context::Output) -> Result<()> {
        self.encoder.send_eof()?;
        drain(&mut self.encoder, octx, self.stream, AUDIO_TIME)
    }
}
/// The note of the picture side, for what the finished file has to be explained by.
fn write(
    project: &Project,
    settings: &Export,
    part: &Path,
    on_cpu: bool,
    progress: &mut impl FnMut(i64, i64) -> bool,
) -> Result<Option<String>> {
    let size = (project.size.0 & !1, project.size.1 & !1);
    let rate = project.rate;
    let codec = settings.codec;
    let (from, to) = settings.span(project);
    let first_frame = rate.frame_at(from);
    let total = rate.frame_at(to - 1) + 1 - first_frame;
    let fps = rate.num as f64 / rate.den as f64;
    let mut picture = Picture::default();

    let mut octx = format::output_as(part, codec.muxer(&settings.path))?;
    let mut video = None;
    let mut canvas = None;
    if codec.has_picture() {
        // The output is tagged like the first picture; the others are converted to match. Nothing shows before the
        // first picture clip, so the search starts at its frame rather than walking a long stretch of sound only.
        let shown = project.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.muted);
        let start = shown.filter_map(|t| t.between(from, to).first()).map(|c| c.start).min();
        let first = start.and_then(|start| {
            let from = rate.frame_at(start).max(first_frame);
            (from..first_frame + total).find(|&n| !project.layers(rate.frame_time(n)).is_empty())
        });
        let colour = picture.colour(project, first.unwrap_or(first_frame))?;
        video = Some(video_stream(project, settings, &mut octx, size, colour, on_cpu)?);
        canvas = Some(Canvas::new(size, colour));
    }
    let mut audio = codec.has_sound().then(|| audio_stream(codec, &mut octx)).transpose()?;

    let mut options = Dictionary::new();
    options.set("movflags", "faststart");
    octx.write_header_with(options)?;

    let sample_at = |t: Time| ticks_in(t, AUDIO_RATE);
    let first_sample = sample_at(from);
    let total_samples = sample_at(to - from);
    // Measuring the level is much quicker than encoding: it gets the first sixth of the bar.
    let target = settings.loudness.filter(|_| codec.has_sound());
    let lead = target.map_or(0, |_| (total / 5).max(1));
    let mut mixer = levelled(project, target, (first_sample, total_samples), |done| {
        progress(
            (done as i128 * lead as i128 / total_samples.max(1) as i128) as i64,
            lead + total,
        )
    })?;
    let mut sample = 0i64;
    let step = video.as_ref().map(|v| v.step);

    // Putting the pictures together, making them ready for the encoder and encoding them overlap: each of the first
    // two runs a few ahead on a thread of its own.
    let prep = video.as_mut().and_then(|v| v.prep.take());
    let note = video.as_mut().and_then(|v| v.note.take());
    let encoded = std::thread::scope(|scope| -> Result<()> {
        let (composed_to, composed) = sync_channel::<Result<frame::Video>>(AHEAD);
        let (prepared_to, prepared) = sync_channel::<Result<frame::Video>>(AHEAD);
        if let (Some(step), Some(mut canvas)) = (step, canvas.take()) {
            scope.spawn(move || {
                for n in (0..total).step_by(step as usize) {
                    let picture = picture.at(project, first_frame + n, &mut canvas);
                    let failed = picture.is_err();
                    // Nobody listens any more once the export was cancelled or failed.
                    if composed_to.send(picture).is_err() || failed {
                        break;
                    }
                }
            });
        }
        if let Some(mut prep) = prep {
            scope.spawn(move || {
                for (k, picture) in composed.into_iter().enumerate() {
                    let ready = picture.and_then(|picture| prep.apply(picture, k as i64));
                    let failed = ready.is_err();
                    if prepared_to.send(ready).is_err() || failed {
                        break;
                    }
                }
            });
        }
        // Owned here, so that leaving early lets the threads go.
        let prepared = prepared;
        for n in 0..total {
            if !progress(lead + n, lead + total) {
                bail!("cancelled");
            }
            if let Some(video) = &mut video
                && n % video.step == 0
            {
                let picture = prepared.recv().context("the pictures stopped coming")??;
                video.send(&picture, &mut octx)?;
            }

            // Keep audio level with the picture so the muxer does not have to buffer.
            let reached = ((n + 1) as f64 / fps * AUDIO_RATE as f64) as i64;
            let reached = if n + 1 == total { total_samples } else { reached };
            if let Some(audio) = &mut audio {
                while sample < reached.min(total_samples) {
                    let count = audio.block.min((total_samples - sample) as usize);
                    let mixed = mixer.whole(project, first_sample + sample, count)?;
                    audio.encode(&mixed, sample, &mut octx)?;
                    sample += count as i64;
                }
            }
        }
        Ok(())
    });
    encoded?;
    if let Some(video) = &mut video {
        video.finish(&mut octx)?;
    }
    if let Some(audio) = &mut audio {
        audio.finish(&mut octx)?;
    }
    octx.write_trailer()?;
    progress(lead + total, lead + total);
    Ok(note)
}

/// Says in the stream which colour matrix and range its frames are in.
pub(crate) fn tag_colour(v: &mut ffmpeg_next::encoder::video::Video, colour: Colour) {
    let Colour { bt709, full_range } = colour;
    v.set_colorspace(if bt709 {
        color::Space::BT709
    } else {
        color::Space::SMPTE170M
    });
    v.set_color_range(if full_range {
        color::Range::JPEG
    } else {
        color::Range::MPEG
    });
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

#[cfg(test)]
#[path = "tests/export.rs"]
mod tests;
