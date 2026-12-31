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
    let (next, ..) = Editor::restore(&data, &Default::default());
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

/// Another project starts from a black screen and new decoders: one that reads a file of the same name, rendered
/// again in between, shows it as it is now.
#[test]
fn another_project_does_not_show_the_pictures_of_the_last() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("switch-preview");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("a.mkv");
    let write = |colour: &str| {
        let next = data.join("next.mkv");
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c={colour}:s=320x180:r=30:d=1"))
            .args(["-pix_fmt", "yuv420p"])
            .arg(&next)
            .status()
            .expect("ffmpeg command");
        assert!(status.success());
        // Written over in place: Windows does not let an open file be replaced by renaming.
        std::fs::copy(next, &file).unwrap();
    };
    write("black");
    let mut project = Project::default();
    let info = one_core::VideoInfo {
        width: 320,
        height: 180,
        rate: project.rate,
    };
    let id = project.add_media(file.clone(), SECOND, Some(info), 0);
    project.append(id);
    one_core::save(&project, &data.join("b.one.json")).unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.replace(Editor::new(project, data.join("a.one.json")));
    let shows = |app: &mut App, want: fn(u8) -> bool| {
        app.request_preview();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !app.preview.layers().first().is_some_and(|l| want(l.0.plane(0).0[0])) {
            assert!(std::time::Instant::now() < end, "the picture did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    shows(&mut app, |y| y < 60);
    write("white");
    app.open_project_at(data.join("b.one.json"));
    assert!(app.preview.layers().is_empty(), "the last project's picture is gone");
    shows(&mut app, |y| y > 200);
    drop(app);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_file_that_changes_loses_its_old_pictures() {
    let mut app = app("stale-art");
    let ctx = egui::Context::default();
    app.analyze(&ctx);
    let id = app.editor.project().media[0].id;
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
    let id = app.editor.project().media[0].id;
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
    let (editor, message, _) = Editor::restore(&data, &Default::default());
    assert_ne!(editor.path, gone);
    assert!(message.is_some());
    std::fs::remove_dir_all(data).unwrap();
}

/// A backup or a virus scanner that holds the file while the program starts.
#[test]
#[cfg(windows)]
fn the_last_project_is_not_silently_another_one_when_its_name_cannot_be_read() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let data = crate::tests::support::data_dir("last-held");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("last.txt"), "D:/film.one.json").unwrap();
    let mut options = std::fs::OpenOptions::new();
    let held = options.read(true).share_mode(0).open(data.join("last.txt")).unwrap();
    let (editor, message, _) = Editor::restore(&data, &Default::default());
    drop(held);
    assert_ne!(editor.path, data.join("project.one.json"));
    assert!(message.is_some_and(|m| m.contains("최근 프로젝트")));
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
    assert_eq!(app.editor.project().duration(), 0, "import leaves the timeline empty");
    let id = app.editor.project().media[0].id;
    app.editor.edit(|p| {
        p.append(id);
    });
    write(3);
    app.import(vec![file.clone()]);
    assert_eq!(app.editor.project().media.len(), 1);
    assert_eq!(app.editor.project().media[0].duration, 3 * SECOND);
    // Shorter than the clip that uses it: refused and said so.
    write(1);
    app.import(vec![file.clone()]);
    assert_eq!(app.editor.project().media[0].duration, 3 * SECOND);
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
    let id = app.editor.project().media[0].id;
    app.editor.edit(|p| {
        p.append(id);
    });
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
    for m in app.editor.project().media.clone() {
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

/// Threads that ended are let go as new ones start, not only on exit.
#[test]
fn ended_threads_are_not_kept_until_exit() {
    let mut app = App::new(
        &egui::Context::default(),
        crate::tests::support::data_dir("threads-kept"),
    );
    for _ in 0..20 {
        app.workers.keep(std::thread::spawn(|| {}));
    }
    // Not a fixed time: on a busy machine they take as long as they take.
    while !app.workers.decoding.iter().all(|t| t.is_finished()) {
        std::thread::sleep(Duration::from_millis(5));
    }
    app.workers
        .keep(std::thread::spawn(|| std::thread::sleep(Duration::from_millis(500))));
    assert_eq!(app.workers.decoding.len(), 1);
    eframe::App::on_exit(&mut app);
}

/// Quitting tells an export to stop first, not after the other work was waited for: meanwhile it would go on
/// and might even put its file in place.
#[test]
fn quitting_stops_the_export_before_waiting_for_the_rest() {
    let mut app = App::new(
        &egui::Context::default(),
        crate::tests::support::data_dir("quit-export"),
    );
    let work = crate::job::Job::default();
    let (told, heard) = std::sync::mpsc::channel();
    let seen = work.worker();
    app.workers.keep(std::thread::spawn(move || {
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while !seen.cancelled() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = told.send(seen.cancelled());
    }));
    app.exporting.running = Some(crate::export_panel::Running {
        path: Default::default(),
        done: Default::default(),
        total: Default::default(),
        work,
        levelled: false,
        pace: None,
    });
    eframe::App::on_exit(&mut app);
    assert!(heard.recv().unwrap(), "the export was told only after the rest ended");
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

#[test]
fn opening_the_open_project_again_keeps_an_edit_not_yet_saved() {
    let data = crate::tests::support::data_dir("reopen");
    let mut app = App::new(&eframe::egui::Context::default(), data);
    app.save();
    app.editor.edit(|p| p.toggle_marker(0));
    app.open_project_at(app.editor.path.clone());
    assert_eq!(app.editor.project().markers.len(), 1);
}

#[test]
fn another_project_starts_with_nothing_picked_or_filtered() {
    let data = crate::tests::support::data_dir("carry-over");
    let (mut app, media) = crate::tests::support::app_with_a_file(data.clone());
    app.library.selected.insert(media);
    app.library.search = "a".into();
    app.view.cue_find = "a".into();
    app.replace(Editor::new(Project::default(), data.join("other.one.json")));
    assert!(app.library.selected.is_empty() && app.library.search.is_empty() && app.view.cue_find.is_empty());
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn save_as_takes_the_versions_and_no_export_lands_twice() {
    let data = crate::tests::support::data_dir("save-as-versions");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    app.editor.path = data.join("a.one.json");
    app.editor.save_version("first").unwrap();
    app.save_as_at(data.join("b.one.json"));
    assert_eq!(app.editor.versions().len(), 1);

    app.open_export();
    let form = app.exporting.window.unwrap();
    app.queue_export(form, data.join("v.mp4"));
    app.queue_export(form, data.join("V.MP4"));
    // Only Windows ignores case in file names: elsewhere these are two files.
    assert_eq!(app.exporting.queue.len(), if cfg!(windows) { 1 } else { 2 });
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn closing_over_unfinished_analysis_asks_first() {
    let data = crate::tests::support::data_dir("close-over-work");
    let (mut app, _) = crate::tests::support::app_with_a_file(data.clone());
    app.speech.listening = Some(crate::subtitles::Listening::idle(app.editor.snapshot()));
    let ctx = egui::Context::default();
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.entry(input.viewport_id).or_default();
    viewport.events.push(egui::ViewportEvent::Close);
    crate::tests::support::frame(&ctx, input, |ui| app.ask_before_close(&ui.ctx().clone()));
    assert!(app.quit_question.is_some_and(|q| q.contains("음성 인식")));
    std::fs::remove_dir_all(data).unwrap();
}

/// Opening or starting a project throws away recognition, matting and analysis, as closing the window does.
/// It asks first, and only goes ahead once that is agreed to.
#[test]
fn opening_another_project_asks_before_running_work_is_thrown_away() {
    let mut app = app("leave");
    let other = app.data.join("other.one.json");
    one_core::save(&Project::default(), &other).unwrap();
    app.speech.listening = Some(crate::subtitles::Listening::idle(app.editor.snapshot()));
    app.open_project_at(other.clone());
    assert_eq!(app.editor.path, app.data.join("project.one.json"), "it opened anyway");
    let why = app.leave_question.as_ref().map_or_default(|(why, _)| why.clone());
    assert!(why.contains("음성 인식 중"), "said nothing: {why}");
    // Another one is chosen while the question waits: nothing is opened over it.
    let last = app.data.join("last.one.json");
    one_core::save(&Project::default(), &last).unwrap();
    app.open_project_at(other);
    app.open_project_at(last.clone());
    assert!(app.speech.listening.is_some(), "the work was thrown away");
    let other = last;
    // Agreed to: the same open runs again and goes through, without asking a second time.
    let (_, then) = app.leave_question.take().unwrap();
    app.leave_confirmed = true;
    then(&mut app);
    app.leave_confirmed = false;
    assert_eq!(app.editor.path, other);
    assert!(app.leave_question.is_none());
    std::fs::remove_dir_all(&app.data).unwrap();
}

/// A text export must never be written over a project file, whether or not this build can open it.
#[test]
fn a_subtitle_export_refuses_a_project_file_that_cannot_be_opened() {
    let mut app = app("over-project");
    std::fs::create_dir_all(&app.data).unwrap();
    let newer = app.data.join("newer.one.json");
    std::fs::write(&newer, br#"{"version":99,"project":{"rate":{"num":30,"den":1}}}"#).unwrap();
    let before = std::fs::read(&newer).unwrap();
    app.save_text(&newer, "1\n00:00:00,000 --> 00:00:01,000\nhello\n");
    assert_eq!(std::fs::read(&newer).unwrap(), before, "the project was written over");
    let plain = app.data.join("out.srt");
    app.save_text(&plain, "hello");
    assert_eq!(std::fs::read_to_string(&plain).unwrap(), "hello");
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn a_project_is_not_saved_over_its_footage() {
    let mut app = app("over-footage");
    std::fs::create_dir_all(&app.data).unwrap();
    let film = app.data.join("film.mp4");
    std::fs::write(&film, "film").unwrap();
    app.editor.edit(|p| {
        p.add_media(film.clone(), one_core::SECOND, None, 1);
    });
    let before = app.editor.path.clone();
    app.save_as_at(film.clone());
    app.new_project_at(film.clone());
    assert_eq!(
        (std::fs::read(&film).unwrap(), &app.editor.path),
        (b"film".to_vec(), &before)
    );
    std::fs::remove_dir_all(&app.data).unwrap();
}

#[test]
fn a_dropped_project_is_opened_and_a_dropped_file_is_imported() {
    let mut app = app("drop-project");
    std::fs::create_dir_all(&app.data).unwrap();
    let other = app.data.join("other.one.json");
    one_core::save(&Project::default(), &other).unwrap();
    // Work that would be lost is asked about, as when it is opened from the menu.
    app.speech.listening = Some(crate::subtitles::Listening::idle(app.editor.snapshot()));
    app.open_files(vec![other.clone()]);
    assert!(app.leave_question.take().is_some() && app.editor.path != other);
    app.speech.listening = None;
    app.open_files(vec![other.clone()]);
    assert_eq!(app.editor.path, other);
    // Some other JSON is no project, nor a file to edit.
    let plain = app.data.join("notes.json");
    std::fs::write(&plain, "{}").unwrap();
    app.open_files(vec![plain]);
    assert_eq!(app.editor.path, other);
    assert!(app.errors.lock().unwrap().as_ref().unwrap().contains("가져오기 실패"));
    std::fs::remove_dir_all(&app.data).unwrap();
}

/// A long project is edited and saved without a pause while the program is killed, again and again: what is on the disk
/// is whole and no older than the last save, and the next run goes on with it.
#[test]
fn a_long_project_survives_being_killed_while_it_is_saved() {
    use std::io::{BufRead as _, BufReader, Write as _};
    const CHILD: &str = "ONE_KILLED_DATA";
    /// Every edit adds a marker, a frame after the last.
    fn edit(editor: &mut Editor) {
        editor.edit(|p| {
            let next = p.markers.last().map_or(0, |m| m.at) + p.rate.frame_time(1);
            p.toggle_marker(next);
            let clip = p.tracks[0].clips[p.markers.len() * 7 % 5000].id;
            p.set_opacity(clip, 0, 0.5);
        });
    }
    if let Some(data) = std::env::var_os(CHILD).map(PathBuf::from) {
        let (mut editor, ..) = Editor::restore(&data, &Default::default());
        loop {
            for _ in 0..20 {
                edit(&mut editor);
            }
            editor.save_now(&data).unwrap();
            println!("SAVED {}", editor.project().markers.len());
            std::io::stdout().flush().unwrap();
        }
    }
    let data = crate::tests::support::data_dir("killed");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("project.one.json");
    one_core::save(&one_core::sample::cut_up("a.mp4".as_ref(), 5000, 1), &file).unwrap();
    let mut saved = 0;
    for round in 0..8 {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("tests::project::a_long_project_survives_being_killed_while_it_is_saved")
            .env(CHILD, &data)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap()).lines().map(Result::unwrap);
        let mut told = || said.find_map(|line| line.split_once("SAVED ")?.1.parse::<usize>().ok());
        let first = told().unwrap();
        assert!(first > saved, "round {round} went on from {saved}: {first}");
        // In the middle of a save, at another point of it each time.
        std::thread::sleep(Duration::from_millis(round * 13));
        child.kill().unwrap();
        child.wait().unwrap();
        let last = std::iter::from_fn(told).last().unwrap_or(first);
        let project = load(&file).unwrap();
        saved = project.markers.len();
        assert!(saved >= last, "round {round}: {last} were saved, {saved} are there");
        assert_eq!((saved % 20, project.clips().count()), (0, 10_000));
    }
}
