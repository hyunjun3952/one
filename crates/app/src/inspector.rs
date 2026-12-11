//! Properties of the selected clip: where the picture sits, and how the sound plays.
use crate::App;
use eframe::egui;
use one_core::{Project, SECOND, Time, TrackKind, Transform};

/// A slider or drag value was let go: the change is one finished undo step.
pub(crate) fn finished(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}

impl App {
    /// One frame of dragging a control. Playback stops by itself and comes back when the drag ends.
    pub(crate) fn adjust(&mut self, change: impl FnOnce(&mut Project)) {
        self.editor.gesture(change);
    }

    pub fn inspector(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            self.subtitle_controls(ui);
            self.picture_controls(ui);
            self.sound_controls(ui);
        });
    }

    /// The selected clip if it is of this kind, else the first one of it linked to the selection.
    fn linked(&self, kind: TrackKind) -> Option<(u32, usize)> {
        let group = self.selected_group()?;
        let of_kind = self.editor.project.tracks.iter().filter(|t| t.kind == kind);
        let clips: Vec<(u32, usize)> = of_kind
            .enumerate()
            .flat_map(|(n, t)| t.clips.iter().filter(|c| c.group == group).map(move |c| (c.id, n + 1)))
            .collect();
        clips
            .iter()
            .copied()
            .find(|c| Some(c.0) == self.selected_clip())
            .or_else(|| clips.first().copied())
    }

    fn picture_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, number)) = self.linked(TrackKind::Video) else {
            return;
        };
        let mut t = self.editor.project.clip(id).unwrap().transform;
        ui.heading(format!("화면 (V{number})"));
        let mut responses = Vec::new();
        {
            let mut slider = |value: &mut f32, range: std::ops::RangeInclusive<f32>, name: &str, scale: f32| {
                let mut shown = *value * scale;
                let range = range.start() * scale..=range.end() * scale;
                let r = ui.add(egui::Slider::new(&mut shown, range).text(name).fixed_decimals(0));
                if r.changed() {
                    *value = shown / scale;
                }
                responses.push(r);
            };
            slider(&mut t.x, -1.0..=1.0, "가로 %", 100.0);
            slider(&mut t.y, -1.0..=1.0, "세로 %", 100.0);
            slider(&mut t.scale, 0.05..=4.0, "크기 %", 100.0);
            slider(&mut t.rotate, -180.0..=180.0, "회전 °", 1.0);
            for (i, name) in ["왼쪽", "위", "오른쪽", "아래"].into_iter().enumerate() {
                slider(&mut t.crop[i], 0.0..=0.9, &format!("{name} 자르기 %"), 100.0);
            }
        }
        let reset = ui.button("화면 초기화").clicked();
        if reset {
            self.editor.edit(|p| p.set_transform(id, Transform::default()));
        } else if responses.iter().any(|r| r.changed()) {
            self.adjust(|p| p.set_transform(id, t));
        }
        if responses.iter().any(finished) {
            self.editor.finish_gesture();
        }
    }

    fn sound_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, number)) = self.linked(TrackKind::Audio) else {
            return;
        };
        let c = self.editor.project.clip(id).unwrap();
        let (mut percent, mut fade_in, mut fade_out) = (
            c.volume * 100.0,
            c.fade_in as f32 / SECOND as f32,
            c.fade_out as f32 / SECOND as f32,
        );
        let longest = (c.duration as f32 / SECOND as f32).min(30.0);
        ui.separator();
        ui.heading(format!("소리 (A{number})"));
        let fade = |value, prefix: &'static str| {
            egui::DragValue::new(value)
                .range(0.0..=longest)
                .speed(0.05)
                .prefix(prefix)
                .suffix("초")
        };
        let responses = [
            ui.add(
                egui::Slider::new(&mut percent, 0.0..=200.0)
                    .suffix("%")
                    .text("볼륨")
                    .fixed_decimals(0),
            ),
            ui.add(fade(&mut fade_in, "페이드 인 ")),
            ui.add(fade(&mut fade_out, "페이드 아웃 ")),
        ];
        if responses.iter().any(|r| r.changed()) {
            let ticks = |s: f32| (s as f64 * SECOND as f64) as Time;
            self.adjust(|p| p.set_sound(id, percent / 100.0, ticks(fade_in), ticks(fade_out)));
        }
        if responses.iter().any(finished) {
            self.editor.finish_gesture();
        }
    }
}
