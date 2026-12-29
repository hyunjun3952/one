//! The right-click menus.
use super::*;

impl Timeline {
    /// A menu item, with the shortcut and greyed out as the app says.
    fn item(&mut self, ui: &mut egui::Ui, label: &str, what: Pick) {
        let known = self.actions.iter().find(|a| what == Pick::Do(a.0));
        let (keys, enabled) = known.map_or((String::new(), true), |a| (a.1.clone(), a.2));
        let button = egui::Button::new(label).shortcut_text(crate::chrome::keys_beside(ui.ctx(), keys, enabled));
        let response = ui.add_enabled(enabled, button);
        let response = crate::chrome::explain(response, known.and_then(|a| a.3));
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

    pub(super) fn context_menu(&mut self, ui: &mut egui::Ui, editor: &mut Editor) {
        use Action::*;
        const TRACKS: [Action; 3] = [AddVideoTrack, AddAudioTrack, RemoveEmptyTracks];
        match self.menu {
            Menu::Clip => self.clip_menu(ui),
            Menu::Cue => {
                self.actions_items(ui, &[SplitSubtitle, MergeSubtitle]);
                self.item(ui, "자막 삭제", Pick::Do(Delete));
            }
            Menu::Ruler => self.actions_items(ui, &[Marker, MarkIn, MarkOut, ClearMarks, RippleMarks, ZoomFit]),
            Menu::Header(track) => {
                let Some(t) = editor.project().tracks.get(track) else {
                    return ui.close();
                };
                let (muted, solo, locked, sound) = (t.muted, t.solo, t.locked, t.kind == TrackKind::Audio);
                let duck = t.mix.duck > 0.0;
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
                    let toggle = ui.button(if duck { "덕킹 끄기" } else { "덕킹 켜기" });
                    if toggle.on_hover_text(crate::sound::DUCKING_HELP).clicked() {
                        editor.edit(|p| {
                            let mut mix = p.tracks[track].mix;
                            mix.duck = if duck { 0.0 } else { 1.0 };
                            p.set_mix(track, mix);
                        });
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
                if editor.project().gap_at(self.clicked).is_some() {
                    self.item(ui, "이 빈자리 당기기", Pick::CloseGap(self.clicked));
                    ui.separator();
                }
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
        self.item(ui, "잘라내기", Pick::Do(Action::Cut));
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
        self.item(ui, "강조 확대", Pick::Zoom(Zoom::Punch));
        ui.separator();
        self.item(ui, "중첩", Pick::Do(Action::Nest));
        self.item(ui, "중첩 열기", Pick::Do(Action::OpenSequence));
    }
}
