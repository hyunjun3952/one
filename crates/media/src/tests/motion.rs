use super::*;

/// Smooth noise, the same everywhere it is asked for.
fn texture(x: f32, y: f32) -> f32 {
    let cell = |x: i32, y: i32| {
        let mut v = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        v ^= v >> 15;
        v = v.wrapping_mul(0x2C1B_3C6D);
        v ^= v >> 12;
        (v & 255) as f32
    };
    // Cells of 3 pixels, blended linearly.
    let (fx, fy) = (x / 3.0, y / 3.0);
    let (ix, iy) = (fx.floor(), fy.floor());
    let (u, v) = (fx - ix, fy - iy);
    let (ix, iy) = (ix as i32, iy as i32);
    let top = cell(ix, iy) * (1.0 - u) + cell(ix + 1, iy) * u;
    let bottom = cell(ix, iy + 1) * (1.0 - u) + cell(ix + 1, iy + 1) * u;
    top * (1.0 - v) + bottom * v
}

/// The texture seen through a window whose top left is at `at`.
fn picture(width: usize, height: usize, at: [f32; 2]) -> Levels {
    let px = (0..width * height)
        .map(|i| texture((i % width) as f32 + at[0], (i / width) as f32 + at[1]).round() as u8)
        .collect();
    levels(Grey { width, height, px })
}

#[test]
fn a_moved_picture_is_found_to_a_tenth_of_a_pixel() {
    let a = picture(640, 360, [100.0, 100.0]);
    for d in [[3.3, -7.6], [21.5, 12.25], [-40.2, 5.7], [0.0, 0.0]] {
        // The window moving one way moves the content the other way.
        let b = picture(640, 360, [100.0 - d[0], 100.0 - d[1]]);
        let (found, _) = shift(&a, &b, [220, 130, 200, 100], 48).unwrap();
        let error = (found[0] - d[0]).hypot(found[1] - d[1]);
        assert!(error < 0.1, "{d:?} {found:?}");
    }
}

#[test]
fn thinning_keeps_the_corners_of_a_path() {
    let key = |at: Time, x: f32| Keyframe {
        at,
        transform: Transform {
            x,
            ..Transform::default()
        },
        ease: Ease::Linear,
    };
    // Up for ten frames, then down for ten.
    let keys: Vec<Keyframe> = (0..=20)
        .map(|i| key(i, 0.01 * (10 - (10 - i as i32).abs()) as f32))
        .collect();
    let at: Vec<Time> = thin(&keys).iter().map(|k| k.at).collect();
    assert_eq!(at, [0, 10, 20]);
}
