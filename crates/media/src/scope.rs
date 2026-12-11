//! Waveform and vectorscope of a composed picture, as brightness images.
use ffmpeg_next::frame;

pub const WAVE: (usize, usize) = (256, 128);
pub const VECTOR: usize = 128;

/// A few hits already show; many saturate.
fn plot(counts: Vec<u32>, full: u32) -> Vec<u8> {
    counts
        .into_iter()
        .map(|n| ((n as f32 / full as f32).sqrt().min(1.0) * 255.0) as u8)
        .collect()
}

/// How bright each column of the picture is: code values from 0 at the bottom to 255 at the top.
pub fn waveform(f: &frame::Video) -> Vec<u8> {
    let (w, h) = (f.width() as usize, f.height() as usize);
    let mut counts = vec![0u32; WAVE.0 * WAVE.1];
    for row in f.data(0).chunks(f.stride(0)).take(h) {
        for (x, &y) in row[..w].iter().enumerate() {
            let line = WAVE.1 - 1 - y as usize * WAVE.1 / 256;
            counts[line * WAVE.0 + x * WAVE.0 / w] += 1;
        }
    }
    plot(counts, (w * h / WAVE.0 / 16).max(1) as u32)
}

/// Where the colours lie: grey in the middle, blue to the right, red to the top.
pub fn vectorscope(f: &frame::Video) -> Vec<u8> {
    let (w, h) = (f.width() as usize / 2, f.height() as usize / 2);
    let mut counts = vec![0u32; VECTOR * VECTOR];
    for row in f.data(1).chunks(f.stride(1)).take(h) {
        for c in row[..w * 2].chunks(2) {
            let (x, y) = (c[0] as usize * VECTOR / 256, VECTOR - 1 - c[1] as usize * VECTOR / 256);
            counts[y * VECTOR + x] += 1;
        }
    }
    plot(counts, (w * h / 2000).max(1) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_picture_is_one_line_and_one_dot() {
        let mut f = crate::compose::blank(64, 32, false);
        f.data_mut(0).fill(128);
        let wave = waveform(&f);
        let lit: Vec<usize> = (0..WAVE.1).filter(|y| wave[y * WAVE.0] > 0).collect();
        assert_eq!(lit, vec![WAVE.1 - 1 - 64]);
        let vector = vectorscope(&f);
        assert_eq!(vector.iter().filter(|&&v| v > 0).count(), 1);
        assert!(vector[(VECTOR - 1 - 64) * VECTOR + 64] > 200);
    }
}
