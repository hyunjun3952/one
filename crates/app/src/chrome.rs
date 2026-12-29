//! The frame around the work: theme, menu bar, tool strip and transport.
mod menu;
mod transport;

use crate::editor::{Editor, SaveState};
use crate::keys::{self, Action};
use crate::{App, sound};
use Action::*;
use eframe::egui::{self, Color32, CornerRadius, Stroke, vec2};
pub use menu::{in_source, watches};
use one_core::{MAX_TRACKS, Rate, SECOND, Time, Zoom};
use std::collections::HashSet;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// How long a note stays in the status line.
const NOTE_FOR: Duration = Duration::from_secs(8);
/// How the note of a finished export begins. That note does not fade: see `note`.
pub const EXPORTED: &str = "내보내기 완료: ";

/// What the status line shows: `message` until it has been there for `NOTE_FOR`, then "준비됨".
/// `seen` remembers when the message appeared.
fn note<'a>(message: &'a str, seen: &mut Option<(String, Instant)>, now: Instant) -> &'a str {
    if message.is_empty() {
        *seen = None;
        return "준비됨";
    }
    if seen.as_ref().is_none_or(|(before, _)| before != message) {
        *seen = Some((message.to_owned(), now));
    }
    let since = seen.as_ref().map_or(now, |s| s.1);
    // The end of an export is what one comes back for: it stays until another note comes.
    if now.duration_since(since) >= NOTE_FOR && !message.starts_with(EXPORTED) {
        "준비됨"
    } else {
        message
    }
}

/// The status line while a file is being written, so the progress shows with the window closed.
fn export_note(done: i64, total: i64, left: Option<Duration>, queued: usize) -> String {
    let percent = (done as f64 / total.max(1) as f64 * 100.0).clamp(0.0, 100.0) as u32;
    let mut note = format!("내보내는 중 {percent}%");
    if let Some(left) = left {
        note += &match left.as_secs().div_ceil(60) {
            0 | 1 => " · 1분 이내 남음".to_owned(),
            m @ 2..60 => format!(" · 약 {m}분 남음"),
            m => format!(" · 약 {}시간 {}분 남음", m / 60, m % 60),
        };
    }
    if queued > 0 {
        note += &format!(" · 대기 {queued}개");
    }
    note
}

/// A colour of the interface in each theme.
#[derive(Clone, Copy)]
pub struct Themed {
    pub dark: Color32,
    pub light: Color32,
}

impl Themed {
    pub fn of(self, ctx: &egui::Context) -> Color32 {
        self.pick(ctx.theme())
    }

    fn pick(self, theme: egui::Theme) -> Color32 {
        match theme {
            egui::Theme::Dark => self.dark,
            egui::Theme::Light => self.light,
        }
    }
}

pub const fn themed([r, g, b]: [u8; 3], [lr, lg, lb]: [u8; 3]) -> Themed {
    Themed {
        dark: Color32::from_rgb(r, g, b),
        light: Color32::from_rgb(lr, lg, lb),
    }
}

pub const ACCENT: Themed = themed([76, 141, 255], [40, 98, 200]);
/// The fill of the main button: dark enough to read white words on.
pub const PRIMARY: Color32 = Color32::from_rgb(48, 108, 210);
/// The strongest ink: words on a selection, the border of what is selected.
pub const INK: Themed = themed([255; 3], [16, 17, 20]);
/// The playhead, and the time it stands at.
pub const PLAYHEAD: Themed = themed([226, 228, 232], [30, 31, 35]);
/// The record button.
const RECORD: Themed = themed([255, 92, 72], [214, 48, 36]);
/// Formats text as an error message.
pub(crate) const DANGER: Themed = themed([235, 85, 75], [165, 28, 22]);
/// The hint colour of the theme: help, units, the name of an off track.
pub const MEMO: Themed = themed([150, 152, 160], [84, 86, 94]);
/// Text on buttons and in input fields, and the names of fields.
pub const CONTROL: Themed = themed([230, 231, 235], [24, 25, 29]);
pub const LABEL: Themed = themed([200, 201, 206], [38, 40, 46]);
/// How much of itself a disabled control keeps: its words still read at 4.5:1.
pub const DISABLED_ALPHA: f32 = 0.65;
/// How opaque the fill of a selection is.
const SELECTION_ALPHA: f32 = 0.55;
pub const CHECK_EDGE: Themed = themed([110, 113, 122], [118, 121, 130]);
/// The fill of the switch of an off track.
pub const OFF_SWITCH: Color32 = Color32::from_rgb(150, 60, 55);
pub const PANEL: Themed = themed([30, 31, 34], [246, 247, 249]);
/// Behind the picture and the timeline.
pub const WELL: Themed = themed([19, 20, 22], [226, 228, 232]);
pub const LINE: Themed = themed([48, 50, 55], [204, 207, 213]);
/// The fill of buttons and widgets: at rest, under the mouse, pressed, and open.
const REST: Themed = themed([46, 48, 53], [226, 228, 233]);
const HOVERED: Themed = themed([60, 63, 70], [214, 217, 224]);
const PRESSED: Themed = themed([72, 76, 85], [202, 206, 214]);
/// Also the title bar of the front window, so it stays close to the panel.
const OPEN: Themed = themed([38, 40, 44], [236, 238, 241]);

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

/// The frame of the menu and transport rows.
pub fn bar(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(16, 12))
}

/// egui's menu look, with room around each name so that the hover fill is not tight on the text.
fn roomy(s: &mut egui::Style) {
    egui::containers::menu::menu_style(s);
    s.spacing.button_padding = vec2(12.0, 4.0);
}

/// Buttons of a tool row lie flat until pointed at: a fill behind every one of them is a row of boxes.
pub fn flat(ui: &mut egui::Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
}

/// The one button that goes ahead: filled, as on 내보내기.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE)).fill(PRIMARY)
}

/// Creates a dialog centered on the screen and sized to its contents.
pub fn dialog<'a>(ctx: &egui::Context, title: &'static str) -> egui::Window<'a> {
    let screen = ctx.content_rect();
    let seen = egui::Id::unique(("dialog-screen", title));
    let resized = ctx.data_mut(|d| {
        let before = d.get_temp::<egui::Rect>(seen);
        d.insert_temp(seen, screen);
        before.is_some_and(|before| before != screen)
    });
    let window = egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .max_height(screen.height() - 2.0 * DIALOG_EDGE);
    if resized {
        window.current_pos(screen.center())
    } else {
        window.default_pos(screen.center())
    }
}

/// The least room between a dialog and the edge of the app's window.
const DIALOG_EDGE: f32 = 16.0;

/// The part of a dialog above its buttons, which scrolls when the app's window is too short for it, so that
/// the buttons under it are always on screen.
pub fn dialog_body<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // The title, the margins and a row of buttons with its line.
    let room = ui.ctx().content_rect().height() - 2.0 * DIALOG_EDGE - 140.0;
    egui::ScrollArea::vertical()
        .max_height(room.max(80.0))
        .auto_shrink([true, true])
        .show(ui, add)
        .inner
}

/// The buttons of a dialog: a line, and under it the one that goes ahead first.
pub fn footer<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(add).inner
}

/// A checkbox with an edge: its fill alone hardly shows on a panel. Not in the theme, where the edge would go
/// around every button too.
pub fn check<'a>(ui: &mut egui::Ui, on: &'a mut bool, text: impl egui::IntoAtoms<'a>) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, CHECK_EDGE.of(ui.ctx()));
        ui.checkbox(on, text)
    })
    .inner
}

/// The keys beside a menu entry. A disabled entry writes them as brightly as its name: the hint colour, dimmed
/// once more, could not be read.
pub fn keys_beside(ctx: &egui::Context, keys: String, enabled: bool) -> egui::RichText {
    let keys = egui::RichText::new(keys);
    if enabled {
        keys.weak()
    } else {
        keys.color(LABEL.of(ctx))
    }
}

/// The frame of the side panels: the same edge as the bars.
pub fn side(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL.of(ctx))
        .inner_margin(egui::Margin::same(16))
}

/// The look of every panel and control, in both themes. Which one shows is a preference.
pub fn theme(ctx: &egui::Context) {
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
        s.text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(12.5));
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(16);
        let v = &mut s.visuals;
        let theme = egui::Theme::from_dark_mode(v.dark_mode);
        // Text in three steps: controls, labels, notes.
        v.widgets.noninteractive.fg_stroke.color = LABEL.pick(theme);
        v.widgets.inactive.fg_stroke.color = CONTROL.pick(theme);
        v.disabled_alpha = DISABLED_ALPHA;
        v.weak_text_color = Some(MEMO.pick(theme));
        v.panel_fill = PANEL.pick(theme);
        v.window_fill = PANEL.pick(theme);
        v.extreme_bg_color = WELL.pick(theme);
        v.selection.bg_fill = ACCENT.pick(theme).gamma_multiply(SELECTION_ALPHA);
        v.selection.stroke = Stroke::new(1.0, INK.pick(theme));
        v.hyperlink_color = ACCENT.pick(theme);
        v.window_corner_radius = CornerRadius::same(10);
        // Depth comes from the fill and a thin line, not from shadows (DESIGN.md).
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.window_stroke = Stroke::new(1.0, LINE.pick(theme));
        v.menu_corner_radius = CornerRadius::same(8);
        let w = &mut v.widgets;
        for (state, fill) in [
            (&mut w.inactive, REST),
            (&mut w.hovered, HOVERED),
            (&mut w.active, PRESSED),
            (&mut w.open, OPEN),
        ] {
            state.weak_bg_fill = fill.pick(theme);
            state.bg_fill = fill.pick(theme);
            state.bg_stroke = Stroke::NONE;
            state.corner_radius = CornerRadius::same(8);
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE.pick(theme));
        w.noninteractive.corner_radius = CornerRadius::same(8);
    });
}

impl App {
    pub fn can(&self, action: Action) -> bool {
        if self.source.is_some() && !in_source(action) {
            return false;
        }
        if self.locked_out(action) {
            return false;
        }
        let selected = self.selected_group().is_some();
        match action {
            OpenSource => {
                let clip = self.target().and_then(|id| self.editor.project().clip(id));
                let media = clip.and_then(|c| self.editor.project().media(c.media));
                self.recording.is_none() && media.is_some_and(|m| m.is_footage())
            }
            InsertSource | AppendSource | CloseSource => self.source.is_some(),
            Record => self.recording() || self.microphone || self.recording_input.is_some(),
            RippleDelete | Delete => selected || self.timeline.cue.is_some() || !self.picked_media().is_empty(),
            Cut | Copy | Duplicate | Unlink | Nest => selected,
            LayerUp | LayerDown => selected && !self.picture_groups().is_empty(),
            Roll | SlipBack | SlipForward | SlideBack | SlideForward => self.target().is_some(),
            Link | MakeMulticam => self.timeline.selected.len() > 1,
            Export | SaveFrame => self.editor.project().duration() > 0,
            Paste => !self.copied.is_empty(),
            Unnest | OpenSequence => self.selected_sequence(),
            SelectAll | SelectAfter => self.editor.project().clips().next().is_some(),
            RippleMarks => self.timeline.marks != (None, None),
            CloseGap => self.editor.project().gap_at(self.playhead).is_some(),
            angle if angle.angle().is_some() => self.editor.project().multicam_at(self.playhead).is_some(),
            CloseSequence => self.editor.nested(),
            // A sequence is shown without subtitles, so none can be made in one.
            AddSubtitle => !self.editor.nested(),
            SplitSubtitle => {
                let p = self.editor.project();
                let t = p.rate.snap(self.playhead);
                p.subtitle_at(t).is_some_and(|c| c.start < t)
            }
            MergeSubtitle => self.cue_to_merge().is_some(),
            AddVideoTrack => self.editor.project().tracks_of(one_core::TrackKind::Video).len() < MAX_TRACKS,
            AddAudioTrack => self.editor.project().tracks_of(one_core::TrackKind::Audio).len() < MAX_TRACKS,
            // Ending the take is an edit, which would be the one undone.
            Undo => !self.recording() && self.editor.can_undo(),
            Redo => !self.recording() && self.editor.can_redo(),
            Split => {
                let t = self.playhead;
                let tracks = &self.editor.project().tracks;
                tracks.iter().any(|track| track.clip_at(t).is_some_and(|c| c.start < t))
            }
            _ => true,
        }
    }

    /// Whether all the action would change is on locked tracks.
    fn locked_out(&self, action: Action) -> bool {
        let p = self.editor.project();
        if !p.tracks.iter().any(|t| t.locked) {
            return false;
        }
        // Asked every frame: each action looks at every clip at most once or twice.
        let mut open = p.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips);
        match action {
            RippleDelete | Delete | Cut | Unlink | LayerUp | LayerDown | Nest | Unnest => {
                let groups: HashSet<u32> = self.timeline.selected_groups(p).into_iter().collect();
                !groups.is_empty() && !open.any(|c| groups.contains(&c.group))
            }
            Link => {
                let selected: HashSet<u32> = self.timeline.selected.iter().copied().collect();
                let locked = p.tracks.iter().filter(|t| t.locked).flat_map(|t| &t.clips);
                let fixed = locked.filter(|c| selected.contains(&c.id)).count();
                selected.len() > 1 && selected.len() < fixed + 2
            }
            Split => {
                let t = self.playhead;
                let mut cut = p
                    .tracks
                    .iter()
                    .filter(|track| track.clip_at(t).is_some_and(|c| c.start < t))
                    .peekable();
                cut.peek().is_some() && cut.all(|track| track.locked)
            }
            Roll | SlipBack | SlipForward | SlideBack | SlideForward => self.target().is_some_and(|id| p.locked(id)),
            _ => false,
        }
    }

    /// Puts the app in the states named in `what` (separated by commas), to take a picture of them.
    pub(crate) fn open_for_shot(&mut self, what: &str) {
        for name in what.split(',') {
            match name {
                "select" => self.timeline.selected = self.editor.project().clips().map(|c| c.id).take(1).collect(),
                "export" => self.open_export(),
                "export-prores" => self.open_export_as(one_media::Codec::ProRes),
                "mixer" => self.view.mixer = true,
                "silence" => self.silence_window = Some(sound::Silence::default()),
                "versions" => self.versions_name = Some(String::new()),
                "keys" => self.shortcuts.window = true,
                "thumbnail" => self.thumbnail = Some(Default::default()),
                "scopes" => self.view.scopes = true,
                "subtitles" => {
                    // Three cues a second apart, and the first one's panel open.
                    let mut first = None;
                    self.editor.edit(|p| {
                        for (i, text) in ["첫 자막입니다", "둘째 자막", "셋째 자막"].into_iter().enumerate()
                        {
                            if let Some(at) = p.add_cue(i as Time * SECOND, SECOND, text) {
                                first.get_or_insert(p.subtitles[at].start);
                            }
                        }
                    });
                    self.timeline.cue = first;
                }
                "many" => {
                    // Cut every track at 31 points of the first clip, as the split key does at the playhead.
                    let first = self.editor.project().clips().next().map(|c| (c.start, c.duration));
                    if let Some((start, len)) = first {
                        self.editor.edit(|p| {
                            for k in 1..=31 {
                                p.split(start + len * k / 32, None);
                            }
                        });
                    }
                }
                name if name.starts_with("menu-") => self.view.open_menu = menu::shot_menu(&name[5..]),
                "clipmenu" => self.timeline.open_clip_menu(&self.editor),
                "source" => {
                    if let Some(m) = self.editor.project().media.first().map(|m| m.id) {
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
            Cut,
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
            SplitSubtitle,
            MergeSubtitle,
        ]
        .map(|a| (a, self.keys_text(a), self.can(a), self.why(a)))
        .to_vec()
    }

    /// The name of an action with its shortcut, if it has one.
    pub(crate) fn hint(&self, action: Action) -> String {
        match self.keys_text(action) {
            keys if keys.is_empty() => action.label().to_owned(),
            keys => format!("{} ({keys})", action.label()),
        }
    }

    pub(crate) fn keys_text(&self, action: Action) -> String {
        let names: Vec<String> = self.shortcuts.map.of(action).into_iter().map(keys::shown).collect();
        names.first().cloned().unwrap_or_default()
    }

    /// What to do before a greyed out action works, the open source first.
    pub(crate) fn why(&self, action: Action) -> Option<&'static str> {
        if self.source.is_some() && !in_source(action) {
            Some("원본 보기를 닫으세요 (Esc)")
        } else if self.locked_out(action) {
            Some("트랙 잠금을 푸세요")
        } else if self.recording() && matches!(action, Undo | Redo | OpenSource) {
            Some("녹음을 끝내세요")
        } else {
            why_not(action)
        }
    }

    fn with_reason(&self, response: egui::Response, action: Action) -> egui::Response {
        explain(response, self.why(action))
    }

    /// Shows the latest status message and the project file.
    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("note")
            .frame(
                egui::Frame::new()
                    .fill(WELL.of(ui.ctx()))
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
                        let (state, failed) = match self.editor.save_state() {
                            SaveState::Saved => ("저장됨", false),
                            SaveState::Pending => ("저장 중…", false),
                            SaveState::Failed => ("저장 실패", true),
                        };
                        let text = egui::RichText::new(format!("{name} · {state}"));
                        ui.add(egui::Label::new(if failed {
                            text.color(DANGER.of(ui.ctx()))
                        } else {
                            text.weak()
                        }));
                        if self.editor.nested() && ui.button("중첩 편집 중 · 나가기").clicked() {
                            self.run(Action::CloseSequence);
                        }
                        let mut note = note(&self.message, &mut self.message_since, Instant::now()).to_owned();
                        if let Some(running) = &self.exporting.running {
                            let (done, total) = (running.done.load(Relaxed), running.total.load(Relaxed));
                            note = export_note(done, total, running.left(Instant::now()), self.exporting.queue.len());
                        }
                        if note.starts_with(EXPORTED) && ui.button("폴더 열기").clicked() {
                            self.open_exported_folder();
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

    /// Long work has ended: the task bar button lights up when the user is in another program.
    pub(crate) fn call_back(&self) {
        if !self.ctx.input(|i| i.focused) {
            let ask = egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational);
            self.ctx.send_viewport_cmd(ask);
        }
    }

    pub fn import_dialog(&mut self) {
        self.ask_file(|dialog| dialog.pick_files(), |app, files| app.import(files));
    }
}

/// A question in a dialog, answered by the `yes` button or "취소". None while it waits. A `yes` that destroys
/// something is not the primary button (DESIGN.md).
pub(crate) fn ask(ctx: &egui::Context, title: &'static str, lines: &[&str], yes: egui::Button) -> Option<bool> {
    let mut answer = None;
    dialog(ctx, title).show(ctx, |ui| {
        for &line in lines {
            ui.label(line);
        }
        footer(ui, |ui| {
            if ui.add(yes).clicked() {
                answer = Some(true);
            }
            if ui.button("취소").clicked() {
                answer = Some(false);
            }
        });
    });
    answer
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
    ctx.request_repaint_after(Duration::from_millis(200));
    cancel
}

/// What to do before a greyed out action works.
fn why_not(action: Action) -> Option<&'static str> {
    match action {
        RippleDelete | Delete => Some("삭제할 클립이나 자막을 선택하세요"),
        Link => Some("클립을 두 개 이상 선택하세요"),
        Cut | Copy | Duplicate | Unlink | Nest | Roll | SlipBack | SlipForward | SlideBack | SlideForward => {
            Some("클립을 선택하세요")
        }
        LayerUp | LayerDown => Some("영상 클립을 선택하세요"),
        Export | SaveFrame => Some("타임라인에 영상을 추가하세요"),
        Paste => Some("클립을 복사하세요"),
        Unnest | OpenSequence => Some("중첩 클립을 선택하세요"),
        SelectAll | SelectAfter => Some("타임라인에 클립이 없습니다"),
        RippleMarks => Some("I와 O로 구간을 표시하세요"),
        CloseGap => Some("재생 위치를 빈자리로 옮기세요"),
        MakeMulticam => Some("같은 장면의 녹화를 두 개 이상 선택하세요"),
        angle if angle.angle().is_some() => Some("재생 위치에 멀티캠 클립이 없습니다"),
        CloseSequence => Some("중첩 시퀀스를 열지 않았습니다"),
        Record => Some("마이크를 연결하세요"),
        AddSubtitle => Some("자막은 중첩 밖에서 넣습니다"),
        SplitSubtitle => Some("재생 위치를 자막 안으로 옮기세요"),
        MergeSubtitle => Some("뒤에 다른 자막이 있는 자막을 선택하세요"),
        AddVideoTrack | AddAudioTrack => Some("트랙은 종류별 16개까지입니다"),
        OpenSource => Some("영상이나 소리 클립을 선택하세요"),
        InsertSource | AppendSource | CloseSource => Some("원본 보기를 여세요"),
        Split => Some("재생 위치를 클립 안으로 옮기세요"),
        Undo => Some("되돌릴 작업이 없습니다"),
        Redo => Some("다시 실행할 작업이 없습니다"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "tests/chrome.rs"]
mod tests;
