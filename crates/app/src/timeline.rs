//! The timeline widget: ruler, tracks, clips, and the mouse gestures on them.
use crate::chrome::{ACCENT, LINE, PLAYHEAD, WELL};
use crate::editor::Editor;
use crate::keys::Action;
use crate::media_panel::{strip_index, strip_len};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use one_core::{Edge, Generated, SECOND, Time, TrackKind, Zoom};
use std::collections::HashMap;

pub const HEADER: f32 = 120.0;
pub const RULER: f32 = 24.0;
/// The least height of a track, which holds everything in its header, and the most.
pub const ROW: f32 = 56.0;
pub const ROW_MAX: f32 = 144.0;
/// Height of the scroll bar under the tracks.
const BAR: f32 = 10.0;
/// Pointer distance that counts as grabbing a clip edge, and as snapping.
const GRAB: f32 = 6.0;

/// Where a ruler label of `width` goes for a tick at `x`: right of the tick, or left of it (and true) when it
/// would pass `right`.
fn ruler_label_x(x: f32, right: f32, width: f32) -> (f32, bool) {
    // Right of its tick by more than left of it, so that the playhead's head does not cover 0:00.
    if x + 8.0 + width > right {
        (x - 3.0, true)
    } else {
        (x + 8.0, false)
    }
}
const SNAP: f32 = 8.0;
/// The outline of the clip under the pointer, and the bar on an edge that can be dragged.
const HOVER: Color32 = Color32::from_rgb(170, 172, 178);
const HANDLE: Color32 = Color32::from_rgb(236, 237, 240);

#[derive(Clone, Copy)]
enum Drag {
    Scrub,
    /// The grabbed clip's start and its distance from the pointer when grabbed.
    Move {
        group: u32,
        start: Time,
        offset: Time,
    },
    Trim {
        clip: u32,
        edge: Edge,
    },
    /// The next three keep the time under the pointer when grabbed.
    Roll {
        clip: u32,
        edge: Edge,
    },
    Slip {
        clip: u32,
        from: Time,
    },
    Slide {
        clip: u32,
        from: Time,
    },
    /// A subtitle, named by where it started. `offset` is from there to the pointer.
    Cue {
        start: Time,
        edge: Option<Edge>,
        offset: Time,
    },
    /// The volume bar in the header of a sound track.
    Volume {
        track: usize,
    },
    /// A box dragged over empty space, from where the button went down.
    Marquee {
        from: Pos2,
    },
    /// The thumb of the scroll bar, with where it was when grabbed.
    Pan {
        scroll: Time,
        x: f32,
    },
    /// The line under the header of row `row`: all tracks share one height.
    Height {
        row: usize,
    },
}

/// What was right-clicked.
#[derive(Clone, Copy, Default)]
enum Menu {
    Clip,
    Cue,
    Ruler,
    Header(usize),
    #[default]
    Empty,
}

/// What was chosen from the clip menu. The app does it, because it knows the playhead and the sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Do(Action),
    Zoom(Zoom),
    SyncSound,
}

/// In and out points.
pub type Marks = (Option<Time>, Option<Time>);

pub struct Timeline {
    /// Chosen from the right-click menu, until the app takes it.
    pub picked: Option<Pick>,
    /// Pixels per second.
    pub zoom: f32,
    pub scroll: Time,
    /// Whether the playhead and edits stick to cuts, markers and the playhead.
    pub snapping: bool,
    /// Clip ids; the last one clicked is last.
    pub selected: Vec<u32>,
    /// Start of the selected subtitle.
    pub cue: Option<Time>,
    /// In and out points for export.
    pub marks: Marks,
    drag: Option<Drag>,
    /// The clip a drag took and where what it changes stood then, to say how far it has gone.
    grabbed: Option<(u32, Time)>,
    menu: Menu,
    /// Shortcut and availability of the menus' actions, as the app last gave them.
    pub actions: Vec<(Action, String, bool)>,
    /// Height of a track.
    pub row: f32,
    /// The box being dragged over the tracks, as drawn.
    marquee: Option<Rect>,
    /// Where a dragged media entry would land.
    drop_at: Option<Time>,
    /// Width of the track area at the last frame.
    width: f32,
    /// What the level meters show, by track index. Linear peaks that fall back after a loud moment.
    meters: HashMap<usize, f32>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            picked: None,
            zoom: 40.0,
            scroll: 0,
            snapping: true,
            selected: Vec::new(),
            cue: None,
            marks: (None, None),
            drag: None,
            grabbed: None,
            menu: Menu::default(),
            actions: Vec::new(),
            row: ROW,
            marquee: None,
            drop_at: None,
            width: 800.0,
            meters: HashMap::new(),
        }
    }
}

/// Waveform peaks by (media, audio stream), one value per 10 ms.
pub type Peaks = HashMap<(u32, u32), Vec<u8>>;

/// The pictures of each media, evenly spaced through it, drawn along its video clips.
pub type Thumbnails = HashMap<u32, Vec<egui::TextureHandle>>;

pub fn marker_color(color: one_core::MarkerColor) -> Color32 {
    use one_core::MarkerColor::*;
    match color {
        Yellow => Color32::from_rgb(240, 200, 60),
        Red => Color32::from_rgb(240, 90, 80),
        Green => Color32::from_rgb(90, 200, 110),
        Blue => Color32::from_rgb(90, 150, 250),
        Purple => Color32::from_rgb(170, 110, 240),
    }
}

/// The strip of a clip that holds its name.
const TITLE: f32 = 16.0;

/// Where to scroll so that the playhead stays on screen: the next screenful in the way it is going.
fn follow(scroll: Time, span: Time, playhead: Time) -> Time {
    if (scroll..scroll + span).contains(&playhead) {
        scroll
    } else if playhead < scroll {
        (playhead - span).max(0)
    } else {
        playhead
    }
}

impl Timeline {
    fn x(&self, area: Rect, t: Time) -> f32 {
        area.left() + HEADER + ((t - self.scroll) as f64 / SECOND as f64) as f32 * self.zoom
    }

    fn time(&self, area: Rect, x: f32) -> Time {
        self.scroll + (((x - area.left() - HEADER) / self.zoom) as f64 * SECOND as f64) as Time
    }

    /// How far from something an edit sticks to it.
    fn near(&self) -> Time {
        if self.snapping { self.span(SNAP) } else { 0 }
    }

    fn span(&self, pixels: f32) -> Time {
        ((pixels / self.zoom) as f64 * SECOND as f64) as Time
    }

    /// Zooms and scrolls so that all of `duration` is on screen, with a little room after its end.
    pub fn fit(&mut self, duration: Time) {
        self.scroll = 0;
        if duration <= 0 {
            self.zoom = Self::default().zoom;
            return;
        }
        let seconds = (duration as f64 / SECOND as f64).max(1.0) as f32 * 1.05;
        self.zoom = (self.width / seconds).clamp(0.2, 2000.0);
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(0.2, 2000.0);
    }

    /// Tracks from top to bottom: upper video layers first, then audio.
    fn rows(editor: &Editor) -> Vec<(usize, String)> {
        let of = |kind| {
            editor
                .project
                .tracks
                .iter()
                .enumerate()
                .filter(move |(_, t)| t.kind == kind)
                .map(|(i, _)| i)
        };
        let video: Vec<usize> = of(TrackKind::Video).collect();
        let mut rows: Vec<(usize, String)> = video
            .iter()
            .enumerate()
            .rev()
            .map(|(n, &i)| (i, format!("V{}", n + 1)))
            .collect();
        rows.extend(
            of(TrackKind::Audio)
                .enumerate()
                .map(|(n, i)| (i, format!("A{}", n + 1))),
        );
        rows
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        art: (&Thumbnails, &Peaks),
        playhead: &mut Time,
        playing: bool,
    ) {
        let rows = Self::rows(editor);
        let height = RULER + (rows.len() + 1) as f32 * self.row + BAR + 4.0;
        let (area, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), height.max(ui.available_height())),
            Sense::click_and_drag(),
        );
        let width = (area.width() - HEADER).max(1.0);
        self.width = width;
        self.take_drop(ui, &response, area, editor, *playhead);

        if response.hovered() {
            let (zoom, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
            if zoom != 1.0 {
                // Keep the time under the pointer where it is.
                let x = ui
                    .input(|i| i.pointer.hover_pos())
                    .map_or(area.left() + HEADER, |p| p.x);
                let anchor = self.time(area, x);
                self.zoom_by(zoom);
                self.scroll = anchor - self.span(x - area.left() - HEADER);
            }
            self.scroll -= self.span(wheel.x + wheel.y);
        }
        if playing {
            self.scroll = follow(self.scroll, self.span(width), *playhead);
        }
        self.scroll = self.scroll.clamp(0, editor.project.duration());

        let top = self.cue_row(area, rows.len());
        // The scroll bar stays at the bottom of what is in sight, only when the film runs past the view.
        let bar = Rect::from_min_max(
            pos2(area.left() + HEADER, area.bottom().min(ui.clip_rect().bottom()) - BAR),
            pos2(area.right(), area.bottom().min(ui.clip_rect().bottom())),
        );
        let bar = (editor.project.duration() > self.span(width)).then_some(bar);
        if response.secondary_clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            self.right_click(area, &rows, editor, playhead, p);
        } else if !self.interact_bar(ui, &response, bar, editor.project.duration())
            && !self.interact_cues(ui, &response, area, top, editor)
        {
            self.interact(ui, &response, area, &rows, editor, playhead);
        }
        response.context_menu(|ui| self.context_menu(ui, editor));
        self.paint(ui, area, &rows, editor, art, *playhead);
        if let Some(bar) = bar {
            self.paint_bar(ui, bar, editor.project.duration());
        }
        for (row, &(track, _)) in rows.iter().enumerate() {
            let t = &editor.project.tracks[track];
            let hint = match (t.kind, t.muted) {
                (TrackKind::Video, false) => "이 트랙의 화면을 끕니다",
                (TrackKind::Video, true) => "이 트랙의 화면을 다시 켭니다",
                (TrackKind::Audio, false) => "이 트랙의 소리를 끕니다",
                (TrackKind::Audio, true) => "이 트랙의 소리를 다시 켭니다",
            };
            let id = ui.scope_id().with(("switch", row));
            ui.interact(self.switch(area, row), id, Sense::hover())
                .on_hover_text(hint);
            let locking = if t.locked {
                "잠금을 풉니다"
            } else {
                "이 트랙을 잠급니다. 잠근 트랙의 클립은 편집해도 그대로입니다"
            };
            ui.interact(self.lock(area, row), ui.scope_id().with(("lock", row)), Sense::hover())
                .on_hover_text(locking);
            if t.kind == TrackKind::Audio {
                let solo = if t.solo {
                    "솔로를 끕니다"
                } else {
                    "이 트랙만 듣습니다 (솔로)"
                };
                ui.interact(self.solo(area, row), ui.scope_id().with(("solo", row)), Sense::hover())
                    .on_hover_text(solo);
                let volume = format!("볼륨 {:.0}% (끌어서 조절, 100%에 붙습니다)", t.mix.volume * 100.0);
                ui.interact(
                    self.volume_bar(area, row),
                    ui.scope_id().with(("volume", row)),
                    Sense::hover(),
                )
                .on_hover_text(volume);
            }
        }
        ui.interact(Self::master_bar(area), ui.scope_id().with("master"), Sense::hover())
            .on_hover_text("전체 소리 크기 (재생 중)");
        // With nothing imported the preview already says what to do.
        if editor.project.duration() == 0 && !editor.project.media.is_empty() {
            let at = pos2(area.left() + HEADER + 16.0, area.top() + RULER + self.row / 2.0);
            let (font, ink) = (egui::FontId::proportional(13.0), ui.visuals().weak_text_color());
            let hint = "미디어 목록에서 \"타임라인에 추가\"를 누르면 여기에 놓입니다";
            ui.painter().text(at, egui::Align2::LEFT_CENTER, hint, font, ink);
        }
    }

    /// Selects what is under the pointer, so that the menu acts on it, and notes what kind of thing it is.
    fn right_click(&mut self, area: Rect, rows: &[(usize, String)], editor: &Editor, playhead: &mut Time, p: Pos2) {
        let row = ((p.y - area.top() - RULER) / self.row) as usize;
        self.menu = if p.y < area.top() + RULER {
            if p.x >= area.left() + HEADER {
                let t = editor.project.snap(self.time(area, p.x), self.near(), None, &[]);
                *playhead = editor.clamp(editor.project.rate.snap(t));
            }
            Menu::Ruler
        } else if p.x < area.left() + HEADER {
            rows.get(row).map_or(Menu::Empty, |r| Menu::Header(r.0))
        } else if let Some((clip, _)) = self.hit(area, rows, editor, p) {
            if !self.selected.contains(&clip) {
                self.selected = vec![clip];
            }
            self.cue = None;
            Menu::Clip
        } else if row == rows.len()
            && let Some((start, _)) = self.hit_cue(area, editor, p)
        {
            self.selected.clear();
            self.cue = Some(start);
            Menu::Cue
        } else {
            self.selected.clear();
            Menu::Empty
        };
    }

    /// A menu item, with the shortcut and greyed out as the app says.
    fn item(&mut self, ui: &mut egui::Ui, label: &str, what: Pick) {
        let known = self.actions.iter().find(|a| what == Pick::Do(a.0));
        let (keys, enabled) = known.map_or((String::new(), true), |a| (a.1.clone(), a.2));
        let button = egui::Button::new(label).shortcut_text(keys);
        let response = ui.add_enabled(enabled, button);
        let response = match what {
            Pick::Do(action) => crate::chrome::explain(response, action),
            _ => response,
        };
        if response.clicked() {
            self.picked = Some(what);
            ui.close();
        }
    }

    fn actions_items(&mut self, ui: &mut egui::Ui, actions: &[Action]) {
        for &action in actions {
            self.item(ui, action.label(), Pick::Do(action));
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, editor: &mut Editor) {
        use Action::*;
        const TRACKS: [Action; 3] = [AddVideoTrack, AddAudioTrack, RemoveEmptyTracks];
        match self.menu {
            Menu::Clip => self.clip_menu(ui),
            Menu::Cue => self.item(ui, "자막 지우기", Pick::Do(Delete)),
            Menu::Ruler => self.actions_items(ui, &[Marker, MarkIn, MarkOut, ClearMarks, ZoomFit]),
            Menu::Header(track) => {
                let Some(t) = editor.project.tracks.get(track) else {
                    return ui.close();
                };
                let (muted, solo, locked, sound) = (t.muted, t.solo, t.locked, t.kind == TrackKind::Audio);
                if ui.button(if muted { "트랙 켜기" } else { "트랙 끄기" }).clicked() {
                    editor.edit(|p| p.tracks[track].muted ^= true);
                    ui.close();
                }
                if ui.button(if locked { "잠금 풀기" } else { "트랙 잠그기" }).clicked() {
                    editor.edit(|p| p.tracks[track].locked ^= true);
                    ui.close();
                }
                if sound {
                    if ui.button(if solo { "솔로 끄기" } else { "솔로" }).clicked() {
                        editor.edit(|p| p.tracks[track].solo ^= true);
                        ui.close();
                    }
                    if ui.button("볼륨 100%로").clicked() {
                        editor.edit(|p| {
                            let mut mix = p.tracks[track].mix;
                            mix.volume = 1.0;
                            p.set_mix(track, mix);
                        });
                        ui.close();
                    }
                }
                ui.separator();
                self.actions_items(ui, &TRACKS);
            }
            Menu::Empty => {
                self.actions_items(ui, &TRACKS);
                ui.separator();
                self.actions_items(ui, &[Split, Paste, AddSubtitle, Marker, ZoomFit]);
            }
        }
    }

    /// The menu of the selected clips. Nothing selected, nothing to offer.
    fn clip_menu(&mut self, ui: &mut egui::Ui) {
        if self.selected.is_empty() {
            ui.close();
            return;
        }
        self.item(ui, "재생 위치에서 자르기", Pick::Do(Action::Split));
        self.item(ui, "삭제하고 당기기", Pick::Do(Action::RippleDelete));
        self.item(ui, "빈자리 남기고 삭제", Pick::Do(Action::Delete));
        ui.separator();
        self.item(ui, "복사", Pick::Do(Action::Copy));
        self.item(ui, "복제", Pick::Do(Action::Duplicate));
        self.item(ui, "재생 위치에 붙여넣기", Pick::Do(Action::Paste));
        ui.separator();
        if self.selected.len() > 1 {
            self.item(ui, "묶기", Pick::Do(Action::Link));
        }
        self.item(ui, "묶음 풀기", Pick::Do(Action::Unlink));
        if self.selected.len() == 2 {
            self.item(ui, "소리로 맞추기", Pick::SyncSound);
        }
        ui.separator();
        self.item(ui, "천천히 확대", Pick::Zoom(Zoom::SlowIn));
        self.item(ui, "천천히 축소", Pick::Zoom(Zoom::SlowOut));
        self.item(ui, "강조 확대 (재생 위치부터)", Pick::Zoom(Zoom::Punch));
        ui.separator();
        self.item(ui, "중첩", Pick::Do(Action::Nest));
        self.item(ui, "중첩 시퀀스 열어서 편집", Pick::Do(Action::OpenSequence));
    }

    /// Where the thumb of the scroll bar stands. The view can start anywhere up to the end of the film, so the
    /// bar stands for the film and one view after it.
    fn thumb(&self, bar: Rect, duration: Time) -> Rect {
        let total = (duration + self.span(self.width)).max(1) as f64;
        let at = |t: Time| (t as f64 / total) as f32 * bar.width();
        let width = at(self.span(self.width)).max(24.0);
        let left = bar.left() + at(self.scroll).min(bar.width() - width);
        Rect::from_min_size(pos2(left, bar.top() + 2.0), vec2(width, bar.height() - 4.0))
    }

    /// Drags of the scroll bar; a press beside the thumb brings the view there first. True when it was for it.
    fn interact_bar(&mut self, ui: &egui::Ui, response: &egui::Response, bar: Option<Rect>, duration: Time) -> bool {
        let Some(bar) = bar else { return false };
        let pressed = ui.input(|i| i.pointer.press_origin());
        let Some(p) = response.interact_pointer_pos() else {
            return false;
        };
        let per_pixel = (duration + self.span(self.width)) as f64 / bar.width() as f64;
        if (response.drag_started() || response.clicked())
            && let Some(from) = pressed.or(Some(p))
            && bar.contains(from)
        {
            if !self.thumb(bar, duration).expand2(vec2(0.0, 2.0)).contains(from) {
                let middle = ((from.x - bar.left()) as f64 * per_pixel) as Time - self.span(self.width) / 2;
                self.scroll = middle.clamp(0, duration);
            }
            self.drag = Some(Drag::Pan {
                scroll: self.scroll,
                x: from.x,
            });
        }
        let Some(Drag::Pan { scroll, x }) = self.drag else {
            return pressed.is_some_and(|p| bar.contains(p));
        };
        self.scroll = (scroll + ((p.x - x) as f64 * per_pixel) as Time).clamp(0, duration);
        if response.drag_stopped() || response.clicked() {
            self.drag = None;
        }
        true
    }

    fn paint_bar(&self, ui: &egui::Ui, bar: Rect, duration: Time) {
        let painter = ui.painter();
        painter.rect_filled(bar, 0.0, crate::chrome::PANEL);
        let held = matches!(self.drag, Some(Drag::Pan { .. })) || ui.rect_contains_pointer(bar);
        let fill = if held {
            ui.visuals().widgets.active.bg_fill
        } else {
            ui.visuals().widgets.hovered.bg_fill
        };
        painter.rect_filled(self.thumb(bar, duration), 2.0, fill);
    }

    /// The row whose lower line the pointer is on, in the headers.
    fn divider(&self, area: Rect, rows: usize, p: Pos2) -> Option<usize> {
        let below = |row: usize| area.top() + RULER + (row + 1) as f32 * self.row;
        (p.x < area.left() + HEADER)
            .then(|| (0..rows).find(|&row| (p.y - below(row)).abs() <= 3.0))
            .flatten()
    }

    /// What a drag says beside the pointer: where the thing is now, and how far it has gone.
    fn readout(&self, editor: &Editor) -> Option<String> {
        let (id, from) = self.grabbed?;
        let c = editor.project.clip(id)?;
        let (now, length) = match self.drag? {
            Drag::Move { .. } | Drag::Slide { .. } => (c.start, None),
            Drag::Slip { .. } => (c.source_in, None),
            Drag::Trim { edge, .. } | Drag::Roll { edge, .. } => {
                let at = if edge == Edge::Start { c.start } else { c.end() };
                (at, Some(c.duration))
            }
            _ => return None,
        };
        let seconds = |t: Time| t as f64 / SECOND as f64;
        let mut text = format!(
            "{}  {:+.2}초",
            crate::chrome::timecode(editor.project.rate, now),
            seconds(now - from)
        );
        if let Some(length) = length {
            text += &format!("  길이 {:.2}초", seconds(length));
        }
        Some(text)
    }

    /// The clip under the pointer and the edge if the pointer is on one.
    fn hit(&self, area: Rect, rows: &[(usize, String)], editor: &Editor, p: Pos2) -> Option<(u32, Option<Edge>)> {
        if p.x < area.left() + HEADER || p.y < area.top() + RULER {
            return None;
        }
        let (track, _) = rows.get(((p.y - area.top() - RULER) / self.row) as usize)?;
        let track = &editor.project.tracks[*track];
        track.clips.iter().find_map(|c| {
            let (left, right) = (self.x(area, c.start), self.x(area, c.end()));
            // On a narrow clip the middle must stay grabbable.
            // A locked clip has no edge to take hold of.
            let grab = if track.locked {
                0.0
            } else {
                GRAB.min((right - left) / 3.0)
            };
            (p.x >= left && p.x < right).then(|| {
                let edge = if p.x < left + grab {
                    Some(Edge::Start)
                } else if p.x > right - grab {
                    Some(Edge::End)
                } else {
                    None
                };
                (c.id, edge)
            })
        })
    }

    /// The y of the subtitle row, below the tracks.
    fn cue_row(&self, area: Rect, rows: usize) -> f32 {
        area.top() + RULER + rows as f32 * self.row
    }

    /// The subtitle under the pointer and the edge if the pointer is on one.
    fn hit_cue(&self, area: Rect, editor: &Editor, p: Pos2) -> Option<(Time, Option<Edge>)> {
        editor.project.subtitles.iter().find_map(|c| {
            let (left, right) = (self.x(area, c.start), self.x(area, c.end()));
            let grab = GRAB.min((right - left) / 3.0);
            (p.x >= left && p.x < right).then(|| {
                let edge = if p.x < left + grab {
                    Some(Edge::Start)
                } else if p.x > right - grab {
                    Some(Edge::End)
                } else {
                    None
                };
                (c.start, edge)
            })
        })
    }

    /// Presses and drags on the subtitle row. True when they were for it.
    fn interact_cues(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        area: Rect,
        top: f32,
        editor: &mut Editor,
    ) -> bool {
        // A drag begun on the tracks is theirs to the end, wherever the button comes up.
        if self.drag.is_some_and(|d| !matches!(d, Drag::Cue { .. })) {
            return false;
        }
        let height = self.row;
        let on_row = |p: Pos2| p.y >= top && p.y < top + height && p.x >= area.left() + HEADER;
        let pressed = ui.input(|i| i.pointer.press_origin());
        let pointer = response.interact_pointer_pos();
        if (response.drag_started() || response.clicked() || response.double_clicked())
            && let Some(p) = pressed.or(pointer)
        {
            if !on_row(p) {
                self.cue = None;
                return false;
            }
            editor.finish_gesture();
            self.selected.clear();
            let from = self.time(area, p.x);
            match self.hit_cue(area, editor, p) {
                Some((start, edge)) => {
                    self.cue = Some(start);
                    self.drag = response.drag_started().then_some(Drag::Cue {
                        start,
                        edge,
                        offset: from - start,
                    });
                }
                None => {
                    self.cue = None;
                    self.drag = None;
                    if response.double_clicked() {
                        self.add_cue(editor, from);
                    }
                }
            }
        }
        let Some(Drag::Cue { start, edge, offset }) = self.drag else {
            return pressed.or(pointer).is_some_and(on_row);
        };
        if let Some(p) = pointer
            && (response.dragged() || response.drag_stopped())
        {
            let (t, near) = (self.time(area, p.x), self.near());
            let mut now = start;
            editor.gesture(|project| {
                let Some(i) = project.subtitles.iter().position(|c| c.start == start) else {
                    return;
                };
                let cue = project.subtitles[i].clone();
                match edge {
                    None => {
                        now = project
                            .move_cue(i, project.snap(t - offset, near, None, &[]))
                            .unwrap_or(start)
                    }
                    Some(edge) => {
                        let to = project.snap(t, near, None, &[]);
                        let (from, until) = match edge {
                            Edge::Start => (to, cue.end()),
                            Edge::End => (cue.start, to),
                        };
                        project.set_cue(i, from, until, &cue.text);
                        now = project.subtitles[i].start;
                    }
                }
            });
            self.cue = Some(now);
        }
        if response.drag_stopped() {
            self.drag = None;
            editor.finish_gesture();
        }
        true
    }

    /// A two-second subtitle at `at`, selected.
    pub fn add_cue(&mut self, editor: &mut Editor, at: Time) {
        // A sequence is exported without its subtitles: see `App::can`.
        if editor.nested() {
            return;
        }
        let mut added = None;
        editor.edit(|p| added = p.add_cue(at, 2 * SECOND, "자막").map(|i| p.subtitles[i].start));
        if added.is_some() {
            self.cue = added;
            self.selected.clear();
        }
    }

    fn interact(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        area: Rect,
        rows: &[(usize, String)],
        editor: &mut Editor,
        playhead: &mut Time,
    ) {
        if let Some(p) = response.hover_pos()
            && (matches!(self.drag, Some(Drag::Trim { .. } | Drag::Roll { .. }))
                || (self.drag.is_none() && self.hit(area, rows, editor, p).is_some_and(|h| h.1.is_some())))
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        let switch_at = |p: Pos2| (0..rows.len()).find(|&row| self.switch(area, row).contains(p));
        if response.hover_pos().is_some_and(|p| switch_at(p).is_some()) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let sound_row = |p: Pos2, rect: fn(&Self, Rect, usize) -> Rect, grow: f32| {
            (0..rows.len()).find(|&row| {
                editor.project.tracks[rows[row].0].kind == TrackKind::Audio
                    && rect(self, area, row).expand(grow).contains(p)
            })
        };
        let lock_at = |p: Pos2| (0..rows.len()).find(|&row| self.lock(area, row).contains(p));
        if response.hover_pos().is_some_and(|p| lock_at(p).is_some()) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if response.clicked()
            && let Some(row) = response.interact_pointer_pos().and_then(lock_at)
        {
            let track = rows[row].0;
            editor.edit(|project| project.tracks[track].locked ^= true);
            return;
        }
        // The solo button of a sound track.
        if response.clicked()
            && let Some(row) = response
                .interact_pointer_pos()
                .and_then(|p| sound_row(p, Self::solo, 0.0))
        {
            let track = rows[row].0;
            editor.edit(|project| project.tracks[track].solo ^= true);
            return;
        }
        // The volume bar: the press sets the level, a drag goes on from there.
        if (response.drag_started() || response.clicked())
            && let Some(p) = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos())
            && let Some(row) = sound_row(p, Self::volume_bar, 3.0)
        {
            let track = rows[row].0;
            editor.finish_gesture();
            let volume = Self::volume_at(self.volume_bar(area, row), p.x);
            editor.gesture(|project| {
                let mut mix = project.tracks[track].mix;
                mix.volume = volume;
                project.set_mix(track, mix);
            });
            self.drag = Some(Drag::Volume { track });
            if response.clicked() {
                self.drag = None;
                editor.finish_gesture();
            }
            return;
        }
        // The switch in a track header turns the track off and on.
        if response.clicked()
            && let Some(row) = response.interact_pointer_pos().and_then(switch_at)
        {
            let track = rows[row].0;
            editor.edit(|project| project.tracks[track].muted ^= true);
            return;
        }
        // The line under a header: drag it to make every track taller or shorter.
        let pressed_at = ui.input(|i| i.pointer.press_origin());
        if response.drag_started()
            && let Some(row) = pressed_at.and_then(|p| self.divider(area, rows.len(), p))
        {
            editor.finish_gesture();
            self.drag = Some(Drag::Height { row });
        }
        if let Some(Drag::Height { row }) = self.drag {
            if let Some(p) = response.interact_pointer_pos() {
                self.row = ((p.y - area.top() - RULER) / (row + 1) as f32).clamp(ROW, ROW_MAX);
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if response.drag_stopped() {
                self.drag = None;
            }
            return;
        }
        if response
            .hover_pos()
            .is_some_and(|p| self.divider(area, rows.len(), p).is_some())
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        // A drag starts where the button went down, not where egui noticed the movement.
        let pressed = ui.input(|i| i.pointer.press_origin());
        let pointer = response.interact_pointer_pos();
        if response.drag_started() || response.clicked() {
            let Some(p) = pressed.or(pointer) else { return };
            // Anything still open (a volume slider) is its own undo step.
            editor.finish_gesture();
            let hit = self.hit(area, rows, editor, p);
            let modifiers = ui.input(|i| i.modifiers);
            let in_header = p.x < area.left() + HEADER;
            match hit {
                // Shift adds a clip to the selection or takes it out.
                Some((clip, _)) if modifiers.shift => {
                    let Some(group) = editor.project.clip(clip).map(|c| c.group) else {
                        return;
                    };
                    let before = self.selected.len();
                    self.selected
                        .retain(|&id| editor.project.clip(id).is_some_and(|c| c.group != group));
                    if self.selected.len() == before {
                        self.selected.push(clip);
                    }
                    self.drag = None;
                    return;
                }
                Some((clip, _)) => self.selected = vec![clip],
                None if p.y >= area.top() + RULER => self.selected.clear(),
                None => {}
            }
            let from = self.time(area, p.x);
            self.drag = match hit {
                _ if in_header => None,
                // Selected, but nothing to drag: not even what is linked to it.
                Some((clip, _)) if editor.project.locked(clip) => None,
                Some((clip, Some(edge))) if modifiers.command => Some(Drag::Roll { clip, edge }),
                Some((clip, Some(edge))) => Some(Drag::Trim { clip, edge }),
                Some((clip, None)) if modifiers.alt => Some(Drag::Slip { clip, from }),
                Some((clip, None)) if modifiers.command => Some(Drag::Slide { clip, from }),
                Some((clip, None)) => {
                    let c = editor.project.clip(clip).unwrap();
                    Some(Drag::Move {
                        group: c.group,
                        start: c.start,
                        offset: from - c.start,
                    })
                }
                None if response.drag_started() && p.y >= area.top() + RULER => Some(Drag::Marquee { from: p }),
                None => Some(Drag::Scrub),
            };
            self.grabbed = self.drag.and_then(|drag| {
                let id = hit?.0;
                let c = editor.project.clip(id)?;
                let from = match drag {
                    Drag::Trim { edge, .. } | Drag::Roll { edge, .. } if edge == Edge::End => c.end(),
                    Drag::Slip { .. } => c.source_in,
                    _ => c.start,
                };
                Some((id, from))
            });
            if response.clicked() && !matches!(self.drag, Some(Drag::Scrub)) {
                self.drag = None; // a click on a clip only selects it
            }
        }
        if let (Some(drag), Some(p)) = (self.drag, pointer) {
            let (t, near) = (self.time(area, p.x), self.near());
            match drag {
                Drag::Scrub => {
                    *playhead = editor.clamp(editor.project.rate.snap(editor.project.snap(t, near, None, &[])))
                }
                Drag::Move { group, start, offset } if response.dragged() || response.drag_stopped() => {
                    let head = *playhead;
                    editor.gesture(|project| {
                        // Snap whichever edge of the grabbed clip is closer to something.
                        let length = project
                            .group(group)
                            .find(|c| c.start == start)
                            .map_or(0, |c| c.duration);
                        let wanted = (t - offset).max(0);
                        let by_start = project.snap(wanted, near, Some(group), &[head]) - wanted;
                        let by_end = project.snap(wanted + length, near, Some(group), &[head]) - wanted - length;
                        let nudge = if by_start != 0 && (by_end == 0 || by_start.abs() <= by_end.abs()) {
                            by_start
                        } else {
                            by_end
                        };
                        let to = project.rate.snap(wanted + nudge);
                        project.move_group(group, to - start);
                    });
                }
                Drag::Move { .. } => {}
                Drag::Marquee { from } => {
                    let boxed = Rect::from_two_pos(from, p);
                    self.marquee = Some(boxed);
                    self.selected = Self::clips_in(self, area, rows, editor, boxed);
                }
                // Handled by `interact_cues`, `interact_bar` and above.
                Drag::Cue { .. } | Drag::Pan { .. } | Drag::Height { .. } => {}
                Drag::Volume { track } => {
                    let Some(row) = rows.iter().position(|r| r.0 == track) else {
                        return;
                    };
                    let volume = Self::volume_at(self.volume_bar(area, row), p.x);
                    editor.gesture(|project| {
                        let mut mix = project.tracks[track].mix;
                        mix.volume = volume;
                        project.set_mix(track, mix);
                    });
                }
                Drag::Roll { clip, edge } => editor.gesture(|project| {
                    project.roll(clip, edge, t);
                }),
                Drag::Slip { clip, from } => editor.gesture(|project| {
                    // The picture follows the pointer, so dragging left shows later material.
                    project.slip(clip, from - t);
                }),
                Drag::Slide { clip, from } => editor.gesture(|project| {
                    project.slide(clip, t - from);
                }),
                Drag::Trim { clip, edge } => {
                    let head = *playhead;
                    editor.gesture(|project| {
                        let group = project.clip(clip).map(|c| c.group);
                        let to = project.snap(t, near, group, &[head]);
                        project.trim(clip, edge, to);
                    });
                }
            }
        }
        if response.drag_stopped() || response.clicked() {
            self.drag = None;
            self.marquee = None;
            editor.finish_gesture();
        }
    }

    /// A media entry dragged from the media list: where it would land while over the timeline, laid there when let go.
    /// On an empty timeline it starts the film; otherwise it goes over it, like "위에 겹치기".
    fn take_drop(&mut self, ui: &egui::Ui, response: &egui::Response, area: Rect, editor: &mut Editor, head: Time) {
        let at = |s: &Self, editor: &Editor| {
            let x = ui
                .input(|i| i.pointer.interact_pos())
                .map_or(area.left() + HEADER, |p| p.x);
            editor.project.snap(s.time(area, x).max(0), s.near(), None, &[head])
        };
        self.drop_at = response.dnd_hover_payload::<u32>().map(|_| at(self, editor));
        if let Some(media) = response.dnd_release_payload::<u32>() {
            let t = at(self, editor);
            editor.edit(|p| {
                if p.duration() == 0 {
                    p.append(*media);
                } else {
                    p.overlay(*media, t);
                }
            });
        }
    }

    /// The clips that the box touches.
    fn clips_in(&self, area: Rect, rows: &[(usize, String)], editor: &Editor, boxed: Rect) -> Vec<u32> {
        let mut found = Vec::new();
        // Bottom row first: the last one selected is what the panels show, and that is the top picture.
        for (row, &(track, _)) in rows.iter().enumerate().rev() {
            let top = area.top() + RULER + row as f32 * self.row;
            if top > boxed.bottom() || top + self.row < boxed.top() {
                continue;
            }
            for c in &editor.project.tracks[track].clips {
                if self.x(area, c.start) <= boxed.right() && self.x(area, c.end()) >= boxed.left() {
                    found.push(c.id);
                }
            }
        }
        found
    }

    /// Takes the peaks of what is heard now (none when nothing plays). A meter rises at once and falls slowly.
    /// Whether any meter still moves, so the caller keeps repainting until they are down.
    pub fn hear(&mut self, peaks: &[(usize, f32)]) -> bool {
        self.meters.retain(|_, level| {
            *level *= 0.93;
            *level > 0.001
        });
        for &(track, peak) in peaks {
            let level = self.meters.entry(track).or_insert(0.0);
            *level = level.max(peak);
        }
        !self.meters.is_empty()
    }

    /// The meter of `key` (a track index or `MASTER`) in `slot`: an empty well, filled while it sounds.
    fn paint_meter(&self, painter: &egui::Painter, slot: Rect, key: usize) {
        painter.rect_filled(slot, 2.0, WELL);
        if let Some(&peak) = self.meters.get(&key) {
            let (full, color) = Self::meter(peak);
            let filled = Rect::from_min_size(slot.min, vec2(slot.width() * full, slot.height()));
            painter.rect_filled(filled, 2.0, color);
        }
    }

    /// How full the meter is for a linear peak (-60 dB to 0 dB), and its colour.
    fn meter(peak: f32) -> (f32, Color32) {
        let db = 20.0 * peak.max(1e-6).log10();
        let color = match db {
            d if d >= -1.0 => Color32::from_rgb(220, 70, 60),
            d if d >= -9.0 => Color32::from_rgb(230, 190, 60),
            _ => Color32::from_rgb(60, 170, 120),
        };
        (((db + 60.0) / 60.0).clamp(0.0, 1.0), color)
    }

    /// The on/off switch in the header of the track in row `row`.
    fn switch(&self, area: Rect, row: usize) -> Rect {
        let top = area.top() + RULER + row as f32 * self.row;
        Rect::from_min_size(pos2(area.left() + 32.0, top + 6.0), vec2(24.0, 24.0))
    }

    /// The master meter in the corner of the ruler: the whole mix, not one track.
    fn master_bar(area: Rect) -> Rect {
        Rect::from_min_max(
            pos2(area.left() + 32.0, area.top() + RULER / 2.0 - 2.0),
            pos2(area.left() + HEADER - 8.0, area.top() + RULER / 2.0 + 2.0),
        )
    }

    /// The solo button, right of the switch. Sound tracks only.
    fn solo(&self, area: Rect, row: usize) -> Rect {
        self.switch(area, row).translate(vec2(28.0, 0.0))
    }

    /// The lock, third of the switches, on every track.
    fn lock(&self, area: Rect, row: usize) -> Rect {
        self.switch(area, row).translate(vec2(56.0, 0.0))
    }

    /// The volume bar under the switches: the left end is silence, the right end 200 %.
    fn volume_bar(&self, area: Rect, row: usize) -> Rect {
        let top = area.top() + RULER + row as f32 * self.row;
        Rect::from_min_max(
            pos2(area.left() + 8.0, top + 36.0),
            pos2(area.left() + HEADER - 8.0, top + 42.0),
        )
    }

    /// The volume the pointer at `x` asks for. Near 100 % it snaps there.
    fn volume_at(bar: Rect, x: f32) -> f32 {
        let f = ((x - bar.left()) / bar.width()).clamp(0.0, 1.0);
        // The left half is 0 to 100 %, the right half 100 to 400 %, the most the mixer takes.
        let v = if f <= 0.5 { f * 2.0 } else { 1.0 + (f - 0.5) * 6.0 };
        // Snapping is by distance along the bar, so it is as easy on either side.
        if (f - 0.5).abs() < 0.03 { 1.0 } else { v }
    }

    /// How far along the bar a volume sits: the inverse of `volume_at`.
    fn volume_fill(volume: f32) -> f32 {
        if volume <= 1.0 {
            volume / 2.0
        } else {
            0.5 + (volume - 1.0) / 6.0
        }
        .clamp(0.0, 1.0)
    }

    fn paint(
        &self,
        ui: &egui::Ui,
        area: Rect,
        rows: &[(usize, String)],
        editor: &Editor,
        (thumbnails, peaks): (&Thumbnails, &Peaks),
        playhead: Time,
    ) {
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, WELL);
        painter.rect_filled(area.with_max_x(area.left() + HEADER), 0.0, crate::chrome::PANEL);
        let body = painter.with_clip_rect(Rect::from_min_max(pos2(area.left() + HEADER, area.top()), area.max));
        let text = |p: &egui::Painter, at: Pos2, s: String, color| {
            p.text(
                at,
                egui::Align2::LEFT_CENTER,
                s,
                egui::FontId::proportional(12.0),
                color,
            );
        };

        // The ruler stands on the panel colour, apart from the tracks.
        painter.rect_filled(area.with_max_y(area.top() + RULER), 0.0, crate::chrome::PANEL);
        // Ruler: pick a step that keeps labels about 80 pixels apart.
        let step = [1, 2, 5, 10, 30, 60, 300, 600, 1800]
            .into_iter()
            .find(|&s| s as f32 * self.zoom >= 80.0)
            .unwrap_or(3600);
        let mut second = self.scroll / SECOND / step * step;
        while self.x(area, second * SECOND) < area.right() {
            let x = self.x(area, second * SECOND);
            body.vline(
                x,
                area.top() + RULER - 6.0..=area.top() + RULER,
                Stroke::new(1.0, Color32::GRAY),
            );
            for quarter in 1..4 {
                let x = self.x(area, second * SECOND + step * SECOND * quarter / 4);
                body.vline(x, area.top() + RULER - 3.0..=area.top() + RULER, Stroke::new(1.0, LINE));
            }
            let label = crate::chrome::min_sec(second);
            let (at, flip) = ruler_label_x(x, area.right(), 7.0 * label.len() as f32);
            let align = if flip {
                egui::Align2::RIGHT_CENTER
            } else {
                egui::Align2::LEFT_CENTER
            };
            body.text(
                pos2(at, area.top() + 9.0),
                align,
                label,
                egui::FontId::proportional(12.0),
                Color32::GRAY,
            );
            second += step;
        }

        // The whole mix, in the corner of the ruler.
        let master = Self::master_bar(area);
        painter.text(
            pos2(area.left() + 8.0, master.center().y),
            egui::Align2::LEFT_CENTER,
            "전체",
            egui::FontId::proportional(10.0),
            Color32::from_gray(150),
        );
        self.paint_meter(&painter, master, one_media::MASTER);

        // Nothing lights up during a drag: the pointer is busy with what it took.
        let hovered = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|&p| self.drag.is_none() && ui.rect_contains_pointer(area) && body.clip_rect().contains(p))
            .and_then(|p| self.hit(area, rows, editor, p));

        for (row, (track, name)) in rows.iter().enumerate() {
            let track = &editor.project.tracks[*track];
            let top = area.top() + RULER + row as f32 * self.row;
            painter.hline(area.x_range(), top, Stroke::new(1.0, LINE));
            let color = if track.muted {
                Color32::from_gray(120)
            } else {
                Color32::from_gray(220)
            };
            text(
                &painter,
                pos2(area.left() + 8.0, self.switch(area, row).center().y),
                name.clone(),
                color,
            );
            // An eye for a picture track and a speaker for a sound track, struck through when off.
            let switch = self.switch(area, row);
            let (fill, ink) = if track.muted {
                (Color32::from_rgb(150, 60, 55), Color32::WHITE)
            } else {
                (Color32::from_gray(46), Color32::from_gray(170))
            };
            painter.rect_filled(switch, 4.0, fill);
            switch_icon(&painter, switch.center(), track.kind, track.muted, ink);
            let lock = self.lock(area, row);
            let (fill, ink) = if track.locked {
                (Color32::from_gray(200), Color32::from_gray(25))
            } else {
                (Color32::from_gray(46), Color32::from_gray(170))
            };
            painter.rect_filled(lock, 4.0, fill);
            padlock(&painter, lock.center(), track.locked, ink);
            if track.kind == TrackKind::Audio {
                let solo = self.solo(area, row);
                let (fill, ink) = if track.solo {
                    (Color32::from_gray(200), Color32::from_gray(25))
                } else {
                    (Color32::from_gray(46), Color32::from_gray(170))
                };
                painter.rect_filled(solo, 4.0, fill);
                headphones(&painter, solo.center(), ink);
                let bar = self.volume_bar(area, row);
                painter.rect_filled(bar, 3.0, WELL);
                let shown = Self::volume_fill(track.mix.volume);
                let filled = Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * shown, bar.bottom()));
                painter.rect_filled(filled, 3.0, Color32::from_gray(if track.muted { 70 } else { 120 }));
                // The 100 % tick.
                painter.vline(bar.center().x, bar.y_range(), Stroke::new(1.0, Color32::from_gray(200)));
                let slot = Rect::from_min_size(pos2(bar.left(), bar.bottom() + 2.0), vec2(bar.width(), 4.0));
                self.paint_meter(&painter, slot, rows[row].0);
            }
            for c in &track.clips {
                let rect = Rect::from_min_max(
                    pos2(self.x(area, c.start), top + 2.0),
                    pos2(self.x(area, c.end()), top + self.row - 2.0),
                );
                if rect.right() < area.left() + HEADER || rect.left() > area.right() {
                    continue;
                }
                let mut fill = match track.kind {
                    TrackKind::Video => Color32::from_rgb(52, 86, 140),
                    TrackKind::Audio => Color32::from_rgb(40, 105, 80),
                };
                if track.muted {
                    fill = fill.gamma_multiply(0.4);
                }
                body.rect_filled(rect, 4.0, fill);
                let inner = body.with_clip_rect(rect.intersect(body.clip_rect()));
                let named = rect.with_max_y(rect.top() + TITLE);
                if track.kind == TrackKind::Video
                    && let Some(strip) = thumbnails.get(&c.media)
                    && let Some(last) = strip.last()
                    && let Some(m) = editor.project.media(c.media)
                {
                    let below = rect.with_min_y(named.bottom()).shrink(1.0);
                    let width = (below.height() * last.aspect_ratio()).max(1.0);
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    let count = strip_len(m.duration);
                    // Only the visible tiles: an hour-long clip is wider than any screen.
                    let skipped = ((inner.clip_rect().left() - below.left()) / width).floor().max(0.0);
                    let mut x = below.left() + skipped * width;
                    while x < below.right().min(area.right()) {
                        let t = self.time(area, x).clamp(c.start, c.end());
                        let at = strip_index(c.source_at(t - c.start).max(0), m.duration, count);
                        // Pictures still being made are stood in for by the latest one.
                        let picture = strip.get(at).unwrap_or(last);
                        let shown = Rect::from_min_size(pos2(x, below.top()), vec2(width, below.height()));
                        inner.image(picture.id(), shown, whole, Color32::WHITE);
                        x += width;
                    }
                }
                inner.rect_filled(named, 0.0, Color32::from_black_alpha(70));
                if track.kind == TrackKind::Audio
                    && c.audible()
                    && let Some(wave) = peaks.get(&(c.media, c.stream))
                {
                    // Only the visible columns: an hour-long clip is wider than any screen.
                    let middle = (rect.top() + TITLE + rect.bottom()) / 2.0;
                    let mut x = rect.left().max(area.left() + HEADER).floor();
                    while x < rect.right().min(area.right()) {
                        let t = self.time(area, x);
                        // The source heard across this column, either way round.
                        let at = |t: Time| (c.source_at(t - c.start).max(0) / (SECOND / 100)) as usize;
                        let (a, b) = (at(t), at(t + self.span(1.0)));
                        let (from, to) = (a.min(b), a.max(b).max(a.min(b) + 1));
                        let loud = wave
                            .get(from..to.min(wave.len()))
                            .and_then(|w| w.iter().max())
                            .copied()
                            .unwrap_or(0);
                        let h = (loud as f32 / 255.0 * c.gain(t.clamp(c.start, c.end()))).min(1.0)
                            * (rect.height() - TITLE - 4.0);
                        body.vline(
                            x + 0.5,
                            middle - h / 2.0..=middle + h / 2.0,
                            Stroke::new(1.0, Color32::from_rgb(150, 220, 180)),
                        );
                        x += 1.0;
                    }
                }
                if let Some(m) = editor.project.media(c.media).filter(|_| rect.width() > 40.0) {
                    let name = match &m.generated {
                        None => m.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        Some(Generated::Title(t)) => format!("제목: {}", t.text.lines().next().unwrap_or_default()),
                        Some(Generated::Adjustment) => "조정 레이어".to_owned(),
                        Some(Generated::Sequence(_)) => "중첩".to_owned(),
                    };
                    text(
                        &body.with_clip_rect(rect.intersect(body.clip_rect())),
                        pos2(rect.left().max(area.left() + HEADER) + 6.0, named.center().y),
                        name,
                        Color32::WHITE,
                    );
                }
                let selected = self
                    .selected
                    .iter()
                    .any(|&id| editor.project.clip(id).is_some_and(|s| s.group == c.group));
                let edge = hovered.filter(|h| h.0 == c.id).map(|h| h.1);
                let border = if selected {
                    Stroke::new(2.0, Color32::WHITE)
                } else if edge.is_some() {
                    Stroke::new(1.0, HOVER)
                } else {
                    Stroke::new(1.0, Color32::BLACK)
                };
                body.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
                if let Some(Some(edge)) = edge {
                    let x = match edge {
                        Edge::Start => rect.left(),
                        Edge::End => rect.right() - 4.0,
                    };
                    let bar = Rect::from_min_size(pos2(x, rect.top()), vec2(4.0, rect.height()));
                    body.rect_filled(bar, 2.0, HANDLE);
                }
            }
        }
        let top = self.cue_row(area, rows.len());
        painter.hline(area.x_range(), top, Stroke::new(1.0, LINE));
        text(
            &painter,
            pos2(area.left() + 8.0, top + self.row / 2.0),
            "자막".to_owned(),
            Color32::LIGHT_GRAY,
        );
        for c in &editor.project.subtitles {
            let rect = Rect::from_min_max(
                pos2(self.x(area, c.start), top + 2.0),
                pos2(self.x(area, c.end()), top + self.row - 2.0),
            );
            if rect.right() < area.left() + HEADER || rect.left() > area.right() {
                continue;
            }
            body.rect_filled(rect, 4.0, Color32::from_rgb(120, 80, 140));
            text(
                &body.with_clip_rect(rect.intersect(body.clip_rect())),
                pos2(rect.left().max(area.left() + HEADER) + 4.0, rect.center().y),
                c.text.lines().next().unwrap_or_default().to_owned(),
                Color32::WHITE,
            );
            let border = if self.cue == Some(c.start) {
                Stroke::new(2.0, Color32::WHITE)
            } else {
                Stroke::new(1.0, Color32::BLACK)
            };
            body.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
        }
        // The marked stretch, on the ruler.
        if self.marks != (None, None) {
            let from = self.marks.0.unwrap_or(0);
            let to = self.marks.1.unwrap_or(editor.project.duration());
            body.hline(
                self.x(area, from)..=self.x(area, to),
                area.top() + RULER - 2.0,
                Stroke::new(3.0, ACCENT),
            );
        }
        for marker in &editor.project.markers {
            let at = pos2(self.x(area, marker.at), area.top() + RULER - 5.0);
            body.circle_filled(at, 4.0, marker_color(marker.color));
            if !marker.note.is_empty() {
                let font = egui::FontId::proportional(10.0);
                let ink = marker_color(marker.color);
                body.text(at + vec2(7.0, 0.0), egui::Align2::LEFT_CENTER, &marker.note, font, ink);
            }
        }
        if let Some(boxed) = self.marquee {
            body.rect_filled(boxed, 0.0, ACCENT.gamma_multiply(0.15));
            body.rect_stroke(boxed, 0.0, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
        }
        if let Some(t) = self.drop_at {
            body.vline(self.x(area, t), area.y_range(), Stroke::new(2.0, ACCENT));
        }
        let x = self.x(area, playhead);
        let red = PLAYHEAD;
        body.vline(x, area.y_range(), Stroke::new(1.5, red));
        let head = vec![
            pos2(x - 6.0, area.top()),
            pos2(x + 6.0, area.top()),
            pos2(x + 6.0, area.top() + 7.0),
            pos2(x, area.top() + 14.0),
            pos2(x - 6.0, area.top() + 7.0),
        ];
        // Over the header's edge when it stands at the very start, so that it is not cut in half.
        if x >= area.left() + HEADER - 0.5 {
            painter.add(egui::Shape::convex_polygon(head, red, Stroke::NONE));
        }
        if let Some(text) = self.readout(editor)
            && let Some(p) = ui.input(|i| i.pointer.latest_pos())
        {
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), Color32::WHITE);
            let size = galley.size() + vec2(12.0, 6.0);
            let at = pos2(
                (p.x + 12.0).min(area.right() - size.x),
                (p.y - size.y - 8.0).max(area.top()),
            );
            let back = Rect::from_min_size(at, size);
            painter.rect_filled(back, 4.0, crate::chrome::PANEL);
            painter.rect_stroke(back, 4.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
            painter.galley(at + vec2(6.0, 3.0), galley, Color32::WHITE);
        }
    }
}

/// Solo: only this track is heard.
/// Closed, the shackle goes back into the body on both sides; open, it stands free on one.
fn padlock(painter: &egui::Painter, c: Pos2, closed: bool, ink: Color32) {
    let lift = if closed { 0.0 } else { -2.0 };
    let mut shackle: Vec<Pos2> = (0..=8)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 8.0);
            c + vec2(3.5 * a.cos(), 3.5 * a.sin() - 2.0 + lift)
        })
        .collect();
    shackle.insert(0, c + vec2(-3.5, 0.0));
    if closed {
        shackle.push(c + vec2(3.5, 0.0));
    }
    painter.add(egui::Shape::line(shackle, Stroke::new(1.5, ink)));
    painter.rect_filled(Rect::from_center_size(c + vec2(0.0, 3.0), vec2(11.0, 8.0)), 1.0, ink);
}

fn headphones(painter: &egui::Painter, c: Pos2, ink: Color32) {
    let band = (0..=8)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 8.0);
            c + vec2(6.0 * a.cos(), 6.0 * a.sin() + 0.5)
        })
        .collect();
    painter.add(egui::Shape::line(band, Stroke::new(1.5, ink)));
    for x in [-6.0, 6.0] {
        painter.rect_filled(Rect::from_center_size(c + vec2(x, 3.0), vec2(3.0, 6.0)), 1.0, ink);
    }
}

fn switch_icon(painter: &egui::Painter, c: Pos2, kind: TrackKind, off: bool, ink: Color32) {
    let line = Stroke::new(1.5, ink);
    match kind {
        TrackKind::Video => {
            let lid = |sign: f32| -> Vec<Pos2> {
                (0..=8)
                    .map(|i| {
                        let x = -7.0 + 14.0 * i as f32 / 8.0;
                        c + vec2(x, sign * 4.5 * (1.0 - (x / 7.0).powi(2)))
                    })
                    .collect()
            };
            painter.add(egui::Shape::line(lid(-1.0), line));
            painter.add(egui::Shape::line(lid(1.0), line));
            painter.circle_filled(c, 2.2, ink);
        }
        TrackKind::Audio => {
            painter.rect_filled(Rect::from_center_size(c + vec2(-5.0, 0.0), vec2(3.0, 5.0)), 0.0, ink);
            let cone = vec![
                c + vec2(-3.5, -2.5),
                c + vec2(1.0, -6.0),
                c + vec2(1.0, 6.0),
                c + vec2(-3.5, 2.5),
            ];
            painter.add(egui::Shape::convex_polygon(cone, ink, Stroke::NONE));
            if !off {
                let wave: Vec<Pos2> = (0..=6)
                    .map(|i| {
                        let a = -0.9 + 1.8 * i as f32 / 6.0;
                        c + vec2(2.0 + 5.0 * a.cos(), 5.0 * a.sin())
                    })
                    .collect();
                painter.add(egui::Shape::line(wave, line));
            }
        }
    }
    if off {
        painter.line_segment([c + vec2(-8.0, 8.0), c + vec2(8.0, -8.0)], Stroke::new(2.0, ink));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ruler_has_small_ticks_between_the_labels() {
        let mut b = Bench::new();
        b.frame(vec![]);
        // 40 px a second labels every 2 s, so a small tick falls every 20 px.
        let ticks = b.shapes.iter().filter(|s| {
            matches!(s, egui::Shape::LineSegment { points, .. }
                if points[0].x == points[1].x && points[1].y == RULER && points[0].x == HEADER + 20.0)
        });
        assert_eq!(ticks.count(), 1);
    }

    #[test]
    fn a_clip_lights_up_under_the_pointer_and_shows_the_edge_that_can_be_trimmed() {
        let mut b = Bench::new();
        let outlines = |b: &Bench| {
            let lit = |s: &&egui::Shape| matches!(s, egui::Shape::Rect(r) if r.stroke.color == HOVER);
            b.shapes.iter().filter(lit).count()
        };
        let handle = |b: &Bench| {
            let lit = |s: &&egui::Shape| matches!(s, egui::Shape::Rect(r) if r.fill == HANDLE);
            b.shapes.iter().filter(lit).map(|s| s.visual_bounding_rect()).next()
        };
        b.frame(vec![]);
        assert_eq!((outlines(&b), handle(&b)), (0, None));
        b.frame(vec![Event::PointerMoved(pos2(HEADER + 200.0, RULER + 24.0))]);
        b.frame(vec![]);
        assert_eq!((outlines(&b), handle(&b)), (1, None));
        b.frame(vec![Event::PointerMoved(pos2(HEADER + 398.0, RULER + 24.0))]);
        b.frame(vec![]);
        assert!((handle(&b).unwrap().right() - (HEADER + 400.0)).abs() < 1.0);
    }

    #[test]
    fn a_ruler_label_at_the_right_edge_ends_at_its_tick_instead_of_being_cut() {
        assert_eq!(super::ruler_label_x(100.0, 900.0, 24.0), (108.0, false));
        assert_eq!(super::ruler_label_x(890.0, 900.0, 24.0), (887.0, true));
    }

    use super::*;

    #[test]
    fn the_view_follows_playback_a_screen_at_a_time_either_way() {
        let span = 10 * SECOND;
        assert_eq!(follow(0, span, 5 * SECOND), 0);
        assert_eq!(follow(0, span, 11 * SECOND), 11 * SECOND);
        assert_eq!(follow(20 * SECOND, span, 19 * SECOND), 9 * SECOND);
    }
    use egui::{Event, Modifiers, PointerButton, RawInput};
    use one_core::Project;

    /// Runs the widget in a headless egui with scripted pointer events.
    struct Bench {
        ctx: egui::Context,
        timeline: Timeline,
        editor: Editor,
        playhead: Time,
        time: f64,
        modifiers: Modifiers,
        /// What the last frame drew.
        shapes: Vec<egui::Shape>,
        /// The part of the screen each of them may draw in.
        clips: Vec<Rect>,
    }

    impl Bench {
        /// One 10 s clip with sound at 40 px per second.
        fn new() -> Self {
            let mut editor = Editor::new(Project::default(), "unused".into());
            editor.edit(|p| {
                let info = one_core::VideoInfo {
                    width: 640,
                    height: 360,
                    rate: one_core::Rate { num: 60, den: 1 },
                };
                let id = p.add_media("a.mp4".into(), 10 * SECOND, Some(info), 1);
                p.append(id);
            });
            let mut b = Self {
                ctx: egui::Context::default(),
                timeline: Timeline::default(),
                editor,
                playhead: 0,
                time: 0.0,
                modifiers: Modifiers::NONE,
                shapes: Vec::new(),
                clips: Vec::new(),
            };
            b.frame(vec![]);
            b
        }

        /// Returns the texts that were drawn.
        fn frame(&mut self, events: Vec<Event>) -> Vec<String> {
            self.time += 0.1;
            let mut events = events;
            events.insert(0, Event::ModifiersChanged(self.modifiers));
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                    self.timeline.show(
                        ui,
                        &mut self.editor,
                        (&Thumbnails::new(), &Peaks::new()),
                        &mut self.playhead,
                        false,
                    );
                });
            });
            // Nothing is drawn: there is no GPU to hand the font texture to.
            output.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            };
            self.shapes = output.shapes.iter().map(|s| s.shape.clone()).collect();
            self.clips = output.shapes.iter().map(|s| s.clip_rect).collect();
            output.shapes.iter().filter_map(text).collect()
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.drag_with(Modifiers::NONE, from, to);
        }

        fn drag_with(&mut self, modifiers: Modifiers, from: Pos2, to: Pos2) {
            self.modifiers = modifiers;
            let button = |pressed, pos| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![button(true, from)]);
            self.frame(vec![Event::PointerMoved(from + (to - from) / 2.0)]);
            self.frame(vec![Event::PointerMoved(to)]);
            self.frame(vec![button(false, to)]);
            self.frame(vec![]);
        }

        fn video(&self) -> (f64, f64) {
            let c = &self.editor.project.tracks[0].clips[0];
            (c.start as f64 / SECOND as f64, c.end() as f64 / SECOND as f64)
        }
    }

    /// Screen position of `seconds` on the first row (video).
    fn at(seconds: f32) -> Pos2 {
        pos2(HEADER + seconds * 40.0, RULER + ROW / 2.0)
    }

    fn button(b: &mut Bench, button: PointerButton, pos: Pos2, pressed: bool) -> Vec<String> {
        b.frame(vec![Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }])
    }

    fn right_click(b: &mut Bench, pos: Pos2) -> Vec<String> {
        b.frame(vec![Event::PointerMoved(pos)]);
        button(b, PointerButton::Secondary, pos, true);
        button(b, PointerButton::Secondary, pos, false);
        b.frame(vec![])
    }

    #[test]
    fn an_empty_timeline_only_points_at_the_media_list_once_there_is_media_in_it() {
        let mut b = Bench::new();
        let hinted = |texts: Vec<String>| texts.iter().any(|t| t.contains("타임라인에 추가"));
        b.editor = Editor::new(Project::default(), "unused".into());
        assert!(!hinted(b.frame(vec![])), "the preview already asks for an import");
        b.editor.edit(|p| {
            p.add_media("a.mp4".into(), SECOND, None, 1);
        });
        assert!(hinted(b.frame(vec![])));
    }

    #[test]
    fn the_playhead_at_the_start_is_drawn_whole() {
        let mut b = Bench::new();
        b.frame(vec![]);
        let head = b
            .shapes
            .iter()
            .zip(&b.clips)
            .find(|(s, _)| matches!(s, egui::Shape::Path(p) if p.fill == PLAYHEAD))
            .unwrap();
        assert!(head.1.left() <= HEADER - 6.0, "{:?}", head.1);
    }

    #[test]
    fn a_bar_under_the_tracks_scrolls_a_film_longer_than_the_view() {
        let mut b = Bench::new();
        b.timeline.zoom = 400.0;
        b.frame(vec![]);
        // 10 s at 400 px a second in a view of 880 px.
        b.drag(pos2(HEADER + 5.0, 295.0), pos2(HEADER + 445.0, 295.0));
        let seconds = b.timeline.scroll as f64 / SECOND as f64;
        assert!(seconds > 3.0, "{seconds}");
        assert_eq!(b.video(), (0.0, 10.0));
    }

    #[test]
    fn dragging_the_line_under_a_track_header_makes_the_tracks_taller() {
        let mut b = Bench::new();
        let tallest = |b: &Bench| {
            let clip = |s: &egui::Shape| match s {
                egui::Shape::Rect(r) if r.fill == Color32::from_rgb(52, 86, 140) => Some(r.rect.height()),
                _ => None,
            };
            b.shapes.iter().filter_map(clip).fold(0.0, f32::max)
        };
        b.frame(vec![]);
        assert_eq!(tallest(&b), ROW - 4.0);
        b.drag(pos2(60.0, RULER + ROW), pos2(60.0, RULER + ROW + 40.0));
        assert_eq!(tallest(&b), ROW + 36.0);
    }

    #[test]
    fn a_right_click_offers_something_on_the_ruler_the_headers_and_empty_tracks() {
        for (pos, offered) in [
            (pos2(HEADER + 80.0, RULER / 2.0), "마커"),
            (pos2(20.0, RULER + 14.0), "트랙 끄기"),
            (pos2(HEADER + 600.0, RULER + 24.0), "영상 트랙 추가"),
        ] {
            let mut b = Bench::new();
            let texts = right_click(&mut b, pos);
            assert!(texts.iter().any(|t| t.contains(offered)), "{offered}: {texts:?}");
        }
    }

    #[test]
    fn a_drag_shows_how_far_it_has_gone() {
        let mut b = Bench::new();
        b.frame(vec![Event::PointerMoved(at(5.0))]);
        button(&mut b, PointerButton::Primary, at(5.0), true);
        b.frame(vec![Event::PointerMoved(at(6.0))]);
        let texts = b.frame(vec![Event::PointerMoved(at(7.0))]);
        assert!(texts.iter().any(|t| t.contains("+2.00초")), "{texts:?}");
    }

    #[test]
    fn a_right_click_selects_the_clip_under_it_and_empty_space_selects_nothing() {
        let mut b = Bench::new();
        let click = |b: &mut Bench, pos: Pos2| {
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            b.frame(vec![Event::PointerMoved(pos)]);
            b.frame(vec![button(true)]);
            b.frame(vec![button(false)]);
        };
        click(&mut b, at(5.0));
        assert_eq!(b.timeline.selected.len(), 1);
        // Beyond the end of the clip, on the same row.
        click(&mut b, at(20.0));
        assert!(b.timeline.selected.is_empty());
    }

    #[test]
    fn dragging_a_clip_moves_picture_and_sound_as_one_undo_step() {
        let mut b = Bench::new();
        b.drag(at(5.0), at(8.0));
        assert_eq!(b.video(), (3.0, 13.0));
        assert_eq!(b.editor.project.tracks[1].clips[0].start, 3 * SECOND);
        b.editor.undo();
        assert_eq!(b.video(), (0.0, 10.0));
    }

    #[test]
    fn a_subtitle_is_selected_moved_and_stretched_with_the_mouse() {
        let mut b = Bench::new();
        b.editor.edit(|p| {
            p.add_cue(SECOND, 2 * SECOND, "a");
        });
        // The subtitle row is below the video and the audio track.
        let on = |seconds| at(seconds) + vec2(0.0, 2.0 * ROW);
        b.drag(on(2.0), on(2.0));
        assert_eq!(b.timeline.cue, Some(SECOND));
        b.drag(on(2.0), on(5.0));
        let cue = |b: &Bench| {
            let c = &b.editor.project.subtitles[0];
            (c.start / SECOND, c.end() / SECOND)
        };
        assert_eq!((cue(&b), b.timeline.cue), ((4, 6), Some(4 * SECOND)));
        b.drag(on(6.0) - vec2(2.0, 0.0), on(9.0));
        assert_eq!(cue(&b), (4, 9));
        b.editor.undo();
        assert_eq!(cue(&b), (4, 6), "one step per drag");
        assert_eq!(b.video(), (0.0, 10.0), "clips did not move");
        b.drag(at(2.0), at(2.0));
        assert_eq!(b.timeline.cue, None);
    }

    #[test]
    fn a_trim_released_on_the_subtitle_row_ends_there() {
        let mut b = Bench::new();
        b.drag(at(10.0) - vec2(2.0, 0.0), at(8.0) + vec2(0.0, 2.0 * ROW));
        assert!(!b.editor.dragging());
        b.drag(at(3.0), at(3.0));
        assert_eq!(b.video(), (0.0, 8.0));
    }

    #[test]
    fn dragging_an_edge_trims() {
        let mut b = Bench::new();
        b.drag(at(10.0) - vec2(2.0, 0.0), at(7.0));
        assert_eq!(b.video(), (0.0, 7.0));
        b.drag(at(0.0) + vec2(2.0, 0.0), at(2.0));
        assert_eq!(b.video(), (2.0, 7.0));
    }

    #[test]
    fn clicking_the_ruler_moves_the_playhead_and_a_clip_selects_it() {
        let mut b = Bench::new();
        b.drag(pos2(at(4.0).x, RULER / 2.0), pos2(at(6.0).x, RULER / 2.0));
        assert_eq!(b.playhead, 6 * SECOND);
        b.drag(at(2.0), at(2.0));
        assert_eq!(b.timeline.selected.len(), 1);
        assert_eq!(b.video(), (0.0, 10.0));
    }

    #[test]
    fn dragging_a_box_over_empty_space_selects_the_clips_it_touches_and_leaves_the_playhead() {
        let mut b = Bench::new();
        // From empty space right of the clip, across both rows, back over the clip.
        b.drag(
            pos2(HEADER + 12.0 * 40.0, RULER + ROW * 1.5),
            pos2(HEADER + 5.0 * 40.0, RULER + 10.0),
        );
        assert_eq!(b.timeline.selected.len(), 2);
        assert_eq!(b.playhead, 0);
        // A box that touches nothing selects nothing.
        b.drag(
            pos2(HEADER + 20.0 * 40.0, RULER + 10.0),
            pos2(HEADER + 15.0 * 40.0, RULER + 20.0),
        );
        assert!(b.timeline.selected.is_empty());
    }

    #[test]
    fn fitting_an_empty_project_goes_back_to_the_normal_zoom() {
        let mut t = Timeline {
            zoom: 7.0,
            ..Timeline::default()
        };
        t.fit(0);
        assert_eq!(t.zoom, Timeline::default().zoom);
    }

    #[test]
    fn fitting_shows_the_whole_project_with_a_margin_at_the_right() {
        let mut b = Bench::new();
        b.timeline.scroll = 3 * SECOND;
        b.timeline.fit(b.editor.project.duration());
        assert_eq!(b.timeline.scroll, 0);
        let shown = 880.0 / b.timeline.zoom;
        assert!((10.0..11.0).contains(&shown), "{shown}");
    }

    #[test]
    fn the_playhead_sticks_to_a_clip_end_unless_snapping_is_off() {
        let mut b = Bench::new();
        let ruler = |s: f32| pos2(at(s).x, RULER / 2.0);
        b.drag(ruler(4.0), ruler(9.9));
        assert_eq!(b.playhead, 10 * SECOND);
        b.timeline.snapping = false;
        b.drag(ruler(4.0), ruler(9.9));
        assert_eq!(b.playhead, SECOND * 99 / 10);
    }

    #[test]
    fn a_file_dropped_on_the_timeline_is_laid_over_at_the_pointer_as_one_undo_step() {
        let mut b = Bench::new();
        let id = {
            let mut id = 0;
            b.editor.edit(|p| id = p.add_media("b.mp4".into(), 2 * SECOND, None, 1));
            id
        };
        let steps = b.editor.revision;
        let to = at(5.0);
        let button = |pressed| Event::PointerButton {
            pos: to,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        b.frame(vec![Event::PointerMoved(to)]);
        egui::DragAndDrop::set_payload(&b.ctx, id);
        b.frame(vec![button(true)]);
        b.frame(vec![button(false)]);
        b.frame(vec![]);
        let sound = b.editor.project.clips().filter(|c| c.media == id).collect::<Vec<_>>();
        assert_eq!(sound.len(), 1);
        assert_eq!(sound[0].start, 5 * SECOND);
        assert!(b.editor.revision > steps);
    }

    #[test]
    fn a_drag_keeps_an_unfinished_volume_change() {
        let mut b = Bench::new();
        let sound = b.editor.project.tracks[1].clips[0].id;
        b.editor.gesture(|p| p.set_sound(sound, 0.5, 0, 0));
        b.drag(at(5.0), at(8.0));
        assert_eq!(b.video(), (3.0, 13.0));
        assert_eq!(b.editor.project.clip(sound).unwrap().volume, 0.5);
    }

    /// The 10 s clip cut at 2 s and 6 s.
    fn three() -> Bench {
        let mut b = Bench::new();
        b.editor.edit(|p| {
            p.split(2 * SECOND, None);
            p.split(6 * SECOND, None);
        });
        b
    }

    fn picture(b: &Bench, i: usize) -> (i64, i64, i64) {
        let c = &b.editor.project.tracks[0].clips[i];
        (c.start / SECOND, c.end() / SECOND, c.source_in / SECOND)
    }

    #[test]
    fn alt_drag_slips() {
        let mut b = three();
        b.drag_with(Modifiers::ALT, at(4.0), at(3.0));
        assert_eq!(picture(&b, 1), (2, 6, 3));
    }

    #[test]
    fn ctrl_drag_slides_the_middle_and_rolls_an_edge() {
        let mut b = three();
        b.drag_with(Modifiers::COMMAND, at(4.0), at(5.0));
        assert_eq!(
            (picture(&b, 0), picture(&b, 1), picture(&b, 2)),
            ((0, 3, 0), (3, 7, 2), (7, 10, 7))
        );
        b.drag_with(Modifiers::COMMAND, at(3.0) + vec2(2.0, 0.0), at(4.0));
        assert_eq!((picture(&b, 0), picture(&b, 1)), ((0, 4, 0), (4, 7, 3)));
    }

    #[test]
    fn only_the_switch_in_a_track_header_turns_the_track_off() {
        let mut b = Bench::new();
        let muted = |b: &Bench| b.editor.project.tracks[0].muted;
        let name = pos2(10.0, RULER + ROW / 2.0);
        b.drag(name, name);
        assert!(!muted(&b), "the name is not a button");
        let switch = Timeline::default().switch(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0)), 0);
        b.drag(switch.center(), switch.center());
        assert!(muted(&b));
        b.drag(switch.center(), switch.center());
        assert!(!muted(&b));
    }

    #[test]
    fn the_lock_in_a_track_header_locks_the_track_as_one_undo_step() {
        let mut b = Bench::new();
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0));
        for row in [0, 1] {
            let lock = Timeline::default().lock(area, row).center();
            b.drag(lock, lock);
            assert!(b.editor.project.tracks[row].locked);
            b.drag(lock, lock);
            assert!(!b.editor.project.tracks[row].locked);
        }
        b.editor.undo();
        assert!(b.editor.project.tracks[1].locked);
    }

    #[test]
    fn a_clip_on_a_locked_track_is_selected_but_not_dragged() {
        let mut b = Bench::new();
        b.editor.edit(|p| p.tracks[0].locked = true);
        let before = b.editor.project.clone();
        // Its middle, its end, and with the slip and slide keys: the linked sound stays too.
        for (from, modifiers) in [
            (at(5.0), Modifiers::NONE),
            (at(10.0) - vec2(2.0, 0.0), Modifiers::NONE),
            (at(5.0), Modifiers::ALT),
            (at(5.0), Modifiers::COMMAND),
        ] {
            b.drag_with(modifiers, from, from + vec2(120.0, 0.0));
            assert_eq!(b.editor.project, before);
        }
        assert_eq!(b.timeline.selected, [before.tracks[0].clips[0].id]);
    }

    #[test]
    fn solo_and_volume_in_a_sound_track_header() {
        let mut b = Bench::new();
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0));
        let sound = |b: &Bench| b.editor.project.tracks[1].clone();
        let solo = Timeline::default().solo(area, 1);
        b.drag(solo.center(), solo.center());
        assert!(sound(&b).solo);
        b.drag(solo.center(), solo.center());
        assert!(!sound(&b).solo);
        // The picture track has no solo: the same place does nothing.
        let none = Timeline::default().solo(area, 0);
        b.drag(none.center(), none.center());
        assert!(!b.editor.project.tracks[0].solo);
        let bar = Timeline::default().volume_bar(area, 1);
        let y = bar.center().y;
        b.drag(pos2(bar.left() + 2.0, y), pos2(bar.left() + bar.width() * 0.25, y));
        assert!((sound(&b).mix.volume - 0.5).abs() < 0.05, "{}", sound(&b).mix.volume);
        b.drag(pos2(bar.center().x + 1.0, y), pos2(bar.center().x + 1.0, y));
        assert_eq!(sound(&b).mix.volume, 1.0, "a click near the middle snaps to 100 %");
        b.editor.undo();
        assert!((sound(&b).mix.volume - 0.5).abs() < 0.05, "one undo step per press");
    }

    #[test]
    fn the_volume_bar_reaches_400_percent_and_shows_it() {
        let bar = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 6.0));
        assert_eq!(Timeline::volume_at(bar, -5.0), 0.0);
        assert_eq!(Timeline::volume_at(bar, 50.0), 1.0);
        assert_eq!(Timeline::volume_at(bar, 100.0), 4.0);
        for v in [0.0, 0.3, 1.0, 2.0, 3.5, 4.0] {
            let x = Timeline::volume_fill(v) * 100.0;
            assert!((Timeline::volume_at(bar, x) - v).abs() < 0.06, "{v}");
        }
    }

    #[test]
    fn a_meter_rises_at_once_and_falls_back_to_nothing() {
        let mut t = Timeline::default();
        t.hear(&[(1, 0.5)]);
        assert_eq!(t.meters[&1], 0.5);
        t.hear(&[(1, 0.1)]);
        assert!(t.meters[&1] > 0.4, "a quieter block does not drop it at once");
        for _ in 0..100 {
            t.hear(&[]);
        }
        assert!(t.meters.is_empty(), "silence clears it");
        let (quiet, _) = Timeline::meter(0.001);
        let (loud, color) = Timeline::meter(1.0);
        assert!(quiet < 0.4 && loud == 1.0 && color.r() > 200 && color.g() < 100);
    }

    #[test]
    fn shift_click_selects_several() {
        let mut b = three();
        b.drag(at(1.0), at(1.0));
        b.drag_with(Modifiers::SHIFT, at(8.0), at(8.0));
        assert_eq!(b.timeline.selected.len(), 2);
        b.drag_with(Modifiers::SHIFT, at(8.0), at(8.0));
        assert_eq!(b.timeline.selected.len(), 1);
    }

    #[test]
    fn the_volume_tooltip_says_the_level() {
        let mut b = Bench::new();
        let over = Timeline::default()
            .volume_bar(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0)), 1)
            .center();
        b.frame(vec![Event::PointerMoved(over)]);
        let mut texts = Vec::new();
        for _ in 0..20 {
            texts = b.frame(vec![]);
        }
        let tips: Vec<_> = texts.iter().filter(|t| t.starts_with("볼륨")).collect();
        assert_eq!(tips, ["볼륨 100% (끌어서 조절, 100%에 붙습니다)"]);
    }

    #[test]
    fn a_box_over_a_recording_ends_on_its_picture() {
        let mut b = Bench::new();
        // From empty space after the clip, over the sound and the picture.
        b.drag(at(12.0) + vec2(0.0, ROW), at(5.0));
        let video = b.editor.project.tracks[0].clips[0].id;
        assert_eq!(b.timeline.selected.len(), 2);
        assert_eq!(b.timeline.selected.last(), Some(&video));
    }
}
