//! Which panels and windows are open and how sharp the preview is: kept between runs, with a few ready-made sets.
use crate::App;
use crate::playback::Quality;
use eframe::egui;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub media: bool,
    pub inspector: bool,
    pub scopes: bool,
    pub mixer: bool,
    pub quality: Quality,
}

impl Default for Layout {
    fn default() -> Self {
        Self::EDIT
    }
}

impl Layout {
    const EDIT: Layout = Layout {
        media: true,
        inspector: true,
        scopes: false,
        mixer: false,
        quality: Quality::Auto,
    };

    /// By the use they are for. The preview quality is the user's own and stays.
    pub const PRESETS: [(&'static str, Layout); 4] = [
        ("편집", Self::EDIT),
        (
            "색",
            Layout {
                media: false,
                scopes: true,
                ..Self::EDIT
            },
        ),
        (
            "소리",
            Layout {
                mixer: true,
                ..Self::EDIT
            },
        ),
        (
            "미리보기 크게",
            Layout {
                media: false,
                inspector: false,
                ..Self::EDIT
            },
        ),
    ];

    const FILE: &'static str = "layout.txt";

    fn text(self) -> String {
        let q = Quality::ALL.iter().position(|&q| q == self.quality).unwrap_or(0);
        format!(
            "media={}\ninspector={}\nscopes={}\nmixer={}\nquality={q}\n",
            self.media, self.inspector, self.scopes, self.mixer
        )
    }

    /// One line per setting, so that a setting added later takes its default.
    fn parse(text: &str) -> Self {
        let mut layout = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let on = value == "true";
            match key {
                "media" => layout.media = on,
                "inspector" => layout.inspector = on,
                "scopes" => layout.scopes = on,
                "mixer" => layout.mixer = on,
                "quality" => {
                    layout.quality = value
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| Quality::ALL.get(n).copied())
                        .unwrap_or_default()
                }
                _ => {}
            }
        }
        layout
    }

    pub fn load(data: &Path) -> Self {
        std::fs::read_to_string(data.join(Self::FILE)).map_or_else(|_| Self::default(), |t| Self::parse(&t))
    }

    pub fn save(self, data: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data)?;
        std::fs::write(data.join(Self::FILE), self.text())
    }
}

impl App {
    pub(crate) fn layout(&self) -> Layout {
        Layout {
            media: self.show_media,
            inspector: self.show_inspector,
            scopes: self.scopes,
            mixer: self.mixer_window,
            quality: self.quality,
        }
    }

    pub(crate) fn apply_layout(&mut self, layout: Layout) {
        self.show_media = layout.media;
        self.show_inspector = layout.inspector;
        self.scopes = layout.scopes;
        self.mixer_window = layout.mixer;
        self.set_quality(layout.quality);
    }

    pub(crate) fn set_quality(&mut self, quality: Quality) {
        self.quality = quality;
        self.preview.set_quality(quality);
        // Ask again, so that the picture on screen is made the new way.
        self.requested = None;
    }

    /// Writes the layout when it changed.
    pub(crate) fn keep_layout(&mut self) {
        let now = self.layout();
        if now != self.saved_layout {
            self.saved_layout = now;
            if let Err(e) = now.save(&self.data) {
                self.fail(format!("화면 배치를 저장하지 못했습니다: {e}"));
            }
        }
    }

    pub(crate) fn workspace_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("작업 공간", |ui| {
            for (name, layout) in Layout::PRESETS {
                let layout = Layout {
                    quality: self.quality,
                    ..layout
                };
                if ui.selectable_label(self.layout() == layout, name).clicked() {
                    self.apply_layout(layout);
                    ui.close();
                }
            }
        });
        ui.menu_button("미리보기 품질", |ui| {
            for quality in Quality::ALL {
                if ui
                    .selectable_label(self.quality == quality, quality.label())
                    .on_hover_text("제목, 블렌드, 조정 레이어처럼 합쳐서 그리는 장면을 재생할 때의 크기입니다")
                    .clicked()
                {
                    self.set_quality(quality);
                    ui.close();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_survives_a_restart_and_a_missing_file_gives_the_default() {
        let dir = std::env::temp_dir().join(format!("one-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Layout::load(&dir), Layout::default());
        let layout = Layout {
            media: false,
            mixer: true,
            quality: Quality::Fast,
            ..Layout::default()
        };
        layout.save(&dir).unwrap();
        assert_eq!(Layout::load(&dir), layout);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_layout_file_does_not_stop_the_start() {
        let text = "media=maybe\nquality=99\ngarbage\nfuture=1\n";
        assert_eq!(
            Layout::parse(text),
            Layout {
                media: false,
                ..Layout::default()
            }
        );
    }

    #[test]
    fn every_preset_differs_so_that_the_menu_shows_which_one_is_on() {
        let all: Vec<Layout> = Layout::PRESETS.iter().map(|p| p.1).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a));
        }
    }
}
