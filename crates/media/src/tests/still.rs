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
