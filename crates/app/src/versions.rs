//! The versions window: name the project as it is now, or go back to an earlier named state.
use crate::App;
use eframe::egui;
use std::path::Path;

impl App {
    pub fn versions_ui(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.versions_name.take() else {
            return;
        };
        let (mut open, mut save, mut restore) = (true, false, None);
        crate::chrome::dialog(ctx, "버전").open(&mut open).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut name).hint_text("이름 (선택)"));
                save = ui.add(crate::chrome::primary("지금 상태 저장")).clicked();
            });
            ui.weak("프로젝트 옆 .versions 폴더에 저장");
            ui.separator();
            let versions = self.editor.versions();
            if versions.is_empty() {
                ui.label("저장한 버전 없음");
            }
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for path in versions {
                    let label = path
                        .file_stem()
                        .map_or(String::new(), |s| s.to_string_lossy().into_owned());
                    if ui.button(label).on_hover_text("이 버전으로 되돌리기").clicked() {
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

    fn restore_version(&mut self, path: &Path) {
        self.pause();
        // The version replaces the whole project: out of any sequence first, as its way out would have it.
        self.leave_sequences();
        match self.editor.restore_version(path) {
            Ok(()) => {
                self.timeline.selected.clear();
                self.timeline.cue = None;
                self.playhead = self.editor.clamp(self.playhead);
                self.message = "버전으로 되돌림".into();
            }
            Err(e) => self.fail(format!("버전 열기 실패: {e:#}")),
        }
    }
}

#[cfg(test)]
#[path = "tests/versions.rs"]
mod tests;
