//! Subtitles: the text and look of the selected cue, files, speech recognition, and the preview.
mod files;
mod fonts;
mod speech;

use crate::App;
use crate::inspector::finished;
use crate::job::Job;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, vec2};
pub(crate) use files::Replace;
pub(crate) use fonts::font_picker;
use one_core::{Cue, Project, SubtitleStyle, Time, load, srt};
use one_media::{Bitmap, Whisper};
pub(crate) use speech::{Fetching, Listening, Purpose, Script};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// What a recognition result depends on: where every clip sits and what part of its file it plays.
fn timing(p: &Project) -> Vec<(u32, u32, Time, Time, Time, i32)> {
    let clips = p.tracks.iter().flat_map(|t| &t.clips);
    clips
        .map(|c| (c.media, c.stream, c.start, c.source_in, c.duration, c.speed))
        .collect()
}

/// The preview's copy of the subtitle bitmap on the GPU.
#[derive(Default)]
pub struct Overlay {
    renderer: one_media::Subtitles,
    texture: Option<(Arc<Bitmap>, egui::TextureHandle)>,
}

/// What `chrome::footer` with one button takes under the content.
fn footer_height(ui: &egui::Ui) -> f32 {
    4.0 + 6.0 + ui.spacing().interact_size.y + 3.0 * ui.spacing().item_spacing.y
}

impl App {
    pub fn subtitle_controls(&mut self, ui: &mut egui::Ui) {
        let Some(start) = self.timeline.cue else { return };
        let Some(cue) = self.editor.project.subtitles.iter().find(|c| c.start == start) else {
            return;
        };
        let text = cue.text.clone();
        // Folded away, there would be no box to type in.
        if self.timeline.type_cue {
            self.view.closed.retain(|c| c != "자막");
        }
        self.section(ui, "자막", "자막", |app, ui| {
            let mut text = text;
            let mut edit = egui::TextEdit::multiline(&mut text).desired_rows(3).show(ui);
            let field = edit.response.response;
            // Asked for after the field is drawn: the key that added the cue is not typed into it.
            if std::mem::take(&mut app.timeline.type_cue) {
                field.request_focus();
                let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
                edit.state.cursor.set_char_range(Some(all));
                edit.state.store(ui.ctx(), field.id);
            }
            if field.changed() {
                app.set_cue_text(start, &text);
            }
            if field.lost_focus() {
                app.editor.finish_gesture();
            }
            if ui.button("자막 지우기").clicked() {
                app.delete_cue();
            }
        });
        self.section(ui, "자막 모양", "모양 (모든 자막)", |app, ui| {
            app.style_presets(ui);
            let mut style = app.editor.project.style.clone();
            ui.horizontal_wrapped(|ui| {
                for (name, preset) in SubtitleStyle::presets() {
                    if ui.button(name).clicked() {
                        let font = std::mem::take(&mut style.font);
                        app.editor.edit(|p| p.style = SubtitleStyle { font, ..preset });
                        style = app.editor.project.style.clone();
                    }
                }
            });
            if let Some(font) = font_picker(ui, "subtitle font", &app.editor.project.style.font) {
                app.editor.edit(|p| p.style.font = font);
                style = app.editor.project.style.clone();
            }
            let mut responses = Vec::new();
            for (value, range, name) in [
                (&mut style.size, 0.03..=0.15, "크기 %"),
                (&mut style.bottom, 0.1..=1.0, "높이 %"),
                (&mut style.outline, 0.0..=0.15, "외곽선 %"),
                (&mut style.shadow, 0.0..=0.15, "그림자 %"),
                (&mut style.background, 0.0..=1.0, "배경 %"),
            ] {
                crate::inspector::slider(ui, &mut responses, value, range, name, 100.0);
            }
            let mut coloured = false;
            for (value, name) in [(&mut style.color, "글자색"), (&mut style.outline_color, "외곽선색")] {
                ui.horizontal(|ui| {
                    coloured |= ui.color_edit_button_srgb(value).changed();
                    ui.label(name);
                });
            }
            ui.horizontal(|ui| {
                let mut on = style.highlight.is_some();
                let toggled = ui
                    .checkbox(&mut on, "말하는 단어 강조")
                    .on_hover_text("말하는 순서에 맞춰 단어 색을 바꿉니다. 글자 수로 시간을 나눠 추정합니다")
                    .changed();
                if toggled {
                    let highlight = on.then_some([255, 225, 60]);
                    app.editor.edit(|p| p.style.highlight = highlight);
                    style.highlight = highlight;
                }
                if let Some(colour) = &mut style.highlight {
                    coloured |= ui.color_edit_button_srgb(colour).changed();
                }
            });
            let held = ui.input(|i| i.pointer.any_down());
            app.pick(coloured.then(|| style.clone()), held);
            if responses.iter().any(|r| r.changed()) {
                let style = style.clamped();
                app.adjust(|p| p.style = style);
            }
            if responses.iter().any(finished) {
                app.editor.finish_gesture();
            }
        });
    }

    /// Only the text: times from files and speech fall between frames and must not move.
    pub(crate) fn set_cue_text(&mut self, start: Time, text: &str) {
        self.adjust(|p| {
            if let Some(c) = p.subtitles.iter_mut().find(|c| c.start == start && c.text != text) {
                // The heard word times were of the old words.
                (c.text, c.words) = (text.to_owned(), Vec::new());
            }
        });
    }

    /// The colour picker reports changes but no end of a drag: the step ends when the button is up.
    pub(crate) fn pick(&mut self, style: Option<SubtitleStyle>, held: bool) {
        if let Some(style) = style {
            self.view.picking = true;
            self.adjust(|p| p.style = style);
        }
        if self.view.picking && !held {
            self.view.picking = false;
            self.editor.finish_gesture();
        }
    }

    pub fn delete_cue(&mut self) {
        let Some(start) = self.timeline.cue.take() else { return };
        self.editor.edit(|p| {
            if let Some(i) = p.subtitles.iter().position(|c| c.start == start) {
                p.remove_cue(i);
            }
        });
    }

    /// Draws the cue at the playhead over the preview, from the same bitmap as the export.
    pub fn paint_subtitle(&mut self, ui: &egui::Ui, canvas: egui::Rect) -> Option<egui::Rect> {
        let p = &self.editor.project;
        let size = p.size;
        let cue = p.subtitle_at(self.playhead)?;
        let word = Some(cue.word_at(self.playhead - cue.start));
        let bitmap = match self.overlay.renderer.bitmap_at(&cue.text, &p.style, size, word) {
            Ok(Some(b)) => b,
            Ok(None) => return None,
            Err(e) => {
                self.fail(format!("자막을 그릴 수 없습니다: {e:#}"));
                return None;
            }
        };
        if self
            .overlay
            .texture
            .as_ref()
            .is_none_or(|t| !Arc::ptr_eq(&t.0, &bitmap))
        {
            let image = egui::ColorImage::from_rgba_unmultiplied([bitmap.width, bitmap.height], &bitmap.rgba);
            let texture = ui.ctx().load_texture("subtitle", image, Default::default());
            self.overlay.texture = Some((bitmap.clone(), texture));
        }
        let scale = canvas.width() / size.0 as f32;
        let at = canvas.min + vec2(bitmap.x as f32, bitmap.y as f32) * scale;
        let rect = egui::Rect::from_min_size(at, vec2(bitmap.width as f32, bitmap.height as f32) * scale);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let texture = self.overlay.texture.as_ref().unwrap().1.id();
        ui.painter()
            .with_clip_rect(canvas)
            .image(texture, rect, uv, Color32::WHITE);
        Some(rect)
    }

    /// Selects the cue that is on screen and puts the keyboard in its text.
    pub(crate) fn edit_cue_at_playhead(&mut self, ctx: &egui::Context) {
        let Some(start) = self.editor.project.subtitle_at(self.playhead).map(|c| c.start) else {
            return;
        };
        self.pause();
        (self.timeline.cue, self.timeline.type_cue) = (Some(start), true);
        self.timeline.selected.clear();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::Purpose;
    use super::Replace;
    use super::fonts::latin_only;
    use super::speech::Recognised;
    use eframe::egui;

    fn app(name: &str) -> crate::App {
        let data = crate::tests::support::data_dir(name);
        crate::App::new(&egui::Context::default(), data)
    }

    #[test]
    fn only_the_fonts_without_korean_letters_are_taken_as_latin() {
        for korean in [
            "GmarketSansMedium.otf",
            "GmarketSansBold.otf",
            "KCC-Ganpan.ttf",
            "Pretendard-Bold.otf",
        ] {
            assert!(!latin_only(korean), "{korean}");
        }
        assert!(latin_only("Anton-Regular.ttf"));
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
            heard: app.editor.snapshot.clone(),
            words: Vec::new(),
            marked: Vec::new(),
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
    fn a_subtitle_file_from_a_korean_windows_tool_is_read() {
        let mut app = app("cp949");
        let file = app.data.join("a.srt");
        std::fs::create_dir_all(&app.data).unwrap();
        std::fs::write(&file, b"1\r\n00:00:00,000 --> 00:00:01,000\r\n\xbe\xc8\xb3\xe7\r\n").unwrap();
        app.import_srt(&file);
        assert_eq!(app.editor.project.subtitles[0].text, "안녕");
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
            app.editor.project.subtitles[0].text, "새것",
            "nothing there: no question"
        );
        app.set_cue_text(0, "손본 것");
        app.request_subtitles(Replace::Import(file), &ctx);
        assert_eq!(app.editor.project.subtitles[0].text, "손본 것");
        assert!(app.close_window(&ctx) && app.speech.ask_replace.is_none());
    }

    fn cue(at: i64, text: &str) -> one_core::Cue {
        one_core::Cue {
            start: at * one_core::SECOND,
            duration: one_core::SECOND,
            text: text.to_owned(),
            words: Vec::new(),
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
            heard: app.editor.snapshot.clone(),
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
            (Subtitles, Ok(Vec::new()), "알아들은 말이 없습니다"),
            (Subtitles, Ok(vec![cue(1, "안녕")]), "자막 1개"),
            (Fillers, Ok(vec![cue(1, "안녕")]), "군말을 찾지 못했습니다"),
            (Fillers, Ok(vec![cue(2, "음")]), "군말 1곳"),
        ] {
            app.speech.listening = Some(heard(&app, purpose, Some(result)));
            probe.words(|ui| app.listening_ui(ui.ctx()));
            assert!(app.speech.listening.is_none());
            assert!(app.message.contains(said), "{}", app.message);
        }
        assert_eq!(app.editor.project.duration(), ten - one_core::SECOND);
        app.speech.listening = Some(heard(&app, super::Purpose::Script, Some(Ok(vec![cue(1, "하나")]))));
        probe.words(|ui| app.listening_ui(ui.ctx()));
        assert_eq!(app.speech.script.as_ref().unwrap().words.len(), 1);
        app.speech.listening = Some(heard(&app, super::Purpose::Subtitles, Some(Err("고장".to_owned()))));
        probe.words(|ui| app.listening_ui(ui.ctx()));
        assert!(crate::tests::probe::failure(&app).contains("고장"));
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
        let before = app.editor.snapshot.clone();
        app.editor.edit(|p| {
            p.split(5 * one_core::SECOND, None);
        });
        app.cut_fillers(&before, vec![cue(2, "음")]);
        assert_eq!(app.editor.project.duration(), 10 * one_core::SECOND);
        assert!(crate::tests::probe::failure(&app).contains("바뀌어"));
    }

    #[test]
    fn a_word_of_the_script_is_jumped_to_marked_and_cut_out() {
        let mut app = talking("script-cut");
        app.speech.script = Some(super::Script {
            heard: app.editor.snapshot.clone(),
            words: vec![cue(2, "하나"), cue(6, "두울")],
            marked: vec![false; 2],
        });
        let mut probe = crate::tests::probe::Probe::default();
        probe.click("두울", |ui| app.script_ui(ui.ctx()));
        assert_eq!(app.playhead, 6 * one_core::SECOND);
        probe.click_with(egui::Modifiers::COMMAND, "하나", |ui| app.script_ui(ui.ctx()));
        assert_eq!(app.speech.script.as_ref().unwrap().marked, [true, false]);
        probe.click("표시한 1개 자르기", |ui| app.script_ui(ui.ctx()));
        assert_eq!(app.editor.project.duration(), 9 * one_core::SECOND);
        // The script stays, in step with the shorter timeline.
        let script = app.speech.script.as_ref().unwrap();
        assert_eq!(script.words.len(), 1);
        assert_eq!(script.words[0].start, 5 * one_core::SECOND);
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
        for (result, said) in [(Ok(()), "받았습니다"), (Err("끊김".to_owned()), "끊김")] {
            app.speech.fetching = Some(running(Some(result)));
            probe.words(|ui| app.fetching_ui(ui.ctx()));
            assert!(app.speech.fetching.is_none());
            let told = crate::tests::probe::failure(&app) + &app.message;
            assert!(told.contains(said), "{told}");
        }
        app.speech.ask_fetch = Some(Purpose::Subtitles);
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
            assert_eq!(app.editor.project.subtitles[0].text, text);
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
        assert_eq!(app.editor.project.subtitles[0].text, "안녕\nhello");
        // Lines that do not match leave the subtitles as they are.
        std::fs::write(&file, "").unwrap();
        app.add_translation_from(&file);
        assert!(crate::tests::probe::failure(&app).contains("번역"));
        app.add_translation_from(&app.data.join("none.srt"));
        assert!(crate::tests::probe::failure(&app).contains("가져올 수 없습니다"));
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
        };
        app.editor.edit(|p| p.set_cues(vec![heard]));
        app.set_cue_text(0, "안녕 여러분");
        assert_eq!(
            app.editor.project.subtitles[0].words,
            [0, one_core::SECOND],
            "same words"
        );
        app.set_cue_text(0, "안녕하세요 여러분");
        assert!(app.editor.project.subtitles[0].words.is_empty());
    }
}
