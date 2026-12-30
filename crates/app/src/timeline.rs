//! The timeline widget: ruler, tracks, clips, and the mouse gestures on them.
use crate::chrome::{ACCENT, INK, LINE, MEMO, PANEL, PLAYHEAD, Themed, WELL, themed};
use crate::editor::Editor;
use crate::keys::Action;
use crate::media_panel::{strip_index, strip_len};
use eframe::egui::{self, Color32, CursorIcon, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use one_core::{Edge, Generated, SECOND, Time, TrackKind, Zoom, from_seconds, to_seconds};
use std::collections::{HashMap, HashSet};

mod header;
mod interact;
mod menu;
mod paint;

use header::{headphones, padlock, switch_icon};

pub const HEADER: f32 = 120.0;
pub const RULER: f32 = 24.0;
/// The least height of a track, which holds everything in its header, and the most.
pub const ROW: f32 = 56.0;
pub const ROW_MAX: f32 = 144.0;
/// Height of the scroll bar under the tracks.
const BAR: f32 = 10.0;
/// Pixels per second, from a day on one screen to single frames.
pub const ZOOM: std::ops::RangeInclusive<f32> = 0.01..=2000.0;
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
/// How near the side of the tracks a drag moves the view, and how fast: pixels a second for each pixel further out.
const SIDE: f32 = 24.0;
const SIDE_SPEED: f32 = 20.0;
/// The outline of the clip under the pointer, and the bar on an edge that can be dragged.
pub(crate) const HOVER: Themed = themed([170, 172, 178], [70, 73, 82]);
const HANDLE: Color32 = Color32::from_rgb(236, 237, 240);

#[derive(Clone, Copy)]
enum Drag {
    Scrub,
    /// The hand tool moving the tracks: where they stood and where it took hold.
    Hand {
        scroll: Time,
        x: f32,
    },
    /// The selected clips. The grabbed one's start and its distance from the pointer when grabbed.
    Move {
        start: Time,
        offset: Time,
    },
    Trim {
        clip: u32,
        edge: Edge,
        last: Option<(Time, Time, Time)>,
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
    /// The empty stretch that was right-clicked, not the one at the playhead.
    CloseGap(Time),
}

/// In and out points.
pub type Marks = (Option<Time>, Option<Time>);

/// What a press on the tracks does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tool {
    #[default]
    Select,
    Razor,
    Hand,
    Zoom,
}

pub struct Timeline {
    pub tool: Tool,
    /// Chosen from the right-click menu, until the app takes it.
    pub picked: Option<Pick>,
    /// The time under the last right click on empty space.
    clicked: Time,
    /// Pixels per second.
    pub zoom: f32,
    pub scroll: Time,
    /// Whether the playhead and edits stick to cuts, markers and the playhead.
    pub snapping: bool,
    /// Clip ids; the last one clicked is last.
    pub selected: Vec<u32>,
    /// Start of the selected subtitle.
    pub cue: Option<Time>,
    /// The text of that cue is to take the keyboard, all of it selected: typing replaces it.
    pub type_cue: bool,
    /// In and out points for export.
    pub marks: Marks,
    drag: Option<Drag>,
    /// Where the playhead stood at the last frame: a jump since then brings it back into view.
    followed: Time,
    /// The playhead is being dragged: the preview may show a nearby picture until it stops.
    scrubbing: bool,
    /// The clip a drag took and where what it changes stood then, to say how far it has gone.
    grabbed: Option<(u32, Time)>,
    /// The groups a `Drag::Move` takes along: the same from its first frame to its last.
    carried: Vec<u32>,
    menu: Menu,
    /// The clip menu hangs open in the middle of the tracks, for a picture of it (`--open clipmenu`). It
    /// stays so until the app closes: only a picture asks for it.
    pub(crate) open_menu: bool,
    /// Shortcut, availability and reason against of the menus' actions, as the app last gave them.
    pub actions: Vec<(Action, String, bool, Option<&'static str>)>,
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
            clicked: -1,
            zoom: 40.0,
            scroll: 0,
            tool: Tool::Select,
            snapping: true,
            selected: Vec::new(),
            cue: None,
            type_cue: false,
            marks: (None, None),
            drag: None,
            followed: 0,
            scrubbing: false,
            grabbed: None,
            carried: Vec::new(),
            menu: Menu::default(),
            open_menu: false,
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

/// The light ones are darker, as the notes are written in them.
pub fn marker_color(color: one_core::MarkerColor) -> Themed {
    use one_core::MarkerColor::*;
    match color {
        Yellow => themed([240, 200, 60], [125, 90, 0]),
        Red => themed([240, 90, 80], [185, 40, 30]),
        Green => themed([90, 200, 110], [20, 110, 45]),
        Blue => themed([90, 150, 250], [30, 90, 200]),
        Purple => themed([170, 110, 240], [120, 60, 190]),
    }
}

/// The strip of a clip that holds its name.
const TITLE: f32 = 16.0;

/// Where to scroll so that the playhead stays on screen: the next screenful in the way it is going, with the end
/// of the film no further left than the middle.
fn follow(scroll: Time, span: Time, playhead: Time, duration: Time) -> Time {
    if (scroll..scroll + span).contains(&playhead) {
        scroll
    } else if playhead < scroll {
        (playhead - span).max(0)
    } else if playhead <= duration {
        playhead.min((duration - span / 2).max(0))
    } else {
        // A narration take can run past the end of the film.
        playhead
    }
}

impl Timeline {
    /// For a picture: the clip menu opens as after a right click on the first clip, which is selected if
    /// nothing is.
    pub(crate) fn open_clip_menu(&mut self, editor: &Editor) {
        if self.selected.is_empty() {
            self.selected = editor.project().clips().map(|c| c.id).take(1).collect();
        }
        self.menu = Menu::Clip;
        self.open_menu = true;
    }

    fn x(&self, area: Rect, t: Time) -> f32 {
        area.left() + HEADER + to_seconds(t - self.scroll) as f32 * self.zoom
    }

    fn time(&self, area: Rect, x: f32) -> Time {
        self.scroll + from_seconds(((x - area.left() - HEADER) / self.zoom) as f64)
    }

    /// The clips of `track` that may reach from `left` to `right` on the screen, and a pixel more either way for
    /// rounding: a long film has more than any screen shows.
    fn reaching<'a>(&self, area: Rect, track: &'a one_core::Track, left: f32, right: f32) -> &'a [one_core::Clip] {
        track.between(self.time(area, left - 2.0), self.time(area, right + 2.0))
    }

    /// `reaching` for subtitles, which are sorted and apart as clips are.
    fn cues_reaching<'a>(&self, area: Rect, cues: &'a [one_core::Cue], left: f32, right: f32) -> &'a [one_core::Cue] {
        let (from, to) = (self.time(area, left - 2.0), self.time(area, right + 2.0));
        let first = cues.partition_point(|c| c.end() <= from);
        let last = cues.partition_point(|c| c.start < to).max(first);
        &cues[first..last]
    }

    /// Returns the maximum snapping distance in timeline time.
    fn near(&self) -> Time {
        if self.snapping { self.span(SNAP) } else { 0 }
    }

    fn span(&self, pixels: f32) -> Time {
        from_seconds((pixels / self.zoom) as f64)
    }

    /// Zooms and scrolls so that all of `duration` is on screen, with a little room after its end.
    pub fn fit(&mut self, duration: Time) {
        self.scroll = 0;
        if duration <= 0 {
            self.zoom = Self::default().zoom;
            return;
        }
        let seconds = to_seconds(duration).max(1.0) as f32 * 1.05;
        self.zoom = (self.width / seconds).clamp(*ZOOM.start(), *ZOOM.end());
    }

    /// Zooms with the playhead kept where it is on the screen. Out of sight, the left edge stays.
    pub fn zoom_to(&mut self, zoom: f32, playhead: Time) {
        let ahead = playhead - self.scroll;
        let x = to_seconds(ahead) as f32 * self.zoom;
        let seen = (0..=self.span(self.width)).contains(&ahead);
        self.zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
        if seen {
            self.scroll = (playhead - self.span(x)).max(0);
        }
    }

    fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(*ZOOM.start(), *ZOOM.end());
    }

    /// Tracks from top to bottom: upper video layers first, then audio.
    fn rows(editor: &Editor) -> Vec<(usize, String)> {
        let of = |kind| {
            editor
                .project()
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

    /// Lets go of a drag without finishing it. Whether there was one.
    pub(crate) fn give_up_drag(&mut self) -> bool {
        self.marquee = None;
        let drag = self.drag.take();
        if let Some(Drag::Cue { start, .. }) = drag {
            self.cue = Some(start);
        }
        drag.is_some()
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
        let cursor = match self.tool {
            Tool::Select => None,
            Tool::Razor => Some(egui::CursorIcon::Crosshair),
            Tool::Hand => Some(egui::CursorIcon::Grab),
            Tool::Zoom => Some(egui::CursorIcon::ZoomIn),
        };
        let over = response
            .hover_pos()
            .is_some_and(|p| p.x > area.left() + HEADER && p.y > area.top() + RULER);
        if let Some(cursor) = cursor.filter(|_| over) {
            ui.ctx().set_cursor_icon(cursor);
        }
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
        // Not while something is dragged: the tracks would move away from under the pointer.
        if playing || *playhead != self.followed && self.drag.is_none() {
            self.scroll = follow(self.scroll, self.span(width), *playhead, editor.project().duration());
        }
        self.scroll_at_side(ui, &response, area, editor.project().duration());
        self.scroll = self.scroll.clamp(0, editor.project().duration());

        let top = self.row_top(area, rows.len());
        // The scroll bar stays at the bottom of what is in sight, only when the film runs past the view.
        let bar = Rect::from_min_max(
            pos2(area.left() + HEADER, area.bottom().min(ui.clip_rect().bottom()) - BAR),
            pos2(area.right(), area.bottom().min(ui.clip_rect().bottom())),
        );
        let bar = (editor.project().duration() > self.span(width)).then_some(bar);
        if response.secondary_clicked()
            // Not in the middle of a drag: the release that ends it would be swallowed.
            && self.drag.is_none()
            && let Some(p) = response.interact_pointer_pos()
        {
            self.right_click(area, &rows, editor, playhead, p);
        } else if !self.interact_bar(ui, &response, bar, editor.project().duration())
            && !self.interact_cues(ui, &response, area, top, editor)
        {
            self.interact(ui, &response, area, &rows, editor, playhead);
        }
        // An undo or a cut may have moved the selected subtitle or taken it away.
        self.cue = self
            .cue
            .filter(|&at| editor.project().subtitles.iter().any(|c| c.start == at));
        self.followed = *playhead;
        self.scrubbing = matches!(self.drag, Some(Drag::Scrub)) && response.dragged();
        if self.open_menu {
            // Pinned for a picture: a click-opened menu is placed at the pointer, which a picture has not got.
            egui::Popup::context_menu(&response)
                .at_position(area.center())
                .open(true)
                .show(|ui| self.context_menu(ui, editor));
        } else {
            response.context_menu(|ui| self.context_menu(ui, editor));
        }
        self.paint(ui, area, &rows, editor, art, *playhead);
        if let Some(bar) = bar {
            self.paint_bar(ui, bar, editor.project().duration());
        }
        self.header_tips(ui, area, &rows, editor);
        // With nothing imported the preview already says what to do.
        if editor.project().duration() == 0 && !editor.project().media.is_empty() {
            let at = pos2(area.left() + HEADER + 16.0, area.top() + RULER + self.row / 2.0);
            let (font, ink) = (egui::FontId::proportional(12.0), ui.visuals().weak_text_color());
            let hint = "여기에 클립을 끌어다 놓기";
            ui.painter().text(at, egui::Align2::LEFT_CENTER, hint, font, ink);
        }
    }

    /// The playhead is being dragged along the ruler or empty space.
    pub fn scrubbing(&self) -> bool {
        self.scrubbing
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

    /// The y where a row starts. The subtitles have the row below the tracks.
    fn row_top(&self, area: Rect, row: usize) -> f32 {
        area.top() + RULER + row as f32 * self.row
    }

    /// The row at a height below the ruler.
    fn row_at(&self, area: Rect, y: f32) -> usize {
        ((y - area.top() - RULER) / self.row) as usize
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
            self.type_cue = true;
            self.selected.clear();
        }
    }
}

#[cfg(test)]
#[path = "tests/timeline.rs"]
mod tests;
