//! Draws the timeline: the ruler, the tracks and their clips, the subtitles and what lies over them.
use super::*;
use one_core::{Clip, Media, Track};

/// What the clips are drawn from, the same for every track.
struct Scene<'a> {
    editor: &'a Editor,
    thumbnails: &'a Thumbnails,
    peaks: &'a Peaks,
    /// The groups with a selected clip.
    selected: HashSet<u32>,
    /// The clip under the pointer and the edge if the pointer is on one.
    hovered: Option<(u32, Option<Edge>)>,
}

fn label(painter: &egui::Painter, at: Pos2, text: impl ToString, color: Color32) {
    let font = egui::FontId::proportional(12.0);
    painter.text(at, egui::Align2::LEFT_CENTER, text, font, color);
}

/// The fill and the ink of a button in a track header, lit while it is on.
fn button_colors(on: bool) -> (Color32, Color32) {
    if on {
        (Color32::from_gray(200), Color32::from_gray(25))
    } else {
        (Color32::from_gray(46), Color32::from_gray(170))
    }
}

impl Timeline {
    pub(super) fn paint(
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
        self.paint_ruler(&painter, &body, area);

        // Nothing lights up during a drag: the pointer is busy with what it took.
        let hovered = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|&p| self.drag.is_none() && ui.rect_contains_pointer(area) && body.clip_rect().contains(p))
            .and_then(|p| self.hit(area, rows, editor, p));
        // Looked up once: all of a long video may be selected, thousands of clips.
        let picked: HashSet<u32> = self.selected.iter().copied().collect();
        let scene = Scene {
            editor,
            thumbnails,
            peaks,
            selected: match picked.is_empty() {
                true => HashSet::new(),
                false => editor
                    .project
                    .clips()
                    .filter(|c| picked.contains(&c.id))
                    .map(|c| c.group)
                    .collect(),
            },
            hovered,
        };
        for (row, (index, name)) in rows.iter().enumerate() {
            let track = &editor.project.tracks[*index];
            let top = area.top() + RULER + row as f32 * self.row;
            painter.hline(area.x_range(), top, Stroke::new(1.0, LINE));
            self.paint_header(&painter, area, row, *index, name, track);
            self.paint_clips(&body, area, top, track, &scene);
        }
        self.paint_cues(&painter, &body, area, self.cue_row(area, rows.len()), editor);
        self.paint_marks(&body, area, editor);
        self.paint_playhead(&painter, &body, area, playhead);
        self.paint_readout(ui, &painter, area, editor);
    }

    fn paint_ruler(&self, painter: &egui::Painter, body: &egui::Painter, area: Rect) {
        // The ruler stands on the panel colour, apart from the tracks.
        painter.rect_filled(area.with_max_y(area.top() + RULER), 0.0, crate::chrome::PANEL);
        // Pick a step that keeps labels about 80 pixels apart.
        let step = [1, 2, 5, 10, 30, 60, 300, 600, 1800, 3600, 7200, 14400]
            .into_iter()
            .find(|&s| s as f32 * self.zoom >= 80.0)
            .unwrap_or(28800);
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
            let text = crate::chrome::min_sec(second);
            let (at, flip) = ruler_label_x(x, area.right(), 7.0 * text.len() as f32);
            let align = if flip {
                egui::Align2::RIGHT_CENTER
            } else {
                egui::Align2::LEFT_CENTER
            };
            let font = egui::FontId::proportional(12.0);
            body.text(pos2(at, area.top() + 9.0), align, text, font, Color32::GRAY);
            second += step;
        }

        // The whole mix, in the corner of the ruler.
        let master = Self::master_bar(area);
        painter.text(
            pos2(area.left() + 8.0, master.center().y),
            egui::Align2::LEFT_CENTER,
            "마스터",
            egui::FontId::proportional(10.0),
            Color32::from_gray(150),
        );
        self.paint_meter(painter, master, one_media::MASTER);
    }

    /// The name and the buttons of the track in row `row`, and the volume of a sound track.
    fn paint_header(&self, painter: &egui::Painter, area: Rect, row: usize, index: usize, name: &str, track: &Track) {
        let color = if track.muted {
            crate::chrome::MEMO
        } else {
            Color32::from_gray(220)
        };
        let switch = self.switch(area, row);
        label(painter, pos2(area.left() + 8.0, switch.center().y), name, color);
        // An eye for a picture track and a speaker for a sound track, struck through when off.
        let (fill, ink) = if track.muted {
            (crate::chrome::OFF_SWITCH, Color32::WHITE)
        } else {
            button_colors(false)
        };
        painter.rect_filled(switch, 4.0, fill);
        switch_icon(painter, switch.center(), track.kind, track.muted, ink);
        let lock = self.lock(area, row);
        let (fill, ink) = button_colors(track.locked);
        painter.rect_filled(lock, 4.0, fill);
        padlock(painter, lock.center(), track.locked, ink);
        if track.kind != TrackKind::Audio {
            return;
        }
        let solo = self.solo(area, row);
        let (fill, ink) = button_colors(track.solo);
        painter.rect_filled(solo, 4.0, fill);
        headphones(painter, solo.center(), ink);
        let bar = self.volume_bar(area, row);
        painter.rect_filled(bar, 3.0, WELL);
        let shown = Self::volume_fill(track.mix.volume);
        let filled = Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * shown, bar.bottom()));
        painter.rect_filled(filled, 3.0, Color32::from_gray(if track.muted { 70 } else { 120 }));
        // The 100 % tick.
        painter.vline(bar.center().x, bar.y_range(), Stroke::new(1.0, Color32::from_gray(200)));
        let slot = Rect::from_min_size(pos2(bar.left(), bar.bottom() + 2.0), vec2(bar.width(), 4.0));
        self.paint_meter(painter, slot, index);
    }

    /// Where a clip or a cue from `start` to `end` lies in the row at `top`. None when it is off the screen.
    fn block(&self, area: Rect, top: f32, start: Time, end: Time) -> Option<Rect> {
        let rect = Rect::from_min_max(
            pos2(self.x(area, start), top + 2.0),
            pos2(self.x(area, end), top + self.row - 2.0),
        );
        (rect.right() >= area.left() + HEADER && rect.left() <= area.right()).then_some(rect)
    }

    fn paint_clips(&self, body: &egui::Painter, area: Rect, top: f32, track: &Track, scene: &Scene) {
        for c in self.reaching(area, track, area.left() + HEADER, area.right()) {
            let Some(rect) = self.block(area, top, c.start, c.end()) else {
                continue;
            };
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
            if track.kind == TrackKind::Video {
                self.paint_strip(&inner, area, rect, c, scene);
            }
            inner.rect_filled(named, 0.0, Color32::from_black_alpha(70));
            if track.kind == TrackKind::Audio
                && c.audible()
                && let Some(wave) = scene.peaks.get(&(c.media, c.stream))
            {
                self.paint_wave(body, area, rect, c, wave);
            }
            if let Some(m) = scene.editor.project.media(c.media).filter(|_| rect.width() > 40.0) {
                let at = pos2(rect.left().max(area.left() + HEADER) + 6.0, named.center().y);
                label(&inner, at, clip_name(m), Color32::WHITE);
            }
            // Only the selection tool trims.
            let edge = scene.hovered.filter(|h| h.0 == c.id);
            let edge = edge.map(|h| h.1.filter(|_| self.tool == Tool::Select));
            paint_outline(body, rect, scene.selected.contains(&c.group), edge);
        }
    }

    /// The pictures of the file along a video clip, under its name.
    fn paint_strip(&self, inner: &egui::Painter, area: Rect, rect: Rect, c: &Clip, scene: &Scene) {
        let Some(strip) = scene.thumbnails.get(&c.media) else {
            return;
        };
        let (Some(last), Some(m)) = (strip.last(), scene.editor.project.media(c.media)) else {
            return;
        };
        let below = rect.with_min_y(rect.top() + TITLE).shrink(1.0);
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

    fn paint_wave(&self, body: &egui::Painter, area: Rect, rect: Rect, c: &Clip, wave: &[u8]) {
        // Only the visible columns: an hour-long clip is wider than any screen.
        let middle = (rect.top() + TITLE + rect.bottom()) / 2.0;
        let mut x = rect.left().max(area.left() + HEADER).floor();
        while x < rect.right().min(area.right()) {
            let t = self.time(area, x);
            // The source heard across this column, either way round.
            let at = |t: Time| (c.source_at(t - c.start).max(0) / one_core::PEAK) as usize;
            let (a, b) = (at(t), at(t + self.span(1.0)));
            let (from, to) = (a.min(b), a.max(b).max(a.min(b) + 1));
            let loud = wave
                .get(from..to.min(wave.len()))
                .and_then(|w| w.iter().max())
                .copied()
                .unwrap_or(0);
            let h = (loud as f32 / 255.0 * c.gain(t.clamp(c.start, c.end()))).min(1.0) * (rect.height() - TITLE - 4.0);
            body.vline(
                x + 0.5,
                middle - h / 2.0..=middle + h / 2.0,
                Stroke::new(1.0, Color32::from_rgb(150, 220, 180)),
            );
            x += 1.0;
        }
    }

    fn paint_cues(&self, painter: &egui::Painter, body: &egui::Painter, area: Rect, top: f32, editor: &Editor) {
        painter.hline(area.x_range(), top, Stroke::new(1.0, LINE));
        let name = pos2(area.left() + 8.0, top + self.row / 2.0);
        label(painter, name, "자막", Color32::LIGHT_GRAY);
        for c in self.cues_reaching(area, &editor.project.subtitles, area.left() + HEADER, area.right()) {
            let Some(rect) = self.block(area, top, c.start, c.end()) else {
                continue;
            };
            body.rect_filled(rect, 4.0, Color32::from_rgb(120, 80, 140));
            label(
                &body.with_clip_rect(rect.intersect(body.clip_rect())),
                pos2(rect.left().max(area.left() + HEADER) + 4.0, rect.center().y),
                c.text.lines().next().unwrap_or_default(),
                Color32::WHITE,
            );
            let border = if self.cue == Some(c.start) {
                Stroke::new(2.0, Color32::WHITE)
            } else {
                Stroke::new(1.0, Color32::BLACK)
            };
            body.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
        }
    }

    /// The marked stretch and the markers on the ruler, the box being dragged and where a drop would land.
    fn paint_marks(&self, body: &egui::Painter, area: Rect, editor: &Editor) {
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
    }

    fn paint_playhead(&self, painter: &egui::Painter, body: &egui::Painter, area: Rect, playhead: Time) {
        let x = self.x(area, playhead);
        body.vline(x, area.y_range(), Stroke::new(1.5, PLAYHEAD));
        let head = vec![
            pos2(x - 6.0, area.top()),
            pos2(x + 6.0, area.top()),
            pos2(x + 6.0, area.top() + 7.0),
            pos2(x, area.top() + 14.0),
            pos2(x - 6.0, area.top() + 7.0),
        ];
        // Over the header's edge when it stands at the very start, so that it is not cut in half.
        if x >= area.left() + HEADER - 0.5 {
            painter.add(egui::Shape::convex_polygon(head, PLAYHEAD, Stroke::NONE));
        }
    }

    /// What a drag says, in a box beside the pointer.
    fn paint_readout(&self, ui: &egui::Ui, painter: &egui::Painter, area: Rect, editor: &Editor) {
        let Some(text) = self.readout(editor) else { return };
        let Some(p) = ui.input(|i| i.pointer.latest_pos()) else {
            return;
        };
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
        let seconds = one_core::to_seconds;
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

    pub(super) fn paint_bar(&self, ui: &egui::Ui, bar: Rect, duration: Time) {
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
}

fn clip_name(m: &Media) -> String {
    match &m.generated {
        None => m.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        Some(Generated::Title(t)) => format!("제목: {}", t.text.lines().next().unwrap_or_default()),
        Some(Generated::Adjustment) => "조정 레이어".to_owned(),
        Some(Generated::Sequence(_)) => "중첩".to_owned(),
    }
}

/// The border of a clip, and the bar on an edge that can be dragged.
fn paint_outline(body: &egui::Painter, rect: Rect, selected: bool, edge: Option<Option<Edge>>) {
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
