use super::*;
use crate::{Colour, Grader, Item};
use one_core::{Blend, Look, Mask, Transform};
use std::sync::Arc;

/// What HD video is tagged with.
const BT709: Colour = Colour {
    bt709: true,
    full_range: false,
};

fn flat(size: (u32, u32), y: u8, bt709: bool) -> Frame {
    let mut nv12 = blank(size.0, size.1, false).unwrap();
    nv12.data_mut(0).fill(y);
    Frame {
        pts: 0,
        nv12,
        colour: Colour {
            bt709,
            full_range: false,
        },
        turn: 0,
        alpha: None,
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
    let mut canvas = Canvas::new((64, 32), BT709);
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
    let mut canvas = Canvas::new((64, 32), BT709);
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
    let mut canvas = Canvas::new(
        (16, 16),
        Colour {
            bt709: false,
            full_range: false,
        },
    );
    let out = canvas.compose(&[(&red, Transform::default(), 1.0)]).unwrap();
    // The same red in BT.601 is Y 81, Cb 90, Cr 240.
    let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
    assert!(near(luma_at(&out, 8, 8), 81), "{}", luma_at(&out, 8, 8));
    assert!(near(out.data(1)[0], 90) && near(out.data(1)[1], 240));
    let rgb = rgb(
        &out,
        Colour {
            bt709: false,
            full_range: false,
        },
    );
    assert!(rgb[0] >= 253 && rgb[1] <= 2 && rgb[2] <= 2, "{:?}", &rgb[..3]);
}

#[test]
fn opacity_blends_with_what_is_below() {
    let below = flat((64, 32), 50, true);
    let above = flat((64, 32), 200, true);
    let mut canvas = Canvas::new((64, 32), BT709);
    let full = Transform::default();
    let out = canvas.compose(&[(&below, full, 1.0), (&above, full, 0.5)]).unwrap();
    assert_eq!(luma_at(&out, 10, 10), 125);
    // Fading in over nothing starts from black.
    let out = canvas.compose(&[(&above, full, 0.0)]).unwrap();
    assert_eq!(luma_at(&out, 10, 10), 16);
}

fn picture(frame: Frame, opacity: f32, blend: Blend) -> Item {
    Item::Picture {
        frame: Arc::new(frame),
        transform: Transform::default(),
        opacity,
        blend,
    }
}

fn composed(items: &[Item], transparent: bool) -> (frame::Video, Option<Vec<u8>>) {
    let mut canvas = Canvas::new((64, 32), BT709);
    canvas
        .compose_items(items, &mut Grader::default(), transparent)
        .unwrap()
}

/// White, with the right half see-through.
fn half_clear() -> Frame {
    let mut f = flat((64, 32), 235, true);
    f.alpha = Some(Arc::new(
        (0..64 * 32).map(|i| if i % 64 < 32 { 255 } else { 0 }).collect(),
    ));
    f
}

#[test]
fn a_see_through_pixel_shows_what_is_below() {
    let below = picture(flat((64, 32), 40, true), 1.0, Blend::Normal);
    let (out, _) = composed(&[below, picture(half_clear(), 1.0, Blend::Normal)], false);
    assert_eq!((luma_at(&out, 10, 10), luma_at(&out, 50, 10)), (235, 40));
}

#[test]
fn a_transparent_canvas_keeps_colour_and_coverage_apart() {
    let (out, cover) = composed(&[picture(half_clear(), 0.5, Blend::Normal)], true);
    let cover = cover.unwrap();
    assert!((cover[10 * 64 + 10] as i32 - 128).abs() <= 1 && cover[10 * 64 + 50] == 0);
    // The colour is that of the picture, not darkened by being half over black.
    assert!((luma_at(&out, 10, 10) as i32 - 235).abs() <= 2);
}

#[test]
fn blend_modes_mix_with_the_picture_below() {
    // 16 is black and 235 white: halves of the way are 125 and 126.
    let run = |top, blend| {
        let below = picture(flat((64, 32), 126, true), 1.0, Blend::Normal);
        let (out, _) = composed(&[below, picture(flat((64, 32), top, true), 1.0, blend)], false);
        luma_at(&out, 10, 10) as i32
    };
    for (top, blend, want) in [
        (16, Blend::Multiply, 16),
        (235, Blend::Multiply, 126),
        (16, Blend::Screen, 126),
        (235, Blend::Screen, 235),
        (16, Blend::Add, 126),
        (235, Blend::Add, 235),
        (126, Blend::Overlay, 126),
    ] {
        let got = run(top, blend);
        assert!((got - want).abs() <= 2, "{blend:?} {top}: {got}");
    }
}

#[test]
fn an_adjustment_changes_everything_below_it_but_not_above() {
    let look = Look {
        exposure: 1.0,
        mask: Some(Mask {
            area: [0.0, 0.0, 0.5, 0.0],
            ..Mask::default()
        }),
        ..Look::default()
    };
    let adjust = Item::Adjust {
        look: Box::new(look),
        opacity: 1.0,
        angle: 0.0,
        slot: 1,
    };
    let below = picture(flat((64, 32), 80, true), 1.0, Blend::Normal);
    // A picture above the adjustment, inside the masked half.
    let above = Item::Picture {
        frame: Arc::new(flat((64, 32), 80, true)),
        transform: Transform {
            x: -0.25,
            scale: 0.25,
            ..Default::default()
        },
        opacity: 1.0,
        blend: Blend::Normal,
    };
    let (out, _) = composed(&[below, adjust, above], false);
    assert_eq!(luma_at(&out, 16, 16), 80, "above the adjustment");
    assert!(luma_at(&out, 10, 10) > 95, "{}", luma_at(&out, 10, 10));
    assert_eq!(luma_at(&out, 50, 10), 80, "outside the mask");
}

#[test]
fn a_turned_area_hides_what_it_lies_on_and_no_more() {
    // A wide strip in the middle, turned a quarter: it stands upright.
    let adjust = |angle: f32| Item::Adjust {
        look: Box::new(Look {
            mosaic: 1.0,
            area: [8.0 / 64.0, 14.0 / 32.0, 8.0 / 64.0, 14.0 / 32.0],
            ..Look::default()
        }),
        opacity: 1.0,
        angle,
        slot: 1,
    };
    let seen = noise((64, 32), 7, false);
    let original = seen.nv12;
    let draw = |angle| {
        let below = Item::Picture {
            frame: Arc::new(Frame {
                nv12: original.clone(),
                colour: BT709,
                ..noise((64, 32), 7, false)
            }),
            transform: Transform::default(),
            opacity: 1.0,
            blend: Blend::Normal,
        };
        composed(&[below, adjust(angle)], false).0
    };
    let changed = |out: &frame::Video, x: usize, y: usize| luma_at(out, x, y) != luma_at(&original, x, y);
    let hidden = |out: &frame::Video, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
        let all = ys.flat_map(|y| xs.clone().map(move |x| (x, y)));
        all.filter(|&(x, y)| changed(out, x, y)).count()
    };
    let flat_out = draw(0.0);
    assert!(hidden(&flat_out, 10..24, 14..18) > 40);
    let upright = draw(std::f32::consts::FRAC_PI_2);
    assert!(hidden(&upright, 30..34, 4..12) > 20, "above the middle");
    assert_eq!(hidden(&upright, 10..24, 14..18), 0, "where the strip lay");
}

/// Lying exactly on the canvas takes a shortcut: it must draw what the sampling does.
#[test]
fn a_see_through_picture_over_the_whole_canvas_is_drawn_like_a_moved_one() {
    let mut f = flat((64, 32), 200, true);
    f.alpha = Some(Arc::new((0..64 * 32).map(|i| (i % 64 * 4) as u8).collect()));
    let below = || picture(flat((64, 32), 40, true), 1.0, Blend::Normal);
    let (quick, _) = composed(&[below(), picture(f, 0.8, Blend::Normal)], false);
    for x in [0, 1, 20, 63] {
        let weight = (x * 4) as f32 / 255.0 * 0.8;
        let want = (40.0 + 160.0 * weight).round() as i32;
        assert!((luma_at(&quick, x, 5) as i32 - want).abs() <= 1, "{x}");
    }
}

/// Every value differs from its neighbours, so that a sample read from the wrong place shows.
fn noise(size: (u32, u32), seed: u32, full_range: bool) -> Frame {
    // Rows as far apart as when the fingerprints were taken: the bytes between them take from the noise too.
    let mut nv12 = frame::Video::new(Pixel::NV12, size.0, size.1);
    let mut state = seed;
    for plane in 0..2 {
        for byte in nv12.data_mut(plane) {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (state >> 24) as u8;
        }
    }
    Frame {
        pts: 0,
        nv12,
        colour: Colour {
            bt709: true,
            full_range,
        },
        turn: 0,
        alpha: None,
    }
}

/// FNV-1a over the pixels, without the padding at the end of each row.
fn fingerprint(f: &frame::Video) -> u64 {
    let (w, h) = (f.width() as usize, f.height() as usize);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for (plane, rows) in [(0, h), (1, h / 2)] {
        for row in f.data(plane).chunks(f.stride(plane)).take(rows) {
            for &b in &row[..w] {
                hash = (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    hash
}

/// The expected numbers are those of the straightforward per-pixel code. A faster one must give the same
/// picture, to the bit.
#[test]
fn blending_gives_the_same_pixels_however_it_is_done() {
    let moved = Transform {
        x: 0.1,
        scale: 0.7,
        rotate: 10.0,
        ..Default::default()
    };
    let mut got = Vec::new();
    for full_range in [false, true] {
        // 70 wide: not a whole number of any block the code may work in.
        let below = Arc::new(noise((70, 32), 1, full_range));
        let mut above = noise((70, 32), 2, full_range);
        let clear = noise((70, 32), 3, full_range).nv12.data(0).to_vec();
        let stride = above.nv12.stride(0);
        let rows = clear.chunks(stride).take(32).flat_map(|r| &r[..70]);
        above.alpha = Some(Arc::new(rows.copied().collect()));
        let opaque = Arc::new(noise((70, 32), 2, full_range));
        let above = Arc::new(above);
        for blend in [Blend::Multiply, Blend::Screen, Blend::Overlay, Blend::Add] {
            for (frame, transform, opacity) in [
                (&opaque, Transform::default(), 1.0),
                (&above, Transform::default(), 0.6),
                (&above, moved, 0.6),
            ] {
                let items = [
                    Item::Picture {
                        frame: below.clone(),
                        transform: Transform::default(),
                        opacity: 1.0,
                        blend: Blend::Normal,
                    },
                    Item::Picture {
                        frame: frame.clone(),
                        transform,
                        opacity,
                        blend,
                    },
                ];
                let mut canvas = Canvas::new(
                    (70, 32),
                    Colour {
                        bt709: true,
                        full_range,
                    },
                );
                let (out, _) = canvas.compose_items(&items, &mut Grader::default(), false).unwrap();
                got.push(fingerprint(&out));
            }
        }
    }
    let want: [u64; 24] = [
        13979486920144816564,
        9570152834396937651,
        14984813831214491942,
        5356729918220479484,
        17386597330533468168,
        6187985500608388284,
        7188583499085732954,
        8224747316235309515,
        17823870056623537212,
        4666795147978537211,
        13461639986073991636,
        12619662146617118343,
        5605697191993738299,
        548488639164331278,
        1093489828337357986,
        16982672020561749757,
        1195063069608380270,
        3141476312233730984,
        11282639539169241835,
        3022449767982701820,
        1345172604501089627,
        3867363219863609351,
        1839468326979444178,
        15491721957641136575,
    ];
    assert_eq!(got, want);
}

/// Scaling runs on all cores; the picture must be the one a single thread makes.
#[test]
fn a_scaled_picture_is_what_one_thread_would_make() {
    crate::init().unwrap();
    for full_range in [false, true] {
        for draft in [false, true] {
            let mut source = noise((1280, 720), 4, full_range);
            // Tagged as a decoded picture is.
            source.nv12.set_color_space(ffmpeg_next::color::Space::BT709);
            source.nv12.set_color_range(if full_range {
                ffmpeg_next::color::Range::JPEG
            } else {
                ffmpeg_next::color::Range::MPEG
            });
            // SAFETY: the frame is ours.
            unsafe {
                (*source.nv12.as_mut_ptr()).chroma_location = ffmpeg_next::ffi::AVChromaLocation::AVCHROMA_LOC_LEFT;
            };
            let mut canvas = Canvas::new(
                (640, 360),
                Colour {
                    bt709: true,
                    full_range,
                },
            );
            canvas.draft = draft;
            let out = canvas.compose(&[(&source, Transform::default(), 1.0)]).unwrap();
            let filter = if draft {
                software::scaling::Flags::BILINEAR
            } else {
                software::scaling::Flags::BICUBIC
            };
            let mut one =
                software::scaling::Context::get(Pixel::NV12, 1280, 720, Pixel::NV12, 640, 360, filter).unwrap();
            let mut want = frame::Video::empty();
            one.run(&source.nv12, &mut want).unwrap();
            assert_eq!(
                fingerprint(&out),
                fingerprint(&want),
                "full range {full_range}, draft {draft}"
            );
        }
    }
}

/// A turned blur or mosaic area works the filter out in the box around it. The mask of the adjustment still
/// says where the look applies at all, as it does without a turn.
#[test]
fn a_turned_area_still_obeys_the_mask_of_the_adjustment() {
    let look = Look {
        exposure: 1.0,
        // Only the left half is the adjustment's.
        mask: Some(Mask {
            area: [0.0, 0.0, 0.5, 0.0],
            ..Mask::default()
        }),
        mosaic: 1.0,
        area: [8.0 / 64.0, 14.0 / 32.0, 8.0 / 64.0, 14.0 / 32.0],
        ..Look::default()
    };
    let adjust = Item::Adjust {
        look: Box::new(look),
        opacity: 1.0,
        angle: std::f32::consts::FRAC_PI_2,
        slot: 1,
    };
    let below = picture(flat((64, 32), 80, true), 1.0, Blend::Normal);
    let (out, _) = composed(&[below, adjust], false);
    assert!(luma_at(&out, 10, 10) > 95, "inside the mask: {}", luma_at(&out, 10, 10));
    assert_eq!(luma_at(&out, 50, 10), 80, "outside the mask");
}

#[test]
fn a_nested_picture_is_fitted_like_one_that_is_not() {
    // Larger, smaller and of another shape than the canvas.
    for size in [(128, 64), (32, 16), (48, 48)] {
        let item = || [picture(noise(size, 5, false), 1.0, Blend::Normal)];
        let ((plain, _), (nested, cover)) = (composed(&item(), false), composed(&item(), true));
        assert_eq!(fingerprint(&plain), fingerprint(&nested), "{size:?}");
        let (x, y, w, h) = crate::fit(size, (64, 32));
        for (i, a) in cover.unwrap().into_iter().enumerate() {
            let (px, py) = (i as u32 % 64, i as u32 / 64);
            let inside = (x..x + w).contains(&px) && (y..y + h).contains(&py);
            assert_eq!(a, if inside { 255 } else { 0 }, "{size:?} at {px}, {py}");
        }
    }
}

#[test]
fn drawing_on_a_composed_picture_leaves_the_layer_it_came_from_alone() {
    let source = Arc::new(noise((64, 32), 3, false));
    let before = fingerprint(&source.nv12);
    let mut canvas = Canvas::new((64, 32), BT709);
    let mut out = canvas.compose(&[(&source, Transform::default(), 1.0)]).unwrap();
    assert_eq!(fingerprint(&out), before);
    let white = Bitmap {
        x: 0,
        y: 0,
        width: 64,
        height: 32,
        rgba: vec![255; 64 * 32 * 4],
    };
    canvas.overlay(&mut out, &white).unwrap();
    assert_eq!(luma_at(&out, 9, 9), 235);
    let over = flat((64, 32), 90, true);
    let t = Transform::default();
    canvas.compose(&[(&source, t, 1.0), (&over, t, 0.5)]).unwrap();
    assert_eq!(fingerprint(&source.nv12), before);
}

/// A picture moved without a turn reads the same columns in every row. It must draw what working out the place of every
/// pixel does.
#[test]
fn a_moved_or_turned_picture_is_what_sampling_every_pixel_gives() {
    let source = noise((70, 38), 7, false);
    let clear = noise((70, 38), 8, false);
    for (scale, x, crop, opacity, rotate, turn, see_through) in [
        (0.6, 0.13, [0.0; 4], 1.0, 0.0, 0, false),
        (1.7, -0.2, [0.1, 0.6, 0.0, 0.05], 0.4, 0.0, 0, false),
        // Past the edges on both sides, and off the canvas altogether.
        (3.0, 0.9, [0.0; 4], 1.0, 0.0, 0, false),
        (0.5, 2.0, [0.0; 4], 1.0, 0.0, 0, false),
        // At an angle, stored on its side, and with clear parts.
        (0.8, 0.1, [0.0; 4], 1.0, 17.0, 0, false),
        (2.5, 0.0, [0.1, 0.0, 0.2, 0.0], 0.3, -140.0, 1, false),
        (1.0, 0.0, [0.0; 4], 1.0, 0.0, 3, false),
        (0.9, 0.05, [0.0; 4], 0.7, 45.0, 2, true),
    ] {
        let t = Transform {
            x,
            y: x / 3.0,
            scale,
            crop,
            rotate,
        };
        let p = place((70, 38), turn, (64, 32), &t);
        let sines = p.angle.sin_cos();
        let alpha = see_through.then(|| Plane {
            data: clear.nv12.data(0),
            stride: clear.nv12.stride(0),
            width: 70,
            height: 38,
            step: 1,
        });
        for (index, step) in [(0, 1), (1, 2)] {
            let plane = Plane {
                data: source.nv12.data(index),
                stride: source.nv12.stride(index),
                width: 70 / step,
                height: 38 / step,
                step,
            };
            let (w, h) = (64 / step, 32 / step);
            let mut quick = vec![50; 64 * h];
            let mut want = quick.clone();
            draw_plane(&mut quick, 64, (w, h), step, &plane, &p, opacity, alpha.as_ref());
            for (i, out) in want.iter_mut().enumerate() {
                let at = |i: usize| (i as f32 + 0.5) * step as f32;
                if let Some(uv) = p.sample(at(i % 64 / step), at(i / 64), sines) {
                    let shown = alpha
                        .as_ref()
                        .map_or(opacity, |a| opacity * a.sample(uv, 0) as f32 / 255.0);
                    let new = plane.sample(uv, i % step) as f32;
                    *out = byte(50.0 + (new - 50.0) * shown);
                }
            }
            assert!(quick == want, "plane {index}, scale {scale}, rotated {rotate}");
        }
    }
}
