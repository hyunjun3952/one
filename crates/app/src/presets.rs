//! Looks and subtitle styles the user saved under a name, kept in the data folder for every project.
use crate::App;
use eframe::egui;
use one_core::{Look, SubtitleStyle, Time};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Presets {
    pub looks: Vec<(String, Look)>,
    pub styles: Vec<(String, SubtitleStyle)>,
    /// There is a file that could not be read: it is not written over.
    #[serde(skip)]
    unread: bool,
}

const FILE: &str = "presets.json";

/// Puts `value` under `name`, in place of one with the same name. A blank name is refused.
fn put<T>(list: &mut Vec<(String, T)>, name: &str, value: T) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    match list.iter_mut().find(|(n, _)| n == name) {
        Some(entry) => entry.1 = value,
        None => list.push((name.to_owned(), value)),
    }
    true
}

impl Presets {
    /// A missing file gives none. A damaged one is first moved to `presets.json.broken`, or beside an earlier one of
    /// that name, so that the next save does not write over what was in it.
    pub fn load(data: &Path) -> Self {
        let path = data.join(FILE);
        let unread = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(presets) => return presets,
                Err(_) => {
                    let numbered = (2..).map(|n| format!("json.broken-{n}"));
                    let mut names = std::iter::once("json.broken".to_owned()).chain(numbered);
                    let free = names.find_map(|name| Some(path.with_extension(name)).filter(|p| !p.exists()));
                    std::fs::rename(&path, free.expect("a free number")).is_err()
                }
            },
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        Self {
            unread,
            ..Self::default()
        }
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        if self.unread {
            return Err(crate::keys::unread());
        }
        std::fs::create_dir_all(data)?;
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        one_core::write_whole(&data.join(FILE), text)
    }
}

/// What the user did in a row of presets.
#[derive(Debug, PartialEq)]
pub enum Choice {
    Apply(usize),
    Delete(usize),
    Save(String),
}

/// A pick list of saved names, each with a delete button, and a field to save the current values under a name.
pub fn row(ui: &mut egui::Ui, salt: &str, names: &[&str], name: &mut String) -> Option<Choice> {
    let mut choice = None;
    // Undo does not bring a preset back, so its deletion is asked about first.
    let asked = egui::Id::unique(("delete-preset", salt));
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(salt)
            .selected_text("프리셋")
            .width(90.0)
            .show_ui(ui, |ui| {
                if names.is_empty() {
                    ui.weak("프리셋 없음");
                }
                for (i, n) in names.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.button(*n).clicked() {
                            choice = Some(Choice::Apply(i));
                            ui.close();
                        }
                        let delete = egui::RichText::new("삭제").color(crate::chrome::DANGER.of(ui.ctx()));
                        if ui.small_button(delete).clicked() {
                            ui.data_mut(|d| d.insert_temp(asked, (*n).to_owned()));
                            ui.close();
                        }
                    });
                }
            });
        ui.add(egui::TextEdit::singleline(name).hint_text("이름").desired_width(72.0));
        if ui
            .add_enabled(!name.trim().is_empty(), egui::Button::new("저장"))
            .on_hover_text("같은 이름은 덮어씁니다")
            .on_disabled_hover_text("이름을 입력하세요")
            .clicked()
        {
            choice = Some(Choice::Save(name.trim().to_owned()));
        }
    });
    if let Some(wanted) = ui.data(|d| d.get_temp::<String>(asked)) {
        let line = format!("'{wanted}' 프리셋을 삭제하면 되돌릴 수 없습니다.");
        let yes = egui::Button::new("삭제");
        let answer = crate::chrome::ask(ui.ctx(), "프리셋 삭제", &[&line], yes)
            .or_else(|| ui.input(|i| i.key_pressed(egui::Key::Escape)).then_some(false));
        if let Some(yes) = answer {
            ui.data_mut(|d| d.remove::<String>(asked));
            if yes {
                choice = names.iter().position(|n| *n == wanted).map(Choice::Delete);
            }
        }
    }
    choice
}

impl App {
    /// Whether they were written.
    pub(crate) fn save_presets(&mut self) -> bool {
        let saved = self.presets.save(&self.data);
        if let Err(e) = &saved {
            self.fail(format!("프리셋 저장 실패: {e}"));
        }
        saved.is_ok()
    }

    pub(crate) fn look_presets(&mut self, ui: &mut egui::Ui, (clip, at): (u32, Time), current: &Look) {
        let names: Vec<&str> = self.presets.looks.iter().map(|p| p.0.as_str()).collect();
        let mut name = std::mem::take(&mut self.preset_name);
        let choice = row(ui, "look presets", &names, &mut name);
        self.preset_name = name;
        match choice {
            Some(Choice::Apply(i)) => {
                let look = self.presets.looks[i].1.clone();
                let (files, project) = (Vec::from_iter(look.lut.clone()), self.editor.path.clone());
                self.reach(&files, &project, move |app| {
                    app.editor.edit(|p| p.set_look_at(clip, at, look));
                });
            }
            Some(Choice::Delete(i)) => {
                self.presets.looks.remove(i);
                self.save_presets();
            }
            Some(Choice::Save(name)) => {
                put(&mut self.presets.looks, &name, current.clone());
                if self.save_presets() {
                    self.message = format!("\"{name}\" 프리셋 저장");
                }
            }
            None => {}
        }
    }

    pub(crate) fn style_presets(&mut self, ui: &mut egui::Ui) {
        let names: Vec<&str> = self.presets.styles.iter().map(|p| p.0.as_str()).collect();
        let mut name = std::mem::take(&mut self.style_name);
        let choice = row(ui, "style presets", &names, &mut name);
        self.style_name = name;
        match choice {
            Some(Choice::Apply(i)) => {
                let style = self.presets.styles[i].1.clone();
                let (files, project) = ([style.font.clone().into()], self.editor.path.clone());
                self.reach(&files, &project, move |app| {
                    app.editor.edit(|p| p.style = style.clamped());
                });
            }
            Some(Choice::Delete(i)) => {
                self.presets.styles.remove(i);
                self.save_presets();
            }
            Some(Choice::Save(name)) => {
                put(&mut self.presets.styles, &name, self.editor.project().style.clone());
                if self.save_presets() {
                    self.message = format!("\"{name}\" 프리셋 저장");
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "tests/presets.rs"]
mod tests;
