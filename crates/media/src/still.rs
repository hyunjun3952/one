//! One timeline frame as a PNG, for thumbnails of the finished video.
use crate::export::Picture;
use crate::{Canvas, rgb};
use anyhow::{Context as _, Result};
use ff::{Packet, Rational, codec, encoder, frame, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Project, Time};
use std::path::Path;

pub fn still(project: &Project, t: Time, path: &Path) -> Result<()> {
    crate::export::refuse_source(project, path)?;
    let mut picture = Picture::default();
    let n = project.rate.frame_at(t);
    let (bt709, full_range) = picture.colour(project, n)?;
    let mut canvas = Canvas::new(project.size, bt709, full_range);
    let nv12 = picture.at(project, n, &mut canvas)?;
    let pixels = rgb(&nv12, bt709, full_range);

    let (w, h) = project.size;
    let mut image = frame::Video::new(Pixel::RGB24, w, h);
    let stride = image.stride(0);
    for (row, line) in pixels.chunks(w as usize * 3).enumerate() {
        image.data_mut(0)[row * stride..row * stride + line.len()].copy_from_slice(line);
    }
    let png = encoder::find(codec::Id::PNG).context("no PNG encoder")?;
    let mut v = codec::context::Context::new_with_codec(png).encoder().video()?;
    v.set_width(w);
    v.set_height(h);
    v.set_format(Pixel::RGB24);
    v.set_time_base(Rational(1, 25));
    let mut enc = v.open_as(png)?;
    enc.send_frame(&image)?;
    enc.send_eof()?;
    let mut packet = Packet::empty();
    enc.receive_packet(&mut packet)?;
    std::fs::write(path, packet.data().context("empty picture")?).with_context(|| format!("write {}", path.display()))
}
