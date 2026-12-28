use super::*;

#[test]
fn only_a_newer_release_with_a_checksum_is_taken() {
    let release = |tag: &str, digest: &str| {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"one-x-setup.exe","browser_download_url":"u","digest":{digest}}}]}}"#
        )
    };
    let found = newer(&release("v0.2701.10", r#""sha256:ab""#), "0.2652.307").unwrap();
    assert_eq!(found, Some(("0.2701.10".into(), "u".into(), "ab".into())));
    for old in ["v0.2652.307", "v0.2652.99"] {
        assert_eq!(newer(&release(old, "null"), "0.2652.307").unwrap(), None, "{old}");
    }
    assert!(newer(&release("v1.0.0", "null"), "0.2652.307").is_err());
}

#[test]
fn an_installer_that_is_there_already_is_not_downloaded_again() {
    let folder = crate::tests::support::data_dir("update").join("update");
    std::fs::create_dir_all(&folder).unwrap();
    let setup = folder.join("setup-9999.1.1.exe");
    one_core::write_whole(&setup, "whole").unwrap();
    // Nothing answers at this address.
    let release = r#"{"tag_name":"v9999.1.1","assets":[{"name":"one-x-setup.exe",
        "browser_download_url":"http://127.0.0.1:1/setup.exe","digest":"sha256:ab"}]}"#;
    let found = fetch(release, &folder, || false).unwrap();
    assert_eq!(
        found.as_ref().map(|(version, path)| (version.as_str(), path)),
        Some(("9999.1.1", &setup))
    );
}

#[test]
fn updates_turned_off_install_nothing_that_was_found() {
    let dir = crate::tests::support::data_dir("no-updates");
    let mut app = App::new(&eframe::egui::Context::default(), dir.clone());
    assert!(!app.update.off, "on until the user turns it off");
    let worker = app.update.job.worker();
    app.update.job.worker().finish(("9.9.9".into(), "setup.exe".into()));
    app.update_found();
    assert!(app.update.installer.is_some());
    app.switch_updates(false);
    // A download that ends after all finds nobody waiting.
    assert!(worker.cancelled());
    worker.finish(("9.9.9".into(), "setup.exe".into()));
    app.update_found();
    assert!(app.update.installer.is_none());
    app.keep_prefs();
    assert!(App::new(&eframe::egui::Context::default(), dir).update.off);
}

/// Opened while the installer runs, the program comes back with its files, but not before the installer has ended.
#[cfg(windows)]
#[test]
fn a_program_opened_during_an_update_opens_after_it() {
    let folder = crate::tests::support::data_dir("installing").join("update");
    std::fs::create_dir_all(&folder).unwrap();
    let setup = folder.join("setup-9999.2.1.exe");
    let system = PathBuf::from(std::env::var_os("SYSTEMROOT").unwrap()).join("System32");
    std::fs::copy(system.join("ping.exe"), &setup).unwrap();
    assert_eq!(installing(&folder), None, "downloaded, not started");

    let mut installer = std::process::Command::new(&setup)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    assert_eq!(installing(&folder).as_ref(), Some(&setup));
    let release = r#"{"tag_name":"v9999.2.1","assets":[{"name":"one-x-setup.exe",
        "browser_download_url":"http://127.0.0.1:1/setup.exe","digest":"sha256:ab"}]}"#;
    assert!(
        fetch(release, &folder, || false).is_err(),
        "a second installer would get in its way"
    );
    // Stands in for the program: what it does shows that it ran and was given both names, spaces and Korean included.
    let (from, to) = (folder.join("내 영상.json"), folder.join("열린 영상.json"));
    std::fs::write(&from, "whole").unwrap();
    let files = ["/d".into(), "/c".into(), "copy".into(), from.into(), to.clone().into()];
    reopen(&setup, &system.join("cmd.exe"), &files).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(3));
    let early = to.exists();
    installer.kill().unwrap();
    installer.wait().unwrap();
    assert!(!early, "opened while the installer ran");
    let opened = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::fs::read(&to).is_ok_and(|text| text == b"whole")
    });
    assert!(opened, "not opened again");
    assert_eq!(installing(&folder), None, "the installer has ended");
}
