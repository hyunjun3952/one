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
