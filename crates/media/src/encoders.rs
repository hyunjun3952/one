//! The Windows FFmpeg is an LGPL build, without x264 or x265.
//! HEVC requires a GPU encoder. Kvazaar in the bundled FFmpeg crashes after a few frames.
use crate::export::{Codec, PRORES_ON_CPU, PRORES_ON_GPU, prores_encoder};
use anyhow::{Context as _, Result, anyhow};
use ff::{Dictionary, Packet, codec, encoder, util::error::EAGAIN, util::format::Pixel};
use ffmpeg_next as ff;
use std::sync::{Mutex, PoisonError};

const H264: [&str; 6] = [
    "h264_nvenc",
    "h264_amf",
    "h264_qsv",
    "h264_mf",
    "h264_mf_cpu",
    "libopenh264",
];
const HEVC: [&str; 4] = ["hevc_nvenc", "hevc_amf", "hevc_qsv", "hevc_mf"];

pub(crate) fn encoders(codec: Codec) -> &'static [&'static str] {
    match codec {
        Codec::H264 => &H264,
        Codec::Hevc => &HEVC,
        Codec::ProRes if prores_encoder() == PRORES_ON_GPU => &[PRORES_ON_GPU, PRORES_ON_CPU],
        Codec::ProRes => &[PRORES_ON_CPU],
        Codec::Vp9 => &["libvpx-vp9"],
        Codec::Gif => &["gif"],
        Codec::Mp3 | Codec::Wav => &[],
    }
}

pub(crate) fn codec_name(name: &str) -> &str {
    name.strip_suffix("_cpu").unwrap_or(name)
}

/// Whether `name` is a software encoder.
pub fn on_processor(name: &str) -> bool {
    matches!(
        name,
        "h264_mf_cpu" | "libopenh264" | PRORES_ON_CPU | "libvpx-vp9" | "gif"
    )
}

pub(crate) fn pixel(name: &str) -> Pixel {
    match name {
        "libopenh264" | "libvpx-vp9" => Pixel::YUV420P,
        PRORES_ON_CPU | PRORES_ON_GPU => Pixel::YUV422P10LE,
        "gif" => Pixel::PAL8,
        _ => Pixel::NV12,
    }
}

/// The encoder `name` set up for pictures of `size`, to be tuned and opened, and what a stream of it is made with.
pub(crate) fn unopened(
    name: &str,
    size: (u32, u32),
    time: ff::Rational,
    rate: ff::Rational,
) -> Result<(encoder::video::Video, ff::Codec)> {
    let found = encoder::find_by_name(codec_name(name)).ok_or_else(|| anyhow!("not in this FFmpeg build"))?;
    let mut v = codec::context::Context::new_with_codec(found).encoder().video()?;
    v.set_width(size.0);
    v.set_height(size.1);
    v.set_format(pixel(name));
    v.set_time_base(time);
    v.set_frame_rate(Some(rate));
    if name.ends_with("_nvenc") {
        crate::video::share_cuda(&mut v);
    }
    Ok((v, found))
}

pub(crate) enum EncoderUse {
    Export,
    Proxy,
}

pub(crate) fn tune(name: &str, v: &mut encoder::video::Video, use_for: EncoderUse) -> Dictionary<'static> {
    let quick = matches!(use_for, EncoderUse::Proxy);
    #[cfg(windows)]
    if codec_name(name).ends_with("_mf") {
        crate::mf::add_start();
    }
    let mut options = Dictionary::new();
    let vendor = name.rsplit('_').next().unwrap_or_default();
    match (name, vendor) {
        (_, "nvenc") => {
            v.set_max_b_frames(if quick { 0 } else { 2 });
            // p5 is 0.1 dB better, 0.3 with pictures that are hard to encode, and H.264 takes nearly twice as long.
            options.set("preset", "p4");
            options.set("rc", "vbr");
        }
        (_, "mf") => options.set("hw_encoding", "1"),
        ("h264_amf", _) => {
            options.set("quality", if quick { "speed" } else { "balanced" });
            // h264_amf pays no attention to max_b_frames: its own option is the only way to turn them off.
            if quick {
                options.set("bf", "0");
            }
        }
        (_, "amf") => options.set("quality", if quick { "speed" } else { "balanced" }),
        (_, "qsv") => options.set("preset", if quick { "veryfast" } else { "medium" }),
        ("libopenh264", _) => {
            v.set_max_b_frames(0);
            options.set("rc_mode", "bitrate");
        }
        _ => {}
    }
    if on_processor(name) {
        // A zero thread count lets FFmpeg select the count automatically.
        v.set_threading(codec::threading::Config::kind(codec::threading::Type::Frame));
    }
    options
}

pub(crate) struct OpenedEncoder<T> {
    pub(crate) encoder: T,
    pub(crate) name: &'static str,
    pub(crate) earlier_failures: Option<String>,
}

pub(crate) fn first_that_opens<T>(
    names: &[&'static str],
    mut open: impl FnMut(&'static str) -> Result<T>,
) -> Result<OpenedEncoder<T>> {
    let mut passed = Vec::new();
    for &name in names {
        match open(name) {
            Ok(encoder) => {
                crate::log::note(format_args!("{name} started"));
                return Ok(OpenedEncoder {
                    encoder,
                    name,
                    earlier_failures: (!passed.is_empty()).then(|| passed.join("; ")),
                });
            }
            Err(e) => {
                crate::log::note(format_args!("{name} did not start: {e:#}"));
                passed.push(format!("{name}: {e:#}"));
            }
        }
    }
    Err(anyhow!("no encoder started ({})", passed.join("; ")))
}

/// Whether an encoder that had started is what failed, so the next one is worth a try. A cancel, a full disk
/// or a source that cannot be read would fail the same way for every encoder.
fn its_own_fault(e: &anyhow::Error) -> bool {
    e.is::<EncoderFailed>() || e.is::<crate::export::GpuShort>() || e.is::<crate::export::GpuLost>()
}

/// Runs `attempt` with the encoders left to try, which it picks the first working one of; it says in `used`
/// which it took. One that fails after it started is dropped and the rest are tried, so one encoder's fault
/// does not leave the file unwritten. What the encoders before the one that worked said comes back.
pub(crate) fn retry_next(
    names: &[&'static str],
    mut attempt: impl FnMut(&[&'static str], &mut Option<&'static str>) -> Result<()>,
) -> Result<Option<String>> {
    let mut left = names.to_vec();
    let mut failed: Vec<String> = Vec::new();
    loop {
        let mut used = None;
        let Err(e) = attempt(&left, &mut used) else {
            return Ok((!failed.is_empty()).then(|| failed.join("; ")));
        };
        let Some(used) = used.filter(|_| its_own_fault(&e)) else {
            crate::log::note(format_args!("gave up: {e:#}"));
            return Err(match failed.is_empty() {
                true => e,
                false => e.context(failed.join("; ")),
            });
        };
        crate::log::note(format_args!("{used} failed midway: {e:#}"));
        failed.push(format!("{used}: {e:#}"));
        left.retain(|&n| n != used);
        if left.is_empty() {
            return Err(anyhow!("every encoder failed ({})", failed.join("; ")));
        }
    }
}

pub(crate) fn processor_note(name: &str, passed: Option<String>) -> Option<String> {
    passed.filter(|_| on_processor(name))
}

/// The encoder that will write `codec` on this PC, found by encoding a picture with each in turn; None when none
/// can (HEVC without a card that encodes it, or a format without pictures). One that was found is kept. None is
/// looked for again at the next call: the card may only have been busy. The export tries the list again at its own
/// size, so this only tells the window what to expect.
///
/// The trial encodes take about 0.4 s a format, and ProRes makes a Vulkan device: call it off the UI thread, and let
/// the window ask [`encoder_known`], which does not wait.
pub fn encoder_for(codec: Codec) -> Option<&'static str> {
    let Some(slot) = found(codec) else {
        return encoders(codec).first().copied();
    };
    look_for(slot, || match codec {
        Codec::ProRes => encoders(codec).first().copied(),
        _ => first_that_opens(encoders(codec), |name| encodes(name, (1280, 720), ff::Rational(30, 1)))
            .ok()
            .map(|opened| opened.name),
    })
}

/// What [`encoder_for`] said last, without waiting for it: None while it was not asked for a format that takes time.
pub fn encoder_known(codec: Codec) -> Option<Option<&'static str>> {
    match found(codec) {
        Some(slot) => *slot.lock().unwrap_or_else(PoisonError::into_inner),
        None => Some(encoders(codec).first().copied()),
    }
}

/// What the last search for an encoder came to; None before the first.
type Search = Mutex<Option<Option<&'static str>>>;

/// Where the search for the encoder of a format that takes time is kept.
fn found(codec: Codec) -> Option<&'static Search> {
    static FOUND: [Search; 3] = [const { Mutex::new(None) }; 3];
    match codec {
        Codec::H264 => Some(&FOUND[0]),
        Codec::Hevc => Some(&FOUND[1]),
        Codec::ProRes => Some(&FOUND[2]),
        _ => None,
    }
}

/// The encoder found before, else the outcome of another `search`, during which the slot stays free to be asked.
fn look_for(slot: &Search, search: impl FnOnce() -> Option<&'static str>) -> Option<&'static str> {
    let kept = || slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(Some(name)) = *kept() {
        return Some(name);
    }
    let name = search();
    let mut kept = kept();
    // A search that overlapped this one may have found an encoder meanwhile.
    let name = name.or((*kept).flatten());
    *kept = Some(name);
    name
}

/// Hands `each` the packets the encoder has ready. Only "send more first" and "that was the last" end it well:
/// after any other error the rest of the file would be missing.
pub(crate) fn drain(encoder: &mut encoder::Encoder, mut each: impl FnMut(&mut Packet) -> Result<()>) -> Result<()> {
    let mut packet = Packet::empty();
    loop {
        match encoder.receive_packet(&mut packet) {
            Ok(()) => each(&mut packet)?,
            Err(ff::Error::Eof | ff::Error::Other { errno: EAGAIN }) => return Ok(()),
            Err(e) => return Err(e).context(EncoderFailed),
        }
    }
}

/// Marks an error as the encoder's own, apart from one of reading the source or writing the file.
#[derive(Debug)]
pub(crate) struct EncoderFailed;

impl std::fmt::Display for EncoderFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the encoder failed")
    }
}

/// Whether the encoder writes a picture of `size` at `rate`. Starting is not enough: Windows' HEVC encoder on an
/// NVIDIA card starts, then refuses the first picture.
pub(crate) fn encodes(name: &'static str, size: (u32, u32), rate: ff::Rational) -> Result<()> {
    let (mut v, _) = unopened(name, size, rate.invert(), rate)?;
    v.set_bit_rate(8_000_000);
    let options = tune(name, &mut v, EncoderUse::Export);
    let mut encoder = v.open_with(options)?;
    let mut picture = ff::frame::Video::new(pixel(name), size.0, size.1);
    for plane in 0..picture.planes() {
        picture.data_mut(plane).fill(128);
    }
    picture.set_pts(Some(0));
    encoder.send_frame(&picture)?;
    encoder.send_eof()?;
    let mut packets = 0;
    drain(&mut encoder, |_| {
        packets += 1;
        Ok(())
    })?;
    anyhow::ensure!(packets > 0, "wrote nothing");
    Ok(())
}

#[cfg(test)]
#[path = "tests/encoders.rs"]
mod tests;
