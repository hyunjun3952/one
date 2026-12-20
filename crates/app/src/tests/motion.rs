use super::*;
use one_core::{SECOND, Transform};

fn job(app: &App, kind: Kind) -> (Analysis, Vec<Keyframe>) {
    let clip = app.editor.project.clips().next().unwrap().clone();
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
        project: app.editor.snapshot.clone(),
        done: Default::default(),
        work: Default::default(),
    };
    (job, keys)
}

#[test]
fn tracking_keys_are_discarded_if_the_video_under_the_mosaic_changes() {
    let data = crate::tests::support::data_dir("track-stale");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let video = app.editor.project.clips().next().unwrap().id;
    let mut adjustment = None;
    app.editor.edit(|p| adjustment = p.add_adjustment(0, SECOND));
    let adjustment = adjustment.unwrap();
    let (mut analysis, keys) = job(&app, Kind::Track);
    analysis.before = app.editor.project.clip(adjustment).unwrap().clone();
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
    assert!(app.editor.project.clip(adjustment).unwrap().keys.is_empty());
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_result_is_one_undo_step_unless_the_clip_changed_meanwhile() {
    let data = crate::tests::support::data_dir("motion");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    let id = app.editor.project.clips().next().unwrap().id;
    let (stale, keys) = job(&app, Kind::Stabilize);
    // Cut while it was analysed.
    app.editor.edit(|p| {
        p.split(SECOND, None);
    });
    app.finish_motion(&stale, Ok(Some(keys.clone())));
    assert!(app.editor.project.clip(id).unwrap().keys.is_empty());
    app.editor.undo();
    let (fresh, _) = job(&app, Kind::Track);
    app.finish_motion(&fresh, Ok(Some(keys)));
    assert_eq!(app.editor.project.clip(id).unwrap().keys.len(), 1);
    app.editor.undo();
    assert!(app.editor.project.clip(id).unwrap().keys.is_empty());
    let _ = std::fs::remove_dir_all(data);
}
