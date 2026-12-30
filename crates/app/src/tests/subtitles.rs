use super::fonts::{font_label, row_label, writes_in_own_face};
use super::speech::Recognised;
use super::{Purpose, Replace};
use eframe::egui;

fn app(name: &str) -> crate::App {
    let data = crate::tests::support::data_dir(name);
    crate::App::new(&egui::Context::default(), data)
}

#[test]
fn the_fonts_of_the_program_have_korean_names_and_the_others_go_by_their_own() {
    for (file, label) in [
        ("Pretendard-Bold.otf", "프리텐다드 Bold"),
        ("C:\\other\\pc\\Pretendard-Regular.otf", "프리텐다드"),
        ("Somefont-Light.otf", "Somefont-Light"),
        ("", "기본 글꼴"),
    ] {
        assert_eq!(font_label(file), label, "{file}");
    }
    let info = |file: &str, label: &str| one_media::FontInfo {
        file: file.into(),
        label: label.into(),
        size: 0,
    };
    // A list row: the Korean name of a font of the program, else the name the font gives itself.
    assert_eq!(
        row_label(&info("Pretendard-Bold.otf", "Pretendard Bold")),
        "프리텐다드 Bold"
    );
    assert_eq!(row_label(&info("malgun.ttf", "맑은 고딕")), "맑은 고딕");
    assert_eq!(row_label(&info("arialbd.ttf", "Arial Bold")), "Arial Bold");
}

/// Writing a name in its font loads the whole file into the UI: a big one (a Chinese or Japanese font
/// of tens of megabytes) is not worth it for a row of a list.
#[test]
fn only_a_font_of_a_few_megabytes_writes_its_name_in_itself() {
    assert!(writes_in_own_face(200 << 10));
    assert!(writes_in_own_face(3 << 20));
    assert!(!writes_in_own_face((3 << 20) + 1));
    assert!(!writes_in_own_face(35 << 20));
}

#[test]
fn asking_again_while_downloading_only_changes_what_follows() {
    let data = crate::tests::support::data_dir("fetch-again");
    let mut app = crate::App::new(&egui::Context::default(), data);
    let dead = ("http://127.0.0.1:1/x", "");
    app.fetch_whisper_from(&egui::Context::default(), Purpose::Subtitles, dead, dead);
    // Its thread holds no decoder: a stalled download must not keep the app from closing.
    assert!(app.workers.decoding.is_empty());
    app.recognise_speech(&egui::Context::default());
    app.find_fillers(&egui::Context::default());
    assert_eq!(app.speech.ask_fetch, None);
    assert_eq!(app.speech.fetching.as_ref().unwrap().then, Some(Purpose::Fillers));
    // Another project: the download goes on, nothing runs on it afterwards.
    app.replace(crate::editor::Editor::new(
        Default::default(),
        app.data.join("b.one.json"),
    ));
    assert_eq!(app.speech.fetching.as_ref().unwrap().then, None);
}

fn scripted(name: &str) -> crate::App {
    let data = crate::tests::support::data_dir(name);
    let mut app = crate::App::new(&egui::Context::default(), data);
    app.speech.script = Some(super::Script {
        fillers: false,
        heard: app.editor.snapshot().clone(),
        words: Vec::new(),
        marked: Vec::new(),
        last: 0,
    });
    app
}

#[test]
fn escape_closes_the_script_and_the_download_question() {
    let mut app = scripted("esc-script");
    let ctx = app.ctx.clone();
    assert!(app.close_window(&ctx) && app.speech.script.is_none());
    app.speech.ask_fetch = Some(Purpose::Subtitles);
    assert!(app.close_window(&ctx) && app.speech.ask_fetch.is_none());
    assert!(!app.close_window(&ctx));
}

#[test]
fn the_script_window_keeps_its_height_with_the_button_under_it() {
    let mut app = scripted("script-size");
    let ctx = egui::Context::default();
    crate::chrome::theme(&ctx);
    let mut heights = Vec::new();
    for _ in 0..20 {
        let mut out = ctx.run_ui(Default::default(), |ui| app.script_ui(&ui.ctx().clone()));
        out.textures_delta.clear();
        heights.extend(ctx.memory(|m| m.layer_ids().find_map(|l| m.area_rect(l.id)).map(|r| r.height())));
    }
    assert_eq!(heights[5], heights[heights.len() - 1], "{heights:?}");
}

#[test]
fn invalid_srt_times_leave_existing_subtitles_alone() {
    let mut app = with_cues("invalid-times", &[(1, "기존")]);
    let file = app.data.join("bad.srt");
    std::fs::create_dir_all(&app.data).unwrap();
    std::fs::write(&file, "1\n00:00:02,000 --> 00:00:01,000\nnew").unwrap();
    app.import_subtitles_from(&file);
    assert_eq!(app.editor.project().subtitles[0].text, "기존");
}

#[test]
fn srt_entries_left_out_are_mentioned() {
    let mut app = app("skipped-times");
    let file = app.data.join("a.srt");
    std::fs::create_dir_all(&app.data).unwrap();
    std::fs::write(&file, "1\n00:00:01 --> 00:00:02\na\n\n2\nsoon --> later\nb\n").unwrap();
    app.import_subtitles_from(&file);
    assert_eq!(app.editor.project().subtitles.len(), 1);
    assert!(app.message.contains("1개 제외"), "{}", app.message);
}

#[test]
fn a_subtitle_file_from_a_korean_windows_tool_is_read() {
    let mut app = app("cp949");
    let file = app.data.join("a.srt");
    std::fs::create_dir_all(&app.data).unwrap();
    std::fs::write(&file, b"1\r\n00:00:00,000 --> 00:00:01,000\r\n\xbe\xc8\xb3\xe7\r\n").unwrap();
    app.import_subtitles_from(&file);
    assert_eq!(app.editor.project().subtitles[0].text, "안녕");
}

#[test]
fn a_subtitle_file_is_read_in_its_encoding_or_refused() {
    let mut app = with_cues("encodings", &[(1, "기존")]);
    std::fs::create_dir_all(&app.data).unwrap();
    let file = app.data.join("a.srt");
    let text = "1\n00:00:00,000 --> 00:00:01,000\n안녕\n";
    let wide = |mark: &str| -> Vec<u8> {
        format!("{mark}{text}")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    // UTF-16 without its mark, and more than any film has.
    for bytes in [wide(""), vec![b' '; (16 << 20) + 1]] {
        std::fs::write(&file, bytes).unwrap();
        app.import_subtitles_from(&file);
        assert_eq!(app.editor.project().subtitles[0].text, "기존");
    }
    std::fs::write(&file, wide("\u{feff}")).unwrap();
    app.import_subtitles_from(&file);
    assert_eq!(app.editor.project().subtitles[0].text, "안녕");
}

#[test]
fn subtitles_go_out_in_every_format_and_come_back() {
    let mut app = with_cues("formats", &[(1, "안녕 <3"), (4, "R&D\n둘째 줄")]);
    let before = app.editor.project().subtitles.clone();
    std::fs::create_dir_all(&app.data).unwrap();
    for format in one_core::SubtitleFormat::ALL {
        let file = app.data.join("out").with_extension(format.extension());
        app.write_subtitles(&file, format);
        app.import_subtitles_from(&file);
        assert_eq!(app.editor.project().subtitles, before, "{}", app.message);
    }
    // What most `.smi` files are written in.
    let old =
        b"<SAMI><BODY>\r\n<SYNC Start=1000><P Class=KRCC>\xbe\xc8\xb3\xe7\r\n<SYNC Start=2000><P Class=KRCC>&nbsp;";
    let file = app.data.join("old.smi");
    std::fs::write(&file, old).unwrap();
    app.import_subtitles_from(&file);
    assert_eq!(app.editor.project().subtitles[..], [cue(1, "안녕")]);
}

#[test]
fn subtitles_that_are_there_are_replaced_only_after_asking() {
    let mut app = app("replace-subtitles");
    let file = app.data.join("a.srt");
    std::fs::create_dir_all(&app.data).unwrap();
    std::fs::write(&file, "1\n00:00:00,000 --> 00:00:01,000\n새것\n").unwrap();
    let ctx = app.ctx.clone();
    app.request_subtitles(Replace::Import(file.clone()), &ctx);
    assert_eq!(
        app.editor.project().subtitles[0].text,
        "새것",
        "nothing there: no question"
    );
    app.set_cue_text(0, "손본 것");
    app.request_subtitles(Replace::Import(file), &ctx);
    assert_eq!(app.editor.project().subtitles[0].text, "손본 것");
    assert!(app.close_window(&ctx) && app.speech.ask_replace.is_none());
}

fn cue(at: i64, text: &str) -> one_core::Cue {
    one_core::Cue {
        start: at * one_core::SECOND,
        duration: one_core::SECOND,
        text: text.to_owned(),
        words: Vec::new(),
        style: Default::default(),
    }
}

/// An app with 10 s of sound on the timeline.
fn talking(name: &str) -> crate::App {
    let mut app = app(name);
    app.editor.edit(|p| {
        let m = p.add_media("a.mp4".into(), 10 * one_core::SECOND, None, 1);
        p.append(m);
    });
    app
}

fn heard(app: &crate::App, purpose: super::Purpose, result: Option<Recognised>) -> super::Listening {
    let work = crate::job::Job::default();
    if let Some(result) = result {
        work.worker().finish(result);
    }
    super::Listening {
        progress: Default::default(),
        inside: app.editor.open_chain(),
        heard: app.editor.snapshot().clone(),
        work,
        purpose,
    }
}

#[test]
fn what_was_heard_becomes_subtitles_a_script_or_cuts() {
    use super::Purpose::{Fillers, Subtitles};
    let mut app = talking("heard");
    let mut probe = crate::tests::probe::Probe::default();
    let ten = 10 * one_core::SECOND;
    for (purpose, result, said) in [
        (Subtitles, Ok(Vec::new()), "인식된 말이 없으니"),
        (Subtitles, Ok(vec![cue(1, "안녕")]), "자막 1개"),
        (Fillers, Ok(vec![cue(1, "안녕")]), "군말 없음"),
        (Fillers, Ok(vec![cue(2, "음")]), "군말 1곳"),
    ] {
        app.speech.listening = Some(heard(&app, purpose, Some(result)));
        probe.words(|ui| app.listening_ui(ui.ctx()));
        assert!(app.speech.listening.is_none());
        assert!(app.message.contains(said), "{}", app.message);
    }
    assert_eq!(app.editor.project().duration(), ten);
    assert!(app.speech.script.as_ref().unwrap().fillers);
    probe.click("표시한 1개 삭제", |ui| app.script_ui(ui.ctx()));
    assert_eq!(app.editor.project().duration(), ten - one_core::SECOND);
    app.speech.listening = Some(heard(&app, super::Purpose::Script, Some(Ok(vec![cue(1, "하나")]))));
    probe.words(|ui| app.listening_ui(ui.ctx()));
    assert_eq!(app.speech.script.as_ref().unwrap().words.len(), 1);
    app.speech.listening = Some(heard(&app, super::Purpose::Subtitles, Some(Err("고장".to_owned()))));
    probe.words(|ui| app.listening_ui(ui.ctx()));
    assert!(crate::tests::probe::failure(&app).contains("고장"));
}

/// Background removal waits the same way.
#[test]
fn what_was_heard_waits_until_its_timeline_is_open_again() {
    use crate::keys::Action;
    let mut app = talking("heard-outside");
    app.timeline.selected = app.editor.project().clips().map(|c| c.id).collect();
    app.run(Action::Nest);
    app.speech.listening = Some(heard(&app, super::Purpose::Subtitles, Some(Ok(vec![cue(1, "안녕")]))));
    app.run(Action::OpenSequence);
    assert!(app.editor.nested());
    let mut probe = crate::tests::probe::Probe::default();
    assert!(probe.shows("시작한 시퀀스로 돌아가면", |ui| app.listening_ui(ui.ctx())));
    app.run(Action::CloseSequence);
    app.listening_done();
    assert!(app.speech.listening.is_none());
    assert_eq!(app.editor.project().subtitles.len(), 1);
    // The sequence that was listened to is taken back: nothing is left to wait for.
    app.run(Action::OpenSequence);
    app.speech.listening = Some(heard(&app, super::Purpose::Fillers, Some(Ok(vec![cue(1, "음")]))));
    app.run(Action::CloseSequence);
    app.run(Action::Delete);
    app.listening_done();
    assert!(app.speech.listening.is_none());
    assert!(crate::tests::probe::failure(&app).contains("없어져"));
}

#[test]
fn listening_says_what_it_is_for_and_can_be_cancelled() {
    use super::Purpose::{Fillers, Script, Subtitles};
    let mut app = talking("listening");
    for (purpose, title) in [
        (Subtitles, "자동 자막"),
        (Fillers, "군말 삭제"),
        (Script, "대본으로 편집"),
    ] {
        let job = heard(&app, purpose, None);
        let worker = job.work.worker();
        app.speech.listening = Some(job);
        let mut probe = crate::tests::probe::Probe::default();
        assert!(probe.shows(title, |ui| app.listening_ui(ui.ctx())));
        probe.click("취소", |ui| app.listening_ui(ui.ctx()));
        assert!(app.speech.listening.is_none() && worker.cancelled());
    }
}

#[test]
fn hesitations_are_not_cut_from_a_timeline_that_changed_meanwhile() {
    let mut app = talking("stale-fillers");
    let before = app.editor.snapshot().clone();
    app.editor.edit(|p| {
        p.split(5 * one_core::SECOND, None);
    });
    app.review_fillers(&before, vec![cue(2, "음")]);
    assert_eq!(app.editor.project().duration(), 10 * one_core::SECOND);
    assert!(crate::tests::probe::failure(&app).contains("바뀌어"));
}

#[test]
fn filler_candidates_are_discarded_after_relink_or_speed_ramp_changes() {
    let mut app = talking("filler-source-change");
    let before = app.editor.snapshot().clone();
    app.editor.edit(|p| p.media[0].path = "replacement.wav".into());
    app.review_fillers(&before, vec![cue(2, "음")]);
    assert!(app.speech.script.is_none());
    assert!(crate::tests::probe::failure(&app).contains("바뀌어"));

    let before = app.editor.snapshot().clone();
    app.editor
        .edit(|p| p.tracks[1].clips[0].ramp = Some(one_core::NORMAL * 3 / 2));
    app.review_fillers(&before, vec![cue(2, "음")]);
    assert!(app.speech.script.is_none());
    assert!(crate::tests::probe::failure(&app).contains("바뀌어"));
}

#[test]
fn a_word_of_the_script_is_jumped_to_marked_and_cut_out() {
    let mut app = talking("script-cut");
    app.speech.script = Some(super::Script {
        fillers: false,
        heard: app.editor.snapshot().clone(),
        words: vec![cue(2, "하나"), cue(6, "두울")],
        marked: vec![false; 2],
        last: 0,
    });
    let mut probe = crate::tests::probe::Probe::default();
    probe.click("두울", |ui| app.script_ui(ui.ctx()));
    assert_eq!(app.playhead, 6 * one_core::SECOND);
    probe.click_with(egui::Modifiers::COMMAND, "하나", |ui| app.script_ui(ui.ctx()));
    assert_eq!(app.speech.script.as_ref().unwrap().marked, [true, false]);
    probe.click("표시한 1개 삭제", |ui| app.script_ui(ui.ctx()));
    assert_eq!(app.editor.project().duration(), 9 * one_core::SECOND);
    // The script stays, in step with the shorter timeline.
    let script = app.speech.script.as_ref().unwrap();
    assert_eq!(script.words.len(), 1);
    assert_eq!(script.words[0].start, 5 * one_core::SECOND);
}

/// The subtitles count the pause and the hesitation before a word as that word: it is still said.
#[test]
fn only_what_was_cut_out_leaves_the_subtitles() {
    let words = |app: &crate::App| app.editor.project().subtitles[0].text.clone();
    let mut app = talking("words-cut");
    let s = one_core::SECOND;
    app.editor.edit(|p| {
        p.set_cues(vec![one_core::Cue {
            start: 0,
            duration: 8 * s,
            text: "하나 음, 두울 세엣".to_owned(),
            words: vec![0, 2 * s, 4 * s, 6 * s],
            style: Default::default(),
        }]);
    });
    app.cut_silences(&[(4 * s, 5 * s)]);
    assert_eq!(words(&app), "하나 음, 두울 세엣");
    app.review_fillers(&app.editor.snapshot().clone(), vec![cue(2, "음"), cue(4, "어")]);
    app.cut_script();
    assert_eq!(words(&app), "하나 두울 세엣");
    app.speech.script = Some(super::Script {
        fillers: false,
        heard: app.editor.snapshot().clone(),
        words: vec![cue(0, "하나")],
        marked: vec![true],
        last: 0,
    });
    app.cut_script();
    assert_eq!(words(&app), "두울 세엣");
    app.editor.undo();
    assert_eq!(words(&app), "하나 두울 세엣");
}

#[test]
fn a_download_shows_how_far_it_is_and_ends_in_a_message() {
    let mut app = app("download-window");
    let running = |result| {
        let work = crate::job::Job::default();
        if let Some(result) = result {
            work.worker().finish(result);
        }
        super::Fetching {
            progress: std::sync::Arc::new(std::sync::Mutex::new(("모델".to_owned(), 5_000_000, Some(10_000_000)))),
            work,
            then: None,
        }
    };
    let mut probe = crate::tests::probe::Probe::default();
    let job = running(None);
    let worker = job.work.worker();
    app.speech.fetching = Some(job);
    assert!(probe.shows("모델 5 / 10 MB", |ui| app.fetching_ui(ui.ctx())));
    probe.click("취소", |ui| app.fetching_ui(ui.ctx()));
    assert!(app.speech.fetching.is_none() && worker.cancelled());
    for (result, said) in [(Ok(()), "구성 요소 받음"), (Err("끊김".to_owned()), "끊김")] {
        app.speech.fetching = Some(running(Some(result)));
        probe.words(|ui| app.fetching_ui(ui.ctx()));
        assert!(app.speech.fetching.is_none());
        let told = crate::tests::probe::failure(&app) + &app.message;
        assert!(told.contains(said), "{told}");
    }
    app.speech.ask_fetch = Some(Purpose::Subtitles);
    assert!(probe.shows("CPU로 받기", |ui| app.ask_fetch_ui(ui.ctx())));
    // The GPU build of whisper.cpp is fetched on Windows only.
    assert_eq!(
        probe.shows("NVIDIA GPU용 받기", |ui| app.ask_fetch_ui(ui.ctx())),
        cfg!(windows)
    );
    probe.click("취소", |ui| app.ask_fetch_ui(ui.ctx()));
    assert_eq!(app.speech.ask_fetch, None);
}

#[test]
fn the_question_before_replacing_subtitles_is_answered_either_way() {
    let mut app = app("replace-answer");
    std::fs::create_dir_all(&app.data).unwrap();
    let file = app.data.join("a.srt");
    std::fs::write(&file, "1\n00:00:00,000 --> 00:00:01,000\n새것\n").unwrap();
    app.editor.edit(|p| p.set_cues(vec![cue(0, "지금 것")]));
    let mut probe = crate::tests::probe::Probe::default();
    for (answer, text) in [("취소", "지금 것"), ("바꾸기", "새것")] {
        app.speech.ask_replace = Some(Replace::Import(file.clone()));
        probe.click(answer, |ui| app.ask_replace_ui(ui.ctx()));
        assert!(app.speech.ask_replace.is_none());
        assert_eq!(app.editor.project().subtitles[0].text, text);
    }
}

#[test]
fn a_translation_goes_under_the_lines_and_text_is_not_written_over_a_source() {
    let mut app = talking("translation");
    std::fs::create_dir_all(&app.data).unwrap();
    app.editor.edit(|p| p.set_cues(vec![cue(1, "안녕")]));
    let file = app.data.join("en.srt");
    std::fs::write(&file, "1\n00:00:01,000 --> 00:00:02,000\nhello\n").unwrap();
    app.add_translation_from(&file);
    assert_eq!(app.editor.project().subtitles[0].text, "안녕\nhello");
    // Lines that do not match leave the subtitles as they are.
    std::fs::write(&file, "").unwrap();
    app.add_translation_from(&file);
    assert!(crate::tests::probe::failure(&app).contains("번역"));
    app.add_translation_from(&app.data.join("none.srt"));
    assert!(crate::tests::probe::failure(&app).contains("가져오기 실패"));
    let out = app.data.join("out.txt");
    app.save_text(&out, "글");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "글");
    app.save_text("a.mp4".as_ref(), "글");
    assert!(crate::tests::probe::failure(&app).contains("원본"));
}

#[test]
fn typing_over_a_heard_cue_drops_its_word_times() {
    let mut app = app("retyped");
    let heard = one_core::Cue {
        start: 0,
        duration: 2 * one_core::SECOND,
        text: "안녕 여러분".to_owned(),
        words: vec![0, one_core::SECOND],
        style: Default::default(),
    };
    app.editor.edit(|p| p.set_cues(vec![heard]));
    app.set_cue_text(0, "안녕 여러분");
    assert_eq!(
        app.editor.project().subtitles[0].words,
        [0, one_core::SECOND],
        "same words"
    );
    app.set_cue_text(0, "안녕하세요 여러분");
    assert!(app.editor.project().subtitles[0].words.is_empty());
}

/// An app with a cue of one second at each of the seconds, all of them on a 100 s timeline.
fn with_cues(name: &str, cues: &[(i64, &str)]) -> crate::App {
    let mut app = app(name);
    app.editor.edit(|p| {
        let id = p.add_media("v.mp4".into(), 100 * one_core::SECOND, None, 1);
        p.append(id);
        for &(at, text) in cues {
            p.add_cue(at * one_core::SECOND, one_core::SECOND, text);
        }
    });
    app
}

#[test]
fn the_cue_list_shows_time_and_words_and_the_find_box_keeps_the_matching_ones() {
    let mut app = with_cues("cue-list", &[(1, "첫 자막"), (65, "Hello World"), (70, "둘째")]);
    let mut probe = crate::tests::probe::Probe::tall();
    let words = probe.words(|ui| app.subtitle_list(ui));
    let texts: Vec<_> = words.iter().map(|w| w.0.as_str()).collect();
    assert!(
        texts.contains(&"0:01  첫 자막") && texts.contains(&"1:05  Hello World"),
        "{texts:?}"
    );
    app.view.cue_find = "hELLO".to_owned();
    let words = probe.words(|ui| app.subtitle_list(ui));
    let texts: Vec<_> = words.iter().map(|w| w.0.as_str()).collect();
    assert!(texts.contains(&"1:05  Hello World"), "{texts:?}");
    assert!(
        !texts.iter().any(|t| t.contains("첫 자막") || t.contains("둘째")),
        "{texts:?}"
    );
}

#[test]
fn a_row_of_the_cue_list_goes_to_its_cue_selects_it_and_gives_it_the_keyboard() {
    let mut app = with_cues("cue-row", &[(1, "첫 자막"), (4, "넷째")]);
    let mut probe = crate::tests::probe::Probe::tall();
    // A file being watched makes way: the time is one of the timeline, not of the file.
    app.open_source(app.editor.project().media[0].id);
    probe.click("0:04  넷째", |ui| app.subtitle_list(ui));
    assert!(app.source.is_none());
    assert_eq!(app.playhead, 4 * one_core::SECOND);
    assert_eq!(app.timeline.cue, Some(4 * one_core::SECOND));
    assert!(app.timeline.type_cue, "the text box of the inspector takes the typing");
    // Typing in that box is one undo step, as before.
    app.set_cue_text(4 * one_core::SECOND, "넷째 고침");
    app.editor.finish_gesture();
    app.editor.undo();
    assert_eq!(app.editor.project().subtitles[1].text, "넷째");
}

#[test]
fn a_subtitle_is_split_at_the_playhead_and_merged_with_the_next() {
    use crate::keys::Action::{MergeSubtitle, SplitSubtitle, Undo};
    let mut app = with_cues("cue-split", &[(1, "하나 둘"), (4, "넷째")]);
    let texts = |app: &crate::App| {
        let cues = app.editor.project().subtitles.iter();
        cues.map(|c| c.text.clone()).collect::<Vec<_>>()
    };
    app.playhead = one_core::SECOND;
    assert!(!app.can(SplitSubtitle), "it begins here");
    app.playhead += one_core::SECOND / 2;
    let mut probe = crate::tests::probe::Probe::tall();
    probe.click("자막", |ui| app.menu_bar(ui));
    probe.click(SplitSubtitle.label(), |ui| app.menu_bar(ui));
    assert_eq!(texts(&app), ["하나", "둘", "넷째"]);
    // The one at the playhead, unless another is selected.
    app.run(MergeSubtitle);
    assert_eq!(texts(&app), ["하나", "둘 넷째"]);
    app.run(Undo);
    app.timeline.cue = Some(one_core::SECOND);
    app.run(MergeSubtitle);
    assert_eq!(texts(&app), ["하나 둘", "넷째"]);
    app.timeline.cue = Some(4 * one_core::SECOND);
    assert!(!app.can(MergeSubtitle), "nothing follows the last");
    app.run(Undo);
    app.run(Undo);
    assert_eq!(texts(&app), ["하나 둘", "넷째"]);
}

/// With no subtitles there is no list: the subtitle menu's greyed "자막 목록" says how to make them, once.
#[test]
fn a_timeline_without_subtitles_shows_no_list() {
    let mut app = with_cues("cue-none", &[]);
    let mut probe = crate::tests::probe::Probe::tall();
    let words = probe.words(|ui| app.subtitle_list(ui));
    assert!(words.is_empty(), "{words:?}");
}

/// The list goes under the look of the subtitles, so a long list does not push the look down.
#[test]
fn the_cue_list_comes_after_the_look() {
    let mut app = with_cues("cue-order", &[(1, "첫 자막"), (4, "넷째")]);
    app.timeline.cue = Some(one_core::SECOND);
    let mut probe = crate::tests::probe::Probe::tall();
    let words = probe.words(|ui| app.subtitle_controls(ui));
    let y = |text: &str| {
        words
            .iter()
            .find(|w| w.0.starts_with(text))
            .unwrap_or_else(|| panic!("{text} {words:?}"))
            .1
            .y
    };
    assert!(y("모든 자막 모양") < y("자막 목록"));
}

/// With nothing on the timeline there is nothing to subtitle: the empty project shows only how to start.
#[test]
fn an_empty_project_has_no_subtitle_list() {
    let mut app = app("cue-empty-project");
    app.editor.edit(|p| *p = one_core::Project::default());
    let mut probe = crate::tests::probe::Probe::tall();
    let words = probe.words(|ui| app.inspector(ui));
    assert!(!words.iter().any(|w| w.0.contains("자막 목록")), "{words:?}");
}

#[test]
fn thousands_of_cues_draw_only_the_rows_in_view() {
    let cues: Vec<(i64, String)> = (0..3000).map(|i| (i, format!("줄 {i}"))).collect();
    let cues: Vec<(i64, &str)> = cues.iter().map(|c| (c.0, c.1.as_str())).collect();
    let mut app = with_cues("cue-many", &cues);
    let mut probe = crate::tests::probe::Probe::tall();
    let words = probe.words(|ui| app.subtitle_list(ui));
    assert!(words.len() < 100, "{}", words.len());
    assert!(words.iter().any(|w| w.0.contains("줄 0")), "{words:?}");
}

#[test]
fn the_subtitle_menu_brings_the_list_up() {
    let mut app = with_cues("cue-menu", &[(1, "첫 자막")]);
    app.timeline.selected = vec![app.editor.project().clips().next().unwrap().id];
    app.view.closed = vec!["자막 목록".to_owned()];
    let mut probe = crate::tests::probe::Probe::tall();
    probe.click("자막", |ui| app.menu_bar(ui));
    probe.click("자막 목록", |ui| app.menu_bar(ui));
    assert!(
        app.timeline.selected.is_empty(),
        "the list shows when no clip is chosen"
    );
    assert!(!app.view.closed.contains(&"자막 목록".to_owned()));
    assert!(app.view.inspector);
}

/// Each recognition that came too late is kept: the user was told where.
#[test]
fn a_second_late_recognition_does_not_replace_the_first() {
    let mut app = talking("late-twice");
    let before = app.editor.snapshot().clone();
    app.editor.edit(|p| {
        p.split(5 * one_core::SECOND, None);
    });
    for text in ["하나", "둘"] {
        app.recognised(&before, vec![cue(1, text)]);
        assert!(crate::tests::probe::failure(&app).contains("따로 저장"));
    }
    let kept: Vec<String> = std::fs::read_dir(&app.data)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "srt"))
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(kept.concat().contains("하나") && kept.concat().contains("둘"));
}

/// Subtitles belong to the whole timeline: when the download ends inside a sequence they are not made there.
#[test]
fn subtitles_are_not_recognised_inside_a_sequence() {
    let mut app = talking("nested-listen");
    let clips: Vec<u32> = app.editor.project().clips().map(|c| c.id).collect();
    app.editor.edit(|p| {
        p.nest(&clips);
    });
    app.timeline.selected = vec![app.editor.project().clips().next().unwrap().id];
    app.open_sequence();
    assert!(app.editor.nested());
    app.listen(&egui::Context::default(), Purpose::Subtitles);
    assert!(app.speech.ask_fetch.is_none() && app.speech.listening.is_none());
    assert!(!crate::tests::probe::failure(&app).is_empty());
}

/// Words on a locked track would leave the script and still be heard.
#[test]
fn words_are_not_cut_while_the_voice_track_is_locked() {
    let mut app = talking("script-locked");
    app.editor.edit(|p| p.tracks[1].locked = true);
    app.speech.script = Some(super::Script {
        fillers: false,
        heard: app.editor.snapshot().clone(),
        words: vec![cue(2, "하나"), cue(6, "두울")],
        marked: vec![true, false],
        last: 0,
    });
    app.cut_script();
    assert_eq!(app.speech.script.as_ref().unwrap().words.len(), 2);
    assert!(crate::tests::probe::failure(&app).contains("잠금"));
}

/// A sentence is many words: Shift+click takes all from the word clicked last, or lets them all go.
#[test]
fn shift_click_marks_the_words_of_the_script_from_the_last_one_clicked() {
    let mut app = talking("script-range");
    app.speech.script = Some(super::Script {
        fillers: false,
        heard: app.editor.snapshot().clone(),
        words: vec![cue(0, "하나"), cue(2, "두울"), cue(4, "세엣"), cue(6, "네엣")],
        marked: vec![false; 4],
        last: 0,
    });
    let mut probe = crate::tests::probe::Probe::default();
    let mut click = |app: &mut crate::App, held, word| {
        probe.click_with(held, word, |ui| app.script_ui(ui.ctx()));
        app.speech.script.as_ref().unwrap().marked.clone()
    };
    click(&mut app, egui::Modifiers::NONE, "두울");
    assert_eq!(
        click(&mut app, egui::Modifiers::SHIFT, "네엣"),
        [false, true, true, true]
    );
    assert_eq!(app.playhead, 2 * one_core::SECOND, "marking does not jump");
    assert_eq!(click(&mut app, egui::Modifiers::SHIFT, "하나"), [true; 4], "backwards");
    click(&mut app, egui::Modifiers::NONE, "하나");
    assert_eq!(
        click(&mut app, egui::Modifiers::SHIFT, "세엣"),
        [false, false, false, true]
    );
}

#[test]
fn the_words_found_in_the_cues_are_all_replaced_in_one_undo_step() {
    let mut app = with_cues("cue-replace", &[(1, "원 편집기"), (4, "둘째"), (8, "이 원")]);
    let mut probe = crate::tests::probe::Probe::tall();
    assert!(
        !probe.shows("모두 바꾸기", |ui| app.subtitle_list(ui)),
        "nothing is looked for"
    );
    app.view.cue_find = "원".to_owned();
    app.view.cue_replace = "one".to_owned();
    probe.click("모두 바꾸기", |ui| app.subtitle_list(ui));
    let texts = |app: &crate::App| {
        let cues = app.editor.project().subtitles.iter();
        cues.map(|c| c.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(texts(&app), ["one 편집기", "둘째", "이 one"]);
    assert_eq!(app.message, "자막 2개 수정");
    app.editor.undo();
    assert_eq!(texts(&app), ["원 편집기", "둘째", "이 원"]);
}

#[test]
fn undo_in_a_cue_box_does_not_bring_in_the_text_of_another_cue() {
    let mut app = talking("cue-undo");
    app.editor.edit(|p| p.set_cues(vec![cue(1, "첫째"), cue(3, "넷째")]));
    let ctx = egui::Context::default();
    let draw = |app: &mut crate::App, events| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        crate::tests::support::frame(&ctx, input, |ui| app.subtitle_controls(ui));
    };
    for second in [1, 3] {
        app.timeline.cue = Some(second * one_core::SECOND);
        app.timeline.type_cue = true;
        for _ in 0..3 {
            draw(&mut app, vec![]);
        }
    }
    let undo = egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    draw(&mut app, vec![undo]);
    assert_eq!(app.editor.project().subtitles[1].text, "넷째");
}

#[test]
fn delete_takes_the_cue_when_the_clip_that_was_selected_is_gone() {
    let mut app = talking("cue-delete");
    app.editor.edit(|p| p.set_cues(vec![cue(1, "첫째")]));
    app.timeline.selected = vec![u32::MAX];
    app.timeline.cue = Some(one_core::SECOND);
    app.delete(false);
    assert!(app.editor.project().subtitles.is_empty());
}

#[test]
fn a_cue_gets_a_style_of_its_own_and_goes_back_to_that_of_all() {
    let mut app = app("cue-style");
    app.editor.edit(|p| {
        p.add_cue(0, one_core::SECOND, "하나");
        p.add_cue(one_core::SECOND, one_core::SECOND, "둘");
    });
    app.timeline.cue = Some(0);
    app.view.closed = vec!["자막 모양".to_owned()];
    let mut probe = crate::tests::probe::Probe::tall();
    let own = |app: &crate::App| app.editor.project().subtitles[0].style;
    probe.drag("크기 %", egui::vec2(150.0, 0.0), |ui| app.subtitle_controls(ui));
    assert!(own(&app).size.is_some(), "{:?}", own(&app));
    assert_eq!(
        (own(&app).color, own(&app).bottom),
        (None, None),
        "only what was changed"
    );
    assert_eq!(app.editor.project().subtitles[1].style, Default::default());
    assert!(!app.editor.dragging());
    app.editor.undo();
    assert_eq!(own(&app), Default::default());
    app.editor.redo();
    probe.click("기본값으로", |ui| app.subtitle_controls(ui));
    assert_eq!(own(&app), Default::default());
}
