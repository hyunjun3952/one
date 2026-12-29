//! The versions window: name the project as it is now, or go back to an earlier named state.
use crate::App;
use eframe::egui;
use std::path::Path;

/// "123-name", as `Editor::save_version` names a file, as the name and how long before `now` it was saved.
fn label(stem: &str, now: u64) -> String {
    let (seconds, name) = stem.split_once('-').unwrap_or((stem, ""));
    let Ok(seconds) = seconds.parse::<u64>() else {
        return stem.to_owned();
    };
    let ago = match now.saturating_sub(seconds) {
        0..60 => "방금".to_owned(),
        s @ 60..3600 => format!("{}분 전", s / 60),
        s @ 3600..86400 => format!("{}시간 전", s / 3600),
        s => format!("{}일 전", s / 86400),
    };
    if name.is_empty() {
        ago
    } else {
        format!("{name} · {ago}")
    }
}

impl App {
    pub fn versions_ui(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.versions_name.take() else {
            return;
        };
        let (mut open, mut save, mut restore) = (true, false, None);
        crate::chrome::dialog(ctx, "버전").open(&mut open).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut name).hint_text("이름 · 선택"));
                save = ui.add(crate::chrome::primary("지금 상태 저장")).clicked();
            });
            ui.weak("프로젝트 옆 .versions 폴더에 저장");
            ui.separator();
            let versions = self.editor.versions();
            if versions.is_empty() {
                ui.label("저장한 버전 없음");
            }
            let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for path in versions {
                    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                    if ui
                        .button(label(&stem, now))
                        .on_hover_text("이 버전으로 되돌리기")
                        .clicked()
                    {
                        restore = Some(path);
                    }
                }
            });
        });
        if save {
            match self.editor.save_version(&name) {
                Ok(path) => self.message = format!("버전 저장: {}", path.display()),
                Err(e) => self.fail(format!("버전 저장 실패: {e:#}")),
            }
            name.clear();
        }
        if let Some(path) = restore {
            self.restore_version(&path);
        }
        if open {
            self.versions_name = Some(name);
        }
    }

    pub(crate) fn restore_version(&mut self, path: &Path) {
        match one_core::load(path) {
            Ok(version) => {
                let project = self.editor.path.clone();
                self.reach(&crate::network::paths(&version), &project, |app| {
                    app.replace_with(version);
                });
            }
            Err(e) => self.fail(format!("버전 열기 실패: {e:#}")),
        }
    }

    fn replace_with(&mut self, version: one_core::Project) {
        self.pause();
        // The version replaces the whole project: out of any sequence first, as its way out would have it.
        self.leave_sequences();
        self.editor.restore_version(version);
        self.timeline.selected.clear();
        self.timeline.cue = None;
        self.playhead = self.editor.clamp(self.playhead);
        self.message = "버전으로 되돌림".into();
    }
}

#[cfg(test)]
#[path = "tests/versions.rs"]
mod tests;
