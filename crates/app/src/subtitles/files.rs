//! Subtitle files read and written, and the question before the ones there are replaced.
use super::*;

fn only_subtitles(dialog: rfd::FileDialog) -> rfd::FileDialog {
    dialog.add_filter("자막", &["srt", "vtt", "smi"])
}

/// What would replace the subtitles.
pub(crate) enum Replace {
    Import(std::path::PathBuf),
    Recognise,
}

impl App {
    pub fn import_subtitles(&mut self) {
        self.ask_file(
            |dialog| only_subtitles(dialog).pick_file(),
            |app, path| app.request_subtitles(Replace::Import(path), &app.ctx.clone()),
        );
    }

    /// Brings new subtitles, asking first when there are some that would go.
    pub(crate) fn request_subtitles(&mut self, what: Replace, ctx: &egui::Context) {
        if self.editor.project().subtitles.is_empty() {
            self.bring_subtitles(what, ctx);
        } else {
            self.speech.ask_replace = Some(what);
        }
    }

    pub(crate) fn bring_subtitles(&mut self, what: Replace, ctx: &egui::Context) {
        match what {
            Replace::Import(path) => self.import_subtitles_from(&path),
            Replace::Recognise => self.listen(ctx, Purpose::Subtitles),
        }
    }

    pub fn ask_replace_ui(&mut self, ctx: &egui::Context) {
        if self.speech.ask_replace.is_none() {
            return;
        }
        let lines = ["직접 고친 내용을 포함해 현재 자막이 모두 새 자막으로 바뀝니다."];
        if let Some(yes) = crate::chrome::ask(ctx, "자막 바꾸기", &lines, crate::chrome::primary("바꾸기"))
            && let Some(what) = self.speech.ask_replace.take()
            && yes
        {
            self.bring_subtitles(what, ctx);
        }
    }

    pub(crate) fn read_subtitles(path: &std::path::Path) -> anyhow::Result<(Vec<Cue>, usize)> {
        // A film's subtitles are under 1 MB, and the window waits while they are read.
        anyhow::ensure!(std::fs::metadata(path)?.len() <= 16 << 20, "16MB보다 큰 자막 파일");
        let bytes = std::fs::read(path)?;
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            // Korean Windows tools write CP949, or UTF-16 with a mark at the start.
            Err(e) => {
                let (text, _, broken) = encoding_rs::EUC_KR.decode(e.as_bytes());
                anyhow::ensure!(!broken, "UTF-8, UTF-16, CP949가 아닌 인코딩");
                text.into_owned()
            }
        };
        one_core::read_cues(&text)
    }

    pub(crate) fn import_subtitles_from(&mut self, path: &std::path::Path) {
        match Self::read_subtitles(path) {
            Ok((mut cues, skipped)) => {
                cues.retain(|c| c.duration > 0);
                if cues.is_empty() {
                    self.fail("재생 시간이 올바른 자막이 없습니다".to_owned());
                    return;
                }
                self.timeline.cue = None;
                self.editor.edit(|p| p.set_cues(cues));
                self.message = format!("자막 {}개 가져옴", self.editor.project().subtitles.len());
                if skipped > 0 {
                    self.message += &format!(", 시간을 읽지 못한 {skipped}개 제외");
                }
            }
            Err(e) => self.fail(format!("자막 가져오기 실패: {e:#}")),
        }
    }

    pub fn import_translation(&mut self) {
        self.ask_file(
            |dialog| only_subtitles(dialog).pick_file(),
            |app, path| app.add_translation_from(&path),
        );
    }

    pub(crate) fn add_translation_from(&mut self, path: &std::path::Path) {
        let lines = match Self::read_subtitles(path) {
            // Cleaned up as an import is, or the counts differ for the same file.
            Ok((mut lines, _)) => {
                lines.retain(|c| c.duration > 0);
                let mut cleaned = one_core::Project::default();
                cleaned.set_cues(lines);
                cleaned.subtitles.to_vec()
            }
            Err(e) => return self.fail(format!("번역 가져오기 실패: {e:#}")),
        };
        // Checked on a copy first, so a wrong count leaves no undo step.
        if let Err(e) = self.editor.project().clone().add_translation(&lines) {
            return self.fail(format!("번역 붙이기 실패: {e:#}"));
        }
        self.editor.edit(|p| {
            let _ = p.add_translation(&lines);
        });
        self.message = "번역 추가".into();
    }

    /// The format is chosen before the dialog: Windows puts the extension of its first filter behind a typed one that
    /// no program is registered for, such as `.vtt`.
    pub fn export_subtitles(&mut self, format: SubtitleFormat) {
        let extension = format.extension();
        let name = format!("{}.{extension}", crate::bundle::stem(&self.editor.path));
        self.ask_file(
            move |dialog| {
                let dialog = dialog.add_filter(format.name(), &[extension]);
                dialog.set_file_name(name).save_file()
            },
            move |app, path| app.write_subtitles(&path, format),
        );
    }

    pub(crate) fn write_subtitles(&mut self, path: &std::path::Path, format: SubtitleFormat) {
        let text = format.write(&self.editor.project().subtitles);
        self.save_text(path, &text);
    }

    /// Whether the project uses the file: by name for one that is gone, by what it is for one spelled another way.
    pub(crate) fn is_source(&self, path: &std::path::Path) -> bool {
        let root = self.editor.root();
        root.files_read().iter().any(|f| f == path) || one_media::refuse_source(&root, path).is_err()
    }

    /// Writes a text export, never over a media file or a project.
    pub(crate) fn save_text(&mut self, path: &std::path::Path, text: &str) {
        // Any project file, not only one this build opens: a newer or damaged one is still the user's work.
        let result = if self.is_source(path) || one_core::is_project(path) {
            Err(std::io::Error::other("원본이나 프로젝트 파일에는 저장할 수 없습니다"))
        } else {
            one_core::write_whole(path, text)
        };
        match result {
            Ok(()) => self.message = format!("저장: {}", path.display()),
            Err(e) => self.fail(format!("저장 실패: {e}")),
        }
    }
}
