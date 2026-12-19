use super::*;

#[test]
fn an_entry_says_the_version_thread_and_what_happened() {
    let said = entry(
        1_700_000_000,
        Some("main"),
        "panicked at src/x.rs:3:5:\nboom",
        "0: one::f",
    );
    assert!(said.contains(env!("CARGO_PKG_VERSION")), "{said}");
    assert!(said.contains("1700000000") && said.contains("main"), "{said}");
    assert!(
        said.contains("src/x.rs:3:5") && said.contains("boom") && said.contains("one::f"),
        "{said}"
    );
    assert!(entry(0, None, "x", "").contains("unnamed"));
}

#[test]
fn entries_are_added_to_the_log_and_an_old_big_one_starts_over() {
    let data = crate::tests::support::data_dir("panic-log");
    let log = data.join(LOG);
    append(&log, "first\n").unwrap();
    append(&log, "second\n").unwrap();
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "first\nsecond\n");
    std::fs::write(&log, vec![b'x'; LOG_MAX as usize + 1]).unwrap();
    append(&log, "third\n").unwrap();
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "third\n");
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn the_failure_window_says_why_and_where_the_log_is() {
    let said = failure_message("no Vulkan or DirectX 12 adapter", None);
    assert!(
        said.contains("no Vulkan or DirectX 12 adapter") && said.contains("시작"),
        "{said}"
    );
    let log = Path::new(r"C:\data\panic.log");
    let said = failure_message("index out of bounds", Some(log));
    assert!(
        said.contains("index out of bounds") && said.contains(r"C:\data\panic.log"),
        "{said}"
    );
}

#[test]
fn a_panic_payload_is_read_as_text() {
    assert_eq!(
        payload_text(&(Box::new("static") as Box<dyn std::any::Any + Send>)),
        "static"
    );
    assert_eq!(
        payload_text(&(Box::new(String::from("owned")) as Box<dyn std::any::Any + Send>)),
        "owned"
    );
    assert_eq!(
        payload_text(&(Box::new(3) as Box<dyn std::any::Any + Send>)),
        "알 수 없는 오류"
    );
}
