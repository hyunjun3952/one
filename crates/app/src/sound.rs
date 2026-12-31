//! The mixer window and removing silent stretches.
use crate::App;
use crate::inspector::changed;
use eframe::egui;
use one_core::{Clip, SECOND, Time, TrackKind, TrackMix, from_seconds, to_seconds};

/// What ducking does, in the mixer and in the menu of a track head.
pub(crate) const DUCKING_HELP: &str = "배경음용. 말하는 동안 작아짐";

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
        let tracks = self.editor.project().tracks.iter().enumerate();
        tracks
            .filter(|(_, t)| t.kind == TrackKind::Audio)
            .map(|(i, _)| i)
            .collect()
    }

    /// "A1 · interview.mp4": the track and the file at its start, so that the music is found among the rows.
    fn mixer_name(&self, n: usize, track: usize) -> String {
        let p = self.editor.project();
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
                    ui.label("소리 트랙 없음");
                }
                egui::Grid::new("mixer").striped(true).show(ui, |ui| {
                    ui.label("");
                    for (name, what) in [
                        ("트랙 볼륨 %", "트랙 전체 볼륨"),
                        ("좌우", ""),
                        ("저음 dB", ""),
                        ("중음 dB", ""),
                        ("고음 dB", ""),
                        ("압축 %", "큰 소리는 줄이고 작은 소리는 키움"),
                        ("노이즈 제거 %", "웅웅거림, 바람 같은 잡음 감소"),
                        ("덕킹 %", DUCKING_HELP),
                    ] {
                        let label = ui.add(egui::Label::new(name).sense(egui::Sense::hover()));
                        if !what.is_empty() {
                            label.on_hover_text(what);
                        }
                    }
                    ui.end_row();
                    for (n, &track) in tracks.iter().enumerate() {
                        let before = self.editor.project().tracks[track].mix;
                        let mut mix = before;
                        let first = responses.len();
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
                        ui.spacing_mut().slider_width = 64.0;
                        for strength in [&mut mix.compress, &mut mix.denoise, &mut mix.duck] {
                            let mut percent = *strength * 100.0;
                            let slider = egui::Slider::new(&mut percent, 0.0..=TrackMix::STRONGEST * 100.0)
                                .fixed_decimals(0)
                                .clamping(egui::SliderClamping::Edits);
                            let r = ui.add(slider);
                            if r.changed() {
                                *strength = percent / 100.0;
                            }
                            responses.push(r);
                        }
                        ui.end_row();
                        if let Some(held) = changed(&responses[first..]) {
                            changes.push((held, track, mix));
                        }
                    }
                });
                ui.weak("-14 LUFS는 내보낼 때 적용");
            });
        for (held, track, mix) in changes {
            self.adjust(held, |p| p.set_mix(track, mix));
        }
        self.settle(&responses);
        self.view.mixer = open;
    }

    /// What would be cut, or None while a waveform is still being made.
    pub(crate) fn found_silences(&mut self, s: &Silence) -> Option<Vec<(Time, Time)>> {
        // The window asks on every redraw, and an hour is 360,000 pieces of 10 ms.
        let settings = [s.threshold_db, s.shortest, s.keep].map(f32::to_bits);
        let key = (self.editor.revision(), s.track, settings);
        if let Some(found) = self.silences.as_ref().filter(|f| f.made_with == key) {
            return Some(found.stretches.clone());
        }
        let &track = self.audio_tracks().get(s.track)?;
        let p = self.editor.project();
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
        let p = self.editor.project();
        clips
            .iter()
            // Asked of the disk last, and only for the few that have none.
            .filter(|c| !self.library.peaks.contains_key(&(c.media, c.stream)))
            .all(|c| {
                p.media(c.media)
                    .is_none_or(|m| m.generated.is_some() || self.library.gone.has(m))
            })
    }

    /// Markers after every long pause, at least a minute apart.
    pub fn suggest_chapters(&mut self) {
        let pauses = Silence {
            shortest: 2.0,
            keep: 0.0,
            ..Silence::default()
        };
        if self.audio_tracks().is_empty() {
            return self.fail("소리 트랙이 없습니다".into());
        }
        let Some(found) = self.found_silences(&pauses) else {
            return self.fail("파형 분석 중입니다".into());
        };
        let mut added = 0;
        self.editor.edit(|p| added = p.suggest_chapters(&found, 60 * SECOND));
        self.message = if added == 0 {
            "챕터로 나눌 2초 이상의 쉼이 없습니다".into()
        } else {
            format!("챕터 마커 {added}개 추가")
        };
    }

    /// Red markers around the three likeliest highlights, half a minute each: louder reactions and quick talk.
    pub fn suggest_highlights(&mut self) {
        let p = self.editor.project();
        if !p.highlight_tracks().all(|track| self.waveforms_ready(&track.clips)) {
            return self.fail("파형 분석 중입니다".into());
        }
        let found = p.highlights(
            |m, s| self.library.peaks.get(&(m, s)).map(Vec::as_slice),
            30 * SECOND,
            3,
        );
        let mut added = 0;
        self.editor.edit(|p| added = p.mark_highlights(&found));
        self.message = match (found.len(), added) {
            (0, _) => "하이라이트 구간이 없습니다".into(),
            (_, 0) => "이미 마커가 있습니다".into(),
            (n, _) => format!("하이라이트 {n}곳에 마커 추가"),
        };
    }

    /// Cuts the `ranges` out of every track, and the words said in them for which `gone` holds out of the subtitles.
    pub(crate) fn cut_ranges(&mut self, ranges: &[(Time, Time)], gone: fn(&str) -> bool) {
        self.pause();
        self.editor.edit(|p| {
            p.remove_ranges_saying(ranges, gone);
        });
        self.timeline.selected.clear();
        self.timeline.cue = None;
        self.timeline.marks = (None, None);
        self.playhead = self.editor.clamp(self.playhead);
    }

    /// Cuts the quiet parts out of every track and says how much went.
    pub(crate) fn cut_silences(&mut self, found: &[(Time, Time)]) {
        if found.is_empty() {
            self.message = "무음 구간 없음".to_owned();
            return;
        }
        let total: Time = found.iter().map(|r| r.1 - r.0).sum();
        self.cut_ranges(found, |_| false);
        self.message = format!("무음 {}곳 삭제, {:.1}초", found.len(), to_seconds(total));
    }

    pub fn silence_ui(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.silence_window else { return };
        let count = self.audio_tracks().len();
        let mut open = true;
        let mut cut = None;
        crate::chrome::dialog(ctx, "무음 삭제").open(&mut open).show(ctx, |ui| {
            if count == 0 {
                ui.label("소리 트랙 없음");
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
                "무음 기준",
                egui::Slider::new(&mut s.threshold_db, -48.0..=-20.0)
                    .fixed_decimals(0)
                    .suffix(" dB"),
            );
            let shortest = egui::Slider::new(&mut s.shortest, 0.3..=3.0)
                .fixed_decimals(2)
                .suffix("초");
            labelled(ui, "긴 무음", shortest).on_hover_text("이 길이 이상만 삭제");
            let keep = egui::Slider::new(&mut s.keep, 0.0..=0.5).fixed_decimals(2).suffix("초");
            labelled(ui, "남길 여유", keep).on_hover_text("삭제 구간 앞뒤 여유");
            match self.found_silences(&s) {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("파형 분석 중");
                    });
                }
                Some(found) => {
                    let total: Time = found.iter().map(|r| r.1 - r.0).sum();
                    ui.label(format!("무음 {}곳, 모두 {:.1}초", found.len(), to_seconds(total)));
                    if count > 1 {
                        ui.weak("다른 트랙의 소리도 잘릴 수 있습니다.");
                    }
                    let p = self.editor.project();
                    let voice = self.audio_tracks().get(s.track).map(|&i| &p.tracks[i].clips);
                    if voice.is_some_and(|clips| clips.iter().any(|c| p.sequence(c.media).is_some())) {
                        ui.weak("중첩 안의 무음은 중첩을 열어 삭제하세요");
                    }
                    let locked = p.tracks.iter().any(|t| t.locked);
                    let button = crate::chrome::primary(if locked {
                        "잠기지 않은 트랙에서 잘라내고 당기기"
                    } else {
                        "모든 트랙에서 잘라내고 당기기"
                    });
                    if crate::chrome::footer(ui, |ui| {
                        ui.add_enabled(!found.is_empty(), button)
                            .on_disabled_hover_text("무음 구간 없음")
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
