use super::*;
use one_core::{Matte, SECOND};

/// Mattes to settle that have no file: settling keeps them as they are.
fn found(matte: Matte) -> one_media::Found {
    one_media::Found::new(matte, None)
}

#[test]
fn cancelling_does_not_wait_for_work_that_hangs() {
    assert_eq!(unless_cancelled(|| 7, &|| false), Some(7));
    let began = std::time::Instant::now();
    let hung = || std::thread::sleep(Duration::from_secs(30));
    assert!(unless_cancelled(hung, &|| true).is_none());
    assert!(began.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_search_ends_with_its_project_and_its_result_stays_with_its_file() {
    let data = crate::tests::support::data_dir("matte-stale");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    let job = Removing {
        media,
        path: "a.mp4".into(),
        stage: Default::default(),
        inside: Vec::new(),
        work: Default::default(),
    };
    let worker = job.work.worker();
    app.matting = Some(job);
    app.replace(crate::editor::Editor::new(Default::default(), data.join("b.one.json")));
    assert!(app.matting.is_none() && worker.cancelled());
    // The same id is another file here.
    app.editor.edit(|p| {
        p.add_media("b.mp4".into(), 4 * SECOND, None, 1);
    });
    app.finish_matte(media, "a.mp4".as_ref(), Ok(Some(found(Matte::default()))));
    assert!(app.editor.project().media[0].matte.is_none());
    let _ = std::fs::remove_dir_all(data);
}

/// A job cancelled after its last check still finishes with mattes: nobody takes them, so their new file goes and
/// the earlier one is not replaced.
#[test]
fn mattes_of_a_cancelled_search_are_thrown_away_with_their_file() {
    let data = crate::tests::support::data_dir("matte-cancelled");
    std::fs::create_dir_all(&data).unwrap();
    let (earlier, fresh) = (data.join("a-1.zip"), data.join("a-2.zip"));
    std::fs::write(&earlier, b"earlier").unwrap();
    std::fs::write(&fresh, b"fresh").unwrap();
    let job: Job<Outcome> = Job::default();
    let worker = job.worker();
    drop(job);
    let matte = Matte {
        path: fresh.clone(),
        ..Matte::default()
    };
    worker.finish(Ok(Some(one_media::Found::new(matte, Some(earlier.clone())))));
    drop(worker);
    assert_eq!(std::fs::read(&earlier).unwrap(), b"earlier");
    assert!(!fresh.exists());
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn the_search_window_shows_its_stage_and_can_be_cancelled_or_finish() {
    let data = crate::tests::support::data_dir("matte-window");
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        p.add_media("a.mp4".into(), 4 * SECOND, None, 1);
    });
    let media = app.editor.project().media[0].id;
    let running = || Removing {
        media,
        path: "a.mp4".into(),
        stage: Default::default(),
        inside: Vec::new(),
        work: Default::default(),
    };
    let mut probe = crate::tests::probe::Probe::default();
    let job = running();
    let (worker, stage) = (job.work.worker(), job.stage.clone());
    app.matting = Some(job);
    assert!(probe.shows("준비 중", |ui| app.matting_ui(ui.ctx())));
    *stage.lock().unwrap() = ("사람 찾는 중".to_owned(), 500);
    assert!(probe.shows("50%", |ui| app.matting_ui(ui.ctx())));
    probe.click("취소", |ui| app.matting_ui(ui.ctx()));
    assert!(app.matting.is_none() && worker.cancelled());
    let job = running();
    job.work.worker().finish(Ok(Some(found(Matte::default()))));
    app.matting = Some(job);
    probe.words(|ui| app.matting_ui(ui.ctx()));
    assert!(app.matting.is_none());
    assert_eq!(app.editor.project().media[0].matte, Some(Matte::default()));
    assert_eq!(app.message, "배경 제거 완료");
}

#[test]
fn the_background_switch_is_offered_for_video_and_says_what_is_not_searched_yet() {
    let data = crate::tests::support::data_dir("matte-switch");
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let video = one_core::VideoInfo {
            width: 640,
            height: 360,
            rate: one_core::Rate { num: 30, den: 1 },
        };
        let m = p.add_media("a.mp4".into(), 4 * SECOND, Some(video), 0);
        p.append(m);
    });
    let clip = app.editor.project().clips().next().unwrap().id;
    let mut look = Look::default();
    let mut probe = crate::tests::probe::Probe::default();
    if !one_media::MATTING {
        // Not offered without the model, but a switch another build turned on can be turned off.
        assert!(!probe.shows("배경", |ui| app.matte_controls(ui, &mut Vec::new(), &mut look, clip)));
        look.matte = true;
        assert!(probe.shows("지원하지 않습니다", |ui| {
            app.matte_controls(ui, &mut Vec::new(), &mut look, clip);
        }));
        return;
    }
    assert!(probe.shows("26 MB", |ui| app.matte_controls(ui, &mut Vec::new(), &mut look, clip)));
    look.matte = true;
    assert!(probe.shows("사람 찾기", |ui| {
        app.matte_controls(ui, &mut Vec::new(), &mut look, clip);
    }));
    assert!(!probe.shows("배경", |ui| app.matte_controls(ui, &mut Vec::new(), &mut look, 999)));
    // Only drawing the switch starts no search.
    assert!(app.matting.is_none());
}

#[test]
fn found_mattes_are_one_undo_step_and_a_failure_changes_nothing() {
    let data = crate::tests::support::data_dir("matte-app");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    app.finish_matte(media, "a.mp4".as_ref(), Err("모델 없음".to_owned()));
    assert!(app.editor.project().media[0].matte.is_none());
    let matte = Matte {
        path: "m.zip".into(),
        ..Matte::default()
    }
    .with((0, 4 * SECOND));
    app.finish_matte(media, "a.mp4".as_ref(), Ok(Some(found(matte.clone()))));
    assert_eq!(app.editor.project().media[0].matte, Some(matte));
    app.editor.undo();
    assert!(app.editor.project().media[0].matte.is_none());
    let _ = std::fs::remove_dir_all(data);
}

/// What a build with the model found can be turned off and on again by any build, also one without the model,
/// and is kept so in the file.
#[test]
fn a_found_background_is_turned_off_and_on_again_and_kept() {
    let data = crate::tests::support::data_dir("matte-again");
    let mut app = App::new(&egui::Context::default(), data.clone());
    let mut clip = 0;
    app.editor.edit(|p| {
        let video = one_core::VideoInfo {
            width: 640,
            height: 360,
            rate: one_core::Rate { num: 30, den: 1 },
        };
        let m = p.add_media("a.mp4".into(), 4 * SECOND, Some(video), 0);
        p.append(m);
        clip = p.clips().next().unwrap().id;
        let matte = Matte {
            path: "m.zip".into(),
            ..Matte::default()
        };
        p.set_matte(m, matte.with((0, 4 * SECOND)));
        let look = Look {
            matte: true,
            ..Look::default()
        };
        p.set_look(clip, look);
    });
    let label = "배경 제거";
    for on in [false, true] {
        let mut look = app.editor.project().clip(clip).unwrap().look.clone();
        let mut probe = crate::tests::probe::Probe::default();
        probe.click(label, |ui| app.matte_controls(ui, &mut Vec::new(), &mut look, clip));
        assert_eq!(look.matte, on);
        app.editor.edit(|p| p.set_look(clip, look.into_inner()));
        app.editor.save_now(&app.data).unwrap();
        let saved = one_core::load(&app.editor.path).unwrap();
        let c = saved.clips().find(|c| c.id == clip).unwrap();
        assert_eq!(c.look.matte, on);
        assert!(saved.matte_analysed(clip), "what was found stays");
        // Nothing is looked for again: it was all found.
        assert!(app.matting.is_none());
    }
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_matte_waits_while_another_sequence_is_open() {
    let data = crate::tests::support::data_dir("matte-nested");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    // A second clip of the same file, nested, so the file stays in the project around it.
    let mut sequence = 0;
    app.editor.edit(|p| {
        let added = p.append(media).unwrap();
        let clip = p.group(added).next().unwrap().id;
        sequence = p.nest(&[clip]).unwrap();
    });
    let sequence = app.editor.project().group(sequence).next().unwrap().media;
    let job = Removing {
        media,
        path: "a.mp4".into(),
        stage: Default::default(),
        inside: app.editor.open_chain(),
        work: Default::default(),
    };
    let worker = job.work.worker();
    app.matting = Some(job);
    assert!(app.editor.open_sequence(sequence));
    worker.finish(Ok(Some(found(Matte::default()))));
    app.matting_done();
    assert!(
        app.matting.is_some(),
        "it is kept until the sequence it belongs to is back"
    );
    assert!(app.editor.close_sequence());
    app.matting_done();
    assert!(app.matting.is_none());
    assert!(app.editor.project().media(media).unwrap().matte.is_some());
    let _ = std::fs::remove_dir_all(data);
}
