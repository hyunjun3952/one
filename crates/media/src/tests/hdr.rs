use super::*;
use ffmpeg_next::color;

/// A 10-bit picture whose every sample differs a little from its neighbours, tagged as an HDR recording is.
fn picture(format: Pixel, pq: bool, full_range: bool) -> frame::Video {
    let (w, h) = (66u32, 34u32);
    let mut f = frame::Video::new(format, w, h);
    for plane in 0..f.planes() {
        let (stride, rows) = (f.stride(plane), f.plane_height(plane) as usize);
        let eight = format == Pixel::YUV420P;
        let bytes = f.plane_width(plane) as usize
            * if eight {
                1
            } else if format == Pixel::P010LE && plane == 1 {
                4
            } else {
                2
            };
        let data = f.data_mut(plane);
        for row in 0..rows {
            for (i, sample) in data[row * stride..][..bytes]
                .chunks_mut(if eight { 1 } else { 2 })
                .enumerate()
            {
                let code = ((row * 37 + i * 11 + plane * 200) % 877 + 64) as u16;
                match format {
                    Pixel::YUV420P => sample[0] = (code >> 2) as u8,
                    Pixel::P010LE => sample.copy_from_slice(&(code << 6).to_le_bytes()),
                    _ => sample.copy_from_slice(&code.to_le_bytes()),
                }
            }
        }
    }
    f.set_color_transfer_characteristic(if pq {
        color::TransferCharacteristic::SMPTE2084
    } else {
        color::TransferCharacteristic::ARIB_STD_B67
    });
    f.set_color_range(if full_range {
        color::Range::JPEG
    } else {
        color::Range::MPEG
    });
    f
}

/// FNV-1a over the bytes of both planes, row by row without the padding.
fn fingerprint(f: &frame::Video) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for plane in 0..2 {
        let (stride, rows) = (f.stride(plane), f.plane_height(plane) as usize);
        let bytes = f.plane_width(plane) as usize * if plane == 1 { 2 } else { 1 };
        for row in 0..rows {
            for &b in &f.data(plane)[row * stride..][..bytes] {
                hash = (hash ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    hash
}

#[test]
fn an_hdr_picture_comes_out_as_tagged_bt709_nv12() {
    for format in [Pixel::P010LE, Pixel::YUV420P10LE, Pixel::YUV420P] {
        let out = to_sdr(&picture(format, true, false), 66).unwrap();
        assert_eq!(out.format(), Pixel::NV12, "{format:?}");
        assert_eq!((out.width(), out.height()), (66, 34));
        assert_eq!(out.color_space(), color::Space::BT709);
        assert_eq!(out.color_primaries(), color::Primaries::BT709);
        assert_eq!(
            out.color_transfer_characteristic(),
            color::TransferCharacteristic::BT709
        );
        assert_eq!(out.color_range(), color::Range::MPEG);
    }
}

#[test]
fn the_signal_and_range_of_the_source_choose_the_table() {
    let mut seen = Vec::new();
    for (pq, full_range) in [(true, false), (true, true), (false, false), (false, true)] {
        seen.push(fingerprint(
            &to_sdr(&picture(Pixel::YUV420P10LE, pq, full_range), 66).unwrap(),
        ));
    }
    for (i, a) in seen.iter().enumerate() {
        assert!(
            seen[i + 1..].iter().all(|b| a != b),
            "four signals, four pictures: {seen:x?}"
        );
    }
}

#[test]
fn a_picture_converted_first_keeps_its_signal() {
    // 8-bit planar is converted to 10-bit before the table: its tags must survive that.
    let kept = to_sdr(&picture(Pixel::YUV420P, true, false), 66).unwrap();
    let other = to_sdr(&picture(Pixel::YUV420P, false, true), 66).unwrap();
    assert_ne!(fingerprint(&kept), fingerprint(&other));
}

#[test]
fn stretched_pixels_and_whole_pictures_are_pinned() {
    // The exact bytes, so that a change in how the planes are written is seen.
    let same = to_sdr(&picture(Pixel::YUV420P10LE, true, false), 66).unwrap();
    let wide = to_sdr(&picture(Pixel::YUV420P10LE, true, false), 88).unwrap();
    assert_eq!(wide.width(), 88);
    assert_eq!(
        (fingerprint(&same), fingerprint(&wide)),
        (17_770_957_254_399_080_656, 10_962_871_087_667_750_001),
        "the bytes of the tables and planes changed"
    );
}

#[test]
fn a_picture_stored_bottom_up_is_read_from_its_top() {
    let mut upside_down = picture(Pixel::YUV420P10LE, true, false);
    let rows: Vec<usize> = (0..3).map(|plane| upside_down.plane_height(plane) as usize).collect();
    // SAFETY: each plane is made to start at its last row and go back, inside the memory it has.
    unsafe {
        let f = &mut *upside_down.as_mut_ptr();
        for ((data, stride), rows) in f.data.iter_mut().zip(&mut f.linesize).zip(rows) {
            *data = data.add((rows - 1) * *stride as usize);
            *stride = -*stride;
        }
    }
    let (out, normal) = (
        to_sdr(&upside_down, 66).unwrap(),
        to_sdr(&picture(Pixel::YUV420P10LE, true, false), 66).unwrap(),
    );
    let row = |f: &frame::Video, y: usize| f.data(0)[y * f.stride(0)..][..66].to_vec();
    assert_eq!((row(&out, 0), row(&out, 33)), (row(&normal, 33), row(&normal, 0)));
}
