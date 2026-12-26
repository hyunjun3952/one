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
    // One that runs is installing this version now.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let mut options = std::fs::File::options();
        let _running = options.read(true).share_mode(FILE_SHARE_READ).open(&setup).unwrap();
        assert!(fetch(release, &folder, || false).is_err());
    }
}
