use super::*;

fn steps(history: &mut History, p: &mut Project) -> usize {
    std::iter::from_fn(|| history.undo(p).then_some(())).count()
}

#[test]
fn a_long_video_keeps_fewer_undo_steps_and_a_short_one_keeps_them_all() {
    let mut small = Project::default();
    let id = small.add_media("a".into(), crate::SECOND, None, 1);
    small.append(id);
    let mut large = small.clone();
    large.subtitles = vec![
        crate::Cue {
            start: 0,
            duration: 1,
            text: String::new(),
            words: Vec::new(),
        };
        2000
    ];
    // Media, keyframes and title words take memory too.
    let mut heavy = small.clone();
    heavy.media = vec![heavy.media[0].clone(); 2000];
    let mut keyed = small.clone();
    let key = crate::Keyframe {
        at: 0,
        transform: Default::default(),
        ease: Default::default(),
    };
    keyed
        .tracks
        .iter_mut()
        .flat_map(|t| &mut t.clips)
        .for_each(|c| c.keys = vec![key; 16_000]);
    let mut wordy = small.clone();
    let text = "a".repeat(500 * 2000);
    wordy.add_title(
        crate::SECOND,
        crate::SECOND,
        crate::Title {
            text,
            ..Default::default()
        },
    );
    for (mut p, want) in [(small, 500), (large, 99), (heavy, 99), (keyed, 99), (wordy, 99)] {
        let mut history = History::default();
        for _ in 0..600 {
            history.record(p.clone());
        }
        assert_eq!(steps(&mut history, &mut p), want);
    }
}
