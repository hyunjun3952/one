//! Which panels and windows are open and how sharp the preview is: kept between runs, with a few ready-made sets.
use crate::App;
use crate::export_panel::MBPS;
use crate::keys::Action;
use crate::playback::Quality;
use eframe::egui;
use one_media::Codec;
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

/// Settings kept as a text file of their own in the data folder.
pub(crate) trait SettingsFile: Default {
    const FILE: &'static str;
    fn text(&self) -> String;
    /// What is missing or unreadable takes its default.
    fn parse(text: &str) -> Self;

    /// Err when there is a file that another program holds: it must not be written over.
    fn load(data: &Path) -> std::io::Result<Self> {
        use std::io::ErrorKind::{InvalidData, NotFound};
        match std::fs::read_to_string(data.join(Self::FILE)) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if matches!(e.kind(), InvalidData | NotFound) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// `unread` when `load` failed.
    fn save(&self, data: &Path, unread: bool) -> std::io::Result<()> {
        if unread {
            return Err(crate::keys::unread());
        }
        std::fs::create_dir_all(data)?;
        one_core::write_whole(&data.join(Self::FILE), self.text())
    }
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
}

impl SettingsFile for Layout {
    const FILE: &'static str = "layout.txt";

    fn text(&self) -> String {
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
                        .unwrap_or_default();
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
    pub theme: egui::ThemePreference,
    /// What speech recognition is told is spoken.
    pub language: String,
    /// Inspector sections that were folded away.
    pub closed: Vec<String>,
    /// What the command palette ran lately, latest first.
    pub recent: Vec<Action>,
    /// Whether proxies are shown.
    pub proxies: bool,
    /// The microphone chosen for narration. None for the one of the system.
    pub microphone: Option<cpal::DeviceId>,
    /// The format of the last export, and its Mbps if the user chose it.
    pub codec: Codec,
    pub mbps: Option<f32>,
    /// Whether an installed copy updates itself.
    pub updates: bool,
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
            // What the interface was before there was a choice, and what pictures are judged on.
            theme: egui::ThemePreference::Dark,
            // The parts that are seldom needed, so that the ones that are need no scrolling to.
            closed: ["속도", "불투명도", "전환", "화질·색", "움직임"]
                .map(str::to_owned)
                .to_vec(),
            // Until the user has used some, the ones that are easy to miss.
            recent: vec![
                Action::Split,
                Action::ZoomFit,
                Action::Snap,
                Action::Guides,
                Action::Loop,
            ],
            proxies: true,
            microphone: None,
            codec: Codec::default(),
            mbps: None,
            updates: true,
        }
    }
}

impl SettingsFile for Prefs {
    const FILE: &'static str = "prefs.txt";

    fn text(&self) -> String {
        let recent: Vec<String> = self.recent.iter().map(|a| format!("{a:?}")).collect();
        format!(
            "snap={}\nguides={}\nloop={}\nrow={}\nzoom={}\ntheme={:?}\nclosed={}\nrecent={}\nlanguage={}\nproxies={}\nmicrophone={}\ncodec={:?}\nmbps={}\nupdates={}\n",
            self.snap,
            self.guides,
            self.looping,
            self.row,
            self.zoom,
            self.theme,
            self.closed.join(","),
            recent.join(","),
            self.language,
            self.proxies,
            self.microphone.as_ref().map_or_else(String::new, ToString::to_string),
            self.codec,
            self.mbps.map_or_else(String::new, |m| m.to_string()),
            self.updates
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
                "theme" => {
                    use egui::ThemePreference::*;
                    let known = [System, Dark, Light].into_iter().find(|t| format!("{t:?}") == value);
                    prefs.theme = known.unwrap_or(prefs.theme);
                }
                "language" if LANGUAGES.iter().any(|l| l.0 == value) => prefs.language = value.to_owned(),
                "closed" => prefs.closed = value.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect(),
                // An action that no longer exists is left out.
                "recent" => prefs.recent = value.split(',').filter_map(Action::from_name).collect(),
                "proxies" => prefs.proxies = on,
                "updates" => prefs.updates = on,
                "codec" => {
                    let known = Codec::ALL.into_iter().find(|c| format!("{c:?}") == value);
                    prefs.codec = known.unwrap_or_default();
                }
                "mbps" => prefs.mbps = value.parse().ok().filter(|m| MBPS.contains(m)),
                "microphone" => prefs.microphone = value.parse().ok(),
                _ => {}
            }
        }
        prefs
    }
}

impl App {
    fn prefs(&self) -> Prefs {
        Prefs {
            snap: self.timeline.snapping,
            guides: self.view.guides,
            looping: self.looping,
            row: self.timeline.row.round() as u16,
            zoom: self.view.zoom,
            theme: self.theme(),
            language: self.speech.language.clone(),
            closed: self.view.closed.clone(),
            recent: self.palette.recent.clone(),
            proxies: self.proxy.on,
            microphone: self.microphone.chosen.clone(),
            codec: self.exporting.codec,
            mbps: self.exporting.mbps,
            updates: !self.update.off,
        }
    }

    pub(crate) fn apply_prefs(&mut self, prefs: Prefs) {
        self.view.zoom = prefs.zoom.clamp(*UI_ZOOM.start(), *UI_ZOOM.end());
        self.ctx.set_theme(prefs.theme);
        self.timeline.snapping = prefs.snap;
        self.view.guides = prefs.guides;
        self.speech.language = prefs.language.clone();
        self.looping = prefs.looping;
        self.timeline.row = f32::from(prefs.row).clamp(crate::timeline::ROW, crate::timeline::ROW_MAX);
        self.palette.recent = prefs.recent.clone();
        self.view.closed = prefs.closed.clone();
        self.proxy.on = prefs.proxies;
        self.update.off = !prefs.updates;
        self.microphone.chosen = prefs.microphone.clone();
        (self.exporting.codec, self.exporting.mbps) = (prefs.codec, prefs.mbps);
        self.view.saved_prefs = prefs;
    }

    pub(crate) fn apply_zoom(&self, ctx: &egui::Context) {
        let zoom = f32::from(self.view.zoom) / 100.0;
        if ctx.zoom_factor() != zoom {
            ctx.set_zoom_factor(zoom);
        }
    }

    /// The theme chosen. egui holds it.
    fn theme(&self) -> egui::ThemePreference {
        self.ctx.options(|o| o.theme_preference)
    }

    /// Whether `action` is the one that chooses the theme in use.
    pub(crate) fn shows_theme(&self, action: Action) -> bool {
        action
            == match self.theme() {
                egui::ThemePreference::System => Action::ThemeSystem,
                egui::ThemePreference::Dark => Action::ThemeDark,
                egui::ThemePreference::Light => Action::ThemeLight,
            }
    }

    /// When the system changes its theme, winit turns the title bar with it, also when the app has a theme of its
    /// own, and egui does not say again what it should be.
    pub(crate) fn keep_title_bar(&mut self, ctx: &egui::Context) {
        let system = ctx.system_theme();
        if std::mem::replace(&mut self.view.system_theme, system) == system {
            return;
        }
        let own = match self.theme() {
            egui::ThemePreference::System => egui::SystemTheme::SystemDefault,
            egui::ThemePreference::Dark => egui::SystemTheme::Dark,
            egui::ThemePreference::Light => egui::SystemTheme::Light,
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(own));
    }

    /// Writes the preferences when they changed.
    pub(crate) fn keep_prefs(&mut self) {
        let now = self.prefs();
        if now != self.view.saved_prefs {
            if let Err(e) = now.save(&self.data, self.view.unread_prefs) {
                self.fail(format!("설정 저장 실패: {e}"));
            }
            self.view.saved_prefs = now;
        }
    }

    pub(crate) fn layout(&self) -> Layout {
        Layout {
            media: self.view.media,
            inspector: self.view.inspector,
            scopes: self.view.scopes,
            mixer: self.view.mixer,
            quality: self.quality,
            sizes: self.view.sizes,
        }
    }

    pub(crate) fn apply_layout(&mut self, layout: Layout) {
        self.view.media = layout.media;
        self.view.inspector = layout.inspector;
        self.view.scopes = layout.scopes;
        self.view.mixer = layout.mixer;
        self.view.sizes = layout.sizes;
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
        if now != self.view.saved_layout {
            self.view.saved_layout = now;
            if let Err(e) = now.save(&self.data, self.view.unread_layout) {
                self.fail(format!("화면 배치 저장 실패: {e}"));
            }
        }
    }

    pub(crate) fn workspace_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("작업 공간", |ui| {
            for (name, layout) in Layout::PRESETS {
                let layout = Layout {
                    quality: self.quality,
                    sizes: self.view.sizes,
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
                    .on_hover_text("제목·블렌드·조정 레이어를 재생할 때의 해상도")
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
#[path = "tests/layout.rs"]
mod tests;
