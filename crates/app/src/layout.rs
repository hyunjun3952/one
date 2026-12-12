//! Which panels and windows are open and how sharp the preview is: kept between runs, with a few ready-made sets.
use crate::App;
use crate::keys::Action;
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
    /// Timeline height, media panel width, properties panel width in pixels; 0 for the first-run size.
    pub sizes: [u16; 3],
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
        sizes: [0; 3],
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
            "media={}\ninspector={}\nscopes={}\nmixer={}\nquality={q}\nsizes={},{},{}\n",
            self.media, self.inspector, self.scopes, self.mixer, self.sizes[0], self.sizes[1], self.sizes[2]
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
                "sizes" => {
                    let n: Vec<u16> = value.split(',').filter_map(|v| v.parse().ok()).collect();
                    if let Ok(sizes) = n.try_into() {
                        layout.sizes = sizes;
                    }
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

/// The sizes the interface can be shown at, in percent.
pub const UI_ZOOM: std::ops::RangeInclusive<u16> = 80..=200;

/// What can be said to speech recognition, as whisper names it.
pub const LANGUAGES: [(&str, &str); 4] = [
    ("ko", "한국어"),
    ("en", "영어"),
    ("ja", "일본어"),
    ("auto", "자동 감지"),
];

/// What the user last chose, apart from the panels: kept between runs, and left alone by the workspaces.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub snap: bool,
    pub guides: bool,
    pub looping: bool,
    /// Height of a timeline track in pixels.
    pub row: u16,
    /// Size of the whole interface, in percent.
    pub zoom: u16,
    /// What speech recognition is told is spoken.
    pub language: String,
    /// Inspector sections that were folded away.
    pub closed: Vec<String>,
    /// What the command palette ran lately, latest first.
    pub recent: Vec<Action>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            snap: true,
            guides: false,
            looping: false,
            row: crate::timeline::ROW as u16,
            language: "ko".to_owned(),
            zoom: 100,
            closed: Vec::new(),
            // Until the user has used some, the ones that are easy to miss.
            recent: vec![
                Action::Split,
                Action::ZoomFit,
                Action::Snap,
                Action::Guides,
                Action::Loop,
            ],
        }
    }
}

impl Prefs {
    const FILE: &'static str = "prefs.txt";

    fn text(&self) -> String {
        let recent: Vec<String> = self.recent.iter().map(|a| format!("{a:?}")).collect();
        format!(
            "snap={}\nguides={}\nloop={}\nrow={}\nzoom={}\nclosed={}\nrecent={}\nlanguage={}\n",
            self.snap,
            self.guides,
            self.looping,
            self.row,
            self.zoom,
            self.closed.join(","),
            recent.join(","),
            self.language
        )
    }

    /// Like `Layout::parse`: what is missing or unreadable takes its default.
    fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let on = value == "true";
            match key {
                "snap" => prefs.snap = on,
                "guides" => prefs.guides = on,
                "loop" => prefs.looping = on,
                "row" => prefs.row = value.parse().unwrap_or(prefs.row),
                "zoom" => prefs.zoom = value.parse().unwrap_or(prefs.zoom),
                "language" if LANGUAGES.iter().any(|l| l.0 == value) => prefs.language = value.to_owned(),
                "closed" => prefs.closed = value.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect(),
                // An action that no longer exists is left out.
                "recent" => {
                    prefs.recent = value
                        .split(',')
                        .filter_map(|name| Action::ALL.iter().copied().find(|a| format!("{a:?}") == name))
                        .collect()
                }
                _ => {}
            }
        }
        prefs
    }

    pub fn load(data: &Path) -> Self {
        std::fs::read_to_string(data.join(Self::FILE)).map_or_else(|_| Self::default(), |t| Self::parse(&t))
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data)?;
        std::fs::write(data.join(Self::FILE), self.text())
    }
}

impl App {
    fn prefs(&self) -> Prefs {
        Prefs {
            snap: self.timeline.snapping,
            guides: self.guides,
            looping: self.looping,
            row: self.timeline.row.round() as u16,
            zoom: self.zoom,
            language: self.language.clone(),
            closed: self.closed.clone(),
            recent: self.palette_recent.clone(),
        }
    }

    pub(crate) fn apply_prefs(&mut self, prefs: Prefs) {
        self.zoom = prefs.zoom.clamp(*UI_ZOOM.start(), *UI_ZOOM.end());
        self.timeline.snapping = prefs.snap;
        self.guides = prefs.guides;
        self.language = prefs.language.clone();
        self.looping = prefs.looping;
        self.timeline.row = f32::from(prefs.row).clamp(crate::timeline::ROW, crate::timeline::ROW_MAX);
        self.palette_recent = prefs.recent.clone();
        self.closed = prefs.closed.clone();
        self.saved_prefs = prefs;
    }

    pub(crate) fn apply_zoom(&self, ctx: &egui::Context) {
        let zoom = f32::from(self.zoom) / 100.0;
        if ctx.zoom_factor() != zoom {
            ctx.set_zoom_factor(zoom);
        }
    }

    /// Writes the preferences when they changed.
    pub(crate) fn keep_prefs(&mut self) {
        let now = self.prefs();
        if now != self.saved_prefs {
            if let Err(e) = now.save(&self.data) {
                self.fail(format!("설정을 저장하지 못했습니다: {e}"));
            }
            self.saved_prefs = now;
        }
    }

    pub(crate) fn layout(&self) -> Layout {
        Layout {
            media: self.show_media,
            inspector: self.show_inspector,
            scopes: self.scopes,
            mixer: self.mixer_window,
            quality: self.quality,
            sizes: self.sizes,
        }
    }

    pub(crate) fn apply_layout(&mut self, layout: Layout) {
        self.show_media = layout.media;
        self.show_inspector = layout.inspector;
        self.scopes = layout.scopes;
        self.mixer_window = layout.mixer;
        self.sizes = layout.sizes;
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
                    sizes: self.sizes,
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
            sizes: [210, 240, 0],
            ..Layout::default()
        };
        layout.save(&dir).unwrap();
        assert_eq!(Layout::load(&dir), layout);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sizes_line_that_is_not_three_numbers_is_ignored() {
        assert_eq!(Layout::parse("sizes=1,2").sizes, [0; 3]);
        assert_eq!(Layout::parse("sizes=1,x,3").sizes, [0; 3]);
        assert_eq!(Layout::parse("sizes=200,210,250").sizes, [200, 210, 250]);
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
    fn preferences_survive_a_restart_and_a_damaged_file_gives_the_defaults() {
        let dir = std::env::temp_dir().join(format!("one-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Prefs::load(&dir), Prefs::default());
        let prefs = Prefs {
            row: 96,
            zoom: 130,
            language: "en".to_owned(),
            closed: vec!["소리".to_owned()],
            snap: false,
            guides: true,
            looping: true,
            recent: vec![Action::Undo, Action::Split],
        };
        prefs.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), prefs);
        assert_eq!(Prefs::parse("recent=Gone,Undo\njunk").recent, [Action::Undo]);
        assert!(Prefs::parse("recent=").recent.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_preset_differs_so_that_the_menu_shows_which_one_is_on() {
        let all: Vec<Layout> = Layout::PRESETS.iter().map(|p| p.1).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a));
        }
    }
}
