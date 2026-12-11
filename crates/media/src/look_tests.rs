use super::*;
use crate::compose::blank;

/// A BT.709 limited grey with this luma code.
fn grey(size: (u32, u32), y: u8) -> Arc<Frame> {
    let mut nv12 = blank(size.0, size.1, false);
    nv12.data_mut(0).fill(y);
    Arc::new(Frame {
        pts: 0,
        nv12,
        bt709: true,
        full_range: false,
        turn: 0,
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
