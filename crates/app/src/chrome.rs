//! The frame around the work: theme, menu bar, tool strip and transport.
use crate::editor::Editor;
use crate::keys::{self, Action};
use crate::{App, sound};
use eframe::egui::{self, Color32, CornerRadius, Stroke, vec2};
use one_core::MAX_TRACKS;
use one_core::{Rate, SECOND, Time, Zoom};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// How long a note stays in the status line.
const NOTE_FOR: Duration = Duration::from_secs(8);

/// What the status line shows: `message` until it has been there for `NOTE_FOR`, then "준비됨".
/// `seen` remembers when the message appeared.
fn note<'a>(message: &'a str, seen: &mut Option<Instant>, now: Instant) -> &'a str {
    if message.is_empty() {
        *seen = None;
        return "준비됨";
    }
    let since = *seen.get_or_insert(now);
    if now.duration_since(since) >= NOTE_FOR {
        "준비됨"
    } else {
        message
    }
}

/// The status line while a file is being written, so the progress shows with the window closed.
fn export_note(done: i64, total: i64, queued: usize) -> String {
    let percent = (done as f64 / total.max(1) as f64 * 100.0).clamp(0.0, 100.0) as u32;
    match queued {
        0 => format!("내보내는 중 {percent}%"),
        n => format!("내보내는 중 {percent}% (대기 {n}개)"),
    }
}

pub const ACCENT: Color32 = Color32::from_rgb(76, 141, 255);
/// The fill of the main button: dark enough to read white words on.
pub const PRIMARY: Color32 = Color32::from_rgb(48, 108, 210);
/// The playhead, and the time it stands at.
pub const PLAYHEAD: Color32 = Color32::from_rgb(226, 228, 232);
/// The record button.
const RECORD: Color32 = Color32::from_rgb(255, 92, 72);
pub const PANEL: Color32 = Color32::from_rgb(30, 31, 34);
/// Behind the picture and the timeline.
pub const WELL: Color32 = Color32::from_rgb(19, 20, 22);
pub const LINE: Color32 = Color32::from_rgb(48, 50, 55);

/// Hours, minutes, seconds and frames.
pub(crate) fn timecode(rate: Rate, t: Time) -> String {
    let seconds = t / SECOND;
    format!(
        "{:02}:{:02}:{:02}.{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        rate.frame_at(t % SECOND)
    )
}

/// Minutes and seconds, for a length.
pub(crate) fn min_sec(seconds: i64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// A time in the interface font, with every digit in a cell of one width so that it does not shake
/// while it runs.
pub fn digits(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) {
    let font = egui::FontId::proportional(size);
    let glyph = |c: char| ui.painter().layout_no_wrap(c.to_string(), font.clone(), color);
    let cell = ('0'..='9').map(|c| glyph(c).size().x).fold(0.0, f32::max);
    let glyphs: Vec<_> = text
        .chars()
        .map(|c| {
            let g = glyph(c);
            let width = if c.is_ascii_digit() { cell } else { g.size().x };
            (g, width)
        })
        .collect();
    let width = glyphs.iter().map(|g| g.1).sum();
    let height = glyphs.first().map_or(0.0, |g| g.0.size().y);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    let mut x = rect.left();
    for (g, width) in glyphs {
        let at = egui::pos2(x + (width - g.size().x) / 2.0, rect.top());
        ui.painter().galley(at, g, color);
        x += width;
    }
}

type Groups = &'static [&'static [Action]];

use Action::*;
const FILE: Groups = &[&[Save, SaveFrame]];
const EDIT: Groups = &[
    &[Undo, Redo],
    &[Split, TrimStart, TrimEnd, RippleDelete, Delete, RippleMarks, CloseGap],
    &[Copy, Paste, Duplicate],
    &[Roll, SlipBack, SlipForward, SlideBack, SlideForward],
    &[SelectAtPlayhead, SelectAll, SelectAfter],
    &[MarkIn, MarkOut, ClearMarks],
];
const CLIP: Groups = &[
    &[Link, Unlink, LayerUp, LayerDown],
    &[AddVideoTrack, AddAudioTrack, RemoveEmptyTracks],
    &[Nest, Unnest, OpenSequence, CloseSequence],
    &[AddTitle, AddAdjustment, AddSubtitle],
    &[OpenSource, InsertSource, AppendSource, CloseSource],
];
const PLAY: Groups = &[
    &[PlayPause, Backward, Stop, Forward],
    &[StepBack, StepForward, SecondBack, SecondForward],
    &[PreviousCut, NextCut, Home, End],
    &[Marker, PreviousMarker, NextMarker],
    &[Loop],
    &[Record],
];
/// A submenu of 클립.
const MULTICAM: Groups = &[&[MakeMulticam], &keys::ANGLES, &keys::WHOLE_ANGLES];
const VIEW: Groups = &[
    &[Fullscreen],
    &[ZoomIn, ZoomOut, ZoomFit, Snap, Guides],
    &[UiLarger, UiSmaller, UiReset],
    &[Palette, Shortcuts],
];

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

/// The frame of the menu and transport rows.
pub fn bar(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(16, 12))
}

/// egui's menu look, with room around each name so that the hover fill is not tight on the text.
fn roomy(s: &mut egui::Style) {
    egui::containers::menu::menu_style(s);
    s.spacing.button_padding = vec2(10.0, 4.0);
}

/// The menu bar and the menus that drop from it.
/// A menu of the bar. egui cuts off what does not fit the window, so it scrolls.
fn menu(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.menu_button(name, |ui| {
        let room = ui.ctx().content_rect().bottom() - ui.cursor().top() - 16.0;
        egui::ScrollArea::vertical()
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, add);
    });
}

fn menus() -> egui::MenuBar {
    egui::MenuBar::new()
        .config(egui::containers::menu::MenuConfig::new().style(roomy))
        .style(|s: &mut egui::Style| {
            roomy(s);
            s.spacing.item_spacing.x = 0.0;
        })
}

/// The one button that goes ahead: filled, as on 내보내기.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE)).fill(PRIMARY)
}

/// A window that asks or tells something: in the middle of the screen until moved, the size of what is in it.
pub fn dialog<'a>(ctx: &egui::Context, title: &'static str) -> egui::Window<'a> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
}

/// The buttons of a dialog: a line, and under it the one that goes ahead first.
pub fn footer<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(add).inner
}

/// The frame of the side panels: the same edge as the bars.
pub fn side() -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::same(16))
}

/// Every action by menu; each inner slice is separated from the next by a line.
#[cfg(test)]
const MENUS: &[Groups] = &[FILE, EDIT, CLIP, MULTICAM, PLAY, VIEW];

/// The look of every panel and control.
pub fn theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // The size of the interface has actions of its own, so that it is in the menu and kept.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 4.0);
        // Also the width of the number boxes, so that they line up.
        s.spacing.interact_size = vec2(48.0, 28.0);
        s.spacing.slider_width = 96.0;
        s.text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(15.0));
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(16);
        let v = &mut s.visuals;
        // Text in three steps: controls, labels, notes.
        v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(200, 201, 206);
        v.weak_text_color = Some(Color32::from_rgb(150, 152, 160));
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = WELL;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.hyperlink_color = ACCENT;
        v.window_corner_radius = CornerRadius::same(10);
        // Depth comes from the fill and a thin line, not from shadows (DESIGN.md).
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.menu_corner_radius = CornerRadius::same(8);
        let w = &mut v.widgets;
        for (state, fill) in [
            (&mut w.inactive, Color32::from_rgb(46, 48, 53)),
            (&mut w.hovered, Color32::from_rgb(60, 63, 70)),
            (&mut w.active, Color32::from_rgb(72, 76, 85)),
            // Also the title bar of the front window, so it stays close to the panel.
            (&mut w.open, Color32::from_rgb(38, 40, 44)),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.corner_radius = CornerRadius::same(8);
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.corner_radius = CornerRadius::same(8);
    });
}

impl App {
    pub fn can(&self, action: Action) -> bool {
        if self.source.is_some() && !in_source(action) {
            return false;
        }
        let selected = self.selected_group().is_some();
        match action {
            OpenSource => {
                let clip = self.target().and_then(|id| self.editor.project.clip(id));
                let media = clip.and_then(|c| self.editor.project.media(c.media));
                self.recording.is_none() && media.is_some_and(|m| m.generated.is_none() && !m.is_still())
            }
            InsertSource | AppendSource | CloseSource => self.source.is_some(),
            Record => self.recording() || self.microphone,
            RippleDelete | Delete => selected || self.timeline.cue.is_some(),
            Link => self.timeline.selected.len() > 1,
            Copy | Duplicate => selected,
            Paste => !self.copied.is_empty(),
            Unlink | LayerUp | LayerDown | Nest => selected,
            Unnest | OpenSequence => self.selected_sequence(),
            MakeMulticam => self.timeline.selected.len() > 1,
            SelectAll | SelectAfter => self.editor.project.clips().next().is_some(),
            RippleMarks => self.timeline.marks != (None, None),
            CloseGap => self.editor.project.gap_at(self.playhead).is_some(),
            angle if angle.angle().is_some() => self.editor.project.multicam_at(self.playhead).is_some(),
            CloseSequence => self.editor.nested(),
            // A sequence is shown without subtitles, so none can be made in one.
            AddSubtitle => !self.editor.nested(),
            AddVideoTrack => self.editor.project.tracks_of(one_core::TrackKind::Video).len() < MAX_TRACKS,
            AddAudioTrack => self.editor.project.tracks_of(one_core::TrackKind::Audio).len() < MAX_TRACKS,
            SaveFrame => self.editor.project.duration() > 0,
            Undo => self.editor.can_undo(),
            Redo => self.editor.can_redo(),
            Split => {
                let t = self.playhead;
                self.editor.project.clips().any(|c| c.start < t && t < c.end())
            }
            _ => true,
        }
    }

    /// Puts the app in the states named in `what` (separated by commas), to take a picture of them.
    pub(crate) fn open_for_shot(&mut self, what: &str) {
        for name in what.split(',') {
            match name {
                "select" => self.timeline.selected = self.editor.project.clips().map(|c| c.id).take(1).collect(),
                "export" => self.open_export(),
                "mixer" => self.mixer_window = true,
                "silence" => self.silence_window = Some(sound::Silence::default()),
                "versions" => self.versions_name = Some(String::new()),
                "keys" => self.keys_window = true,
                "thumbnail" => self.thumbnail_title = Some(String::new()),
                "scopes" => self.scopes = true,
                "source" => {
                    if let Some(m) = self.editor.project.media.first().map(|m| m.id) {
                        self.open_source(m);
                        if let Some(s) = &mut self.source {
                            let d = s.project.duration();
                            (s.playhead, s.marks) = (d / 2, (Some(d / 4), Some(d * 3 / 4)));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The shortcut, availability and reason against of what the timeline's right-click menus offer.
    pub(crate) fn menu_state(&self) -> Vec<(Action, String, bool, Option<&'static str>)> {
        [
            Split,
            RippleDelete,
            Delete,
            Copy,
            Paste,
            Duplicate,
            Link,
            Unlink,
            Nest,
            OpenSequence,
            Marker,
            MarkIn,
            MarkOut,
            ClearMarks,
            RippleMarks,
            ZoomFit,
            AddVideoTrack,
            AddAudioTrack,
            RemoveEmptyTracks,
            AddSubtitle,
        ]
        .map(|a| (a, self.keys_text(a), self.can(a), self.why(a)))
        .to_vec()
    }

    fn keys_text(&self, action: Action) -> String {
        let names: Vec<String> = self.keys.of(action).into_iter().map(keys::shown).collect();
        names.first().cloned().unwrap_or_default()
    }

    /// A button that runs an action, with its name and shortcut as the tooltip.
    fn tool(&mut self, ui: &mut egui::Ui, text: &str, action: Action) {
        let hint = format!("{} ({})", action.label(), self.keys_text(action));
        let button = egui::Button::new(text);
        let response = ui.add_enabled(self.can(action), button).on_hover_text(hint);
        if self.explain_here(response, action).clicked() {
            self.run(action);
        }
    }

    /// A tool button: a small picture and the name, the shortcut in the tooltip.
    fn tool_icon(&mut self, ui: &mut egui::Ui, text: &str, action: Action) {
        let hint = format!("{} ({})", action.label(), self.keys_text(action));
        let enabled = self.can(action);
        let on = matches!(action, Record) && self.recording();
        let response = self.explain_here(icon_button(ui, text, action, enabled, on).on_hover_text(hint), action);
        if enabled && response.clicked() {
            self.run(action);
        }
    }

    /// What to do before a greyed out action works, the open source first.
    fn why(&self, action: Action) -> Option<&'static str> {
        if self.source.is_some() && !in_source(action) {
            Some("원본 보기를 닫으면 쓸 수 있습니다 (Esc)")
        } else {
            why_not(action)
        }
    }

    fn explain_here(&self, response: egui::Response, action: Action) -> egui::Response {
        explain(response, self.why(action))
    }

    fn actions(&mut self, ui: &mut egui::Ui, groups: Groups) {
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                ui.separator();
            }
            for &action in *group {
                if action == AddTitle {
                    self.title_menu(ui);
                    continue;
                }
                let button = egui::Button::new(action.label()).shortcut_text(self.keys_text(action));
                let response = ui.add_enabled(self.can(action), button);
                if self.explain_here(response, action).clicked() {
                    self.run(action);
                    ui.close();
                }
            }
        }
    }

    /// The entry of the menu bar, which draws its own arrow.
    fn title_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("제목 추가", |ui| self.title_templates(ui));
    }

    fn title_templates(&mut self, ui: &mut egui::Ui) {
        for (i, (name, _)) in one_core::Title::templates().iter().enumerate() {
            if ui.button(*name).clicked() {
                self.add_title(i);
                ui.close();
            }
        }
    }

    pub fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let item = |ui: &mut egui::Ui, text: &str, enabled: bool| {
            let clicked = ui.add_enabled(enabled, egui::Button::new(text)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        let filled = self.editor.project.duration() > 0;
        menus().ui(ui, |ui| {
            menu(ui, "파일", |ui| {
                if item(ui, "새 프로젝트", true) {
                    self.new_project();
                }
                if item(ui, "열기", true) {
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
                if item(ui, "다른 이름으로 저장", true) {
                    self.save_as();
                }
                if item(ui, "버전 (이름 붙여 저장, 되돌리기)", true) {
                    self.versions_name.get_or_insert_with(String::new);
                }
                ui.separator();
                if item(ui, "미디어 가져오기", true) {
                    self.import_dialog();
                }
                if item(ui, "프로젝트 묶기 (파일 모으기)", filled && self.bundling.is_none()) {
                    self.bundle_project();
                }
                if item(ui, "썸네일 만들기", filled) {
                    self.pause();
                    self.thumbnail_title.get_or_insert_with(String::new);
                }
                if item(ui, "내보내기", filled) {
                    self.open_export();
                }
            });
            menu(ui, "편집", |ui| self.actions(ui, EDIT));
            menu(ui, "클립", |ui| {
                self.actions(ui, CLIP);
                ui.menu_button("멀티캠", |ui| self.actions(ui, MULTICAM));
                ui.separator();
                if item(ui, "무음 삭제", true) {
                    self.silence_window = match self.silence_window {
                        Some(_) => None,
                        None => Some(sound::Silence::default()),
                    };
                }
                if item(ui, "군말 삭제 (음, 어)", filled && self.listening.is_none()) {
                    self.find_fillers(ui.ctx());
                }
                if item(ui, "챕터 자동 제안 (긴 쉼 뒤)", filled) {
                    self.suggest_chapters();
                }
                if item(ui, "하이라이트 추천 (큰 반응, 빠른 말)", filled) {
                    self.suggest_highlights();
                }
                if item(ui, "대본으로 편집", filled && self.listening.is_none()) {
                    self.open_script(ui.ctx());
                }
                if item(ui, "소리로 맞추기 (클립 두 개 선택)", self.timeline.selected.len() == 2) {
                    self.sync_sound();
                }
                ui.separator();
                for (label, kind) in [
                    ("천천히 확대", Zoom::SlowIn),
                    ("천천히 축소", Zoom::SlowOut),
                    ("강조 확대 (재생 위치부터)", Zoom::Punch),
                ] {
                    if item(ui, label, filled) {
                        self.zoom_clip(kind);
                    }
                }
            });
            menu(ui, "재생", |ui| self.actions(ui, PLAY));
            menu(ui, "자막", |ui| {
                if self.editor.nested() {
                    ui.disable();
                }
                if item(ui, "자막 가져오기", true) {
                    self.import_subtitles();
                }
                if item(
                    ui,
                    "번역 자막 붙이기 (줄 수가 같은 SRT)",
                    !self.editor.project.subtitles.is_empty(),
                ) {
                    self.import_translation();
                }
                if item(ui, "자막 내보내기", !self.editor.project.subtitles.is_empty()) {
                    self.export_subtitles();
                }
                if item(ui, "자동 자막", filled && self.listening.is_none()) {
                    self.recognise_speech(ui.ctx());
                }
                ui.menu_button("인식 언어", |ui| {
                    for (code, name) in crate::layout::LANGUAGES {
                        if ui.selectable_label(self.language == code, name).clicked() {
                            self.language = code.to_owned();
                            ui.close();
                        }
                    }
                });
            });
            menu(ui, "보기", |ui| {
                self.actions(ui, VIEW);
                ui.separator();
                ui.checkbox(&mut self.show_media, "미디어 패널");
                ui.checkbox(&mut self.show_inspector, "속성 패널");
                ui.separator();
                if item(ui, "믹서", true) {
                    self.mixer_window ^= true;
                }
                if item(ui, "스코프", true) {
                    self.scopes ^= true;
                }
                if item(ui, "멀티캠 각도", true) {
                    self.angles ^= true;
                }
                if ui
                    .checkbox(&mut self.use_proxies, "프록시 보기")
                    .on_hover_text("만들어 둔 프록시로 미리보기. 내보내기는 항상 원본.")
                    .changed()
                {
                    self.refresh_proxies();
                }
                ui.separator();
                self.workspace_menu(ui);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let size = vec2(92.0, 28.0);
                let export = primary("내보내기").min_size(size);
                let export = ui
                    .add_enabled(filled, export)
                    .on_disabled_hover_text("타임라인에 영상을 올리면 내보낼 수 있습니다");
                if export.clicked() {
                    self.open_export();
                }
                let fill = ui.ctx().global_style().visuals.widgets.inactive.weak_bg_fill;
                if ui
                    .add(egui::Button::new("가져오기").fill(fill).min_size(size))
                    .clicked()
                {
                    self.import_dialog();
                }
            });
        });
    }

    /// The bottom line: what just happened, and which project file this is.
    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("note")
            .frame(
                egui::Frame::new()
                    .fill(WELL)
                    .inner_margin(egui::Margin::symmetric(16, 3)),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let name = self
                        .editor
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(name).weak()));
                        if self.editor.nested() && ui.button("중첩 편집 중 · 나가기").clicked() {
                            self.run(Action::CloseSequence);
                        }
                        let mut note = note(&self.message, &mut self.message_since, Instant::now()).to_owned();
                        if let Some(running) = &self.export {
                            let (done, total) = (running.done.load(Relaxed), running.total.load(Relaxed));
                            note = export_note(done, total, self.queue.len());
                        }
                        // The same words again are a new note: forget the old one once it has faded.
                        if note == "준비됨" && !self.message.is_empty() {
                            self.message.clear();
                            self.message_since = None;
                        } else if !self.message.is_empty() {
                            ui.ctx().request_repaint_after(Duration::from_secs(1));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&note).weak()).truncate());
                        });
                    });
                });
            });
    }

    pub fn import_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new().pick_files() {
            self.import(files);
        }
    }

    /// The edits used most, right above the tracks.
    pub fn tool_strip(&mut self, ui: &mut egui::Ui) {
        // Air above and below, between the picture and the tracks.
        let margin = egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 12));
        // Wraps to a second row in a narrow window, instead of running off the edge.
        margin.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Arrows everyone knows: no names, so that the row stays one.
                self.tool_icon(ui, "", Undo);
                self.tool_icon(ui, "", Redo);
                ui.separator();
                self.tool_icon(ui, "자르기", Split);
                self.tool_icon(ui, "삭제", RippleDelete);
                self.tool_icon(ui, "마커", Marker);
                ui.separator();
                let title = icon_button(ui, "제목 추가", AddTitle, true, false);
                egui::Popup::menu(&title).show(|ui| self.title_templates(ui));
                self.tool_icon(ui, "자막 추가", AddSubtitle);
                let record = if self.recording() { "녹음 끝" } else { "녹음" };
                self.tool_icon(ui, record, Record);
                ui.separator();
                // In line with the rest: pinned to the right it would lie over them in a narrow window.
                magnifier(ui);
                self.tool(ui, "−", ZoomOut);
                let zoom = egui::Slider::new(&mut self.timeline.zoom, 0.2..=2000.0)
                    .logarithmic(true)
                    .show_value(false);
                ui.add(zoom);
                self.tool(ui, "+", ZoomIn);
                self.tool(ui, "전체 보기", ZoomFit);
            })
        });
    }

    /// Playback controls and the time, centred under the picture.
    pub fn transport(&mut self, ui: &mut egui::Ui) {
        // Five playback buttons and the full screen one, all of one width, so the row can be centred.
        let (width, gap) = (36.0, 4.0);
        let buttons = 6.0 * width + 5.0 * gap;
        // In a narrow window the buttons get a row of their own under the time.
        if ui.available_width() < buttons + 230.0 {
            ui.horizontal(|ui| self.clock(ui));
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - buttons).max(0.0) / 2.0);
                self.playback_buttons(ui, width, gap);
            });
        } else {
            ui.horizontal(|ui| {
                let (left, full) = (ui.cursor().left(), ui.available_width());
                self.clock(ui);
                // Under the middle of the picture, or after the time when there is no room for that.
                let centred = left + (full - buttons) / 2.0;
                ui.add_space((centred - ui.cursor().left()).max(0.0));
                self.playback_buttons(ui, width, gap);
            });
        }
    }

    fn clock(&self, ui: &mut egui::Ui) {
        let rate = self.watched().rate;
        digits(ui, &timecode(rate, self.head()), 18.0, PLAYHEAD);
        let quiet = ui.visuals().weak_text_color();
        let total = format!("/ {}", timecode(rate, self.watched().duration()));
        digits(ui, &total, 13.0, quiet);
        if !matches!(self.speed(), 0 | 1) {
            ui.monospace(format!("{}x", self.speed()));
        }
    }

    fn playback_buttons(&mut self, ui: &mut egui::Ui, width: f32, gap: f32) {
        ui.spacing_mut().item_spacing.x = gap;
        for action in [Home, StepBack, PlayPause, StepForward, End, Fullscreen] {
            let hint = format!("{} ({})", action.label(), self.keys_text(action));
            let button = ui.add(egui::Button::new("").min_size(vec2(width, 28.0)));
            let color = ui.style().interact(&button).fg_stroke.color;
            let on = match action {
                Fullscreen => self.fullscreen,
                _ => self.player.is_some(),
            };
            glyph(ui.painter(), button.rect.center(), action, on, color);
            named(&button, true, action);
            // Above, so that it does not cover the tool strip.
            let mut tip = egui::Tooltip::for_enabled(&button);
            tip.popup = tip.popup.align(egui::RectAlign::TOP);
            tip.show(|ui| ui.label(hint));
            if button.clicked() {
                self.run(action);
            }
        }
    }
}

/// Says on a greyed out control of an action what to do first.
pub(crate) fn explain(response: egui::Response, why: Option<&'static str>) -> egui::Response {
    match why {
        Some(why) => response.on_disabled_hover_text(why),
        None => response,
    }
}

/// The window of work in the background: what `body` shows of it, and a button to give it up. True when
/// that was pressed.
pub(crate) fn progress(ctx: &egui::Context, title: &'static str, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let mut cancel = false;
    dialog(ctx, title).show(ctx, |ui| {
        body(ui);
        cancel = footer(ui, |ui| ui.button("취소").clicked());
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(200));
    cancel
}

/// What to do before a greyed out action works.
fn why_not(action: Action) -> Option<&'static str> {
    match action {
        RippleDelete | Delete => Some("지울 클립이나 자막을 먼저 고르세요"),
        Link => Some("묶을 클립을 둘 이상 고르세요"),
        Copy | Duplicate => Some("클립을 먼저 고르세요"),
        Paste => Some("먼저 클립을 복사하세요"),
        Unlink | LayerUp | LayerDown | Nest => Some("클립을 먼저 고르세요"),
        Unnest | OpenSequence => Some("중첩 시퀀스 클립을 고르세요"),
        SelectAll | SelectAfter => Some("타임라인에 클립이 없습니다"),
        RippleMarks => Some("I와 O로 구간을 먼저 표시하세요"),
        CloseGap => Some("재생 위치를 뒤에 클립이 있는 빈자리로 옮기세요"),
        MakeMulticam => Some("같은 장면을 찍은 녹화 클립을 둘 이상 고르세요"),
        angle if angle.angle().is_some() => Some("재생 위치에 멀티캠 클립이 없습니다. 먼저 멀티캠을 만드세요"),
        CloseSequence => Some("중첩 시퀀스를 열지 않았습니다"),
        Record => Some("마이크를 연결하세요"),
        AddSubtitle => Some("자막은 중첩 밖에서 넣습니다"),
        AddVideoTrack | AddAudioTrack => Some("트랙을 더 만들 수 없습니다"),
        SaveFrame => Some("타임라인에 영상을 올리세요"),
        OpenSource => Some("파일에서 온 영상이나 소리 클립을 고르세요"),
        InsertSource | AppendSource | CloseSource => Some("원본 보기를 먼저 여세요"),
        Split => Some("재생 위치를 클립 안으로 옮기세요"),
        Undo => Some("되돌릴 작업이 없습니다"),
        Redo => Some("다시 실행할 작업이 없습니다"),
        _ => None,
    }
}

/// Says that the slider and its buttons are the timeline's zoom.
fn magnifier(ui: &mut egui::Ui) {
    let (rect, response) = ui.allocate_exact_size(vec2(14.0, 28.0), egui::Sense::hover());
    response.on_hover_text("타임라인 확대, 축소");
    let pen = Stroke::new(1.5, ui.visuals().weak_text_color());
    let c = rect.center() - vec2(1.5, 1.5);
    ui.painter().circle_stroke(c, 4.5, pen);
    ui.painter().line_segment([c + vec2(3.2, 3.2), c + vec2(7.0, 7.0)], pen);
}

fn icon_button(ui: &mut egui::Ui, text: &str, action: Action, enabled: bool, on: bool) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    let (icon, pad) = (14.0, 10.0);
    let gap = if text.is_empty() { 0.0 } else { 6.0 };
    // Drawn, not written: the arrow character comes out wrong with some system fonts.
    let menu = if action == AddTitle { 14.0 } else { 0.0 };
    let size = vec2(pad * 2.0 + icon + gap + galley.size().x + menu, 28.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let style = *ui.style().interact(&response);
    let ink = if enabled {
        style.fg_stroke.color
    } else {
        ui.visuals().weak_text_color().gamma_multiply(0.6)
    };
    ui.painter().rect_filled(rect, style.corner_radius, style.weak_bg_fill);
    let centre = egui::pos2(rect.left() + pad + icon / 2.0, rect.center().y);
    tool_glyph(ui.painter(), centre, action, on, ink);
    let at = egui::pos2(rect.left() + pad + icon + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, ink);
    if menu > 0.0 {
        let c = egui::pos2(rect.right() - pad - 3.0, rect.center().y);
        let points = vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)];
        ui.painter().add(egui::Shape::convex_polygon(points, ink, Stroke::NONE));
    }
    named(&response, enabled, action);
    response
}

/// A drawn button has no words of its own for a screen reader.
fn named(response: &egui::Response, enabled: bool, action: Action) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, action.label()));
}

/// The tool strip symbols, in a 14 pixel square around `c`.
fn tool_glyph(painter: &egui::Painter, c: egui::Pos2, action: Action, on: bool, color: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y);
    let pen = Stroke::new(1.5, color);
    let line = |points: Vec<egui::Pos2>| painter.add(egui::Shape::line(points, pen));
    // An arc round to an arrowhead, mirrored for redo: `s` is 1 for undo and -1 for redo.
    let turn = |s: f32| {
        let p = |t: f32| at(s * 5.5 * t.cos(), 5.5 * t.sin() + 1.0);
        let arc: Vec<_> = (0..=8).map(|i| p(1.2 - 3.6 * i as f32 / 8.0)).collect();
        let tip = p(-2.4);
        let d = (tip - arc[7]).normalized();
        let side = vec2(-d.y, d.x) * 3.0;
        line(arc);
        line(vec![tip - d * 3.0 + side, tip, tip - d * 3.0 - side]);
    };
    match action {
        Undo => turn(1.0),
        Redo => turn(-1.0),
        // Scissors: two blades crossing above their rings.
        Split => {
            for s in [-1.0, 1.0] {
                line(vec![at(s * 4.5, -7.0), at(-s * 2.0, 2.5)]);
                painter.circle_stroke(at(-s * 3.5, 4.5), 2.3, pen);
            }
        }
        AddTitle => {
            line(vec![at(-5.5, -3.5), at(-5.5, -6.0), at(5.5, -6.0), at(5.5, -3.5)]);
            line(vec![at(0.0, -6.0), at(0.0, 6.0)]);
            line(vec![at(-2.5, 6.0), at(2.5, 6.0)]);
        }
        // A screen with two lines of words at the bottom.
        AddSubtitle => {
            let screen = egui::Rect::from_center_size(c, vec2(14.0, 12.0));
            painter.rect_stroke(screen, 2.0, pen, egui::StrokeKind::Inside);
            line(vec![at(-4.0, 0.5), at(4.0, 0.5)]);
            line(vec![at(-4.0, 3.5), at(1.5, 3.5)]);
        }
        RippleDelete => {
            line(vec![at(-6.0, -4.5), at(6.0, -4.5)]);
            line(vec![at(-2.0, -4.5), at(-2.0, -7.0), at(2.0, -7.0), at(2.0, -4.5)]);
            line(vec![at(-4.5, -4.5), at(-3.8, 7.0), at(3.8, 7.0), at(4.5, -4.5)]);
        }
        Marker => {
            line(vec![at(-4.0, 7.0), at(-4.0, -7.0)]);
            let flag = vec![at(-4.0, -7.0), at(6.0, -3.5), at(-4.0, 0.0)];
            painter.add(egui::Shape::convex_polygon(flag, color, Stroke::NONE));
        }
        Record if on => {
            painter.rect_filled(egui::Rect::from_center_size(c, vec2(10.0, 10.0)), 2.0, RECORD);
        }
        _ => {
            painter.circle_filled(c, 5.5, RECORD);
        }
    }
}

/// The transport symbols, drawn here: the font's media characters come out as coloured emoji.
fn glyph(painter: &egui::Painter, c: egui::Pos2, action: Action, on: bool, color: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y);
    // A triangle with its flat side at `base` and its tip at `tip`.
    let triangle = |base: f32, tip: f32| {
        let points = vec![at(base, -6.0), at(tip, 0.0), at(base, 6.0)];
        painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    };
    let bar = |x: f32, width: f32| {
        let rect = egui::Rect::from_center_size(at(x, 0.0), vec2(width, 12.0));
        painter.rect_filled(rect, 0.0, color);
    };
    let chevron = |back: f32, tip: f32| {
        let points = vec![at(back, -5.0), at(tip, 0.0), at(back, 5.0)];
        painter.add(egui::Shape::line(points, Stroke::new(1.8, color)));
    };
    match action {
        Home => {
            bar(-5.0, 2.0);
            triangle(5.0, -4.0);
        }
        // One frame: a step up to a line, unlike the filled jumps to the ends.
        StepBack => {
            bar(-3.5, 1.8);
            chevron(3.5, -0.5);
        }
        PlayPause if on => {
            bar(-3.0, 3.0);
            bar(3.0, 3.0);
        }
        PlayPause => triangle(-4.0, 6.0),
        StepForward => {
            bar(3.5, 1.8);
            chevron(-3.5, 0.5);
        }
        // Four corners, pointing out to fill the screen and in to leave it.
        Fullscreen => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let (corner, arm) = if on { (2.5, 4.0) } else { (6.5, -4.0) };
                let points = vec![
                    at(x * (corner + arm), y * corner),
                    at(x * corner, y * corner),
                    at(x * corner, y * (corner + arm)),
                ];
                painter.add(egui::Shape::line(points, Stroke::new(1.8, color)));
            }
        }
        _ => {
            triangle(-5.0, 4.0);
            bar(5.0, 2.0);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn menu_names_have_room_around_them() {
        let ctx = egui::Context::default();
        super::theme(&ctx);
        let mut room = egui::Vec2::ZERO;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            super::menus().ui(ui, |ui| {
                let font = egui::TextStyle::Button.resolve(ui.style());
                let text = ui.painter().layout_no_wrap("파일".into(), font, super::Color32::WHITE);
                let name = ui.menu_button("파일", |_| {}).response;
                room = name.rect.size() - text.size();
            });
        });
        output.textures_delta.clear();
        assert!(room.x >= 16.0 && room.y >= 8.0, "{room}");
    }

    use super::*;

    #[test]
    fn controls_have_air_between_them() {
        let ctx = egui::Context::default();
        theme(&ctx);
        let s = ctx.global_style().spacing.clone();
        assert_eq!((s.item_spacing.y, s.interact_size.y), (8.0, 28.0));
        assert_eq!(s.window_margin, egui::Margin::same(16));
    }

    #[test]
    fn the_status_line_shows_export_progress_and_the_queue() {
        assert_eq!(export_note(1, 4, 0), "내보내는 중 25%");
        assert_eq!(export_note(5, 4, 2), "내보내는 중 100% (대기 2개)");
        assert_eq!(export_note(0, 0, 0), "내보내는 중 0%");
    }

    #[test]
    fn a_timecode_counts_frames_after_the_seconds() {
        let rate = one_core::Rate { num: 30, den: 1 };
        assert_eq!(timecode(rate, 3661 * SECOND + SECOND / 2), "01:01:01.15");
    }

    #[test]
    fn a_note_in_the_status_line_fades_after_a_few_seconds() {
        let start = Instant::now();
        let mut seen = None;
        assert_eq!(note("", &mut seen, start), "준비됨");
        assert_eq!(note("저장했습니다", &mut seen, start), "저장했습니다");
        assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR / 2), "저장했습니다");
        assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR), "준비됨");
        // A new note of the same words is a new note.
        assert_eq!(note("", &mut seen, start + NOTE_FOR), "준비됨");
        assert_eq!(note("저장했습니다", &mut seen, start + NOTE_FOR), "저장했습니다");
    }

    #[test]
    fn every_action_is_in_exactly_one_menu() {
        for &action in Action::ALL {
            let listed = MENUS
                .iter()
                .flat_map(|m| m.iter().copied().flatten())
                .filter(|&&a| a == action);
            assert_eq!(listed.count(), 1, "{action:?}");
        }
    }

    #[test]
    fn every_greyed_out_action_says_what_to_do() {
        let data = crate::test_support::data_dir("why");
        let app = App::new(&egui::Context::default(), data);
        for &action in Action::ALL.iter().filter(|&&a| !app.can(a)) {
            assert!(why_not(action).is_some(), "{}", action.label());
        }
    }
}
