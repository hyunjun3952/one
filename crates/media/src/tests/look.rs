use super::filters::{Shape, box_pass};
use super::*;
use crate::Colour;
use crate::compose::blank;
use one_core::{Key, Mask};

/// A BT.709 limited grey with this luma code.
fn grey(size: (u32, u32), y: u8) -> Arc<Frame> {
    let mut nv12 = blank(size.0, size.1, false).unwrap();
    nv12.data_mut(0).fill(y);
    Arc::new(Frame {
        pts: 0,
        nv12,
        colour: Colour {
            bt709: true,
            full_range: false,
        },
        turn: 0,
        alpha: None,
    })
}

/// Left half dark, right half bright.
fn edge() -> Arc<Frame> {
    let mut frame = grey((64, 32), 40);
    let nv12 = &mut Arc::get_mut(&mut frame).unwrap().nv12;
    let stride = nv12.stride(0);
    for row in nv12.data_mut(0).chunks_mut(stride) {
        row[32..64].fill(200);
    }
    frame
}

fn luma(f: &Frame, x: usize, y: usize) -> u8 {
    f.nv12.data(0)[y * f.nv12.stride(0) + x]
}

fn run(frame: &Arc<Frame>, look: Look) -> Arc<Frame> {
    Grader::default().apply(0, frame, &look).unwrap()
}

#[test]
fn an_untouched_look_costs_nothing() {
    let f = grey((16, 16), 100);
    assert!(Arc::ptr_eq(&run(&f, Look::default()), &f));
}

#[test]
fn exposure_contrast_and_saturation_move_the_values() {
    // Code 71 is a quarter of the way from black to white.
    let f = grey((16, 16), 71);
    let up = run(
        &f,
        Look {
            exposure: 2.2,
            ..Default::default()
        },
    );
    assert!(luma(&up, 5, 5).abs_diff(126) <= 1, "{}", luma(&up, 5, 5));
    let flat = run(
        &f,
        Look {
            contrast: -1.0,
            ..Default::default()
        },
    );
    assert!(luma(&flat, 5, 5).abs_diff(126) <= 1);
    let mut red = grey((16, 16), 63);
    for pair in Arc::get_mut(&mut red).unwrap().nv12.data_mut(1).chunks_mut(2) {
        pair.copy_from_slice(&[102, 240]);
    }
    let bare = run(
        &red,
        Look {
            saturation: -1.0,
            ..Default::default()
        },
    );
    assert_eq!(&bare.nv12.data(1)[..2], [128, 128]);
    let warm = run(
        &f,
        Look {
            temperature: 1.0,
            ..Default::default()
        },
    );
    assert!(warm.nv12.data(1)[0] < 128 && warm.nv12.data(1)[1] > 128);
}

fn cube(size: usize, map: impl Fn(f32) -> f32) -> String {
    let mut text = format!("TITLE \"test\"\n# comment\nLUT_3D_SIZE {size}\n");
    let step = |i: usize| map(i as f32 / (size - 1) as f32);
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                text += &format!("{} {} {}\n", step(r), step(g), step(b));
            }
        }
    }
    text
}

#[test]
fn a_cube_file_is_applied_and_reread_after_it_changes() {
    let path = std::env::temp_dir().join(format!("one-lut-{}.cube", std::process::id()));
    std::fs::write(&path, cube(5, |v| v)).unwrap();
    let f = grey((16, 16), 71);
    let look = Look {
        lut: Some(path.clone()),
        ..Default::default()
    };
    let mut grader = Grader::default();
    let same = grader.apply(0, &f, &look).unwrap();
    assert!(luma(&same, 3, 3).abs_diff(71) <= 1);
    assert!(
        Arc::ptr_eq(&grader.apply(0, &f, &look).unwrap(), &same),
        "not computed twice"
    );

    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, cube(2, |v| 1.0 - v)).unwrap();
    let inverted = grader.apply(0, &f, &look).unwrap();
    assert!(luma(&inverted, 3, 3).abs_diff(180) <= 1, "{}", luma(&inverted, 3, 3));

    std::fs::remove_file(&path).unwrap();
    assert!(grader.apply(0, &f, &look).is_err(), "a missing file is an error");
}

#[test]
fn a_cube_file_says_which_values_its_table_covers() {
    let path = std::env::temp_dir().join(format!("one-lut-range-{}.cube", std::process::id()));
    let graded = |range: &str| {
        std::fs::write(&path, format!("LUT_3D_INPUT_RANGE {range}\n{}", cube(5, |v| v))).unwrap();
        let look = Look {
            lut: Some(path.clone()),
            ..Default::default()
        };
        Grader::default().apply(0, &grey((16, 16), 71), &look)
    };
    // A quarter of the way to white is half of a table that ends at 0.5.
    let brighter = graded("0 0.5").unwrap();
    assert!(luma(&brighter, 3, 3).abs_diff(126) <= 1, "{}", luma(&brighter, 3, 3));
    for wrong in ["0", "0 0.5 1", "0 x", "1 0"] {
        assert!(graded(wrong).is_err(), "{wrong}");
    }
    std::fs::remove_file(&path).unwrap();
}

/// Going through many LUT files keeps only the last used in memory; one let go is read again when it is needed.
#[test]
fn only_the_lut_files_used_last_are_kept() {
    let dir = std::env::temp_dir().join(format!("one-luts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..LUT_FILES + 4).map(|i| dir.join(format!("{i}.cube"))).collect();
    for f in &files {
        std::fs::write(f, cube(2, |v| v)).unwrap();
    }
    let (mut grader, f) = (Grader::default(), grey((16, 16), 71));
    for path in files.iter().chain([&files[0]]) {
        let look = Look {
            lut: Some(path.clone()),
            ..Default::default()
        };
        assert!(luma(&grader.apply(0, &f, &look).unwrap(), 3, 3).abs_diff(71) <= 1);
        assert!(grader.luts.len() <= LUT_FILES);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// What was kept for layers past the last one drawn is let go, the second slot of a filtered adjustment with its
/// layer.
#[test]
fn a_grader_keeps_only_the_layers_asked_for() {
    let (mut grader, f) = (Grader::default(), grey((16, 16), 71));
    let look = Look {
        exposure: 1.0,
        ..Default::default()
    };
    for slot in [0, 1, 2, SECOND_SLOT, SECOND_SLOT + 2] {
        grader.apply(slot, &f, &look).unwrap();
    }
    grader.keep_slots(1);
    let mut kept: Vec<usize> = grader.done.keys().copied().collect();
    kept.sort();
    assert_eq!(kept, [0, SECOND_SLOT]);
    assert_eq!(grader.tables.len(), 2);
}

#[test]
fn a_bad_cube_file_is_refused() {
    let good = cube(2, |v| v);
    for bad in [
        good.replacen("0 0 0", "NaN 0 0", 1),
        good.replacen("0 0 0\n", "", 1),
        good.clone() + "0 0 0\n",
        good.replacen("LUT_3D_SIZE 2", "LUT_3D_SIZE 100000", 1),
        good.replacen("LUT_3D_SIZE 2", "LUT_1D_SIZE 2", 1),
        good.replacen("TITLE \"test\"", "DOMAIN_MIN 1 1 1", 1),
        String::new(),
    ] {
        assert!(Lut::parse(&bad).is_err(), "{bad}");
    }
    assert!(Lut::parse(&good).is_ok());
}

#[test]
fn blur_and_mosaic_stay_inside_their_area_and_sharpen_steepens_edges() {
    let f = edge();
    let blur = run(
        &f,
        Look {
            blur: 1.0,
            ..Default::default()
        },
    );
    assert!((41..200).contains(&luma(&blur, 31, 16)), "{}", luma(&blur, 31, 16));
    assert_eq!(luma(&blur, 2, 16), 40);

    // Only the top half is pixelated: blocks cross the edge there and average it.
    let mosaic = run(
        &f,
        Look {
            mosaic: 1.0,
            area: [31.0 / 64.0, 0.0, 0.0, 0.5],
            ..Default::default()
        },
    );
    assert_eq!(luma(&mosaic, 31, 2), 120);
    assert_eq!(luma(&mosaic, 32, 2), 120);
    // Left of the area and below it nothing changes.
    assert_eq!((luma(&mosaic, 30, 2), luma(&mosaic, 31, 20)), (40, 40));

    let sharp = run(
        &f,
        Look {
            sharpen: 0.5,
            ..Default::default()
        },
    );
    assert!(luma(&sharp, 31, 16) < 40 && luma(&sharp, 32, 16) > 200);
}

#[test]
fn green_screen_is_cut_out_and_other_colours_stay() {
    let mut f = grey((64, 32), 100);
    // Right half the key colour.
    let green = crate::compose::from_rgb(
        [0.0, 177.0 / 255.0, 64.0 / 255.0],
        Colour {
            bt709: true,
            full_range: false,
        },
    );
    {
        let nv12 = &mut Arc::get_mut(&mut f).unwrap().nv12;
        let stride = nv12.stride(1);
        for row in nv12.data_mut(1).chunks_mut(stride) {
            for p in row[32..64].chunks_mut(2) {
                (p[0], p[1]) = (green[1] as u8, green[2] as u8);
            }
        }
    }
    let out = run(
        &f,
        Look {
            key: Some(Key::default()),
            ..Look::default()
        },
    );
    let alpha = out.alpha.as_ref().unwrap();
    assert_eq!((alpha[16 * 64 + 10], alpha[16 * 64 + 50]), (255, 0));
}

#[test]
fn a_mask_shows_its_shape_and_can_be_turned_inside_out() {
    let f = grey((64, 32), 100);
    let alpha = |mask| {
        let look = Look {
            mask: Some(mask),
            ..Look::default()
        };
        let out = run(&f, look);
        let a = out.alpha.as_ref().unwrap();
        [a[16 * 64 + 32], a[64 + 1], a[8 * 64 + 17]]
    };
    let mask = Mask::default();
    assert_eq!(alpha(mask), [255, 0, 255]);
    // The corner of the rectangle is outside the ellipse.
    assert_eq!(alpha(Mask { ellipse: true, ..mask }), [255, 0, 0]);
    assert_eq!(alpha(Mask { invert: true, ..mask }), [0, 255, 0]);
    let soft = alpha(Mask { feather: 0.25, ..mask });
    assert!(soft[2] > 0 && soft[2] < 255, "{soft:?}");
}

#[test]
fn wheels_and_curves_move_their_part_of_the_range() {
    let moved =
        |look: Look| [30u8, 125, 220].map(|y| luma(&run(&grey((8, 8), y), look.clone()), 2, 2) as i32 - y as i32);
    let lift = moved(Look {
        lift: [0.5; 3],
        ..Look::default()
    });
    assert!(lift[0] > lift[2] && lift[0] > 10, "{lift:?}");
    let gain = moved(Look {
        gain: [0.5; 3],
        ..Look::default()
    });
    assert!(gain[2] >= 10 && gain[0] < 10, "{gain:?}");
    let gamma = moved(Look {
        gamma: [0.5; 3],
        ..Look::default()
    });
    assert!(gamma[1] > gamma[0] && gamma[1] > gamma[2], "{gamma:?}");
    let mut curves = [[0.0; 5]; 4];
    curves[0][2] = 0.2;
    let curve = moved(Look {
        curves,
        ..Look::default()
    });
    assert!(curve[1] > 25 && curve[0].abs() < 10 && curve[2].abs() < 10, "{curve:?}");
}

#[test]
fn keying_takes_the_green_cast_off_what_is_kept() {
    // Chroma of the key colour, a mix of it with grey as on the rim of a person, and red.
    let key = Key::default();
    let of = |c: [u8; 3]| {
        let [_, cb, cr] = crate::compose::from_rgb(
            c.map(|v| v as f32 / 255.0),
            Colour {
                bt709: true,
                full_range: false,
            },
        );
        [cb.round() as u8, cr.round() as u8]
    };
    let green = of(key.color);
    let rim = [0, 1].map(|i| (128.0 + (green[i] as f32 - 128.0) * 0.35) as u8);
    let red = of([200, 40, 40]);
    let kept = |chroma: [u8; 2]| {
        let mut f = grey((16, 16), 120);
        let nv12 = &mut Arc::get_mut(&mut f).unwrap().nv12;
        for pair in nv12.data_mut(1).chunks_mut(2) {
            pair.copy_from_slice(&chroma);
        }
        let out = run(
            &f,
            Look {
                key: Some(key),
                ..Look::default()
            },
        );
        [out.nv12.data(1)[0], out.nv12.data(1)[1]]
    };
    let away = |c: [u8; 2]| (c[0] as f32 - 128.0).hypot(c[1] as f32 - 128.0);
    assert!(away(kept(rim)) < away(rim) / 2.0, "{:?} -> {:?}", rim, kept(rim));
    assert_eq!(kept(red), red);
}

/// One colour all over.
fn flat(y: u8, cb: u8, cr: u8) -> Arc<Frame> {
    let mut f = grey((64, 32), y);
    let nv12 = &mut Arc::get_mut(&mut f).unwrap().nv12;
    for pair in nv12.data_mut(1).chunks_mut(2) {
        pair.copy_from_slice(&[cb, cr]);
    }
    f
}

fn chroma(f: &Frame) -> (f32, f32) {
    (f.nv12.data(1)[0] as f32 - 128.0, f.nv12.data(1)[1] as f32 - 128.0)
}

#[test]
fn shadows_and_highlights_move_their_own_end_and_leave_black_and_white() {
    let moved = |look: Look, y: u8| luma(&run(&grey((16, 16), y), look), 5, 5) as i32 - y as i32;
    let shadows = Look {
        shadows: 1.0,
        ..Default::default()
    };
    // Codes 71, 180: a quarter and three quarters of the way up; 16 and 235 are black and white.
    assert!(moved(shadows.clone(), 71) > 2 * moved(shadows.clone(), 180).max(1) + 10);
    assert!(moved(shadows.clone(), 16).abs() <= 1 && moved(shadows, 235).abs() <= 1);
    let highlights = Look {
        highlights: -1.0,
        ..Default::default()
    };
    assert!(moved(highlights.clone(), 180) < 2 * moved(highlights.clone(), 71).min(-1) - 10);
    // The table has a point every four codes, so white may move a little.
    assert!(moved(highlights.clone(), 16).abs() <= 1 && moved(highlights, 235).abs() <= 2);
}

#[test]
fn hue_turns_the_colour_and_vibrance_helps_the_weak_one_more() {
    let red = flat(100, 100, 190);
    let turned = run(
        &red,
        Look {
            hue: 1.0,
            ..Default::default()
        },
    );
    let ((b0, r0), (b1, r1)) = (chroma(&red), chroma(&turned));
    assert!(b0 * b1 + r0 * r1 < 0.0, "half a turn: {:?}", (b1, r1));

    let strength = |c: (f32, f32)| c.0.hypot(c.1);
    let gained = |f: Arc<Frame>| {
        let more = Look {
            vibrance: 1.0,
            ..Default::default()
        };
        strength(chroma(&run(&f, more))) / strength(chroma(&f))
    };
    let (weak, strong) = (gained(flat(120, 120, 140)), gained(flat(100, 100, 200)));
    assert!(weak > strong + 0.2 && strong >= 0.99, "{weak} {strong}");
}

#[test]
fn a_vignette_darkens_the_corners_only() {
    let out = run(
        &flat(150, 100, 160),
        Look {
            vignette: 1.0,
            ..Default::default()
        },
    );
    assert_eq!(luma(&out, 32, 16), 150);
    assert!(luma(&out, 0, 0) < 70, "{}", luma(&out, 0, 0));
    // The colour fades with the light.
    let last = out.nv12.data(1)[0] as f32 - 128.0;
    assert!(last.abs() < 14.0, "{last}");
}

/// The vignette as it was first written, one division and one root a sample: what the quicker one must equal.
fn slow_vignette(picture: &mut frame::Video, full: bool, strength: f32) {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let black = if full { 0.0 } else { 16.0 };
    for (plane, step, width, height, zero) in [(0, 1, w, h, black), (1, 2, w.div_ceil(2), h.div_ceil(2), 128.0)] {
        let stride = picture.stride(plane);
        for (y, line) in picture.data_mut(plane)[..stride * height]
            .chunks_mut(stride)
            .enumerate()
        {
            let dy = y as f32 * 2.0 / (height.max(2) - 1) as f32 - 1.0;
            for (x, sample) in line[..width * step].iter_mut().enumerate() {
                let dx = (x / step) as f32 * 2.0 / (width.max(2) - 1) as f32 - 1.0;
                let u = ((((dx * dx + dy * dy) / 2.0).sqrt() - 0.4) / 0.6).clamp(0.0, 1.0);
                let keep = 1.0 - strength * u * u * (3.0 - 2.0 * u);
                *sample = byte(zero + (*sample as f32 - zero) * keep);
            }
        }
    }
}

#[test]
fn the_quick_vignette_gives_the_bytes_of_the_slow_one() {
    // Odd sizes, a plane one sample wide, both ranges, and strengths from a hint to all.
    for (width, height) in [(64, 32), (37, 23), (2, 2), (1, 9), (130, 7)] {
        for (full, strength) in [(false, 1.0), (true, 0.4), (false, 0.05)] {
            let mut slow = blank(width, height, full).unwrap();
            let (luma_len, chroma_len) = (slow.data(0).len(), slow.data(1).len());
            slow.data_mut(0).copy_from_slice(&noise(luma_len, width * 31 + height));
            slow.data_mut(1)
                .copy_from_slice(&noise(chroma_len, width * 17 + height));
            let mut quick = Pool::copy(&mut None, &slow).unwrap();
            slow_vignette(&mut slow, full, strength);
            vignette(&mut quick, full, strength);
            // The picture only: what lies past the end of a row is padding.
            for (plane, step, across, down) in [
                (0, 1, width as usize, height as usize),
                (1, 2, (width as usize).div_ceil(2), (height as usize).div_ceil(2)),
            ] {
                let (a, b) = (slow.stride(plane), quick.stride(plane));
                for y in 0..down {
                    assert!(
                        slow.data(plane)[y * a..][..across * step] == quick.data(plane)[y * b..][..across * step],
                        "plane {plane}, row {y} of {width}x{height}, full {full}, strength {strength}"
                    );
                }
            }
        }
    }
}

/// The colour pass a pixel at a time, with nothing remembered between pixels: what the quicker one must equal.
fn slow_colour(picture: &mut frame::Video, table: &Baked) {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let (ys, uvs) = (picture.stride(0), picture.stride(1));
    let mut chroma = picture.data(1)[..uvs * h.div_ceil(2)].to_vec();
    for cy in 0..h.div_ceil(2) {
        for cx in 0..w.div_ceil(2) {
            let ((cb, fb), (cr, fr)) = (cell(chroma[cy * uvs + cx * 2]), cell(chroma[cy * uvs + cx * 2 + 1]));
            let corner = |cb: usize, cr: usize| (cr * GRID + cb) * GRID;
            let corners = [
                (corner(cb, cr), (1.0 - fb) * (1.0 - fr)),
                (corner(cb + 1, cr), fb * (1.0 - fr)),
                (corner(cb, cr + 1), (1.0 - fb) * fr),
                (corner(cb + 1, cr + 1), fb * fr),
            ];
            let (mut sum, mut count) = ([0.0f32; 2], 0.0);
            for y in cy * 2..(cy * 2 + 2).min(h) {
                for x in cx * 2..(cx * 2 + 2).min(w) {
                    let (at_y, fy) = cell(picture.data(0)[y * ys + x]);
                    let (mut low, mut slope) = ([0.0f32; 4], [0.0f32; 4]);
                    for (at, weight) in corners {
                        let (a, b) = (table.0[at + at_y], table.0[at + at_y + 1]);
                        for i in 0..4 {
                            low[i] += a[i] * weight;
                            slope[i] += (b[i] - a[i]) * weight;
                        }
                    }
                    let out: [f32; 4] = std::array::from_fn(|i| low[i] + slope[i] * fy);
                    picture.data_mut(0)[y * ys + x] = byte(out[0]);
                    sum = [sum[0] + out[1], sum[1] + out[2]];
                    count += 1.0;
                }
            }
            chroma[cy * uvs + cx * 2] = byte(sum[0] / count);
            chroma[cy * uvs + cx * 2 + 1] = byte(sum[1] / count);
        }
    }
    picture.data_mut(1)[..chroma.len()].copy_from_slice(&chroma);
}

#[test]
fn the_quick_colour_pass_gives_the_bytes_of_the_slow_one() {
    let look = Look {
        exposure: 0.3,
        contrast: 0.2,
        saturation: 0.3,
        shadows: 0.2,
        vibrance: 0.2,
        hue: 0.05,
        ..Default::default()
    };
    for bt709 in [true, false] {
        let table = bake(
            Colour {
                bt709,
                full_range: false,
            },
            &look,
            None,
        );
        // Odd sizes, a width of one pair, and one row; smooth pictures as well as noise.
        for (width, height) in [(64, 32), (37, 23), (2, 2), (1, 9), (130, 7), (5, 1)] {
            for smooth in [false, true] {
                let mut slow = blank(width, height, false).unwrap();
                let (luma_len, chroma_len) = (slow.data(0).len(), slow.data(1).len());
                let (mut luma, mut chroma) = (noise(luma_len, width * 31 + height), noise(chroma_len, width + 5));
                if smooth {
                    luma.iter_mut()
                        .enumerate()
                        .for_each(|(i, v)| *v = 60 + (i / 3 % 120) as u8);
                    chroma
                        .iter_mut()
                        .enumerate()
                        .for_each(|(i, v)| *v = 120 + (i / 8 % 12) as u8);
                }
                slow.data_mut(0).copy_from_slice(&luma);
                slow.data_mut(1).copy_from_slice(&chroma);
                let mut quick = frame::Video::new(Pixel::NV12, width, height);
                colour(&slow, &mut quick, &table, &mut Vec::new());
                slow_colour(&mut slow, &table);
                for (plane, step, across, down) in [
                    (0, 1, width as usize, height as usize),
                    (1, 2, (width as usize).div_ceil(2), (height as usize).div_ceil(2)),
                ] {
                    let (a, b) = (slow.stride(plane), quick.stride(plane));
                    for y in 0..down {
                        assert!(
                            slow.data(plane)[y * a..][..across * step] == quick.data(plane)[y * b..][..across * step],
                            "plane {plane}, row {y} of {width}x{height}, bt709 {bt709}, smooth {smooth}"
                        );
                    }
                }
            }
        }
    }
}

/// Bytes that look like noise, the same every run.
fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

#[test]
fn a_box_pass_is_the_mean_of_the_samples_around_with_the_edges_repeated() {
    // Radii that leave a middle and ones wider than the plane.
    for (width, height, step, radius, area) in [
        (37, 23, 1, 3, [0, 0, 37, 23]),
        (37, 23, 1, 3, [5, 2, 30, 20]),
        (19, 11, 2, 4, [1, 1, 18, 10]),
        (7, 5, 2, 9, [0, 0, 7, 5]),
    ] {
        let s = Shape {
            stride: width * step + 3,
            width,
            height,
            step,
        };
        let [l, t, r, b] = area;
        let from = noise(s.stride * height, 7);
        for vertical in [false, true] {
            let mut to = from.clone();
            box_pass(&from, &mut to, s, area, radius, vertical);
            let mut want = from.clone();
            for y in t..b {
                for x in l..r {
                    for c in 0..step {
                        let sum: u32 = (0..=2 * radius)
                            .map(|i| {
                                let at = |v: usize, size: usize| (v + i).saturating_sub(radius).min(size - 1);
                                let (x, y) = if vertical {
                                    (x, at(y, height))
                                } else {
                                    (at(x, width), y)
                                };
                                from[y * s.stride + x * step + c] as u32
                            })
                            .sum();
                        let length = 2 * radius as u32 + 1;
                        want[y * s.stride + x * step + c] = ((sum + length / 2) / length) as u8;
                    }
                }
            }
            assert!(
                to == want,
                "{width}x{height} step {step} radius {radius} vertical {vertical}"
            );
        }
    }
}

#[test]
fn a_cube_file_with_a_mark_and_a_title_in_another_encoding_is_read() {
    let path = std::env::temp_dir().join(format!("one-lut-bom-{}.cube", std::process::id()));
    let mut bytes = b"\xef\xbb\xbf# \xc7\xd1\n".to_vec();
    bytes.extend(cube(2, |v| v).into_bytes());
    one_core::write_whole(&path, &bytes).unwrap();
    let read = Lut::load(&path);
    std::fs::remove_file(&path).unwrap();
    read.unwrap();
}
