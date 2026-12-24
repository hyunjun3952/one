//! The sound side of a file being written.
use super::{AUDIO_RATE, AUDIO_TIME, Codec, write_packets};
use crate::Mixer;
use anyhow::{Context as _, Result, bail};
use ff::{codec, encoder, format, frame, util::channel_layout::ChannelLayout};
use ffmpeg_next as ff;
use one_core::Project;

/// The sound side.
pub(super) struct Audio {
    encoder: encoder::audio::Encoder,
    stream: usize,
    format: ff::format::Sample,
    /// Samples a frame must hold; the last may hold fewer.
    pub(super) block: usize,
}

pub(super) fn audio_stream(codec: Codec, octx: &mut format::context::Output) -> Result<Audio> {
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
pub(super) fn sound(format: ff::format::Sample, mixed: &[f32]) -> frame::Audio {
    use ff::format::Sample;
    let count = mixed.len() / 2;
    let mut f = frame::Audio::new(format, count, ChannelLayout::STEREO);
    f.set_rate(AUDIO_RATE);
    match format {
        Sample::I16(_) => {
            let bytes = mixed
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_ne_bytes());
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

impl Audio {
    /// The packets ready, as the sound encoder's own trouble: `write_packets` marks what goes wrong as
    /// `EncoderFailed`, which would have the export dropped and started over once for every video encoder,
    /// though none of them is at fault and this one would fail the same way again.
    fn written(&mut self, octx: &mut format::context::Output) -> Result<()> {
        write_packets(&mut self.encoder, octx, self.stream, AUDIO_TIME, 0)
            .map_err(|e| anyhow::anyhow!("소리를 인코딩하지 못했습니다: {e:#}"))
    }

    /// `mixed` starts `at` samples into the file.
    pub(super) fn encode(&mut self, mixed: &[f32], at: i64, octx: &mut format::context::Output) -> Result<()> {
        let mut f = sound(self.format, mixed);
        f.set_pts(Some(at));
        self.encoder.send_frame(&f)?;
        self.written(octx)
    }

    pub(super) fn finish(&mut self, octx: &mut format::context::Output) -> Result<()> {
        self.encoder.send_eof()?;
        self.written(octx)
    }

    /// Encodes the mix from `sample` up to `reached` of the `total` samples of the file, which starts `first`
    /// samples into the timeline.
    pub(super) fn write_up_to(
        &mut self,
        reached: i64,
        sample: &mut i64,
        (first, total): (i64, i64),
        (project, mixer): (&Project, &mut Mixer),
        octx: &mut format::context::Output,
    ) -> Result<()> {
        while *sample < reached.min(total) {
            let count = self.block.min((total - *sample) as usize);
            let mixed = mixer.whole(project, first + *sample, count)?;
            self.encode(&mixed, *sample, octx)?;
            *sample += count as i64;
        }
        Ok(())
    }
}
