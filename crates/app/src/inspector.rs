//! Properties of the selected clip: where the picture sits, and how the sound plays.
use crate::App;
use eframe::egui;
use one_core::{
    Anim, Blend, Clip, Direction, Ease, Generated, Keyed, Look, MAX_CLIP_VOLUME, Project, Rate, SECOND, Time,
    TrackKind, Transition, TransitionKind, from_seconds,
};
use one_media::Lut;
use std::collections::HashSet;
use std::path::PathBuf;

const SIZES: [(u32, u32); 5] = [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160), (1080, 1920)];

const RATES: [Rate; 8] = [
    Rate { num: 24000, den: 1001 },
    Rate { num: 24, den: 1 },
    Rate { num: 25, den: 1 },
    Rate { num: 30000, den: 1001 },
    Rate { num: 30, den: 1 },
    Rate { num: 50, den: 1 },
    Rate { num: 60000, den: 1001 },
    Rate { num: 60, den: 1 },
];

pub(crate) fn size_name((w, h): (u32, u32)) -> String {
    format!("{w}x{h}")
}

pub(crate) fn rate_name(r: Rate) -> String {
    format!("{:.2}fps", r.num as f64 / r.den as f64)
}

/// The current value may be one that is not offered: a film decided it.
fn pick<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    name: &str,
    current: String,
    offered: &[T],
    text: fn(T) -> String,
    value: &mut T,
) {
    egui::ComboBox::from_id_salt(name)
        .selected_text(current)
        .width(112.0)
        .show_ui(ui, |ui| {
            for &o in offered {
                ui.selectable_value(value, o, text(o));
            }
        });
}

/// A part of the inspector that can be put back the way a new clip has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    Speed,
    Picture,
    Opacity,
    Sound,
    Transition,
    Colour,
}

/// A slider or drag value was let go: the change is one finished undo step.
pub(crate) fn finished(r: &egui::Response) -> bool {
    // A colour picker changes while the button is held without its own button being dragged.
    let idle = !r.dragged() && !r.has_focus() && !r.ctx.input(|i| i.pointer.any_down());
    r.drag_stopped() || r.lost_focus() || (r.changed() && idle)
}

/// The control that changed, which holds the undo step: a number that was typed is let go only after the next slider is
/// pressed, and with one holder for all of them both would be taken back at once.
pub(crate) fn changed(responses: &[egui::Response]) -> Option<egui::Id> {
    responses.iter().find(|r| r.changed()).map(|r| r.id)
}

const OUTSIDE: &str = "재생 위치를 클립 안으로 옮기세요";

impl App {
    /// One frame of dragging a control. `held` names it, so an unfinished step of another control is closed
    /// instead of its starting point being shared. Playback stops by itself and comes back when the drag ends.
    pub(crate) fn adjust(&mut self, held: egui::Id, change: impl FnOnce(&mut Project)) {
        self.editor.gesture(held, change);
    }

    /// A part that folds away under its heading, and stays folded for the next clip and the next run.
    pub(crate) fn section(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        heading: &str,
        add: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        ui.add_space(4.0);
        let open = !self.view.closed.iter().any(|c| c == name);
        let header = egui::CollapsingHeader::new(egui::RichText::new(heading).size(15.0).strong())
            .id_salt(name)
            .open(Some(open))
            .show(ui, |ui| add(self, ui));
        if header.header_response.clicked() {
            if open {
                self.view.closed.push(name.to_owned());
            } else {
                self.view.closed.retain(|c| c != name);
            }
        }
    }

    /// Puts one part of the selection back the way a new clip has it, as one undo step.
    pub(crate) fn reset(&mut self, section: Section) {
        self.editor.finish_gesture();
        let video = self.linked(TrackKind::Video).map(|c| c.0);
        let audio = self.linked(TrackKind::Audio).map(|c| c.0);
        let group = self.selected_group();
        self.editor.edit(|p| match section {
            Section::Speed => {
                if let Some(group) = group {
                    p.set_speed(group, 100);
                    p.set_keep_pitch(group, false);
                }
            }
            Section::Picture => {
                if let Some(id) = video {
                    p.reset_transform(id);
                    p.set_enter(id, Anim::None);
                    p.set_blend(id, Blend::Normal);
                }
            }
            Section::Opacity => {
                if let Some(id) = video {
                    p.clear_keys(id, Keyed::Opacity);
                    p.set_opacity(id, 0, 1.0);
                }
            }
            Section::Sound => {
                if let Some(id) = audio {
                    p.clear_keys(id, Keyed::Volume);
                    p.set_sound(id, 1.0, 0, 0);
                }
            }
            Section::Transition => {
                if let Some(id) = video.or(audio) {
                    p.set_transition(id, None);
                }
                if let Some(id) = video
                    && let Some(volume) = p.clip(id).map(|c| c.volume)
                {
                    p.set_sound(id, volume, 0, 0);
                }
            }
            Section::Colour => {
                if let Some(id) = video {
                    p.clear_keys(id, Keyed::Colour);
                    p.set_look(id, Look::default());
                }
            }
        });
    }

    /// Does `copy` from clip `from` to every other picture of the selection, as one undo step.
    pub(crate) fn apply_to_selected(&mut self, from: u32, copy: fn(&mut Project, u32, u32)) {
        let to = self.others_selected(from);
        self.editor.edit(|p| to.iter().for_each(|&id| copy(p, from, id)));
        self.message = format!("클립 {}개에 적용", to.len());
    }

    fn others_selected(&self, picture: u32) -> Vec<u32> {
        let p = self.editor.project();
        let groups: HashSet<u32> = self.timeline.selected_groups(p).into_iter().collect();
        let video = p.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.locked);
        let clips = video.flat_map(|t| &t.clips);
        let others = clips.filter(|c| groups.contains(&c.group) && c.id != picture);
        others.map(|c| c.id).collect()
    }

    /// Only with several clips selected: for one there is nothing to apply it to.
    fn apply_button(&mut self, ui: &mut egui::Ui, from: u32, copy: fn(&mut Project, u32, u32)) {
        if !self.others_selected(from).is_empty() && ui.button("선택한 클립에 적용").clicked() {
            self.apply_to_selected(from, copy);
        }
    }

    fn defaults_button(&mut self, ui: &mut egui::Ui, section: Section) {
        if ui.button("기본값으로").clicked() {
            self.reset(section);
        }
    }

    pub fn inspector(&mut self, ui: &mut egui::Ui) {
        let clip_selected = self.selected_group().is_some();
        let subtitle_selected = self.timeline.cue.is_some();
        // As high as the media list's heading with its button, so that the two line up.
        ui.horizontal(|ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            ui.heading(match (clip_selected, subtitle_selected) {
                (_, true) => "자막 속성",
                (true, false) => "클립 속성",
                (false, false) => "프로젝트 속성",
            });
        });
        ui.separator();
        self.marker_controls(ui);
        if !clip_selected && !subtitle_selected {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let p = self.editor.project();
                let (mut size, mut rate) = (p.size, p.rate);
                row(ui, "해상도", |ui| {
                    pick(ui, "해상도", size_name(p.size), &SIZES, size_name, &mut size);
                });
                row(ui, "프레임", |ui| {
                    pick(ui, "프레임", rate_name(p.rate), &RATES, rate_name, &mut rate);
                });
                if (size, rate) != (p.size, p.rate) {
                    self.editor.edit(|p| p.set_format(size, rate));
                }
                if self.editor.project().duration() > 0 {
                    self.auto_edits(ui);
                    self.subtitle_list(ui);
                }
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.subtitle_controls(ui);
            // Nothing changes a clip on a locked track: the controls say so instead of springing back.
            let locked = self.selected_clip().is_some_and(|id| self.editor.project().locked(id));
            if locked {
                ui.weak("트랙 잠금을 풀면 바꿀 수 있습니다");
            }
            ui.add_enabled_ui(!locked, |ui| self.title_controls(ui));
            if !subtitle_selected {
                self.auto_edits(ui);
            }
            if locked {
                ui.disable();
            }
            // An adjustment layer has no picture of its own to move, only a look.
            if self.selected_adjustment() {
                self.area_controls(ui);
                self.opacity_controls(ui);
                self.look_controls(ui);
                self.motion_controls(ui);
                return;
            }
            self.camera_controls(ui);
            self.speed_controls(ui);
            self.picture_controls(ui);
            self.opacity_controls(ui);
            self.motion_controls(ui);
            // Before the long colour section, so that the volume is not below the fold.
            self.sound_controls(ui);
            self.transition_controls(ui);
            self.look_controls(ui);
        });
    }

    /// The edits that work on the whole timeline by themselves, in sight and not only in the menu.
    fn auto_edits(&mut self, ui: &mut egui::Ui) {
        if self.source.is_some() {
            return;
        }
        let idle = self.speech.listening.is_none();
        let nested = self.editor.nested();
        ui.add_space(4.0);
        // One closed line above a clip's own properties, open when nothing else is to be shown.
        let clip = !self.timeline.selected.is_empty();
        egui::CollapsingHeader::new(egui::RichText::new("자동 편집").size(15.0).strong())
            .id_salt(("auto-edits", clip))
            .default_open(!clip)
            .show(ui, |ui| self.auto_edit_buttons(ui, idle, nested));
    }

    fn auto_edit_buttons(&mut self, ui: &mut egui::Ui, idle: bool, nested: bool) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("무음 삭제").clicked() {
                self.silence_window.get_or_insert_with(Default::default);
            }
            let fillers = ui.add_enabled(idle, egui::Button::new("군말 삭제"));
            if fillers.on_disabled_hover_text("음성 인식 중입니다").clicked() {
                self.find_fillers(ui.ctx());
            }
            let why = if nested {
                "자막은 중첩 밖에서 넣습니다"
            } else {
                "음성 인식 중입니다"
            };
            let subtitles = ui.add_enabled(idle && !nested, egui::Button::new("자동 자막"));
            if subtitles.on_disabled_hover_text(why).clicked() {
                self.recognise_speech(ui.ctx());
            }
        });
    }

    /// The colour and note of the marker the playhead stands on.
    fn marker_controls(&mut self, ui: &mut egui::Ui) {
        let p = self.editor.project();
        let Some(marker) = p.marker_at(self.playhead).map(|i| p.markers[i].clone()) else {
            return;
        };
        let (at, mut color, mut note) = (marker.at, marker.color, marker.note);
        ui.label("마커");
        let field = ui.add(
            egui::TextEdit::singleline(&mut note)
                .id_salt(("marker", at))
                .hint_text("챕터 이름")
                .desired_width(f32::INFINITY),
        );
        if field.changed() {
            self.adjust(field.id, |p| p.set_marker(at, color, &note));
        }
        if field.lost_focus() {
            // The spaces typed stay while the field is open, so that one can be typed at all; the ends go now.
            self.adjust(field.id, |p| p.set_marker(at, color, note.trim()));
            self.editor.finish_gesture();
        }
        ui.horizontal(|ui| {
            for c in one_core::MarkerColor::ALL {
                let swatch = egui::Button::new("")
                    .fill(crate::timeline::marker_color(c).of(ui.ctx()))
                    .selected(c == color);
                if ui.add(swatch).clicked() {
                    color = c;
                    self.editor.edit(|p| p.set_marker(at, color, &note));
                }
            }
            if ui.button("삭제").clicked() {
                self.editor.edit(|p| p.toggle_marker(at));
            }
        });
        ui.separator();
    }

    /// Ends the undo step once a control is let go.
    pub(crate) fn settle(&mut self, responses: &[egui::Response]) {
        if responses.iter().any(finished) {
            self.editor.finish_gesture();
        }
    }

    fn speed_controls(&mut self, ui: &mut egui::Ui) {
        let Some(clip) = self.selected_clip().and_then(|id| self.editor.project().clip(id)) else {
            return;
        };
        let (group, (speed, ramp)) = (clip.group, self.editor.project().group_speed(clip));
        let mut keep_pitch = clip.keep_pitch && ramp.is_none();
        // A still picture has no speed.
        let media = self.editor.project().media(clip.media);
        if media.is_some_and(|m| m.is_still() || matches!(m.generated, Some(Generated::Title(_)))) {
            return;
        }
        let (mut percent, mut freeze, mut reverse) =
            (if speed == 0 { 100 } else { speed.abs() }, speed == 0, speed < 0);
        let sound = self.linked(TrackKind::Audio).is_some();
        self.section(ui, "속도", "속도", |app, ui| {
            let value = ui
                .add_enabled_ui(!freeze, |ui| {
                    labelled(
                        ui,
                        "속도",
                        egui::DragValue::new(&mut percent).range(one_core::SPEEDS).suffix("%"),
                    )
                })
                .inner;
            // The row is off as a whole: the reason goes on its value.
            let value = value.on_disabled_hover_text("정지 화면을 끄세요");
            let toggled = crate::chrome::check(ui, &mut freeze, "정지 화면").changed()
                | ui.add_enabled(!freeze, egui::Checkbox::new(&mut reverse, "역재생"))
                    .on_disabled_hover_text("정지 화면을 끄세요")
                    .changed();
            if sound {
                let why = if freeze {
                    "정지 화면을 끄세요"
                } else {
                    "일정한 속도로 바꾸세요"
                };
                let kept = ui.add_enabled(
                    !freeze && ramp.is_none(),
                    egui::Checkbox::new(&mut keep_pitch, "음높이 유지"),
                );
                if kept.on_disabled_hover_text(why).changed() {
                    app.editor.edit(|p| p.set_keep_pitch(group, keep_pitch));
                }
            }
            if let Some(end) = ramp
                && !toggled
            {
                app.ramp_controls(ui, group, speed, end, value, percent);
            } else {
                if !freeze && !reverse && ui.button("점점 빠르게/느리게").clicked() {
                    app.editor.edit(|p| {
                        p.set_ramp(group, percent, (percent * 2).min(800));
                    });
                }
                let wanted = match (freeze, reverse) {
                    (true, _) => 0,
                    (false, true) => -percent,
                    (false, false) => percent,
                };
                if toggled && freeze {
                    // The picture under the playhead is the one that stays, as the preview shows it now.
                    let at = app.playhead;
                    app.editor.edit(|p| {
                        p.freeze(group, at);
                    });
                } else if toggled {
                    app.editor.edit(|p| {
                        p.set_speed(group, wanted);
                    });
                } else if value.changed() {
                    app.adjust(value.id, |p| {
                        p.set_speed(group, wanted);
                    });
                }
                app.settle(&[value]);
            }
            app.defaults_button(ui, Section::Speed);
        });
    }

    /// The start speed is the value above; this adds the speed at the end.
    fn ramp_controls(
        &mut self,
        ui: &mut egui::Ui,
        group: u32,
        from: i32,
        end: i32,
        start: egui::Response,
        percent: i32,
    ) {
        let mut to = end;
        let last = labelled(
            ui,
            "끝 속도",
            egui::DragValue::new(&mut to).range(one_core::SPEEDS).suffix("%"),
        );
        let responses = [start, last];
        if ui.button("일정한 속도로").clicked() {
            self.editor.edit(|p| {
                p.set_speed(group, from);
            });
        } else if let Some(held) = changed(&responses) {
            self.adjust(held, |p| {
                p.set_ramp(group, percent, to);
            });
        }
        self.settle(&responses);
    }

    /// The selected clip if it is of this kind, else the first one of it linked to the selection.
    pub(crate) fn linked(&self, kind: TrackKind) -> Option<(u32, usize)> {
        let group = self.selected_group()?;
        let of_kind = self.editor.project().tracks.iter().filter(|t| t.kind == kind);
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

    /// How large the blur and mosaic area of an adjustment layer is and how it is turned.
    fn area_controls(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.selected_clip() else { return };
        let Some(clip) = self.editor.project().clip(id) else {
            return;
        };
        let now = clip.transform_at(self.playhead - clip.start);
        let (mut scale, mut rotate) = (now.scale, now.rotate);
        self.section(ui, "영역", "블러·모자이크 영역", |app, ui| {
            let mut responses = Vec::new();
            let r = &mut responses;
            slider(ui, r, &mut scale, 0.05..=4.0, "크기 %", 100.0);
            slider(ui, r, &mut rotate, -180.0..=180.0, "회전 °", 1.0);
            if let Some(held) = changed(&responses) {
                app.adjust(held, |p| p.set_area_shape(id, scale, rotate));
            }
            app.settle(&responses);
        });
    }

    /// The frame of the playhead, where a value of `clip` is shown and changed, and whether it can be changed there: an
    /// animated one only at a time inside its clip.
    fn key_time(&self, clip: u32, of: Keyed) -> (Time, bool) {
        let p = self.editor.project();
        // On a frame: while playing the playhead lies between two.
        let now = p.rate.snap(self.playhead);
        let free = |c: &Clip| c.contains(now) || c.keyframes(of).is_empty();
        (now, p.clip(clip).is_some_and(free))
    }

    /// The keyframes of one value of clip `id`: adds, removes and goes to them.
    fn key_controls(&mut self, ui: &mut egui::Ui, id: u32, of: Keyed) {
        let p = self.editor.project();
        let now = p.rate.snap(self.playhead);
        let clip = p.clip(id).unwrap();
        let (keys, inside) = (clip.keyframes(of), clip.contains(now));
        // A trim keeps the keys it cut off.
        let shown = keys.iter().map(|k| clip.start + k.0);
        let shown: Vec<Time> = shown.filter(|&at| clip.contains(at)).collect();
        let (at_key, ease) = (p.key_at(id, now, of), p.ease_at(id, now, of));
        if !keys.is_empty() && !inside {
            ui.weak(OUTSIDE);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("키프레임 {}개", keys.len()));
            let add = egui::Button::new("추가");
            let why = if inside {
                "이미 키프레임이 있습니다"
            } else {
                OUTSIDE
            };
            if ui
                .add_enabled(inside && !at_key, add)
                .on_disabled_hover_text(why)
                .clicked()
            {
                self.editor.edit(|p| p.add_key(id, now, of));
            }
            let remove = ui.add_enabled(at_key, egui::Button::new("삭제"));
            if remove.on_disabled_hover_text("키프레임 위치로 이동하세요").clicked() {
                self.editor.edit(|p| p.remove_key(id, now, of));
            }
            if keys.is_empty() {
                return;
            }
            for (name, forward, there, why) in [
                (
                    "이전",
                    false,
                    shown.iter().any(|&k| k < now),
                    "앞에 키프레임이 없습니다",
                ),
                ("다음", true, shown.iter().any(|&k| k > now), "뒤에 키프레임이 없습니다"),
            ] {
                let button = ui.add_enabled(there, egui::Button::new(name));
                if button.on_disabled_hover_text(why).clicked() {
                    self.close_source();
                    self.jump(shown.iter().copied(), forward);
                }
            }
        });
        if let Some(mut ease) = ease {
            let before = ease;
            ui.horizontal(|ui| {
                ui.label("다음 키까지");
                for (value, name) in [(Ease::Linear, "일정"), (Ease::Smooth, "부드럽게"), (Ease::Hold, "유지")]
                {
                    ui.selectable_value(&mut ease, value, name);
                }
            });
            if ease != before {
                self.editor.edit(|p| p.set_ease(id, now, of, ease));
            }
        }
    }

    fn picture_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, number)) = self.linked(TrackKind::Video) else {
            return;
        };
        let (now, reachable) = self.key_time(id, Keyed::Transform);
        let clip = self.editor.project().clip(id).unwrap();
        let mut t = clip.transform_at(now - clip.start);
        self.section(ui, "화면", &format!("화면 · V{number}"), |app, ui| {
            let mut responses = Vec::new();
            ui.add_enabled_ui(reachable, |ui| {
                let r = &mut responses;
                slider(ui, r, &mut t.x, -1.0..=1.0, "가로 %", 100.0);
                slider(ui, r, &mut t.y, -1.0..=1.0, "세로 %", 100.0);
                slider(ui, r, &mut t.scale, 0.05..=4.0, "크기 %", 100.0);
                slider(ui, r, &mut t.rotate, -180.0..=180.0, "회전 °", 1.0);
                ui.collapsing("크롭", |ui| {
                    for (i, name) in SIDES.into_iter().enumerate() {
                        slider(ui, r, &mut t.crop[i], 0.0..=0.9, &format!("{name} %"), 100.0);
                    }
                });
            });
            if let Some(held) = changed(&responses) {
                app.adjust(held, |p| p.place_at(id, now, t));
            }
            app.settle(&responses);
            app.key_controls(ui, id, Keyed::Transform);
            app.layer_controls(ui);
            app.apply_button(ui, id, Project::copy_picture);
            app.defaults_button(ui, Section::Picture);
        });
    }

    fn opacity_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, _)) = self.linked(TrackKind::Video) else {
            return;
        };
        let (now, reachable) = self.key_time(id, Keyed::Opacity);
        let clip = self.editor.project().clip(id).unwrap();
        let mut opacity = clip.opacity_at(now - clip.start);
        self.section(ui, "불투명도", "불투명도", |app, ui| {
            let mut responses = Vec::new();
            ui.add_enabled_ui(reachable, |ui| {
                slider(ui, &mut responses, &mut opacity, 0.0..=1.0, "불투명도 %", 100.0);
            });
            if let Some(held) = changed(&responses) {
                app.adjust(held, |p| p.set_opacity(id, now, opacity));
            }
            app.settle(&responses);
            app.key_controls(ui, id, Keyed::Opacity);
            app.apply_button(ui, id, Project::copy_opacity);
            app.defaults_button(ui, Section::Opacity);
        });
    }

    fn transition_controls(&mut self, ui: &mut egui::Ui) {
        let picture = self.linked(TrackKind::Video);
        let Some((id, _)) = picture.or_else(|| self.linked(TrackKind::Audio)) else {
            return;
        };
        let c = self.editor.project().clip(id).unwrap();
        let (volume, current) = (c.volume, c.transition);
        let seconds = |t: Time| t as f32 / SECOND as f32;
        let longest = seconds(c.duration);
        let (mut fade_in, mut fade_out) = (seconds(c.fade_in), seconds(c.fade_out));
        self.section(ui, "전환", "전환", |app, ui| {
            use TransitionKind::{Black, Dissolve, Push, White, Wipe};
            // A sound crosses over in one way, whatever the picture it came with does.
            let was = current.map(|t| if picture.is_some() { t.kind } else { Dissolve });
            let mut kind = was;
            let mut length = current.map_or(1.0f32.min(longest), |t| seconds(t.duration));
            let toward = match kind {
                Some(Wipe(toward) | Push(toward)) => toward,
                Some(Dissolve | Black | White) | None => Direction::default(),
            };
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut kind, None, "없음");
                if picture.is_some() {
                    for (value, name) in [
                        (Dissolve, "디졸브"),
                        (Wipe(toward), "와이프"),
                        (Push(toward), "밀어내기"),
                        (Black, "검은색 페이드"),
                        (White, "흰색 페이드"),
                    ] {
                        ui.selectable_value(&mut kind, Some(value), name);
                    }
                } else {
                    ui.selectable_value(&mut kind, Some(Dissolve), "크로스페이드");
                }
            });
            if let Some(Wipe(now) | Push(now)) = &mut kind {
                let ways = [Direction::Right, Direction::Left, Direction::Down, Direction::Up];
                // Not beside the name column, which leaves too little room: the panel would grow.
                ui.horizontal_wrapped(|ui| {
                    ui.label("방향");
                    for (way, name) in ways.into_iter().zip(["오른쪽", "왼쪽", "아래", "위"]) {
                        ui.selectable_value(now, way, name);
                    }
                });
            }
            let transition = |kind, length: f32| Transition {
                kind,
                duration: ticks(length),
            };
            if kind != was {
                app.editor
                    .edit(|p| p.set_transition(id, kind.map(|k| transition(k, length))));
            }
            if let Some(kind) = kind {
                let drag = labelled(
                    ui,
                    "길이",
                    egui::DragValue::new(&mut length)
                        .range(0.1..=longest.max(0.1))
                        .clamp_existing_to_range(false)
                        .speed(0.05)
                        .suffix("초"),
                );
                if drag.changed() {
                    app.adjust(drag.id, |p| p.set_transition(id, Some(transition(kind, length))));
                }
                app.settle(&[drag]);
            }
            // Those of a sound are beside its volume.
            if picture.is_some() {
                let responses = fades(ui, &mut fade_in, &mut fade_out, longest);
                if let Some(held) = changed(&responses) {
                    app.adjust(held, |p| {
                        p.set_sound(id, volume, ticks(fade_in), ticks(fade_out));
                    });
                }
                app.settle(&responses);
            }
            app.defaults_button(ui, Section::Transition);
        });
    }

    fn look_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, _)) = self.linked(TrackKind::Video) else {
            return;
        };
        let (now, reachable) = self.key_time(id, Keyed::Colour);
        let clip = self.editor.project().clip(id).unwrap();
        let mut look = clip.look_at(now - clip.start).into_inner();
        let lut = look.lut.clone();
        self.section(ui, "화질·색", "화질·색", |app, ui| {
            let mut responses = Vec::new();
            // What the keyframes below change.
            ui.add_enabled_ui(reachable, |ui| {
                app.look_presets(ui, (id, now), &look);
                let r = &mut responses;
                slider(ui, r, &mut look.sharpen, 0.0..=1.0, "선명도", 100.0);
                slider(ui, r, &mut look.exposure, -3.0..=3.0, "노출 0.01스톱", 100.0);
                slider(ui, r, &mut look.contrast, -1.0..=1.0, "대비", 100.0);
                slider(ui, r, &mut look.saturation, -1.0..=1.0, "채도", 100.0);
                slider(ui, r, &mut look.highlights, -1.0..=1.0, "하이라이트", 100.0);
                slider(ui, r, &mut look.shadows, -1.0..=1.0, "그림자", 100.0);
                slider(ui, r, &mut look.vibrance, -1.0..=1.0, "생동감", 100.0);
                slider(ui, r, &mut look.temperature, -1.0..=1.0, "색온도", 100.0);
                slider(ui, r, &mut look.tint, -1.0..=1.0, "색조", 100.0);
                slider(ui, r, &mut look.hue, -1.0..=1.0, "색상 회전", 180.0);
                slider(ui, r, &mut look.vignette, 0.0..=1.0, "비네트", 100.0);
                app.grading_controls(ui, r, &mut look);
            });
            app.key_controls(ui, id, Keyed::Colour);
            ui.horizontal(|ui| {
                if ui.button("LUT 선택").clicked() {
                    app.ask_file(
                        |dialog| dialog.add_filter("LUT", &["cube"]).pick_file(),
                        move |app, file| app.set_lut(id, file),
                    );
                }
                if lut.is_some() && ui.button("LUT 삭제").clicked() {
                    app.editor.edit(|p| {
                        let mut look = p.clip(id).unwrap().look.clone();
                        look.lut = None;
                        p.set_look(id, look.into_inner());
                    });
                }
            });
            if let Some(lut) = &lut {
                let name = lut.file_name().unwrap_or_default().to_string_lossy();
                if lut.is_file() {
                    ui.weak(name);
                } else {
                    ui.colored_label(crate::chrome::DANGER.of(ui.ctx()), format!("{name} 파일이 없습니다"));
                }
            }
            ui.collapsing("크로마키·마스크", |ui| {
                App::cut_out_controls(ui, &mut responses, &mut look);
                app.matte_controls(ui, &mut responses, &mut look, id);
            });
            ui.collapsing("필터", |ui| {
                let r = &mut responses;
                slider(ui, r, &mut look.blur, 0.0..=1.0, "블러", 100.0);
                slider(ui, r, &mut look.mosaic, 0.0..=1.0, "모자이크", 100.0);
                ui.label("적용 영역 여백");
                for (i, name) in SIDES.into_iter().enumerate() {
                    slider(ui, r, &mut look.area[i], 0.0..=0.9, &format!("{name} %"), 100.0);
                }
            });
            if let Some(held) = changed(&responses) {
                // The LUT is not a slider: take the one in the project now.
                let lut = app.editor.project().clip(id).unwrap().look.lut.clone();
                app.adjust(held, |p| p.set_look_at(id, now, Look { lut, ..look }));
            }
            app.settle(&responses);
            app.apply_button(ui, id, Project::copy_look);
            app.defaults_button(ui, Section::Colour);
        });
    }

    /// A LUT that cannot be read is not put on the clip.
    pub(crate) fn set_lut(&mut self, clip: u32, file: PathBuf) {
        if let Err(e) = Lut::load(&file) {
            return self.fail(format!("LUT 읽기 실패: {e:#}"));
        }
        let file = crate::stored_path(file);
        self.editor.edit(|p| {
            let Some(c) = p.clip(clip) else { return };
            let look = Look {
                lut: Some(file),
                ..Look::clone(&c.look)
            };
            p.set_look(clip, look);
        });
    }

    fn sound_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, number)) = self.linked(TrackKind::Audio) else {
            return;
        };
        let (now, reachable) = self.key_time(id, Keyed::Volume);
        let c = self.editor.project().clip(id).unwrap();
        let still = c.volume;
        let (mut db, mut fade_in, mut fade_out) = (
            decibels(c.volume_at(now - c.start)),
            c.fade_in as f32 / SECOND as f32,
            c.fade_out as f32 / SECOND as f32,
        );
        let longest = c.duration as f32 / SECOND as f32;
        self.section(ui, "소리", &format!("소리 · A{number}"), |app, ui| {
            let loudest = decibels(MAX_CLIP_VOLUME);
            let volume = ui.add_enabled_ui(reachable, |ui| {
                number_slider(ui, "클립 볼륨", &mut db, SILENT_DB..=loudest, 1, " dB").on_hover_text("이 클립만 조절")
            });
            let volume = volume.inner;
            if volume.changed() {
                app.adjust(volume.id, |p| p.set_volume(id, now, level(db)));
            }
            app.settle(&[volume]);
            app.key_controls(ui, id, Keyed::Volume);
            let responses = fades(ui, &mut fade_in, &mut fade_out, longest);
            if let Some(held) = changed(&responses) {
                app.adjust(held, |p| {
                    p.set_sound(id, still, ticks(fade_in), ticks(fade_out));
                });
            }
            app.settle(&responses);
            app.defaults_button(ui, Section::Sound);
        });
    }
}

pub(crate) const SIDES: [&str; 4] = ["왼쪽", "위", "오른쪽", "아래"];

/// The bottom of the volume slider, which stands for silence.
const SILENT_DB: f32 = -60.0;

/// A volume (1.0 as recorded) as the slider shows it.
pub(crate) fn decibels(level: f32) -> f32 {
    (20.0 * level.log10()).max(SILENT_DB)
}

pub(crate) fn level(decibels: f32) -> f32 {
    if decibels <= SILENT_DB {
        0.0
    } else {
        10f32.powf(decibels / 20.0)
    }
}

/// A slider showing `value` times `scale`.
pub(crate) fn slider(
    ui: &mut egui::Ui,
    responses: &mut Vec<egui::Response>,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    name: &str,
    scale: f32,
) {
    let mut shown = *value * scale;
    let range = range.start() * scale..=range.end() * scale;
    let r = number_slider(ui, name, &mut shown, range, 0, "");
    if r.changed() {
        *value = shown / scale;
    }
    responses.push(r);
}

/// The label in a column of its own, so that every control starts on one line.
pub(crate) fn row<R>(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    row_named(ui, name, |ui, _| add(ui))
}

/// `row` for a single control, which `add` gives the name with `labelled_by`: a screen reader says it.
fn row_named<R>(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui, egui::Id) -> R) -> R {
    ui.horizontal(|ui| {
        let column = egui::Layout::left_to_right(egui::Align::Center);
        let label = ui.allocate_ui_with_layout(egui::vec2(104.0, 28.0), column, |ui| {
            ui.set_min_width(104.0);
            ui.label(name).id
        });
        add(ui, label.inner)
    })
    .inner
}

pub(crate) fn labelled(ui: &mut egui::Ui, name: &str, widget: impl egui::Widget) -> egui::Response {
    row_named(ui, name, |ui, label| ui.add(widget).labelled_by(label))
}

/// The room kept beside a slider for its number.
const NUMBER: f32 = 64.0;
/// The room for one with a unit, "-12.0 dB" the longest.
const NUMBER_WITH_UNIT: f32 = 76.0;
/// The shortest slider worth drawing: below it the number alone, dragged or typed.
const SLIDER_LEAST: f32 = 44.0;

/// A named number in `range` with `decimals` places: a slider beside its number where the panel has room for
/// one, the number alone in a narrow panel.
pub(crate) fn number_slider(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
    suffix: &str,
) -> egui::Response {
    row_named(ui, name, |ui, label| {
        let number = if suffix.is_empty() { NUMBER } else { NUMBER_WITH_UNIT };
        let room = ui.available_width() - number - ui.spacing().item_spacing.x;
        if room >= SLIDER_LEAST {
            // Only what is left beside its number, so that it never pushes the panel wider.
            ui.spacing_mut().slider_width = room.min(96.0);
            // By default a slider writes the rounded number back as soon as it is drawn, which reads as a
            // change: a value between two steps (from a keyframe, a preset) would be edited by being looked at.
            let slider = egui::Slider::new(value, range)
                .fixed_decimals(decimals)
                .suffix(suffix)
                .clamping(egui::SliderClamping::Edits);
            ui.add(slider).labelled_by(label)
        } else {
            // A drag across the box covers the range in about 200 points, as a slider's rail would.
            let speed = (range.end() - range.start()) / 200.0;
            let value = egui::DragValue::new(value)
                .range(range)
                .clamp_existing_to_range(false)
                .fixed_decimals(decimals)
                .suffix(suffix)
                .speed(speed);
            ui.add_sized(egui::vec2(number, ui.spacing().interact_size.y), value)
                .labelled_by(label)
        }
    })
}

fn ticks(seconds: f32) -> Time {
    from_seconds(seconds as f64)
}

/// The two fades of a clip, in seconds.
fn fades(ui: &mut egui::Ui, fade_in: &mut f32, fade_out: &mut f32, longest: f32) -> [egui::Response; 2] {
    [
        labelled(ui, "페이드 인", fade(fade_in, longest)),
        labelled(ui, "페이드 아웃", fade(fade_out, longest)),
    ]
}

fn fade(value: &mut f32, longest: f32) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(0.0..=longest.min(30.0))
        .speed(0.05)
        .suffix("초")
}
