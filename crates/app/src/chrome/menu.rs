//! The menu bar and what is in each menu.
use super::*;

/// The actions of a menu. A line separates each inner slice from the next.
pub(super) type Groups = &'static [&'static [Action]];

use Action::*;
pub(super) const FILE: Groups = &[&[Save, SaveFrame]];
/// Among the file menu's own entries.
const IMPORT: Groups = &[&[Import]];
const EXPORT: Groups = &[&[Export]];
pub(super) const EDIT: Groups = &[
    &[Undo, Redo],
    &[Split, TrimStart, TrimEnd, RippleDelete, Delete, RippleMarks, CloseGap],
    &[Cut, Copy, Paste, Duplicate],
    &[Roll, SlipBack, SlipForward, SlideBack, SlideForward],
    &[SelectAtPlayhead, SelectAll, SelectAfter],
    &[MarkIn, MarkOut, ClearMarks],
];
pub(super) const CLIP: Groups = &[
    &[Link, Unlink, LayerUp, LayerDown],
    &[AddVideoTrack, AddAudioTrack, RemoveEmptyTracks],
    &[Nest, Unnest, OpenSequence, CloseSequence],
    &[AddTitle, AddAdjustment, AddSubtitle],
    &[OpenSource, InsertSource, AppendSource, CloseSource],
];
const SUBTITLE: Groups = &[&[SplitSubtitle, MergeSubtitle]];
pub(super) const PLAY: Groups = &[
    &[PlayPause, Backward, Stop, Forward],
    &[StepBack, StepForward, SecondBack, SecondForward],
    &[PreviousCut, NextCut, Home, End],
    &[Marker, PreviousMarker, NextMarker],
    &[Loop],
    &[Record],
];
/// A submenu of 클립.
pub(super) const MULTICAM: Groups = &[&[MakeMulticam], &keys::ANGLES, &keys::WHOLE_ANGLES];
pub(super) const VIEW: Groups = &[
    &[Fullscreen],
    &[ToolSelect, ToolRazor, ToolHand, ToolZoom],
    &[ZoomIn, ZoomOut, ZoomFit, Snap, Guides],
    &[UiLarger, UiSmaller, UiReset],
    &[Palette, Shortcuts],
];

/// A submenu of 보기.
pub(super) const THEME: Groups = &[&[ThemeSystem, ThemeDark, ThemeLight]];

/// Whether an action only looks at the video, so it is safe with the timeline out of sight.
pub fn watches(action: Action) -> bool {
    matches!(
        action,
        PlayPause
            | Backward
            | Stop
            | Forward
            | StepBack
            | StepForward
            | SecondBack
            | SecondForward
            | PreviousCut
            | NextCut
            | PreviousMarker
            | NextMarker
            | Home
            | End
            | Fullscreen
            | UiLarger
            | UiSmaller
            | UiReset
            | ThemeSystem
            | ThemeDark
            | ThemeLight
    )
}

/// Whether an action works with a source open: it watches, marks or takes the source, or leaves the
/// timeline's clips alone.
pub fn in_source(action: Action) -> bool {
    watches(action)
        || matches!(
            action,
            MarkIn
                | MarkOut
                | ClearMarks
                | Loop
                | ZoomIn
                | ZoomOut
                | ZoomFit
                | Snap
                | Guides
                | OpenSource
                | InsertSource
                | AppendSource
                | CloseSource
                | Undo
                | Redo
                | Save
                | Shortcuts
                | Palette
        )
}

#[cfg(test)]
pub(super) const MENUS: &[Groups] = &[FILE, IMPORT, EXPORT, EDIT, CLIP, MULTICAM, SUBTITLE, PLAY, VIEW, THEME];

/// The bar's menu that `--open menu-<name>` shows open, for a picture of it.
pub(super) fn shot_menu(name: &str) -> Option<&'static str> {
    Some(match name {
        "file" => "파일",
        "edit" => "편집",
        "clip" => "클립",
        "play" => "재생",
        "subtitle" => "자막",
        "view" => "보기",
        _ => return None,
    })
}

/// A menu of the bar. egui cuts off what does not fit the window, so it scrolls. `open` shows it open
/// from the next frame on, as a click would.
fn menu(ui: &mut egui::Ui, name: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    let button = ui.menu_button(name, |ui| {
        let room = ui.ctx().content_rect().bottom() - ui.cursor().top() - 16.0;
        egui::ScrollArea::vertical()
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, add);
    });
    if open {
        egui::Popup::open_id(ui.ctx(), button.response.id.with("popup"));
    }
}

pub(super) fn menus() -> egui::MenuBar {
    egui::MenuBar::new()
        .config(egui::containers::menu::MenuConfig::new().style(roomy))
        .style(|s: &mut egui::Style| {
            roomy(s);
            s.spacing.item_spacing.x = 0.0;
        })
}

/// A checkbox among the entries of a menu, in line with their words, which sit inside the buttons' padding.
fn switch(ui: &mut egui::Ui, on: &mut bool, name: &str) -> egui::Response {
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().button_padding.x);
        crate::chrome::check(ui, on, name)
    })
    .inner
}

const NOTHING_ON_THE_TIMELINE: &str = "타임라인에 영상을 추가하세요";

/// What keeps a menu entry from working: the first of these that holds. None when it works.
fn blocked(reasons: &[(bool, &'static str)]) -> Option<&'static str> {
    reasons.iter().find(|r| r.0).map(|r| r.1)
}

/// A menu entry that closes the menu when clicked. Greyed out with `why` on hover while something blocks it.
fn item(ui: &mut egui::Ui, text: &str, why: Option<&'static str>) -> bool {
    let button = ui.add_enabled(why.is_none(), egui::Button::new(text));
    let clicked = crate::chrome::explain(button, why).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

impl App {
    pub fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let shown = self.view.open_menu;
        menus().ui(ui, |ui| {
            menu(ui, "파일", shown == Some("파일"), |ui| self.file_menu(ui));
            menu(ui, "편집", shown == Some("편집"), |ui| self.actions(ui, EDIT));
            menu(ui, "클립", shown == Some("클립"), |ui| self.clip_menu(ui));
            menu(ui, "재생", shown == Some("재생"), |ui| self.actions(ui, PLAY));
            menu(ui, "자막", shown == Some("자막"), |ui| self.subtitle_menu(ui));
            menu(ui, "보기", shown == Some("보기"), |ui| self.view_menu(ui));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.menu_buttons(ui);
            });
        });
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        let filled = self.filled();
        if item(ui, "새 프로젝트", None) {
            self.new_project();
        }
        if item(ui, "열기", None) {
            self.open_project();
        }
        let recent: Vec<_> = Editor::recent(&self.data)
            .into_iter()
            .filter(|p| *p != self.editor.path && p.exists())
            .collect();
        let no_recent = recent.is_empty();
        let menu = ui.add_enabled_ui(!no_recent, |ui| {
            ui.menu_button("최근 프로젝트", |ui| {
                for path in recent {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    if ui.button(name).on_hover_text(path.display().to_string()).clicked() {
                        self.open_project_at(path);
                        ui.close();
                    }
                }
            });
        });
        menu.response
            .on_disabled_hover_text("최근에 연 다른 프로젝트가 없습니다");
        self.actions(ui, FILE);
        if item(ui, "다른 이름으로 저장", None) {
            self.save_as();
        }
        if item(ui, "버전 관리", None) {
            self.versions_name.get_or_insert_with(String::new);
        }
        ui.separator();
        self.actions(ui, IMPORT);
        let empty = (!filled, NOTHING_ON_THE_TIMELINE);
        let why = blocked(&[empty, (self.bundling.is_some(), "파일을 모으는 중입니다")]);
        if item(ui, "프로젝트 파일 모으기", why) {
            self.bundle_project();
        }
        if item(ui, "썸네일 만들기", blocked(&[empty])) {
            self.pause();
            self.thumbnail.get_or_insert_with(Default::default);
        }
        self.actions(ui, EXPORT);
        if item(ui, "타임라인 내보내기 (OTIO)", blocked(&[empty])) {
            self.export_otio();
        }
    }

    fn clip_menu(&mut self, ui: &mut egui::Ui) {
        // The timeline is not what is on screen: nothing here may edit it unseen.
        let source = (self.source.is_some(), "원본 보기를 닫으세요");
        let empty = (!self.filled(), NOTHING_ON_THE_TIMELINE);
        let listening = (self.speech.listening.is_some(), "음성 인식 중입니다");
        // The automatic edits come first: the menu is taller than a usual window and scrolls.
        ui.horizontal(|ui| {
            // In line with the entries' words, which sit inside the buttons' padding.
            ui.add_space(ui.spacing().button_padding.x);
            ui.weak("자동 편집");
        });
        if item(ui, "무음 삭제", blocked(&[source])) {
            self.silence_window = match self.silence_window {
                Some(_) => None,
                None => Some(sound::Silence::default()),
            };
        }
        if item(ui, "군말 삭제", blocked(&[source, empty, listening])) {
            self.find_fillers(ui.ctx());
        }
        if item(ui, "대본으로 편집", blocked(&[source, empty, listening])) {
            self.open_script(ui.ctx());
        }
        if item(ui, "챕터 자동 제안", blocked(&[source, empty])) {
            self.suggest_chapters();
        }
        if item(ui, "하이라이트 추천", blocked(&[source, empty])) {
            self.suggest_highlights();
        }
        ui.separator();
        self.actions(ui, CLIP);
        ui.menu_button("멀티캠", |ui| self.actions(ui, MULTICAM));
        ui.separator();
        let two = (self.timeline.selected.len() != 2, "클립 두 개를 선택하세요");
        if item(ui, "소리로 맞추기", blocked(&[source, two])) {
            self.sync_sound();
        }
        ui.separator();
        for (label, kind) in [
            ("천천히 확대", Zoom::SlowIn),
            ("천천히 축소", Zoom::SlowOut),
            ("강조 확대", Zoom::Punch),
        ] {
            if item(ui, label, blocked(&[source, empty])) {
                self.zoom_clip(kind);
            }
        }
    }

    fn subtitle_menu(&mut self, ui: &mut egui::Ui) {
        let nested = (self.editor.nested(), "자막은 중첩 밖에서 넣습니다");
        let empty = (!self.filled(), NOTHING_ON_THE_TIMELINE);
        let listening = (self.speech.listening.is_some(), "음성 인식 중입니다");
        let no_subtitles = (self.editor.project().subtitles.is_empty(), "자막이 없습니다");
        if nested.0 {
            ui.disable();
        }
        if item(ui, "자막 목록", blocked(&[nested, no_subtitles])) {
            self.timeline.selected.clear();
            self.view.inspector = true;
            self.view.closed.retain(|c| c != "자막 목록");
        }
        self.actions(ui, SUBTITLE);
        if item(ui, "자막 가져오기", blocked(&[nested])) {
            self.import_subtitles();
        }
        if item(ui, "번역 자막 붙이기", blocked(&[nested, no_subtitles])) {
            self.import_translation();
        }
        let why = blocked(&[nested, no_subtitles]);
        let menu = ui.add_enabled_ui(why.is_none(), |ui| {
            ui.menu_button("자막 내보내기", |ui| {
                for format in one_core::SubtitleFormat::ALL {
                    if item(ui, format.name(), None) {
                        self.export_subtitles(format);
                    }
                }
            });
        });
        crate::chrome::explain(menu.response, why);
        if item(ui, "자동 자막", blocked(&[nested, empty, listening])) {
            self.recognise_speech(ui.ctx());
        }
        ui.menu_button("인식 언어", |ui| {
            for (code, name) in crate::layout::LANGUAGES {
                if ui.selectable_label(self.speech.language == code, name).clicked() {
                    self.speech.language = code.to_owned();
                    ui.close();
                }
            }
        });
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        self.actions(ui, VIEW);
        ui.separator();
        switch(ui, &mut self.view.media, "미디어 패널");
        switch(ui, &mut self.view.inspector, "속성 패널");
        ui.separator();
        if item(ui, "믹서", None) {
            self.view.mixer ^= true;
        }
        if item(ui, "스코프", None) {
            self.view.scopes ^= true;
        }
        if item(ui, "멀티캠 각도", None) {
            self.angles ^= true;
        }
        if switch(ui, &mut self.proxy.on, "프록시 보기")
            .on_hover_text("1920px 이상 영상은 프록시를 자동 생성. 내보내기는 원본 사용")
            .changed()
        {
            self.switch_proxies(ui.ctx());
        }
        let mut updates = !self.update.off;
        if crate::update::installed() && switch(ui, &mut updates, "자동 업데이트").changed() {
            self.switch_updates(updates);
        }
        ui.separator();
        self.workspace_menu(ui);
        ui.menu_button("테마", |ui| self.actions(ui, THEME));
    }

    /// Export, at the right end of the menu bar.
    fn menu_buttons(&mut self, ui: &mut egui::Ui) {
        let filled = self.filled();
        let size = vec2(92.0, 28.0);
        // With nothing to export, the button in the preview is the one that goes ahead.
        let export = if filled {
            primary("내보내기")
        } else {
            egui::Button::new("내보내기")
        };
        let export = export.min_size(size);
        let export = ui
            .add_enabled(filled, export)
            .on_disabled_hover_text("타임라인에 영상을 추가하세요");
        if export.clicked() {
            self.open_export();
        }
    }

    /// Whether there is anything on the timeline.
    fn filled(&self) -> bool {
        self.editor.project().duration() > 0
    }

    pub(super) fn actions(&mut self, ui: &mut egui::Ui, groups: Groups) {
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                ui.separator();
            }
            for &action in *group {
                if action == AddTitle {
                    self.title_menu(ui);
                    continue;
                }
                let can = self.can(action);
                let keys = crate::chrome::keys_beside(ui.ctx(), self.keys_text(action), can);
                let button = egui::Button::new(action.label())
                    .shortcut_text(keys)
                    .selected(self.shows_theme(action));
                let response = ui.add_enabled(can, button);
                if self.with_reason(response, action).clicked() {
                    self.run(action);
                    ui.close();
                }
            }
        }
    }

    /// The entry of the menu bar, which draws its own arrow.
    pub(super) fn title_menu(&mut self, ui: &mut egui::Ui) {
        let enabled = self.can(AddTitle);
        let menu = ui.add_enabled_ui(enabled, |ui| {
            ui.menu_button("제목 추가", |ui| self.title_templates(ui))
        });
        self.with_reason(menu.response, AddTitle);
    }

    pub(super) fn title_templates(&mut self, ui: &mut egui::Ui) {
        for (i, (name, _)) in one_core::Title::templates().iter().enumerate() {
            if ui.button(*name).clicked() {
                self.add_title(i);
                ui.close();
            }
        }
    }
}
