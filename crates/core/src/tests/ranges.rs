use super::*;

#[test]
fn a_gap_is_empty_on_every_unlocked_track_and_holds_no_subtitle() {
    let mut p = Project::default();
    let media = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
    p.append(media);
    p.remove_ranges(&[(0, SECOND)]);
    // Clips at 3..5 s and 7..9 s of what is left.
    for t in [3, 5, 7] {
        p.split(t * SECOND, None);
    }
    for start in [0, 5 * SECOND] {
        let group = p.clips().find(|c| c.start == start).unwrap().group;
        p.delete(group, false);
    }
    assert_eq!(p.gap_at(SECOND), Some((0, 3 * SECOND)));
    assert_eq!(p.gap_at(6 * SECOND), Some((5 * SECOND, 7 * SECOND)));
    assert_eq!(p.gap_at(4 * SECOND), None, "a clip is there");
    assert_eq!(p.gap_at(20 * SECOND), None, "nothing follows");
    p.add_cue(SECOND, SECOND, "안녕");
    let cue = p.subtitles[0].clone();
    assert_eq!(p.gap_at(cue.start), None);
    assert_eq!(p.gap_at(0), Some((0, cue.start)));
}
