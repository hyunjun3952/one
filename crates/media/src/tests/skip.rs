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
