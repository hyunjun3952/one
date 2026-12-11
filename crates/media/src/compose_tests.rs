use super::*;
use one_core::Transform;

fn flat(size: (u32, u32), y: u8, bt709: bool) -> Frame {
    let mut nv12 = blank(size.0, size.1, false);
    nv12.data_mut(0).fill(y);
    Frame {
        pts: 0,
        nv12,
        bt709,
        full_range: false,
        turn: 0,
    }
}

fn luma_at(f: &frame::Video, x: usize, y: usize) -> u8 {
    f.data(0)[y * f.stride(0) + x]
}

#[test]
fn the_default_placement_is_the_letterbox() {
    let p = place((640, 480), 0, (1920, 1080), &Transform::default());
    assert_eq!((p.centre, p.size), ([960.0, 540.0], [1440.0, 1080.0]));
    assert_eq!(p.corners()[0], ([240.0, 0.0], [0.0, 0.0]));
    assert_eq!(p.corners()[3], ([1680.0, 1080.0], [1.0, 1.0]));
}

#[test]
fn crop_cuts_without_moving_and_scale_and_offset_apply() {
    let t = Transform {
        x: 0.25,
        scale: 0.5,
        crop: [0.5, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    let p = place((1920, 1080), 0, (1920, 1080), &t);
    // Half size, centred at 3/4 of the width; the left half is cut away.
    assert_eq!(p.corners()[0], ([1440.0, 270.0], [0.5, 0.0]));
    assert_eq!(p.corners()[3], ([1920.0, 810.0], [1.0, 1.0]));
}

#[test]
fn a_phone_picture_stands_upright() {
    // Coded 1920x1080 with a quarter turn clockwise: shown 1080x1920.
    let p = place((1920, 1080), 1, (1920, 1080), &Transform::default());
    assert_eq!(p.size, [607.5, 1080.0]);
    // The top left corner on screen is the bottom left of the coded picture.
    assert_eq!(p.corners()[0].1, [0.0, 1.0]);
    assert_eq!(p.corners()[1].1, [0.0, 0.0]);
}

#[test]
fn a_small_picture_sits_over_the_one_below() {
    let below = flat((64, 32), 50, true);
    let above = flat((64, 32), 200, true);
    let small = Transform {
        scale: 0.5,
        ..Default::default()
    };
    let mut canvas = Canvas::new((64, 32), true, false);
    let out = canvas
        .compose(&[(&below, Transform::default(), 1.0), (&above, small, 1.0)])
        .unwrap();
    assert_eq!(luma_at(&out, 32, 16), 200);
    assert_eq!(luma_at(&out, 4, 4), 50);
    assert_eq!(luma_at(&out, 17, 9), 200);
    assert_eq!(luma_at(&out, 15, 7), 50);
}

#[test]
fn rotation_turns_the_picture_around_its_centre() {
    let wide = flat((64, 32), 200, true);
    let turned = Transform {
        rotate: 90.0,
        scale: 0.5,
        ..Default::default()
    };
    let mut canvas = Canvas::new((64, 32), true, false);
    let out = canvas.compose(&[(&wide, turned, 1.0)]).unwrap();
    // 32x16 turned upright covers x 24..40 and the whole height.
    assert_eq!(luma_at(&out, 32, 2), 200);
    assert_eq!(luma_at(&out, 20, 16), 16);
}

#[test]
fn a_different_colour_matrix_is_converted_not_copied() {
    let mut red = flat((16, 16), 63, true); // BT.709 limited red
    for pair in red.nv12.data_mut(1).chunks_mut(2) {
        pair.copy_from_slice(&[102, 240]);
    }
    let mut canvas = Canvas::new((16, 16), false, false);
    let out = canvas.compose(&[(&red, Transform::default(), 1.0)]).unwrap();
    // The same red in BT.601 is Y 81, Cb 90, Cr 240.
    let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
    assert!(near(luma_at(&out, 8, 8), 81), "{}", luma_at(&out, 8, 8));
    assert!(near(out.data(1)[0], 90) && near(out.data(1)[1], 240));
    let rgb = rgb(&out, false, false);
    assert!(rgb[0] >= 253 && rgb[1] <= 2 && rgb[2] <= 2, "{:?}", &rgb[..3]);
}

#[test]
fn opacity_blends_with_what_is_below() {
    let below = flat((64, 32), 50, true);
    let above = flat((64, 32), 200, true);
    let mut canvas = Canvas::new((64, 32), true, false);
    let full = Transform::default();
    let out = canvas.compose(&[(&below, full, 1.0), (&above, full, 0.5)]).unwrap();
    assert_eq!(luma_at(&out, 10, 10), 125);
    // Fading in over nothing starts from black.
    let out = canvas.compose(&[(&above, full, 0.0)]).unwrap();
    assert_eq!(luma_at(&out, 10, 10), 16);
}
