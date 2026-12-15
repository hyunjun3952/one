use super::*;

#[test]
fn the_list_is_ordered_by_name_or_by_length_and_keeps_import_order_otherwise() {
    let file = |id: u32, name: &str, seconds: i64| Media {
        id,
        path: name.into(),
        duration: seconds * SECOND,
        video: None,
        audio_streams: 1,
        bin: String::new(),
        generated: None,
        matte: None,
    };
    let all = [file(1, "b.mp4", 5), file(2, "C.mp4", 50), file(3, "a.mp4", 20)];
    let ids = |order: Order| {
        let mut list: Vec<&Media> = all.iter().collect();
        order.sort(&mut list);
        list.iter().map(|m| m.id).collect::<Vec<_>>()
    };
    assert_eq!(ids(Order::Added), [1, 2, 3]);
    assert_eq!(ids(Order::Name), [3, 1, 2]);
    assert_eq!(ids(Order::Length), [2, 3, 1]);
}

#[test]
fn a_proxy_unused_for_months_is_deleted_and_a_used_one_is_not() {
    let data = crate::tests::support::data_dir("prune");
    std::fs::create_dir_all(data.join("proxies")).unwrap();
    let [old, used, new] = ["a.mp4", "b.mp4", "c.mp4"].map(|n| data.join("proxies").join(n));
    let long_ago = SystemTime::now() - PROXY_KEPT - Duration::from_secs(60);
    for path in [&old, &used, &new] {
        std::fs::write(path, b"x").unwrap();
    }
    for path in [&old, &used] {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(long_ago).unwrap();
    }
    used_now(&used);
    prune_proxies(&data);
    assert!(!old.exists() && used.exists() && new.exists());
    assert_eq!(fnv(b"a"), 0xaf63_dc4c_8601_ec8c);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_proxy_of_the_open_project_counts_as_used_with_proxies_off() {
    let data = crate::tests::support::data_dir("off");
    std::fs::create_dir_all(data.join("proxies")).unwrap();
    let source = data.join("a.mp4");
    std::fs::write(&source, b"x").unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    app.editor.edit(|p| {
        p.add_media(source.clone(), SECOND, None, 1);
    });
    let proxy = proxy_path(&data, &source).unwrap();
    std::fs::write(&proxy, b"x").unwrap();
    let file = std::fs::File::options().write(true).open(&proxy).unwrap();
    file.set_modified(SystemTime::now() - PROXY_KEPT - Duration::from_secs(60))
        .unwrap();
    app.proxy.on = false;
    app.refresh_proxies();
    prune_proxies(&data);
    assert!(proxy.exists() && app.proxy.ready.is_empty());
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn the_filmstrip_shows_the_frame_nearest_the_source_time() {
    for seconds in [1, 20, 95, 3600] {
        let duration = seconds * SECOND;
        let times = strip_times(duration);
        assert!((1..=48).contains(&times.len()), "{seconds}");
        for (i, &t) in times.iter().enumerate() {
            assert!(t < duration);
            assert_eq!(strip_index(t, duration, times.len()), i, "{seconds}");
        }
        assert_eq!(strip_index(duration, duration, times.len()), times.len() - 1);
    }
}
