use super::*;
use crate::SECOND;

#[test]
fn a_marker_takes_a_colour_and_a_one_line_note() {
    let mut p = Project::default();
    p.toggle_marker(5 * SECOND);
    p.set_marker(5 * SECOND, MarkerColor::Red, "  인트로\n끝  ");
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
    assert_eq!(back, p.markers);
    let old: Vec<Marker> = serde_json::from_str("[705600000, 1411200000]").unwrap();
    assert_eq!(old, [SECOND, 2 * SECOND]);
}
