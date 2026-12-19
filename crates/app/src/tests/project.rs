//! Projects and files: opening, saving, importing and analysing.
use super::*;

/// `canonicalize` rewrites the path (on Windows into a `\\\\?\\` form FFmpeg may refuse).
#[cfg(unix)]
#[test]
fn an_import_keeps_the_path_the_user_picked() {
    let dir = crate::tests::support::data_dir("import");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("real.mp4"), b"x").unwrap();
    std::os::unix::fs::symlink(dir.join("real.mp4"), dir.join("picked.mp4")).unwrap();
    assert_eq!(stored_path(dir.join("picked.mp4")), dir.join("picked.mp4"));
    assert!(stored_path("relative.mp4".into()).is_absolute());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_project_is_the_one_opened_next_time() {
    let data = crate::tests::support::data_dir("new");
    let mut app = App::new(&egui::Context::default(), data.clone());
    // An edit that autosave has not written yet.
    app.editor.edit(|p| {
        p.add_media("a.mp4".into(), SECOND, None, 1);
    });
    app.new_project_at(data.join("second.one.json"));
    let (next, _) = Editor::restore(&data);
    assert_eq!(next.path, data.join("second.one.json"));
    assert_eq!(
        load(&data.join("project.one.json")).unwrap().media.len(),
        1,
        "the old work is saved"
    );
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn what_was_asked_for_the_old_project_does_not_reach_the_new_one() {
    let mut app = app("jobs");
    let old = app.jobs.0.clone();
    app.replace(Editor::new(Project::default(), app.data.join("other.one.json")));
    let _ = old.send(Finished::Peaks(1, 0, 0, vec![1]));
    app.analyze(&egui::Context::default());
    assert!(app.library.peaks.is_empty());
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn a_file_that_changes_loses_its_old_pictures() {
    let mut app = app("stale-art");
    let ctx = egui::Context::default();
    app.analyze(&ctx);
    let id = app.editor.project.media[0].id;
    app.library.peaks.insert((id, 0), vec![9]);
    app.editor.edit(|p| p.media[0].path = "b.mp4".into());
    app.analyze(&ctx);
    assert!(app.library.peaks.is_empty());
}

#[test]
fn a_late_result_of_an_old_analysis_is_dropped() {
    let mut app = app("late");
    let ctx = egui::Context::default();
    app.analyze(&ctx);
    let id = app.editor.project.media[0].id;
    let old = app.library.analyzed[&id].run;
    app.editor.edit(|p| p.media[0].path = "b.mp4".into());
    app.analyze(&ctx);
    let _ = app.jobs.0.send(Finished::Peaks(id, old, 0, vec![1]));
    app.analyze(&ctx);
    assert!(app.library.peaks.is_empty());
    let _ = app
        .jobs
        .0
        .send(Finished::Peaks(id, app.library.analyzed[&id].run, 0, vec![1]));
    app.analyze(&ctx);
    assert_eq!(app.library.peaks.len(), 1);
}

#[test]
fn a_missing_last_project_is_not_silently_replaced() {
    let data = crate::tests::support::data_dir("gone");
    std::fs::create_dir_all(&data).unwrap();
    let gone = data.join("elsewhere").join("film.one.json");
    std::fs::write(data.join("last.txt"), gone.to_string_lossy().as_bytes()).unwrap();
    let (editor, message) = Editor::restore(&data);
    assert_ne!(editor.path, gone);
    assert!(message.is_some());
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_failed_save_as_keeps_the_old_file() {
    let mut app = app("save-as");
    std::fs::create_dir_all(&app.data).unwrap();
    std::fs::write(app.data.join("file"), b"").unwrap();
    let old = app.editor.path.clone();
    app.save_as_at(app.data.join("file").join("p.one.json"));
    assert_eq!(app.editor.path, old);
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn only_one_copy_holds_the_data_folder() {
    let data = crate::tests::support::data_dir("lock");
    let first = lock_data(&data).unwrap();
    assert!(lock_data(&data).is_err());
    drop(first);
    assert!(lock_data(&data).is_ok());
    std::fs::remove_dir_all(data).unwrap();
}

/// A file rendered again under the same name and imported again is read again.
#[test]
fn importing_a_changed_file_takes_its_new_length() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("reimport");
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("intro.wav");
    let write = |seconds: usize| {
        let _ = std::fs::remove_file(&file);
        let mut wav = one_media::Wav::create(&file, 8000, 1).unwrap();
        wav.push(&vec![0.0; 8000 * seconds]).unwrap();
        wav.finish().unwrap();
    };
    let mut app = App::new(&egui::Context::default(), data.clone());
    write(2);
    app.import(vec![file.clone()]);
    write(3);
    app.import(vec![file.clone()]);
    assert_eq!(app.editor.project.media.len(), 1);
    assert_eq!(app.editor.project.media[0].duration, 3 * SECOND);
    // Shorter than the clip that uses it: refused and said so.
    write(1);
    app.import(vec![file.clone()]);
    assert_eq!(app.editor.project.media[0].duration, 3 * SECOND);
    assert!(app.errors.lock().unwrap().is_some());
    std::fs::remove_dir_all(data).unwrap();
}

/// Same length and streams, other sound: what was worked out from the old file goes.
#[test]
fn importing_a_file_again_drops_what_was_made_from_the_old_one() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("resound");
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("intro.wav");
    let mut wav = one_media::Wav::create(&file, 8000, 1).unwrap();
    wav.push(&vec![0.0; 16000]).unwrap();
    wav.finish().unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.import(vec![file.clone()]);
    let id = app.editor.project.media[0].id;
    app.library.peaks.insert((id, 0), vec![0; 200]);
    let settings = sound::Silence::default();
    assert!(app.found_silences(&settings).is_some());
    app.import(vec![file]);
    assert!(app.library.peaks.is_empty());
    assert_eq!(app.found_silences(&settings), None, "waits for the new waveform");
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn another_project_keeps_snapping_off_and_takes_no_pending_speech_request() {
    let mut app = app("switch");
    app.timeline.snapping = false;
    app.speech.ask_fetch = Some(subtitles::Purpose::Subtitles);
    app.replace(Editor::new(Project::default(), app.data.join("b.one.json")));
    assert!(!app.timeline.snapping);
    assert_eq!(app.speech.ask_fetch, None);
}

#[test]
fn a_file_missing_at_the_start_is_analysed_when_it_comes_back() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("back");
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let wav = data.join("voice.wav");
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    app.editor.edit(|p| {
        let id = p.add_media(wav.clone(), 2 * SECOND, None, 1);
        p.append(id);
    });
    app.analyze(&ctx);
    assert!(app.errors.lock().unwrap().take().is_some());
    app.analyze(&ctx);
    assert_eq!(*app.errors.lock().unwrap(), None, "said once");
    let mut w = one_media::Wav::create(&wav, 48_000, 1).unwrap();
    w.push(&vec![0.0; 96_000]).unwrap();
    w.finish().unwrap();
    for _ in 0..100 {
        app.analyze(&ctx);
        if !app.library.peaks.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.library.peaks.len(), 1);
    std::fs::remove_dir_all(data).unwrap();
}

/// A decoder for every file, or an encoder session for every proxy, would run out.
#[test]
fn many_files_are_read_and_proxied_one_at_a_time() {
    let mut app = app("in-line");
    let dir = app.data.clone();
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..3 {
        let path = dir.join(format!("{n}.mp4"));
        std::fs::write(&path, b"x").unwrap();
        app.editor.edit(|p| {
            let info = one_core::VideoInfo {
                width: 640,
                height: 360,
                rate: one_core::Rate { num: 30, den: 1 },
            };
            p.add_media(path, SECOND, Some(info), 1);
        });
    }
    let ctx = app.ctx.clone();
    app.analyze(&ctx);
    for m in app.editor.project.media.clone() {
        app.make_proxy(&ctx, m.id);
    }
    assert!(app.workers.decoding.is_empty(), "a thread for each file");
    assert_eq!(app.proxy.making.len(), 3);
    eframe::App::on_exit(&mut app);
}

/// A test program without a console gets a window on the screen for every ffmpeg it starts. The app is
/// built without one in release, so this is checked with the release tests.
#[test]
#[ignore]
#[cfg(windows)]
fn the_test_program_has_a_console_for_what_it_starts() {
    let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let header = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    // IMAGE_OPTIONAL_HEADER.Subsystem: 2 is a window program, 3 a console one.
    assert_eq!(u16::from_le_bytes(exe[header + 92..header + 94].try_into().unwrap()), 3);
}

#[test]
fn the_question_before_quitting_stays_or_goes() {
    let mut app = App::new(&egui::Context::default(), crate::tests::support::data_dir("quit-asked"));
    app.quit_question = Some("내보내는 중입니다".to_owned());
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("계속 작업", |ui| app.quit_ui(&ui.ctx().clone()));
    assert!(app.quit_question.is_none() && !app.quit_confirmed);
    app.quit_question = Some("내보내는 중입니다".to_owned());
    probe.click("그래도 끝내기", |ui| app.quit_ui(&ui.ctx().clone()));
    assert!(app.quit_question.is_none() && app.quit_confirmed);
}
