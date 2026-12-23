//! Takes the combing out of an interlaced picture.
use anyhow::{Result, ensure};
use ff::frame;
use ffmpeg_next as ff;

/// An interlaced frame holds two moments, which comb where something moved between them. There lines of the
/// second field are lighter or darker than both lines of the first around them, and are filled from them;
/// where the picture stood still both fields stay, with all their detail. Combing shows on one line of the
/// second field after another, so a line that stands out alone, like a hairline in a caption, is detail.
/// Only this frame is read, so a picture looks the same however it was reached, by playing or by a jump, in
/// the preview and in the export.
pub(super) fn keep_one_field(nv12: &mut frame::Video, top_first: bool) -> Result<()> {
    own(nv12)?;
    for plane in 0..2 {
        let stride = nv12.stride(plane);
        let height = nv12.plane_height(plane) as usize;
        let data = nv12.data_mut(plane);
        // Which bytes of a second field line comb. Every one is read before its line is filled.
        let combing = |data: &[u8], y: usize, out: &mut [u8]| {
            let line = |y: usize| &data[y * stride..][..stride];
            let above = y.checked_sub(1);
            let below = Some(y + 1).filter(|&b| b < height);
            // An edge line has one neighbour, used for both.
            match (above.or(below), below.or(above)) {
                (Some(a), Some(b)) if y < height => comb(line(y), line(a), line(b), out),
                _ => out.fill(0),
            }
        };
        let first = usize::from(top_first);
        let (mut last, mut mine, mut next) = (vec![0; stride], vec![0; stride], vec![0; stride]);
        combing(data, first, &mut mine);
        for y in (first..height).step_by(2) {
            combing(data, y + 2, &mut next);
            let (before, from) = data.split_at_mut(y * stride);
            let (line, after) = from.split_at_mut(stride);
            let above = (y > 0).then(|| &before[(y - 1) * stride..]);
            let below = (y + 1 < height).then(|| &after[..stride]);
            if let (Some(above), Some(below)) = (above.or(below), below.or(above)) {
                for ((((v, &a), &b), &m), (&l, &n)) in line
                    .iter_mut()
                    .zip(above)
                    .zip(below)
                    .zip(&mine)
                    .zip(last.iter().zip(&next))
                {
                    let middle = ((a as u16 + b as u16 + 1) >> 1) as u8;
                    let mask = m & (l | n);
                    *v = (middle & mask) | (*v & !mask);
                }
            }
            (last, mine, next) = (mine, next, last);
        }
    }
    Ok(())
}

/// Makes the picture's memory its own: the decoder may still be predicting other pictures from it.
pub(super) fn own(picture: &mut frame::Video) -> Result<()> {
    ensure!(
        // SAFETY: `picture` is a frame of our own with its buffers.
        unsafe { ff::ffi::av_frame_make_writable(picture.as_mut_ptr()) } >= 0,
        "out of memory"
    );
    Ok(())
}

/// 255 where the byte of `line` is lighter or darker than both `above` and `below`, else 0. A function of its
/// own: inlined into the loop over lines it was not vectorised, and took 2.5 ms of a 1080p picture.
fn comb(line: &[u8], above: &[u8], below: &[u8], out: &mut [u8]) {
    // By more than this it is combing, not noise.
    const COMB: u8 = 12;
    for (((&v, &a), &b), out) in line.iter().zip(above).zip(below).zip(out) {
        // How far it stands out beyond both neighbours, either way.
        let beyond = a.min(b).saturating_sub(v) | v.saturating_sub(a.max(b));
        // A mask, not a branch, so that it runs on whole vectors.
        *out = 0u8.wrapping_sub(u8::from(beyond > COMB));
    }
}
