//! The track headers: where their buttons stand, what they say, their icons and the level meters.
use super::*;

impl Timeline {
    /// What the buttons of the headers do, said on hover.
    pub(super) fn header_tips(&self, ui: &mut egui::Ui, area: Rect, rows: &[(usize, String)], editor: &Editor) {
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
                let volume = format!("트랙 볼륨 {:.0}% (끌어서 조절, 100%에 붙습니다)", t.mix.volume * 100.0);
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
    pub(super) fn paint_meter(&self, painter: &egui::Painter, slot: Rect, key: usize) {
        painter.rect_filled(slot, 2.0, WELL);
        if let Some(&peak) = self.meters.get(&key) {
            let (full, color) = Self::meter(peak);
            let filled = Rect::from_min_size(slot.min, vec2(slot.width() * full, slot.height()));
            painter.rect_filled(filled, 2.0, color);
        }
    }

    /// How full the meter is for a linear peak (-60 dB to 0 dB), and its colour.
    pub(super) fn meter(peak: f32) -> (f32, Color32) {
        let db = 20.0 * peak.max(1e-6).log10();
        let color = match db {
            d if d >= -1.0 => Color32::from_rgb(220, 70, 60),
            d if d >= -9.0 => Color32::from_rgb(230, 190, 60),
            _ => Color32::from_rgb(60, 170, 120),
        };
        (((db + 60.0) / 60.0).clamp(0.0, 1.0), color)
    }

    /// The on/off switch in the header of the track in row `row`.
    pub(super) fn switch(&self, area: Rect, row: usize) -> Rect {
        let top = area.top() + RULER + row as f32 * self.row;
        Rect::from_min_size(pos2(area.left() + 32.0, top + 6.0), vec2(24.0, 24.0))
    }

    /// The master meter in the corner of the ruler: the whole mix, not one track.
    pub(super) fn master_bar(area: Rect) -> Rect {
        Rect::from_min_max(
            pos2(area.left() + 32.0, area.top() + RULER / 2.0 - 2.0),
            pos2(area.left() + HEADER - 8.0, area.top() + RULER / 2.0 + 2.0),
        )
    }

    /// The solo button, right of the switch. Sound tracks only.
    pub(super) fn solo(&self, area: Rect, row: usize) -> Rect {
        self.switch(area, row).translate(vec2(28.0, 0.0))
    }

    /// The lock, third of the switches, on every track.
    pub(super) fn lock(&self, area: Rect, row: usize) -> Rect {
        self.switch(area, row).translate(vec2(56.0, 0.0))
    }

    /// The volume bar under the switches: the left end is silence, the right end 400 %.
    pub(super) fn volume_bar(&self, area: Rect, row: usize) -> Rect {
        let top = area.top() + RULER + row as f32 * self.row;
        Rect::from_min_max(
            pos2(area.left() + 8.0, top + 36.0),
            pos2(area.left() + HEADER - 8.0, top + 42.0),
        )
    }

    /// The volume the pointer at `x` asks for. Near 100 % it snaps there.
    pub(super) fn volume_at(bar: Rect, x: f32) -> f32 {
        let f = ((x - bar.left()) / bar.width()).clamp(0.0, 1.0);
        // The left half is 0 to 100 %, the right half 100 to 400 %, the most the mixer takes.
        let v = if f <= 0.5 { f * 2.0 } else { 1.0 + (f - 0.5) * 6.0 };
        // Snapping is by distance along the bar, so it is as easy on either side.
        if (f - 0.5).abs() < 0.03 { 1.0 } else { v }
    }

    /// How far along the bar a volume sits: the inverse of `volume_at`.
    pub(super) fn volume_fill(volume: f32) -> f32 {
        if volume <= 1.0 {
            volume / 2.0
        } else {
            0.5 + (volume - 1.0) / 6.0
        }
        .clamp(0.0, 1.0)
    }
}

/// Closed, the shackle goes back into the body on both sides; open, it stands free on one.
pub(super) fn padlock(painter: &egui::Painter, c: Pos2, closed: bool, ink: Color32) {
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

pub(super) fn headphones(painter: &egui::Painter, c: Pos2, ink: Color32) {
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

pub(super) fn switch_icon(painter: &egui::Painter, c: Pos2, kind: TrackKind, off: bool, ink: Color32) {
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
