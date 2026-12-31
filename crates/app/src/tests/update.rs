use super::*;
use std::io::{Read as _, Write as _};

#[test]
fn only_a_newer_release_with_a_checksum_and_a_signature_is_taken() {
    let release = |tag: &str, digest: &str| {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"one-x-setup.exe","browser_download_url":"u","digest":{digest}}},
            {{"name":"one-x-setup.exe.minisig","browser_download_url":"s"}}]}}"#
        )
    };
    let offer = Offer {
        version: "0.2701.10".into(),
        url: "u".into(),
        sha256: "ab".into(),
        signature: "s".into(),
    };
    let found = newer(&release("v0.2701.10", r#""sha256:ab""#), "0.2652.307").unwrap();
    assert_eq!(found, Some(offer));
    for old in ["v0.2652.307", "v0.2652.99"] {
        assert_eq!(newer(&release(old, "null"), "0.2652.307").unwrap(), None, "{old}");
    }
    assert!(newer(&release("v1.0.0", "null"), "0.2652.307").is_err());
    let unsigned = release("v1.0.0", r#""sha256:ab""#).replace(".minisig", ".txt");
    assert!(newer(&unsigned, "0.2652.307").is_err());
}

/// Of the text "whole", as version 9999.1.1: `rsign sign -W -s key -t "one 9999.1.1" setup.exe`.
const SIGNATURE: &str = "untrusted comment: signature from rsign secret key\n\
    RUS+TgwfPZipsnJomLG2mtNJcoELpJXFTrOS+qnL5BouxH01EHmpMi7IJ31eEqYYXZkn60tTPKlsxUIwIvgK7GuZqOjbCb5WTQs=\n\
    trusted comment: one 9999.1.1\n\
    B2t9YYmB94xt/c35PyJ2PcHa9QbHrV/dJkC57E6UNFqVY7SxdxtdMAn58h1s53wDcrvl6uSqQUno3U16FNHxCg==\n";

#[test]
fn only_the_signed_installer_of_that_very_version_is_run() {
    assert!(PublicKey::from_base64(KEY).is_ok());
    let folder = crate::tests::support::data_dir("signed");
    std::fs::create_dir_all(&folder).unwrap();
    let mut found = Found {
        version: "9999.1.1".into(),
        setup: folder.join("setup.exe"),
        signature: SIGNATURE.into(),
    };
    one_core::write_whole(&found.setup, "whole").unwrap();
    found.check().unwrap();
    found.version = "9999.1.2".into();
    assert!(found.check().is_err(), "an old installer offered as a new one");
    found.signature = SIGNATURE.replace("one 9999.1.1", "one 9999.1.2");
    assert!(found.check().is_err(), "the version is signed too");
    (found.version, found.signature) = ("9999.1.1".into(), SIGNATURE.into());
    one_core::write_whole(&found.setup, "other").unwrap();
    assert!(found.check().is_err());
}

#[test]
fn an_installer_that_is_there_already_is_not_downloaded_again() {
    let folder = crate::tests::support::data_dir("update").join("update");
    std::fs::create_dir_all(&folder).unwrap();
    let setup = folder.join("setup-9999.1.1.exe");
    one_core::write_whole(&setup, "whole").unwrap();
    // Answers with the signature, once.
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = server.local_addr().unwrap();
    let answer = std::thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        let _ = client.read(&mut [0; 4096]).unwrap();
        let length = SIGNATURE.len();
        write!(client, "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{SIGNATURE}").unwrap();
    });
    let sha256 = "5d5766cf2d78701614200418ee1450690d9af12c84d52545e4802f001ad53099";
    let release = format!(
        r#"{{"tag_name":"v9999.1.1","assets":[{{"name":"one-x-setup.exe",
        "browser_download_url":"http://127.0.0.1:1/setup.exe","digest":"sha256:{sha256}"}},
        {{"name":"one-x-setup.exe.minisig","browser_download_url":"http://{at}/"}}]}}"#
    );
    let found = fetch(&release, &folder, || false).unwrap();
    let there = Found {
        version: "9999.1.1".into(),
        setup,
        signature: SIGNATURE.into(),
    };
    assert_eq!(found, Some(there));
    answer.join().unwrap();
}

#[test]
fn updates_turned_off_install_nothing_that_was_found() {
    let dir = crate::tests::support::data_dir("no-updates");
    let mut app = App::new(&eframe::egui::Context::default(), dir.clone());
    assert!(!app.update.off, "on until the user turns it off");
    let worker = app.update.job.worker();
    let found = || Found {
        version: "9.9.9".into(),
        setup: "setup.exe".into(),
        signature: String::new(),
    };
    app.update.job.worker().finish(found());
    app.update_found();
    assert!(app.update.installer.is_some());
    app.switch_updates(false);
    // A download that ends after all finds nobody waiting.
    assert!(worker.cancelled());
    worker.finish(found());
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
        "browser_download_url":"http://127.0.0.1:1/setup.exe","digest":"sha256:ab"},
        {"name":"one-x-setup.exe.minisig","browser_download_url":"http://127.0.0.1:1/"}]}"#;
    let refused = fetch(release, &folder, || false).unwrap_err();
    assert!(
        refused.is::<std::io::Error>(),
        "a second installer would get in its way: {refused:#}"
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
    // PowerShell can take half a minute to start on a busy CI machine.
    let opened = (0..1200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::fs::read(&to).is_ok_and(|text| text == b"whole")
    });
    assert!(opened, "not opened again");
    // Something else on the PC, such as a virus scanner, may still read a program that has just ended.
    let ended = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        installing(&folder).is_none()
    });
    assert!(ended, "the installer has ended");
}
