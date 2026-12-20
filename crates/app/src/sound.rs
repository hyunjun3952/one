//! The mixer window and removing silent stretches.
/// What ducking does, in the mixer and in the menu of a track head.
pub(crate) const DUCKING_HELP: &str = "배경음에 켜세요. 다른 트랙에서 말하는 동안 작아집니다.";

use crate::App;
use crate::inspector::finished;
use eframe::egui;
use one_core::Clip;
use one_core::{SECOND, Time, TrackKind};
use one_core::{from_seconds, to_seconds};

/// The silences found last, and what they were found with.
pub struct Found {
    /// The revision of the project, the audio track and the settings as bits.
    made_with: (u64, usize, [u32; 3]),
    stretches: Vec<(Time, Time)>,
}

#[derive(Clone, Copy)]
pub struct Silence {
    /// Which audio track carries the voice.
    pub track: usize,
    pub threshold_db: f32,
    pub shortest: f32,
    pub keep: f32,
}

impl Default for Silence {
    fn default() -> Self {
        Self {
            track: 0,
            threshold_db: -36.0,
            shortest: 0.7,
            keep: 0.15,
        }
    }
}

impl App {
    /// Indices of the audio tracks, in the order they are numbered.
    fn audio_tracks(&self) -> Vec<usize> {
        let tracks = self.editor.project.tracks.iter().enumerate();
        tracks
            .filter(|(_, t)| t.kind == TrackKind::Audio)
            .map(|(i, _)| i)
            .collect()
    }

    /// "A1 · interview.mp4": the track and the file at its start, so that the music is found among the rows.
    fn mixer_name(&self, n: usize, track: usize) -> String {
        let p = &self.editor.project;
        let file = p.tracks[track].clips.first().and_then(|c| p.media(c.media));
        let name = file.map(|m| m.path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        match name.filter(|n| !n.is_empty()) {
            Some(name) if name.chars().count() > 16 => {
                format!("A{} · {}…", n + 1, name.chars().take(15).collect::<String>())
            }
            Some(name) => format!("A{} · {name}", n + 1),
            None => format!("A{}", n + 1),
        }
    }

    pub fn mixer_ui(&mut self, ctx: &egui::Context) {
        if !self.view.mixer {
            return;
        }
        let tracks = self.audio_tracks();
        let mut open = true;
        let mut responses = Vec::new();
        let mut changes = Vec::new();
        egui::Window::new("믹서")
            // Beside the media list, clear of the menu bar.
            .default_pos([250.0, 110.0])
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                if tracks.is_empty() {
                    ui.label("소리 트랙이 없습니다.");
                }
                egui::Grid::new("mixer").striped(true).show(ui, |ui| {
                    ui.label("");
                    for (name, what) in [
                        (
                            "트랙 볼륨 %",
                            "이 트랙 전체의 소리 크기. 클립 하나의 크기는 속성 패널의 클립 볼륨",
                        ),
                        ("좌우", ""),
                        ("저음 dB", ""),
                        ("중음 dB", ""),
                        ("고음 dB", ""),
                        ("압축", "큰 소리는 누르고 작은 소리는 키워 크기를 고르게 합니다"),
                        ("노이즈 제거", "배경의 지속적인 잡음(웅웅거림, 바람 소리)을 줄입니다"),
                        ("덕킹", DUCKING_HELP),
                    ] {
                        let label = ui.add(egui::Label::new(name).sense(egui::Sense::hover()));
                        if !what.is_empty() {
                            label.on_hover_text(what);
                        }
                    }
                    ui.end_row();
                    for (n, &track) in tracks.iter().enumerate() {
                        let before = self.editor.project.tracks[track].mix;
                        let mut mix = before;
                        ui.label(self.mixer_name(n, track));
                        let mut percent = mix.volume * 100.0;
                        let r = ui.add(egui::DragValue::new(&mut percent).range(0.0..=400.0).fixed_decimals(0));
                        if r.changed() {
                            mix.volume = percent / 100.0;
                        }
                        responses.push(r);
                        responses.push(ui.add(egui::DragValue::new(&mut mix.pan).range(-1.0..=1.0).speed(0.02)));
                        for band in [&mut mix.low, &mut mix.mid, &mut mix.high] {
                            responses.push(ui.add(egui::DragValue::new(band).range(-12.0..=12.0).speed(0.2)));
                        }
                        responses.push(ui.checkbox(&mut mix.compress, ""));
                        responses.push(ui.checkbox(&mut mix.denoise, ""));
                        responses.push(ui.checkbox(&mut mix.duck, "").on_hover_text(DUCKING_HELP));
                        ui.end_row();
                        if mix != before {
                            changes.push((track, mix));
                        }
                    }
                });
                ui.weak("라우드니스(-14 LUFS)는 내보낼 때 맞춥니다.");
            });
        for (track, mix) in changes {
            self.adjust(|p| p.set_mix(track, mix));
        }
        if responses.iter().any(finished) {
            self.editor.finish_gesture();
        }
        self.view.mixer = open;
    }

    /// What would be cut, or None while a waveform is still being made.
    pub(crate) fn found_silences(&mut self, s: &Silence) -> Option<Vec<(Time, Time)>> {
        // The window asks on every redraw, and an hour is 360,000 pieces of 10 ms.
        let settings = [s.threshold_db, s.shortest, s.keep].map(f32::to_bits);
        let key = (self.editor.revision, s.track, settings);
        if let Some(found) = self.silences.as_ref().filter(|f| f.made_with == key) {
            return Some(found.stretches.clone());
        }
        let &track = self.audio_tracks().get(s.track)?;
        let p = &self.editor.project;
        let ready = self.waveforms_ready(&p.tracks[track].clips);
        let ticks = |seconds: f32| from_seconds(seconds as f64);
        let level = (10f32.powf(s.threshold_db / 20.0) * 255.0).round().clamp(1.0, 255.0) as u8;
        let found = ready.then(|| {
            p.silences(
                track,
                |media, stream| self.library.peaks.get(&(media, stream)).map(Vec::as_slice),
                level,
                ticks(s.shortest),
                ticks(s.keep),
            )
        })?;
        self.silences = Some(Found {
            made_with: key,
            stretches: found.clone(),
        });
        Some(found)
    }

    /// Whether every one of `clips` that will ever have a waveform has it. Titles and nested sequences have none
    /// of their own, so nothing in them counts as silent. Nor does a missing file ever get one: waiting for it
    /// would never end.
    fn waveforms_ready(&self, clips: &[Clip]) -> bool {
        let p = &self.editor.project;
        clips
            .iter()
            .filter(|c| {
                p.media(c.media)
                    .is_some_and(|m| m.generated.is_none() && m.path.exists())
            })
            .all(|c| self.library.peaks.contains_key(&(c.media, c.stream)))
    }

    /// Markers after every long pause, at least a minute apart.
    pub fn suggest_chapters(&mut self) {
        let pauses = Silence {
            shortest: 2.0,
            keep: 0.0,
            ..Silence::default()
        };
        let Some(found) = self.found_silences(&pauses) else {
            return self.fail("파형을 분석하는 중입니다. 잠시 뒤 다시 해 보세요".into());
        };
        let mut added = 0;
        self.editor.edit(|p| added = p.suggest_chapters(&found, 60 * SECOND));
        self.message = if added == 0 {
            "챕터로 삼을 긴 쉼(2초 이상)을 찾지 못했습니다".into()
        } else {
            format!("챕터 마커 {added}개를 넣었습니다. 메모에서 이름을 확인하고 고치세요")
        };
    }

    /// Red markers around the three likeliest highlights, half a minute each: louder reactions and quick talk.
    pub fn suggest_highlights(&mut self) {
        let p = &self.editor.project;
        if !p.highlight_tracks().all(|track| self.waveforms_ready(&track.clips)) {
            return self.fail("파형을 분석하는 중입니다. 잠시 뒤 다시 해 보세요".into());
        }
        let found = p.highlights(
            |m, s| self.library.peaks.get(&(m, s)).map(Vec::as_slice),
            30 * SECOND,
            3,
        );
        let mut added = 0;
        self.editor.edit(|p| added = p.mark_highlights(&found));
        self.message = match (found.len(), added) {
            (0, _) => "평소보다 큰 소리나 말이 몰린 구간을 찾지 못했습니다".into(),
            (_, 0) => "추천 구간에 이미 마커가 있습니다".into(),
            (n, _) => format!("하이라이트 {n}곳의 앞뒤에 빨간 마커를 넣었습니다. 확인하고 필요 없으면 실행 취소하세요"),
        };
    }

    pub(crate) fn cut_ranges(&mut self, ranges: &[(Time, Time)]) {
        self.pause();
        self.editor.edit(|p| {
            p.remove_ranges(ranges);
        });
        self.timeline.selected.clear();
        self.timeline.cue = None;
        self.timeline.marks = (None, None);
        self.playhead = self.editor.clamp(self.playhead);
    }

    /// Cuts the quiet parts out of every track and says how much went.
    pub(crate) fn cut_silences(&mut self, found: &[(Time, Time)]) {
        if found.is_empty() {
            self.message = "잘라낼 무음을 찾지 못했습니다".to_owned();
            return;
        }
        let total: Time = found.iter().map(|r| r.1 - r.0).sum();
        self.cut_ranges(found);
        self.message = format!(
            "무음 {}곳, {:.1}초를 잘랐습니다. 실행 취소로 되돌릴 수 있습니다",
            found.len(),
            to_seconds(total)
        );
    }

    pub fn silence_ui(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.silence_window else { return };
        let count = self.audio_tracks().len();
        let mut open = true;
        let mut cut = None;
        crate::chrome::dialog(ctx, "무음 삭제").open(&mut open).show(ctx, |ui| {
            if count == 0 {
                ui.label("소리 트랙이 없습니다.");
                return;
            }
            s.track = s.track.min(count - 1);
            ui.horizontal(|ui| {
                ui.label("목소리 트랙");
                for n in 0..count {
                    ui.radio_value(&mut s.track, n, format!("A{}", n + 1));
                }
            });
            use crate::inspector::labelled;
            labelled(
                ui,
                "무음 기준 dB",
                egui::Slider::new(&mut s.threshold_db, -48.0..=-20.0),
            );
            labelled(ui, "긴 무음 (초)", egui::Slider::new(&mut s.shortest, 0.3..=3.0))
                .on_hover_text("이보다 긴 무음만 잘라냅니다");
            labelled(ui, "남길 여유 (초)", egui::Slider::new(&mut s.keep, 0.0..=0.5))
                .on_hover_text("잘라낼 구간 앞뒤로 남깁니다");
            match self.found_silences(&s) {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("파형을 분석하는 중");
                    });
                }
                Some(found) => {
                    let total: Time = found.iter().map(|r| r.1 - r.0).sum();
                    ui.label(format!("{}곳, 모두 {:.1}초", found.len(), to_seconds(total)));
                    if count > 1 {
                        ui.weak("선택한 트랙의 무음을 기준으로 자릅니다. 다른 트랙의 소리도 잘릴 수 있습니다.");
                    }
                    let locked = self.editor.project.tracks.iter().any(|t| t.locked);
                    let button = crate::chrome::primary(if locked {
                        "잠기지 않은 트랙에서 잘라내고 당기기"
                    } else {
                        "모든 트랙에서 잘라내고 당기기"
                    });
                    if crate::chrome::footer(ui, |ui| {
                        ui.add_enabled(!found.is_empty(), button)
                            .on_disabled_hover_text("잘라낼 무음이 없습니다. 값을 바꿔 보세요")
                            .clicked()
                    }) {
                        cut = Some(found);
                    }
                }
            }
        });
        if let Some(found) = cut {
            self.cut_silences(&found);
        }
        self.silence_window = open.then_some(s);
    }
}

#[cfg(test)]
#[path = "tests/sound.rs"]
mod tests;
