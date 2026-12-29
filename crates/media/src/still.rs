//! One timeline frame as a PNG, for thumbnails of the finished video.
use crate::export::Picture;
use crate::pool::{Pool, leave_some};
use crate::{Bitmap, Canvas, Subtitles, rgb};
use anyhow::{Context as _, Result};
use ff::{Packet, Rational, codec, encoder, util::format::Pixel};
use ffmpeg_next as ff;
use one_core::{Project, SubtitleStyle, Time};
use std::path::Path;

pub fn still(project: &Project, t: Time, path: &Path) -> Result<()> {
    still_with_text(project, t, path, None)
}

/// A thumbnail: the frame with a title drawn over it the way subtitles are.
pub fn thumbnail(project: &Project, t: Time, path: &Path, title: &str, style: &SubtitleStyle) -> Result<()> {
    still_with_text(project, t, path, Some((title, style)))
}

/// Straight-alpha `b` laid over tightly packed RGB24, clipped to `width` x `height`.
fn blend_rgb(pixels: &mut [u8], (width, height): (usize, usize), b: &Bitmap) {
    for row in 0..b.height {
        let y = b.y + row as i32;
        if y < 0 || y >= height as i32 {
            continue;
        }
        for col in 0..b.width {
            let x = b.x + col as i32;
            if x < 0 || x >= width as i32 {
                continue;
            }
            let from = &b.rgba[(row * b.width + col) * 4..][..4];
            let to = &mut pixels[(y as usize * width + x as usize) * 3..][..3];
            for (d, &c) in to.iter_mut().zip(from) {
                *d = ((c as u32 * from[3] as u32 + *d as u32 * (255 - from[3] as u32) + 127) / 255) as u8;
            }
        }
    }
}

fn still_with_text(project: &Project, t: Time, path: &Path, title: Option<(&str, &SubtitleStyle)>) -> Result<()> {
    crate::export::refuse_source(project, path)?;
    let pixels = render(project, t, title)?;
    let (w, h) = project.size;
    let mut image = Pool::picture(&mut None, Pixel::RGB24, (w, h))?;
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
    one_core::write_whole(path, packet.data().context("empty picture")?)
        .with_context(|| format!("write {}", path.display()))
}

/// The same composed RGB pixels used when saving a thumbnail.
pub fn thumbnail_rgb(project: &Project, t: Time, title: &str, style: &SubtitleStyle) -> Result<Vec<u8>> {
    render(project, t, Some((title, style)))
}

fn render(project: &Project, t: Time, title: Option<(&str, &SubtitleStyle)>) -> Result<Vec<u8>> {
    let mut picture = Picture::default();
    let n = project.rate.frame_at(t);
    let colour = picture.colour(project, n)?;
    let mut canvas = Canvas::new(project.size, colour);
    let nv12 = picture.at(project, n, &mut canvas)?;
    let (w, h) = project.size;
    leave_some(w as usize * h as usize * 3)?;
    let mut pixels = rgb(&nv12, colour);
    if let Some((text, style)) = title
        && let Some(b) = Subtitles::default().bitmap(text, style, (w, h))?
    {
        blend_rgb(&mut pixels, (w as usize, h as usize), &b);
    }
    Ok(pixels)
}

#[cfg(test)]
#[path = "tests/still.rs"]
mod tests;
