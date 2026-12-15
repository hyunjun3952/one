//! Subtitle files read and written, and the question before the ones there are replaced.
use super::*;

/// What would replace the subtitles.
pub(crate) enum Replace {
    Import(std::path::PathBuf),
    Recognise,
}

impl App {
    pub fn import_subtitles(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("자막", &["srt"]).pick_file() else {
            return;
        };
        self.request_subtitles(Replace::Import(path), &self.ctx.clone());
    }

    /// Brings new subtitles, asking first when there are some that would go.
    pub(crate) fn request_subtitles(&mut self, what: Replace, ctx: &egui::Context) {
        if self.editor.project.subtitles.is_empty() {
            self.bring_subtitles(what, ctx);
        } else {
            self.speech.ask_replace = Some(what);
        }
    }

    pub(crate) fn bring_subtitles(&mut self, what: Replace, ctx: &egui::Context) {
        match what {
            Replace::Import(path) => self.import_srt(&path),
            Replace::Recognise => self.listen(ctx, Purpose::Subtitles),
        }
    }

    pub fn ask_replace_ui(&mut self, ctx: &egui::Context) {
        if self.speech.ask_replace.is_none() {
            return;
        }
        let mut answer = None;
        crate::chrome::dialog(ctx, "자막 바꾸기").show(ctx, |ui| {
            ui.label("지금 있는 자막은 손본 것까지 모두 새 자막으로 바뀝니다.");
            ui.label("바꾼 뒤에도 실행 취소로 되돌릴 수 있습니다.");
            crate::chrome::footer(ui, |ui| {
                if ui.add(crate::chrome::primary("바꾸기")).clicked() {
                    answer = Some(true);
                }
                if ui.button("취소").clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer
            && let Some(what) = self.speech.ask_replace.take()
            && yes
        {
            self.bring_subtitles(what, ctx);
        }
    }

    pub(crate) fn read_srt(path: &std::path::Path) -> anyhow::Result<Vec<Cue>> {
        let bytes = std::fs::read(path)?;
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            // Korean Windows tools write CP949, or UTF-16 with a mark at the start.
            Err(e) => {
                let (text, _, broken) = encoding_rs::EUC_KR.decode(e.as_bytes());
                anyhow::ensure!(
                    !broken,
                    "글자 인코딩을 알 수 없습니다 (UTF-8, UTF-16, CP949를 읽습니다)"
                );
                text.into_owned()
            }
        };
        srt::parse(&text)
    }

    pub(crate) fn import_srt(&mut self, path: &std::path::Path) {
        match Self::read_srt(path) {
            Ok(cues) => {
                self.message = format!("자막 {}개를 가져왔습니다", cues.len());
                self.timeline.cue = None;
                self.editor.edit(|p| p.set_cues(cues));
            }
            Err(e) => self.fail(format!("자막을 가져올 수 없습니다: {e:#}")),
        }
    }

    pub fn import_translation(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("자막", &["srt"]).pick_file() else {
            return;
        };
        self.add_translation_from(&path);
    }

    pub(crate) fn add_translation_from(&mut self, path: &std::path::Path) {
        let lines = match Self::read_srt(path) {
            Ok(lines) => lines,
            Err(e) => return self.fail(format!("번역을 가져올 수 없습니다: {e:#}")),
        };
        // Checked on a copy first, so a wrong count leaves no undo step.
        if let Err(e) = self.editor.project.clone().add_translation(&lines) {
            return self.fail(format!("번역을 붙일 수 없습니다: {e:#}"));
        }
        self.editor.edit(|p| {
            let _ = p.add_translation(&lines);
        });
        self.message = "번역을 자막 아래 줄에 붙였습니다".into();
    }

    pub fn export_subtitles(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("자막", &["srt"])
            .set_file_name("subtitles.srt")
            .save_file()
        {
            self.save_text(&path, &srt::format(&self.editor.project.subtitles));
        }
    }

    /// Writes a text export, never over a media file or a project.
    pub(crate) fn save_text(&mut self, path: &std::path::Path, text: &str) {
        let is_source = self.editor.project.media.iter().any(|m| m.path == path);
        let result = if is_source || load(path).is_ok() {
            Err(std::io::Error::other("원본이나 프로젝트 파일입니다"))
        } else {
            std::fs::write(path, text)
        };
        match result {
            Ok(()) => self.message = format!("저장했습니다: {}", path.display()),
            Err(e) => self.fail(format!("저장하지 못했습니다: {e}")),
        }
    }
}
