use super::*;
use crate::SECOND;

#[test]
fn a_marker_takes_a_colour_and_a_one_line_note() {
    let mut p = Project::default();
    p.toggle_marker(5 * SECOND);
    // Spaces are kept as typed, or one could never be typed at all; the field trims when it is left.
    p.set_marker(5 * SECOND, MarkerColor::Red, "인트로 ");
    assert_eq!(p.markers[0].note, "인트로 ");
    p.set_marker(5 * SECOND, MarkerColor::Red, "  인트로\n끝  ");
    assert_eq!(p.markers[0].note, "  인트로 끝  ");
    p.set_marker(5 * SECOND, MarkerColor::Red, "  인트로\n끝  ".trim());
    assert_eq!(p.markers[0].note, "인트로 끝");
    assert_eq!(p.markers[0].color, MarkerColor::Red);
    // Nothing there: nothing is made.
    p.set_marker(9 * SECOND, MarkerColor::Blue, "x");
    assert_eq!(p.markers.len(), 1);
    p.set_marker(5 * SECOND, MarkerColor::Red, &"가".repeat(500));
    assert_eq!(p.markers[0].note.chars().count(), NOTE_LIMIT);
}

#[test]
fn a_plain_marker_is_still_a_number_in_the_file_and_old_files_open() {
    let mut p = Project::default();
    p.toggle_marker(SECOND);
    p.toggle_marker(2 * SECOND);
    p.set_marker(2 * SECOND, MarkerColor::Green, "a");
    let json = serde_json::to_value(&p.markers).unwrap();
    assert_eq!(json[0], serde_json::json!(SECOND));
    assert_eq!(json[1]["note"], "a");
    let back: Vec<Marker> = serde_json::from_value(json).unwrap();
    assert_eq!(back, *p.markers);
    let old: Vec<Marker> = serde_json::from_str("[705600000, 1411200000]").unwrap();
    assert_eq!(old, [Marker::new(SECOND), Marker::new(2 * SECOND)]);
}

/// A change of speed can leave a marker between two frames.
#[test]
fn the_marker_key_removes_a_marker_that_stands_between_frames() {
    let mut p = crate::Project::default();
    p.toggle_marker(crate::SECOND);
    let off = p.markers[0].at + p.rate.frame_time(1) / 3;
    p.markers[0].at = off;
    p.toggle_marker(crate::SECOND);
    assert!(p.markers.is_empty(), "{:?}", p.markers);
}
