//! Everything that touches FFmpeg: probing, decoding, mixing, export.
//!
//! This is the only crate with `unsafe`: where FFmpeg has no safe wrapper (hardware devices, swscale, a few
//! fields of its structs). Each use says why it holds.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![deny(clippy::undocumented_unsafe_blocks)]

mod ahead;
mod audio;
mod child;
mod compose;
mod demux;
mod dsp;
mod encoders;
mod export;
mod fontinfo;
mod hdr;
mod log;
mod look;
mod matte;
#[cfg(feature = "matting")]
mod modnet;
#[cfg(not(feature = "matting"))]
#[path = "no_modnet.rs"]
mod modnet;
mod motion;
mod probe;
mod proxy;
mod render;
mod scope;
mod setup;
mod speech;
mod still;
mod text;
mod video;
mod vulkan;
mod wav;

pub use audio::{MASTER, Mixer, peaks};
pub use compose::{Canvas, Item, Placement, colours, place, rgb, shrunk};
pub use dsp::Loudness;
pub use encoders::{encoder_for, encoder_known, on_processor};
pub use export::{Codec, Export, ProresProfile, YOUTUBE_LOUDNESS, export, prores_encoder, refuse_source};
pub use fontinfo::{FontInfo, font_list};
pub use log::{log_to, note_hardware};
pub use look::{Grader, Lut};
pub use matte::{Found, Infer, MATTE_MODEL_SHA256, MATTE_MODEL_URL, find_person};
pub use modnet::Modnet;
pub use motion::{stabilize, track};
pub use probe::{Info, probe};
pub use proxy::make_proxy;
pub use render::{Fetch, Renderer, plain, smaller};
pub use scope::{VECTOR, WAVE, vectorscope, waveform};
pub use setup::{
    CPU_PROGRAM_SHA256, CPU_PROGRAM_URL, MODEL_SHA256, MODEL_URL, PROGRAM_SHA256, PROGRAM_URL, install_matting,
    install_whisper,
};
pub use speech::Whisper;
pub use still::{still, thumbnail, thumbnail_rgb};
pub use text::{Bitmap, Subtitles, default_font, font_available, font_bytes, set_font_dirs, ui_font};
pub use video::{Colour, Cursor, Frame, Reader, fit, pick, set_picture_max, thumbnails};
pub use wav::Wav;

#[cfg(windows)]
mod mf;
pub const MATTING: bool = cfg!(feature = "matting");

use anyhow::Result;
use demux::{Demux, open};
use ffmpeg_next as ff;
use probe::{is_picture, orientation, picture_stream, square_width, squared, stored_size, upright};

pub fn init() -> Result<()> {
    ff::init()?;
    ff::log::set_level(ff::log::Level::Error);
    Ok(())
}
