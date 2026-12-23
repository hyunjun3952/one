use super::*;

fn packet(units: &[&[u8]]) -> Vec<u8> {
    units
        .iter()
        .flat_map(|u| [&[0, 0, 0, u.len() as u8][..], u].concat())
        .collect()
}

#[test]
fn hevc_pictures_go_only_when_nothing_in_a_higher_layer_can_use_them() {
    let hevc = |top| Framing {
        length: Some(4),
        top_layer: Some(top),
    };
    // TRAIL_N (type 0) and TRAIL_R (type 1) in temporal layer 0, then TRAIL_N in layer 1.
    let trail_n0 = packet(&[&[0x00, 0x01, 0xaa]]);
    let trail_r0 = packet(&[&[0x02, 0x01, 0xaa]]);
    let trail_n1 = packet(&[&[0x00, 0x02, 0xaa]]);
    assert!(unreferenced(&trail_n0, hevc(0)));
    assert!(!unreferenced(&trail_r0, hevc(0)));
    assert!(!unreferenced(&trail_n0, hevc(1)), "layer 1 may use a layer 0 picture");
    assert!(unreferenced(&trail_n1, hevc(1)));
    // A parameter set next to the slice does not matter; a packet with no slice is kept.
    assert!(unreferenced(
        &packet(&[&[0x44, 0x01, 0x01], &[0x00, 0x01, 0xaa]]),
        hevc(0)
    ));
    assert!(!unreferenced(&packet(&[&[0x44, 0x01, 0x01]]), hevc(0)));
}

#[test]
fn h264_pictures_go_only_when_every_slice_says_nothing_uses_it() {
    let [length, codes] = [Some(4), None].map(|length| Framing {
        length,
        top_layer: None,
    });
    // Slices of type 1 with nal_ref_idc 0 and 2, and an access unit delimiter.
    let (free, used, delimiter): (&[u8], &[u8], &[u8]) = (&[0x01, 0xaa], &[0x41, 0xaa], &[0x09, 0x10]);
    let coded = |units: &[&[u8]]| {
        units
            .iter()
            .flat_map(|u| [&[0, 0, 0, 1][..], u].concat())
            .collect::<Vec<u8>>()
    };
    for (units, goes) in [
        (&[delimiter, free][..], true),
        (&[free, free], true),
        (&[free, used], false),
        (&[used], false),
        (&[delimiter], false),
    ] {
        assert_eq!(unreferenced(&packet(units), length), goes, "{units:?} with lengths");
        assert_eq!(unreferenced(&coded(units), codes), goes, "{units:?} with start codes");
    }
    // Cut off in the middle of a unit: what is missing may be used, so it stays.
    let whole = packet(&[free, free]);
    assert!(!unreferenced(&whole[..whole.len() - 1], length));
}
