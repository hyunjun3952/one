//! Looks and subtitle styles the user saved under a name, kept in the data folder for every project.
use crate::App;
use eframe::egui;
use one_core::{Look, SubtitleStyle};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Presets {
    pub looks: Vec<(String, Look)>,
    pub styles: Vec<(String, SubtitleStyle)>,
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
    pub fn put_look(&mut self, name: &str, look: Look) -> bool {
        put(&mut self.looks, name, look)
    }

    pub fn put_style(&mut self, name: &str, style: SubtitleStyle) -> bool {
        put(&mut self.styles, name, style)
    }

    /// A missing or damaged file gives none, and is not touched until something is saved.
    pub fn load(data: &Path) -> Self {
        std::fs::read_to_string(data.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data)?;
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        // Written whole beside the old file, so that a crash cannot leave half of it.
        let part = data.join(format!("{FILE}.part"));
        std::fs::write(&part, text)?;
        std::fs::rename(part, data.join(FILE))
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
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(salt)
            .selected_text("프리셋")
            .width(90.0)
            .show_ui(ui, |ui| {
                if names.is_empty() {
                    ui.weak("저장한 프리셋이 없습니다");
                }
                for (i, n) in names.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.button(*n).clicked() {
                            choice = Some(Choice::Apply(i));
                            ui.close();
                        }
                        if ui.small_button("삭제").clicked() {
                            choice = Some(Choice::Delete(i));
                            ui.close();
                        }
                    });
                }
            });
        ui.add(egui::TextEdit::singleline(name).hint_text("이름").desired_width(80.0));
        if ui
            .add_enabled(!name.trim().is_empty(), egui::Button::new("저장"))
            .on_hover_text("지금 값을 이 이름으로 저장합니다. 같은 이름이 있으면 바꿉니다")
            .clicked()
        {
            choice = Some(Choice::Save(name.trim().to_owned()));
        }
    });
    choice
}

impl App {
    pub(crate) fn save_presets(&mut self) {
        if let Err(e) = self.presets.save(&self.data) {
            self.fail(format!("프리셋을 저장하지 못했습니다: {e}"));
        }
    }

    pub(crate) fn look_presets(&mut self, ui: &mut egui::Ui, clip: u32, current: &Look) {
        let names: Vec<&str> = self.presets.looks.iter().map(|p| p.0.as_str()).collect();
        let mut name = std::mem::take(&mut self.preset_name);
        let choice = row(ui, "look presets", &names, &mut name);
        self.preset_name = name;
        match choice {
            Some(Choice::Apply(i)) => {
                let look = self.presets.looks[i].1.clone();
                self.editor.edit(|p| p.set_look(clip, look));
            }
            Some(Choice::Delete(i)) => {
                self.presets.looks.remove(i);
                self.save_presets();
            }
            Some(Choice::Save(name)) => {
                self.presets.put_look(&name, current.clone());
                self.save_presets();
                self.message = format!("\"{name}\" 프리셋을 저장했습니다");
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
                self.editor.edit(|p| p.style = style);
            }
            Some(Choice::Delete(i)) => {
                self.presets.styles.remove(i);
                self.save_presets();
            }
            Some(Choice::Save(name)) => {
                let style = self.editor.project.style.clone();
                self.presets.put_style(&name, style);
                self.save_presets();
                self.message = format!("\"{name}\" 프리셋을 저장했습니다");
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("one-presets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_saved_look_comes_back_and_the_same_name_is_replaced() {
        let d = dir("roundtrip");
        let mut p = Presets::default();
        let warm = Look {
            temperature: 0.4,
            ..Look::default()
        };
        assert!(p.put_look(" 따뜻하게 ", warm.clone()));
        assert!(p.put_look(
            "따뜻하게",
            Look {
                temperature: 0.6,
                ..warm
            }
        ));
        assert!(!p.put_look("   ", Look::default()));
        assert_eq!(p.looks.len(), 1);
        p.put_style("굵게", SubtitleStyle::default());
        p.save(&d).unwrap();
        let again = Presets::load(&d);
        assert_eq!(again, p);
        assert_eq!(again.looks[0].1.temperature, 0.6);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_damaged_file_gives_no_presets_and_stays_until_something_is_saved() {
        let d = dir("damaged");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(FILE), "{ half").unwrap();
        assert_eq!(Presets::load(&d), Presets::default());
        assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), "{ half");
        std::fs::remove_dir_all(d).unwrap();
    }
}
