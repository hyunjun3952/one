//! One timeline frame as a PNG, for thumbnails of the finished video.
use crate::export::Picture;
use crate::{Bitmap, Canvas, Subtitles, rgb};
use anyhow::{Context as _, Result};
use ff::{Packet, Rational, codec, encoder, frame, util::format::Pixel};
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
    let mut picture = Picture::default();
    let n = project.rate.frame_at(t);
    let (bt709, full_range) = picture.colour(project, n)?;
    let mut canvas = Canvas::new(project.size, bt709, full_range);
    let nv12 = picture.at(project, n, &mut canvas)?;
    let mut pixels = rgb(&nv12, bt709, full_range);

    let (w, h) = project.size;
    if let Some((text, style)) = title
        && let Some(b) = Subtitles::default().bitmap(text, style, (w, h))?
    {
        blend_rgb(&mut pixels, (w as usize, h as usize), &b);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_is_blended_by_its_alpha_and_clipped_at_the_edges() {
        let mut pixels = vec![100u8; 2 * 2 * 3];
        // 2x1 bitmap at (1, 1): the first pixel is inside (half-transparent white), the second is off the picture.
        let b = Bitmap {
            x: 1,
            y: 1,
            width: 2,
            height: 1,
            rgba: vec![255, 255, 255, 128, 0, 0, 0, 255],
        };
        blend_rgb(&mut pixels, (2, 2), &b);
        assert_eq!(&pixels[9..12], &[178, 178, 178]);
        assert!(pixels[..9].iter().all(|&v| v == 100), "the rest is untouched");
    }
}
