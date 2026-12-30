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
        tags: Vec::new(),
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
fn a_large_video_gets_a_preview_proxy_on_import() {
    let data = crate::tests::support::data_dir("auto-proxy");
    let source = data.join("portrait.mp4");
    std::fs::create_dir_all(&data).unwrap();
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=s=1080x1920:d=0.5",
                "-c:v",
                "libx264"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    let info = one_media::probe(&source).unwrap();
    let mut id = 0;
    app.editor
        .edit(|p| id = p.add_media(source, info.duration, info.video, 0));
    app.analyze(&ctx);
    let start = std::time::Instant::now();
    while !app.proxy.making.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(20));
        app.analyze(&ctx);
    }
    let proxy = &app.proxy.ready[&id];
    assert_eq!(one_media::probe(proxy).unwrap().video.unwrap().width, 720);
    drop(app);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn a_relinked_file_gets_its_own_proxy_while_the_old_one_is_in_the_making() {
    let data = crate::tests::support::data_dir("proxy-relink");
    std::fs::create_dir_all(&data).unwrap();
    let [old, new] = ["old.mp4", "new.mp4"].map(|name| data.join(name));
    std::fs::write(&old, b"x").unwrap();
    std::fs::write(&new, b"x").unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data);
    let mut id = 0;
    app.editor.edit(|p| id = p.add_media(old, SECOND, None, 0));
    app.make_proxy(&ctx, id);
    app.editor.edit(|p| p.media[0].path = new);
    app.make_proxy(&ctx, id);
    assert_eq!(app.proxy.making.len(), 2);
    eframe::App::on_exit(&mut app);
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

#[test]
fn the_buttons_of_a_file_put_it_on_the_timeline_watch_it_or_take_it_off_the_list() {
    let data = crate::tests::support::data_dir("card");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("clip.wav");
    std::fs::write(&file, b"x").unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    let mut id = 0;
    app.editor.edit(|p| id = p.add_media(file.clone(), 2 * SECOND, None, 1));
    let mut probe = crate::tests::probe::Probe::default();
    let mut draw = |app: &mut App, label: &str| probe.click(label, |ui| app.media_list(ui));
    app.library.selected.insert(id);
    draw(&mut app, "끝에 붙이기");
    assert_eq!(app.editor.project().duration(), 2 * SECOND);
    app.playhead = SECOND;
    draw(&mut app, "재생 위치에 겹치기");
    assert_eq!(app.editor.project().duration(), 3 * SECOND);
    draw(&mut app, "원본 보기");
    assert!(app.source.is_some());
    let mut monitor = crate::tests::probe::Probe::default();
    monitor.click("타임라인으로", |ui| app.monitor_header(ui));
    assert!(app.source.is_none());
    let mut media = crate::tests::probe::Probe::default();
    media.double_click("clip.wav", |ui| app.media_list(ui));
    assert_eq!(app.source.as_ref().map(|source| source.media), Some(id));
    app.close_source();
    app.timeline.selected.clear();
    app.library.selected.insert(id);
    draw(&mut app, "더 보기");
    draw(&mut app, "목록에서 제거");
    assert_eq!(app.editor.project().media.len(), 1, "clips still use it");
    app.editor.edit(|p| p.tracks.iter_mut().for_each(|t| t.clips.clear()));
    draw(&mut app, "목록에서 제거");
    assert!(app.editor.project().media.is_empty());
    let mut probe = crate::tests::probe::Probe::default();
    assert!(probe.shows("가져온 파일 없음", |ui| app.media_list(ui)));
    std::fs::remove_dir_all(data).unwrap();
}

/// A file with only sound is laid at the playhead or after the end: there is no picture to lay over.
#[test]
fn a_sound_file_card_names_what_its_buttons_do_and_a_picture_file_keeps_its_names() {
    let data = crate::tests::support::data_dir("card-names");
    std::fs::create_dir_all(&data).unwrap();
    let (sound, picture) = (data.join("music.wav"), data.join("clip.mp4"));
    std::fs::write(&sound, b"x").unwrap();
    std::fs::write(&picture, b"x").unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    let info = one_core::VideoInfo {
        width: 640,
        height: 360,
        rate: one_core::Rate { num: 30, den: 1 },
    };
    app.editor.edit(|p| {
        p.add_media(sound.clone(), 2 * SECOND, None, 1);
        p.add_media(picture.clone(), 2 * SECOND, Some(info), 1);
    });
    app.library.selected = app.editor.project().media.iter().map(|m| m.id).collect();
    let mut probe = crate::tests::probe::Probe::tall();
    let words = probe.words(|ui| app.media_list(ui));
    let count = |text: &str| words.iter().filter(|w| w.0 == text).count();
    assert_eq!((count("끝에 붙이기"), count("재생 위치에 겹치기")), (1, 1), "{words:?}");
    assert_eq!((count("타임라인에 추가"), count("위에 겹치기")), (1, 1), "{words:?}");
    std::fs::remove_dir_all(data).unwrap();
}

/// A file taken off the list gives back its pictures and waveforms, a result that arrives after that is not kept,
/// and an undo that brings the file back has it read again.
#[test]
fn a_removed_file_gives_back_what_was_read_from_it() {
    let data = crate::tests::support::data_dir("forget-removed");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("clip.wav");
    std::fs::write(&file, b"x").unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    let mut id = 0;
    app.editor.edit(|p| id = p.add_media(file.clone(), 2 * SECOND, None, 1));
    app.analyze(&ctx);
    let run = app.library.analyzed[&id].run;
    let picture = || egui::ColorImage::new([2, 2], vec![Color32::WHITE; 4]);
    let send = |app: &App, run: u64| {
        app.jobs.0.send(Finished::Peaks(id, run, 0, vec![1, 2, 3])).unwrap();
        app.jobs.0.send(Finished::Thumbnail(id, run, picture())).unwrap();
    };
    send(&app, run);
    app.analyze(&ctx);
    assert!(app.library.peaks.contains_key(&(id, 0)) && app.library.thumbnails.contains_key(&id));

    app.editor.edit(|p| {
        p.remove_media(id);
    });
    app.analyze(&ctx);
    assert!(!app.library.analyzed.contains_key(&id));
    assert!(!app.library.peaks.contains_key(&(id, 0)) && !app.library.thumbnails.contains_key(&id));
    send(&app, run);
    app.analyze(&ctx);
    assert!(!app.library.peaks.contains_key(&(id, 0)) && !app.library.thumbnails.contains_key(&id));

    app.editor.undo();
    app.analyze(&ctx);
    assert!(app.library.analyzed[&id].run > run, "read again");
    drop(app);
    // The waveform thread may still hold a file: it is not waited for. The folder is emptied on the next run.
    let _ = std::fs::remove_dir_all(data);
}

/// Inside a nested sequence the files of the project around it are not in the list, but still in the project.
#[test]
fn a_file_outside_the_open_sequence_keeps_what_was_read_from_it() {
    let data = crate::tests::support::data_dir("forget-nested");
    std::fs::create_dir_all(&data).unwrap();
    let [a, b] = ["a.wav", "b.wav"].map(|n| data.join(n));
    for f in [&a, &b] {
        std::fs::write(f, b"x").unwrap();
    }
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    let (mut ida, mut idb, mut seq) = (0, 0, 0);
    app.editor.edit(|p| {
        ida = p.add_media(a.clone(), SECOND, None, 1);
        idb = p.add_media(b.clone(), SECOND, None, 1);
        p.append(ida);
        p.append(idb);
        let clip = p.clips().find(|c| c.media == ida).unwrap().id;
        let group = p.nest(&[clip]).unwrap();
        seq = p.clips().find(|c| c.group == group).unwrap().media;
    });
    app.analyze(&ctx);
    let run = app.library.analyzed[&idb].run;
    assert!(app.editor.open_sequence(seq));
    assert!(app.editor.project().media.iter().all(|m| m.id != idb));
    app.analyze(&ctx);
    assert_eq!(app.library.analyzed[&idb].run, run);
    assert!(app.editor.close_sequence());
    app.analyze(&ctx);
    assert_eq!(app.library.analyzed[&idb].run, run);
    drop(app);
    // The waveform thread may still hold a file: it is not waited for. The folder is emptied on the next run.
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_missing_file_offers_only_to_be_found_again_and_the_search_hides_the_rest() {
    let data = crate::tests::support::data_dir("card-missing");
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let id = p.add_media("gone.mp4".into(), SECOND, None, 1);
        p.set_bin(id, "인터뷰");
        p.set_media_tags(id, "Interview");
        p.add_media("other.mp4".into(), SECOND, None, 1);
    });
    app.analyze(&egui::Context::default());
    let mut probe = crate::tests::probe::Probe::default();
    assert!(probe.shows("다시 연결", |ui| app.media_list(ui)));
    assert!(probe.shows("인터뷰", |ui| app.media_list(ui)));
    for add in ["타임라인에 추가", "끝에 붙이기", "재생 위치에 겹치기"] {
        assert!(!probe.shows(add, |ui| app.media_list(ui)), "{add}");
    }
    app.library.search = "other".to_owned();
    assert!(probe.shows("other.mp4", |ui| app.media_list(ui)));
    assert!(!probe.shows("gone.mp4", |ui| app.media_list(ui)));
    app.library.search.clear();
    app.library.tag_filter = "view".to_owned();
    assert!(probe.shows("gone.mp4", |ui| app.media_list(ui)));
    assert!(!probe.shows("other.mp4", |ui| app.media_list(ui)));
}

#[test]
fn media_tags_are_saved_and_deduplicated() {
    let data = crate::tests::support::data_dir("media-tags");
    std::fs::create_dir_all(&data).unwrap();
    let path = data.join("project.one");
    let mut project = one_core::Project::default();
    let id = project.add_media("clip.wav".into(), SECOND, None, 1);
    assert!(project.media(id).unwrap().tags.is_empty());
    project.set_media_tags(id, " Interview, , interview, B-roll ");
    one_core::save(&project, &path).unwrap();
    let loaded = one_core::load(&path).unwrap();
    assert_eq!(loaded.media(id).unwrap().tags, ["Interview", "B-roll"]);
    std::fs::remove_dir_all(data).unwrap();
}

#[test]
fn turning_proxies_on_makes_the_missing_ones() {
    let data = crate::tests::support::data_dir("proxies-on");
    let file = data.join("large.mp4");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(&file, "not a video").unwrap();
    let ctx = eframe::egui::Context::default();
    let mut app = App::new(&ctx, data);
    app.proxy.on = false;
    app.editor.edit(|p| {
        let video = Some(one_core::VideoInfo {
            width: 1920,
            height: 1080,
            rate: one_core::Rate { num: 60, den: 1 },
        });
        p.add_media(file, one_core::SECOND, video, 0);
    });
    app.switch_proxies(&ctx);
    assert!(app.proxy.making.is_empty());
    app.proxy.on = true;
    app.switch_proxies(&ctx);
    assert_eq!(app.proxy.making.len(), 1);
}

#[test]
fn search_shows_only_for_a_long_list_and_the_tag_filter_only_with_tags() {
    let data = crate::tests::support::data_dir("few-files");
    let mut app = App::new(&egui::Context::default(), data);
    let add = |app: &mut App, name: &str| {
        let mut id = 0;
        app.editor.edit(|p| id = p.add_media(name.into(), SECOND, None, 1));
        id
    };
    let first = add(&mut app, "0.wav");
    let mut probe = crate::tests::probe::Probe::tall();
    assert!(!probe.shows("이름 검색", |ui| app.media_list(ui)));
    assert!(!probe.shows("태그로 필터", |ui| app.media_list(ui)));
    app.editor.edit(|p| p.set_media_tags(first, "a"));
    assert!(probe.shows("태그로 필터", |ui| app.media_list(ui)));
    for i in 1..5 {
        add(&mut app, &format!("{i}.wav"));
    }
    assert!(probe.shows("이름 검색", |ui| app.media_list(ui)));
}

#[test]
fn the_automatic_edits_in_the_side_panel_start_their_work() {
    let data = crate::tests::support::data_dir("auto-edits");
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let id = p.add_media("a.wav".into(), SECOND, None, 1);
        p.append(id);
    });
    let mut probe = crate::tests::probe::Probe::tall();
    probe.click("무음 삭제", |ui| app.inspector(ui));
    assert!(app.silence_window.is_some());
    for label in ["군말 삭제", "자동 자막"] {
        app.speech.ask_fetch = None;
        probe.click(label, |ui| app.inspector(ui));
        assert!(app.speech.ask_fetch.is_some(), "{label}");
    }
}

#[test]
fn picked_files_leave_together_by_the_delete_key_and_the_used_one_stays() {
    let data = crate::tests::support::data_dir("pick-many");
    let mut app = App::new(&egui::Context::default(), data);
    let mut ids = Vec::new();
    app.editor.edit(|p| {
        ids = ["a.wav", "b.wav", "c.wav"]
            .map(|n| p.add_media(n.into(), SECOND, None, 1))
            .to_vec();
        p.append(ids[0]);
    });
    app.library.selected = ids.iter().copied().collect();
    assert!(app.can(crate::keys::Action::Delete));
    app.run(crate::keys::Action::Delete);
    let left: Vec<u32> = app.editor.project().media.iter().map(|m| m.id).collect();
    assert_eq!(left, [ids[0]]);
    assert_eq!(app.editor.project().clips().count(), 1, "the timeline is not touched");
    app.editor.undo();
    assert_eq!(app.editor.project().media.len(), 3, "one step brings both back");
    let mut probe = crate::tests::probe::Probe::tall();
    probe.click("안 쓰는 파일 제거", |ui| app.media_list(ui));
    assert_eq!(app.editor.project().media.len(), 1);
}

#[test]
fn a_typed_folder_or_tag_is_kept_whatever_is_clicked_next() {
    let data = crate::tests::support::data_dir("typed-bin");
    std::fs::create_dir_all(&data).unwrap();
    let mut app = App::new(&egui::Context::default(), data.clone());
    for name in ["a.wav", "b.wav"] {
        std::fs::write(data.join(name), b"x").unwrap();
        app.editor.edit(|p| _ = p.add_media(data.join(name), SECOND, None, 1));
    }
    let [a, b] = [0, 1].map(|i| app.editor.project().media[i].id);
    let mut probe = crate::tests::probe::Probe::tall();
    probe.click("a.wav", |ui| app.media_list(ui));
    probe.click("더 보기", |ui| app.media_list(ui));
    probe.click("태그", |ui| app.media_list(ui));
    probe.type_text("좋음", |ui| app.media_list(ui));
    assert_eq!(app.editor.project().media(a).unwrap().tags.len(), 0, "still typing");
    probe.click("폴더", |ui| app.media_list(ui));
    probe.type_text("인터뷰", |ui| app.media_list(ui));
    probe.click("b.wav", |ui| app.media_list(ui));
    let media = app.editor.project().media(a).unwrap();
    assert_eq!((media.bin.as_str(), media.tags.join(",").as_str()), ("인터뷰", "좋음"));
    assert!(app.library.selected.contains(&b));

    // A click on the timeline takes the field away.
    probe.click("더 보기", |ui| app.media_list(ui));
    probe.click("폴더", |ui| app.media_list(ui));
    probe.type_text("음악", |ui| app.media_list(ui));
    app.timeline.selected = vec![1];
    probe.words(|ui| app.media_list(ui));
    assert_eq!(app.editor.project().media(b).unwrap().bin, "음악");

    // A field that only has the focus does not put its text back over an undo.
    app.timeline.selected.clear();
    probe.click("b.wav", |ui| app.media_list(ui));
    probe.click("더 보기", |ui| app.media_list(ui));
    probe.click("태그", |ui| app.media_list(ui));
    probe.type_text("x", |ui| app.media_list(ui));
    probe.click("a.wav", |ui| app.media_list(ui));
    probe.click("b.wav", |ui| app.media_list(ui));
    probe.click_last("x", |ui| app.media_list(ui));
    app.editor.undo();
    probe.words(|ui| app.media_list(ui));
    app.timeline.selected = vec![1];
    probe.words(|ui| app.media_list(ui));
    assert_eq!(app.editor.project().media(b).unwrap().tags.len(), 0);
    let _ = std::fs::remove_dir_all(data);
}

/// A drive that is plugged in again.
#[test]
fn a_missing_file_that_comes_back_is_read() {
    let data = crate::tests::support::data_dir("comes-back");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("a.wav");
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    app.editor.edit(|p| _ = p.add_media(file.clone(), SECOND, None, 1));
    app.analyze(&ctx);
    let id = app.editor.project().media[0].id;
    assert!(app.library.analyzed[&id].missing);
    std::fs::write(&file, b"x").unwrap();
    let start = Instant::now();
    while app.library.analyzed[&id].missing {
        assert!(start.elapsed() < Duration::from_secs(10));
        app.library.gone.asked = None;
        std::thread::sleep(Duration::from_millis(5));
        app.analyze(&ctx);
    }
    assert!(!app.library.gone.has(&app.editor.project().media[0]));
    drop(app);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn relinking_one_missing_file_finds_the_others_of_their_names_beside_it() {
    one_media::init().unwrap();
    let data = crate::tests::support::data_dir("relink-many");
    std::fs::create_dir_all(&data).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, data.clone());
    let old = data.join("old");
    // "c" is not there, and the second "b" lay in another folder: it may be some other file.
    let files = [
        old.join("a.wav"),
        old.join("b.wav"),
        old.join("c.wav"),
        old.join("x/b.wav"),
    ];
    app.editor.edit(|p| {
        for file in &files {
            p.add_media(file.clone(), SECOND / 2, None, 1);
        }
    });
    for name in ["a.wav", "b.wav"] {
        let mut wav = one_media::Wav::create(&data.join(name), 48_000, 1).unwrap();
        wav.push(&[0.0; 48_000]).unwrap();
        wav.finish().unwrap();
    }
    app.analyze(&ctx);
    let revision = app.editor.revision();
    app.relink(app.editor.project().media[0].id, data.join("a.wav"));
    let paths: Vec<_> = app.editor.project().media.iter().map(|m| m.path.clone()).collect();
    assert_eq!(
        paths,
        [
            data.join("a.wav"),
            data.join("b.wav"),
            files[2].clone(),
            files[3].clone()
        ]
    );
    assert!(app.message.ends_with("외 1개"), "{}", app.message);
    assert!(app.editor.revision() > revision);
    app.editor.undo();
    assert_eq!(app.editor.project().media[1].path, files[1], "one step takes both back");
    drop(app);
    let _ = std::fs::remove_dir_all(data);
}

/// Proxies of AVI made before its times were read right are a picture or two late.
#[test]
fn an_avi_gets_a_proxy_of_another_name_than_before() {
    let data = crate::tests::support::data_dir("avi-proxy");
    std::fs::create_dir_all(&data).unwrap();
    let source = data.join("a.AVI");
    std::fs::write(&source, b"x").unwrap();
    let meta = std::fs::metadata(&source).unwrap();
    let modified = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap();
    let mut before = source.as_os_str().as_encoded_bytes().to_vec();
    before.extend(1u64.to_le_bytes());
    before.extend(modified.as_nanos().to_le_bytes());
    let name = |key: &[u8]| data.join("proxies").join(format!("{:016x}.mp4", fnv(key)));
    let now = proxy_path(&data, &source).unwrap();
    assert_ne!(now, name(&before));
    before.push(1);
    assert_ne!(now, name(&before));
}
