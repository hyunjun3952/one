use super::*;

/// The smallest table of colours, a file that a project can use.
const LUT: &str = "LUT_3D_SIZE 2\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n";

#[test]
fn files_are_copied_and_a_missing_one_is_reported() {
    let dir = crate::tests::support::data_dir("bundle");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("a.cube"), LUT).unwrap();
    let copies = vec![
        (dir.join("a.cube"), dir.join("out/a.cube")),
        (dir.join("gone.bin"), dir.join("out/gone.bin")),
        (dir.join("id_rsa"), dir.join("out/id_rsa")),
    ];
    // Named by a project, but of no use to one.
    std::fs::write(dir.join("id_rsa"), "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
    let done = AtomicUsize::new(0);
    let missing = copy_all(&copies, &done, &|| false).unwrap();
    assert_eq!(missing, [dir.join("gone.bin"), dir.join("id_rsa")]);
    assert_eq!(std::fs::read(dir.join("out/a.cube")).unwrap(), LUT.as_bytes());
    assert_eq!(done.load(Relaxed), 3);
    // A cancel leaves no half file behind.
    assert!(copy_all(&copies[..1], &done, &|| true).is_err());
    let left: Vec<_> = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["a.cube"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_bundle_holds_the_project_and_its_files_and_says_when_one_is_gone() {
    let data = crate::tests::support::data_dir("bundled");
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(data.join("out")).unwrap();
    std::fs::write(data.join("a.cube"), LUT).unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.editor.edit(|p| {
        p.add_media(data.join("a.cube"), one_core::SECOND, None, 1);
        p.add_media(data.join("gone.mp4"), one_core::SECOND, None, 1);
    });
    app.bundle_into(&data.join("out"));
    for thread in app.workers.decoding.drain(..) {
        thread.join().unwrap();
    }
    let ctx = egui::Context::default();
    app.bundle_ui(&ctx);
    assert!(app.bundling.is_none());
    assert!(app.message.contains("파일 1개"), "{}", app.message);
    let folder = data.join("out").join(format!("{} 묶음", stem(&app.editor.path)));
    assert_eq!(std::fs::read(folder.join("a.cube")).unwrap(), LUT.as_bytes());
    assert!(folder.join(format!("{}.one.json", stem(&app.editor.path))).is_file());
    // The folder is there now: nothing is written over.
    app.bundle_into(&data.join("out"));
    assert!(app.bundling.is_none());
    assert!(crate::tests::probe::failure(&app).contains("이미 있으니"));
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn the_bundle_window_shows_progress_cancels_and_reports_a_failure() {
    let data = crate::tests::support::data_dir("bundle-window");
    let mut app = App::new(&egui::Context::default(), data);
    let running = || Bundling {
        total: 3,
        done: Arc::new(AtomicUsize::new(1)),
        work: Default::default(),
    };
    let job = running();
    let worker = job.work.worker();
    app.bundling = Some(job);
    let mut probe = crate::tests::probe::Probe::default();
    assert!(probe.shows("1/3", |ui| app.bundle_ui(ui.ctx())));
    probe.click("취소", |ui| app.bundle_ui(ui.ctx()));
    assert!(app.bundling.is_none() && worker.cancelled());
    let job = running();
    job.work.worker().finish(Err("디스크가 가득 찼습니다".to_owned()));
    app.bundling = Some(job);
    probe.words(|ui| app.bundle_ui(ui.ctx()));
    assert!(crate::tests::probe::failure(&app).contains("가득"));
}

/// A file another program holds is left out and named, like a missing one: the rest is still copied.
#[test]
#[cfg(windows)]
fn a_file_that_cannot_be_read_does_not_stop_the_others() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = crate::tests::support::data_dir("bundle-held");
    std::fs::create_dir_all(dir.join("out")).unwrap();
    let copies: Vec<_> = ["a", "held", "c"]
        .iter()
        .map(|name| {
            std::fs::write(dir.join(name), LUT).unwrap();
            (dir.join(name), dir.join("out").join(name))
        })
        .collect();
    let _held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&copies[1].0)
        .unwrap();
    let missing = copy_all(&copies, &AtomicUsize::new(0), &|| false).unwrap();
    assert_eq!(missing, [dir.join("held")]);
    let mut left: Vec<_> = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["a", "c"]);
}
