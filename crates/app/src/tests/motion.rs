use super::*;
use one_core::{SECOND, Transform};

fn job(app: &App, kind: Kind) -> (Analysis, Vec<Keyframe>) {
    let clip = app.editor.project().clips().next().unwrap().clone();
    let keys = vec![Keyframe {
        at: 0,
        transform: Transform {
            x: 0.1,
            ..Transform::default()
        },
        ease: Default::default(),
    }];
    let job = Analysis {
        kind,
        before: clip,
        project: app.editor.snapshot().clone(),
        done: Default::default(),
        inside: Vec::new(),
        work: Default::default(),
    };
    (job, keys)
}

#[test]
fn tracking_keys_are_discarded_if_the_video_under_the_mosaic_changes() {
    let data = crate::tests::support::data_dir("track-stale");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let video = app.editor.project().clips().next().unwrap().id;
    let mut adjustment = None;
    app.editor.edit(|p| adjustment = Some(p.add_adjustment(0, SECOND)));
    let adjustment = adjustment.unwrap();
    let (mut analysis, keys) = job(&app, Kind::Track);
    analysis.before = app.editor.project().clip(adjustment).unwrap().clone();
    app.editor.edit(|p| {
        p.set_look(
            video,
            one_core::Look {
                mosaic: 0.5,
                ..Default::default()
            },
        );
    });
    app.finish_motion(&analysis, Ok(Some(keys)));
    assert!(app.editor.project().clip(adjustment).unwrap().keys.is_empty());
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_result_is_one_undo_step_unless_the_clip_changed_meanwhile() {
    let data = crate::tests::support::data_dir("motion");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let id = app.editor.project().clips().next().unwrap().id;
    let (stale, keys) = job(&app, Kind::Stabilize);
    // Cut while it was analysed.
    app.editor.edit(|p| {
        p.split(SECOND, None);
    });
    app.finish_motion(&stale, Ok(Some(keys.clone())));
    assert!(app.editor.project().clip(id).unwrap().keys.is_empty());
    app.editor.undo();
    let (fresh, _) = job(&app, Kind::Track);
    app.finish_motion(&fresh, Ok(Some(keys)));
    assert_eq!(app.editor.project().clip(id).unwrap().keys.len(), 1);
    app.editor.undo();
    assert!(app.editor.project().clip(id).unwrap().keys.is_empty());
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn an_analysis_waits_while_another_sequence_is_open() {
    let data = crate::tests::support::data_dir("motion-nested");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    let id = app.editor.project().clips().next().unwrap().id;
    let (job, keys) = job(&app, Kind::Stabilize);
    let worker = job.work.worker();
    app.motion = Some(job);
    // A second clip of the same file, nested and opened while the analysis runs.
    let mut sequence = 0;
    app.editor.edit(|p| {
        let added = p.append(media).unwrap();
        let clip = p.group(added).next().unwrap().id;
        sequence = p.nest(&[clip]).unwrap();
    });
    let sequence = app.editor.project().group(sequence).next().unwrap().media;
    assert!(app.editor.open_sequence(sequence));
    worker.finish(Ok(Some(keys)));
    app.motion_done();
    assert!(
        app.motion.is_some(),
        "it is kept until the sequence it belongs to is back"
    );
    assert!(app.editor.close_sequence());
    app.motion_done();
    assert!(app.motion.is_none());
    assert!(!app.editor.project().clip(id).unwrap().keys.is_empty());
    let _ = std::fs::remove_dir_all(data);
}

/// A result waits while another sequence is open, but a sequence that was deleted never comes back. It is
/// dropped with a word about it, instead of leaving a window at 100% that nothing can finish.
#[test]
fn a_result_for_a_sequence_that_was_deleted_is_dropped_with_a_message() {
    let data = crate::tests::support::data_dir("motion-gone");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    let (mut job, keys) = job(&app, Kind::Stabilize);
    let mut sequence = 0;
    app.editor.edit(|p| {
        let added = p.append(media).unwrap();
        let clip = p.group(added).next().unwrap().id;
        sequence = p.nest(&[clip]).unwrap();
    });
    let inside = app.editor.project().group(sequence).next().unwrap().media;
    job.inside = vec![inside];
    let worker = job.work.worker();
    app.motion = Some(job);
    worker.finish(Ok(Some(keys)));
    // The nested clip, and with it the sequence, is deleted while the analysis runs.
    app.editor.edit(|p| {
        p.delete(&[sequence], false);
    });
    app.motion_done();
    assert!(app.motion.is_none(), "it waits for a sequence that is gone");
    let said = app.errors.lock().unwrap().clone().unwrap_or_default();
    assert!(said.contains("없어져"), "said nothing: {said}");
    let _ = std::fs::remove_dir_all(data);
}

/// Opening a sequence and closing it again makes a new copy of the same project. A tracking result still
/// fits it, so it must be judged by what is in the project, not by which copy it is.
#[test]
fn a_tracking_result_survives_opening_and_closing_a_sequence() {
    let data = crate::tests::support::data_dir("track-reopen");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    let mut adjustment = None;
    app.editor.edit(|p| adjustment = Some(p.add_adjustment(0, SECOND)));
    let adjustment = adjustment.unwrap();
    let (mut analysis, keys) = job(&app, Kind::Track);
    analysis.before = app.editor.project().clip(adjustment).unwrap().clone();
    analysis.project = app.editor.snapshot().clone();
    let mut sequence = 0;
    app.editor.edit(|p| {
        let added = p.append(media).unwrap();
        let clip = p.group(added).next().unwrap().id;
        sequence = p.nest(&[clip]).unwrap();
    });
    analysis.project = app.editor.snapshot().clone();
    analysis.before = app.editor.project().clip(adjustment).unwrap().clone();
    let inside = app.editor.project().group(sequence).next().unwrap().media;
    assert!(app.editor.open_sequence(inside));
    assert!(app.editor.close_sequence());
    app.finish_motion(&analysis, Ok(Some(keys)));
    assert_eq!(
        app.editor.project().clip(adjustment).unwrap().keys.len(),
        1,
        "{}",
        app.message
    );
    let _ = std::fs::remove_dir_all(data);
}
