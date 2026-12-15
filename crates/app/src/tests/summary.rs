use super::*;

#[test]
fn an_empty_project_summary_says_only_what_it_will_be_made_at() {
    let names: Vec<_> = summary(&Project::default()).iter().map(|l| l.0).collect();
    assert_eq!(names, ["해상도", "프레임"]);
    let mut p = Project::default();
    p.add_media("a.mp4".into(), SECOND, None, 1);
    assert_eq!(summary(&p)[5], ("미디어", "1개".into()));
}

#[test]
fn length_reads_as_it_does_on_the_media_card() {
    let mut p = Project::default();
    let media = p.add_media("a.mkv".into(), 3725 * SECOND, None, 1);
    p.append(media);
    assert_eq!(summary(&p)[2], ("길이", "62:05".to_owned()));
}
