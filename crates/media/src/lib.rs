//! Everything that touches FFmpeg: probing, decoding, mixing, export.

mod audio;
mod compose;
mod dsp;
mod export;
mod look;
mod proxy;
mod render;
mod scope;
mod speech;
mod still;
mod text;
mod video;
mod wav;

pub use audio::{Mixer, peaks};
pub use compose::{Canvas, Item, Placement, place, rgb};
pub use dsp::Loudness;
pub use export::{Codec, Export, YOUTUBE_LOUDNESS, export};
pub use look::{Grader, Lut};
pub use proxy::make_proxy;
pub use render::{Fetch, Renderer, plain, smaller};
pub use scope::{VECTOR, WAVE, vectorscope, waveform};
pub use speech::Whisper;
pub use still::still;
pub use text::{Bitmap, Subtitles, font_file, fonts, set_font_dirs, system_font};
pub use video::{Cursor, Frame, fit, thumbnails};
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
    if duration == ff::ffi::AV_NOPTS_VALUE || duration <= 0 {
        bail!("{}: unknown length", path.display());
    }
    let video = match picture_stream(&input) {
        Some(s) => {
            let params = s.parameters();
            let (width, height) = unsafe { ((*params.as_ptr()).width as u32, (*params.as_ptr()).height as u32) };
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

/// The real video stream, not the cover picture of a music file.
fn picture_stream(input: &format::context::Input) -> Option<ff::format::stream::Stream<'_>> {
    input
        .streams()
        .best(Type::Video)
        .filter(|s| !s.disposition().contains(format::stream::Disposition::ATTACHED_PIC))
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
}

impl Demux {
    fn new(input: format::context::Input, index: usize) -> Self {
        let time_base = input.stream(index).unwrap().time_base();
        let origin = unsafe { (*input.as_ptr()).start_time };
        let origin = if origin == ff::ffi::AV_NOPTS_VALUE { 0 } else { origin };
        Self {
            input,
            index,
            time_base,
            origin,
            eof: false,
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
            match self.input.packets().next() {
                Some((s, packet)) if s.index() == self.index => {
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

#[cfg(test)]
mod rate_tests {
    use super::*;

    #[test]
    fn a_file_that_gives_no_frame_rate_is_taken_as_thirty() {
        assert_eq!(standard_rate(0.0), Rate { num: 30, den: 1 });
        assert_eq!(standard_rate(29.97), Rate { num: 30000, den: 1001 });
    }
}
