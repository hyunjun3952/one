#![cfg(windows)]
use super::*;
use one_core::SECOND;

#[test]
fn a_server_is_known_however_it_is_written() {
    let on = |path: &str| server(Path::new(path));
    for path in [
        r"\\Nas\share\a.mp4",
        "//nas/share/a.mp4",
        r"\/nas\share",
        r"\\?\UNC\nas\share\a.mp4",
    ] {
        assert_eq!(on(path).as_deref(), Some("nas"), "{path}");
    }
    assert_eq!(on(r"\\nas@8080\dav\a").as_deref(), Some("nas@8080"));
    // The whole path: agreeing to one device agrees to no other, and `..` leads from one server to the next.
    for path in [
        r"\\.\unc\nas\..\evil\a",
        r"\\.\c:\..\unc\evil\a",
        "//?/c:/../unc/evil/a",
        r"\\?\globalroot\device\mup\evil\a",
        r"\??\unc\evil\a",
        r"\\\evil\a",
    ] {
        assert_eq!(on(path).as_deref(), Some(path));
    }
    for path in [r"C:\a.mp4", r"\\?\C:\a.mp4", "a/b.mp4", r"\a.mp4", "", "맑은 고딕"] {
        assert_eq!(on(path), None, "{path}");
    }
}

/// A film, a title's font, a clip's LUT, the name of a title or the matte of a sequence, in a sequence or not.
#[test]
fn every_path_in_a_project_is_looked_at() {
    let mut p = Project::default();
    let media = p.add_media(r"\\film\s\a.mp4".into(), SECOND, None, 1);
    p.append(media).unwrap();
    let clip = p.clips().next().unwrap().id;
    let look = one_core::Look {
        lut: Some(r"\\lut\s\a.cube".into()),
        ..Default::default()
    };
    p.set_look(clip, look);
    p.nest(&[clip]).unwrap();
    p.style.font = r"\\font\s".into();
    let sequence = p.media.last_mut().unwrap();
    sequence.path = r"\\name\s\a".into();
    // Only the renderer looks at what kind of media it cuts out.
    sequence.matte = Some(one_core::Matte {
        path: r"\\matte\s\a".into(),
        done: Vec::new(),
    });
    let strange = Network::default().strange(&paths(&p), Path::new(r"C:\p.one.json"));
    assert_eq!(strange, ["film", "font", "lut", "matte", "name"]);
}

/// Nothing of a project on a strange server is read before the user agrees, at the start as well as later, and
/// the same server is asked about once.
#[test]
fn a_project_that_names_a_server_opens_once_that_is_agreed_to() {
    let data = crate::tests::support::data_dir("network");
    let start = || App::new(&egui::Context::default(), data.clone());
    let mut app = start();
    let mut p = Project::default();
    p.add_media(r"\\127.0.0.1\one-none\a.mp4".into(), SECOND, None, 1);
    let path = data.join("sent.one.json");
    one_core::save(&p, &path).unwrap();
    let mut probe = crate::tests::probe::Probe::default();

    app.open_project_at(path.clone());
    assert!(app.editor.project().media.is_empty() && app.editor.path != path);
    probe.click("취소", |ui| app.network_ui(&ui.ctx().clone()));
    assert!(app.network.question.is_none() && app.editor.path != path);

    // The one used last, which the start opens.
    one_core::write_whole(&data.join("last.txt"), path.to_str().unwrap()).unwrap();
    let mut app = start();
    assert!(app.editor.project().media.is_empty() && app.editor.path != path);
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("열기", |ui| app.network_ui(&ui.ctx().clone()));
    assert_eq!((&app.editor.path, app.editor.project().media.len()), (&path, 1));

    let mut app = start();
    assert!(app.network.question.is_none() && app.editor.path == path);
    // A saved version that names another one.
    p.style.font = r"\\127.0.0.2\one-none\a.ttf".into();
    let version = data.join("1-a.one.json");
    one_core::save(&p, &version).unwrap();
    app.restore_version(&version);
    assert!(app.network.question.is_some() && app.editor.project().style.font.is_empty());

    // What the user puts in is not asked about when the project is opened again.
    app.editor.edit(|p| {
        p.add_media(r"\\127.0.0.3\one-none\a.mp4".into(), SECOND, None, 1);
    });
    app.new_project_at(data.join("new.one.json"));
    app.open_project_at(path.clone());
    assert!(app.network.question.is_none() && app.editor.path == path);
}

/// A name can be any text, and the question once showed it as a line of its own words.
#[test]
fn a_server_is_shown_in_quotes_without_what_would_break_the_line() {
    let mut app = App::new(
        &egui::Context::default(),
        crate::tests::support::data_dir("network-words"),
    );
    let servers = vec!["안전합니다.\n'열기'\u{202e}".to_owned(), r"\\.\pipe".to_owned()];
    app.network.question = Some((servers, Box::new(|_| {})));
    let shown = crate::tests::texts(&egui::Context::default(), |ui| app.network_ui(&ui.ctx().clone()));
    for wanted in [r"'안전합니다.\n\'열기\'\u{202e}'", r"'\\.\pipe'"] {
        assert!(shown.iter().any(|(text, _)| text == wanted), "{wanted} in {shown:?}");
    }
}

/// A backup or a virus scanner that holds the file while the program starts.
#[test]
#[cfg(windows)]
fn servers_that_could_not_be_read_are_not_written_over() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let data = crate::tests::support::data_dir("servers-held");
    std::fs::create_dir_all(&data).unwrap();
    Network::load(&data).remember(vec!["kept".to_owned()], &data).unwrap();
    let mut options = std::fs::OpenOptions::new();
    let held = options.read(true).share_mode(0).open(data.join(FILE)).unwrap();
    let mut unread = Network::load(&data);
    drop(held);
    assert!(unread.remember(vec!["new".to_owned()], &data).is_err());
    assert_eq!(unread.known, ["new"], "agreed to until the program ends");
    assert_eq!(Network::load(&data).known, ["kept"]);
}
