//! What a shortcut, a button or a menu item does.
use super::*;
use crate::timeline::Tool;

impl App {
    /// Everything a shortcut or a button can do.
    pub(crate) fn run(&mut self, action: Action) {
        // The timeline is not what is on screen: nothing may edit it unseen.
        // A key says why it does nothing, as the greyed out button does.
        if !self.can(action) {
            if let Some(why) = self.why(action) {
                self.message = why.to_owned();
            }
            return;
        }
        let t = self.head();
        let rate = self.watched().rate;
        let frame = rate.frame_time(1);
        let second = ((rate.num + rate.den / 2) / rate.den) as i64;
        let target = self.target();
        match action {
            Action::PlayPause => self.toggle_play(),
            Action::Forward => self.shuttle(1),
            Action::Backward => self.shuttle(-1),
            Action::Stop => self.pause(),
            Action::StepBack => self.step(-1),
            Action::StepForward => self.step(1),
            Action::SecondBack => self.step(-second),
            Action::SecondForward => self.step(second),
            Action::PreviousCut => self.jump_to_cut(false),
            Action::NextCut => self.jump_to_cut(true),
            Action::PreviousMarker => self.jump_to_marker(false),
            Action::NextMarker => self.jump_to_marker(true),
            Action::Home => self.seek(0),
            Action::End => self.seek(self.watched().duration()),
            Action::Split => self.editor.edit(|p| {
                p.split(t, None);
            }),
            Action::TrimStart => self.trim_at_playhead(Edge::Start),
            Action::TrimEnd => self.trim_at_playhead(Edge::End),
            Action::SelectAtPlayhead => self.select_at_playhead(),
            Action::RippleDelete | Action::Delete if !self.picked_media().is_empty() => {
                self.remove_files(&self.picked_media());
            }
            Action::RippleDelete => self.delete(true),
            Action::Delete => self.delete(false),
            Action::RippleMarks => self.ripple_marks(),
            Action::CloseGap => self.close_gap(t),
            Action::SelectAll => self.select_from(0),
            Action::SelectAfter => self.select_from(t),
            // As in other editors, a cut leaves the gap. Nothing is deleted that was not copied.
            Action::Cut => {
                self.copy();
                self.delete(false);
            }
            Action::Copy => self.copy(),
            Action::Paste => self.paste_at(t),
            Action::Duplicate => self.duplicate(),
            Action::Roll => self.roll_here(),
            Action::SlipBack => self.slip(target, -frame),
            Action::SlipForward => self.slip(target, frame),
            Action::SlideBack => self.slide(target, -frame),
            Action::SlideForward => self.slide(target, frame),
            Action::LayerUp => self.shift_layers(1),
            Action::LayerDown => self.shift_layers(-1),
            Action::AddVideoTrack => self.add_track(TrackKind::Video),
            Action::AddAudioTrack => self.add_track(TrackKind::Audio),
            Action::RemoveEmptyTracks => self.editor.edit(|p| {
                p.remove_empty_tracks();
            }),
            Action::Link => {
                let clips = self.timeline.selected.clone();
                self.editor.edit(|p| {
                    p.link(&clips);
                });
            }
            Action::Unlink => {
                let groups = self.timeline.selected_groups(self.editor.project());
                self.editor.edit(|p| {
                    p.unlink(&groups);
                });
            }
            Action::Marker => self.editor.edit(|p| p.toggle_marker(t)),
            Action::ZoomIn => self.timeline.zoom_to(self.timeline.zoom * 1.25, self.playhead),
            Action::ZoomOut => self.timeline.zoom_to(self.timeline.zoom * 0.8, self.playhead),
            Action::UiLarger => self.view.zoom = (self.view.zoom + 10).min(*layout::UI_ZOOM.end()),
            Action::UiSmaller => self.view.zoom = (self.view.zoom - 10).max(*layout::UI_ZOOM.start()),
            Action::UiReset => self.view.zoom = 100,
            Action::ThemeSystem => self.ctx.set_theme(egui::ThemePreference::System),
            Action::ThemeDark => self.ctx.set_theme(egui::ThemePreference::Dark),
            Action::ThemeLight => self.ctx.set_theme(egui::ThemePreference::Light),
            Action::Loop => self.toggle_loop(),
            Action::Guides => self.view.guides ^= true,
            Action::Snap => self.toggle_snapping(),
            Action::ZoomFit => self.timeline.fit(self.editor.project().duration()),
            Action::Undo => {
                self.pause();
                self.editor.undo();
            }
            Action::Redo => {
                self.pause();
                self.editor.redo();
            }
            Action::ToolSelect => self.timeline.tool = Tool::Select,
            Action::ToolRazor => self.timeline.tool = Tool::Razor,
            Action::ToolHand => self.timeline.tool = Tool::Hand,
            Action::ToolZoom => self.timeline.tool = Tool::Zoom,
            Action::Save => self.save(),
            Action::Import => self.import_dialog(),
            Action::Export => self.open_export(),
            Action::SaveFrame => self.save_frame(),
            Action::AddSubtitle => self.timeline.add_cue(&mut self.editor, t),
            Action::SplitSubtitle => self.editor.edit(|p| {
                p.split_cue(t);
            }),
            Action::MergeSubtitle => {
                if let Some(cue) = self.cue_to_merge() {
                    self.editor.edit(|p| {
                        p.merge_cue(cue);
                    });
                }
            }
            Action::MarkIn => self.mark_in(rate.snap(t)),
            Action::MarkOut => self.mark_out(rate.snap(t)),
            Action::ClearMarks => {
                *self.marks_mut() = (None, None);
                self.restart_loop();
            }
            Action::AddTitle => self.add_title(0),
            Action::AddAdjustment => self.add_adjustment(),
            Action::Nest => self.nest(),
            Action::Unnest => self.unnest(),
            Action::OpenSequence => self.open_sequence(),
            Action::CloseSequence => self.close_sequence(),
            Action::Record => self.toggle_recording(),
            Action::Fullscreen => self.view.fullscreen ^= true,
            Action::Shortcuts => self.shortcuts.window ^= true,
            Action::Palette => self.palette = self.palette.is_none().then(String::new),
            Action::OpenSource => {
                if let Some(media) = target.and_then(|id| self.editor.project().clip(id)).map(|c| c.media) {
                    self.open_source(media);
                }
            }
            Action::InsertSource => self.take_source(true),
            Action::AppendSource => self.take_source(false),
            Action::CloseSource => self.close_source(),
            Action::MakeMulticam => self.make_multicam(),
            Action::Angle1
            | Action::Angle2
            | Action::Angle3
            | Action::Angle4
            | Action::Angle5
            | Action::Angle6
            | Action::Angle7
            | Action::Angle8
            | Action::Angle9
            | Action::WholeAngle1
            | Action::WholeAngle2
            | Action::WholeAngle3
            | Action::WholeAngle4
            | Action::WholeAngle5
            | Action::WholeAngle6
            | Action::WholeAngle7
            | Action::WholeAngle8
            | Action::WholeAngle9 => self.angle(action),
        }
    }

    /// J and L.
    fn shuttle(&mut self, direction: i32) {
        let speed = faster(self.speed(), direction);
        self.pause();
        self.play(speed);
    }

    fn jump_to_cut(&mut self, forward: bool) {
        let cuts = self.watched().clips().flat_map(|c| [c.start, c.end()]);
        let points: Vec<Time> = cuts.chain([0]).collect();
        self.jump(points.into_iter(), forward);
    }

    fn jump_to_marker(&mut self, forward: bool) {
        let points: Vec<Time> = self.watched().markers.iter().map(|m| m.at).collect();
        self.jump(points.into_iter(), forward);
    }

    fn trim_at_playhead(&mut self, side: Edge) {
        let t = self.head();
        let mut from = None;
        self.pause();
        self.editor.edit(|p| from = p.ripple_trim(t, side));
        if let Some(from) = from {
            self.timeline.selected.clear();
            self.seek(from);
        }
    }

    fn slip(&mut self, clip: Option<u32>, by: Time) {
        if let Some(id) = clip {
            self.editor.edit(|p| {
                p.slip(id, by);
            });
        }
    }

    fn slide(&mut self, clip: Option<u32>, by: Time) {
        if let Some(id) = clip {
            self.editor.edit(|p| {
                p.slide(id, by);
            });
        }
    }

    fn shift_layers(&mut self, by: i32) {
        // Each leaves its place before the next one needs it.
        let mut groups = self.picture_groups();
        if by > 0 {
            groups.reverse();
        }
        self.editor.edit(|p| {
            p.shift_track(&groups, by);
        });
    }

    fn add_track(&mut self, kind: TrackKind) {
        self.editor.edit(|p| {
            p.add_track(kind);
        });
    }

    fn toggle_loop(&mut self) {
        self.looping ^= true;
        self.restart();
        let now = if self.looping {
            "구간 반복 켬"
        } else {
            "구간 반복 끔"
        };
        self.message = now.into();
    }

    fn toggle_snapping(&mut self) {
        self.timeline.snapping ^= true;
        let now = if self.timeline.snapping {
            "스냅 켬"
        } else {
            "스냅 끔"
        };
        self.message = now.into();
    }

    /// `t` is on a frame: the playhead lies between frames while playing.
    fn mark_in(&mut self, t: Time) {
        let out = self.marks().1.filter(|&o| o > t);
        *self.marks_mut() = (Some(t), out);
        self.restart_loop();
    }

    fn mark_out(&mut self, t: Time) {
        let start = self.marks().0.filter(|&i| i < t);
        *self.marks_mut() = (start, (t > 0).then_some(t));
        // Marked while playing: that was the end of the round, go to its start.
        if self.looping && self.speed() > 0 && t > 0 {
            *self.head_mut() = start.unwrap_or(0);
        }
        self.restart_loop();
    }

    pub(crate) fn keyboard(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.shortcuts.rebinding {
            // Ctrl+C, X, V and Shift+Delete come as these, without a key: waiting on would never end.
            // With an empty clipboard Ctrl+V sends nothing but the key being let go.
            let clipboard = |e: &egui::Event| match e {
                egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => true,
                egui::Event::Key {
                    key: egui::Key::V,
                    pressed: false,
                    modifiers,
                    ..
                } => modifiers.command,
                _ => false,
            };
            if ctx.input(|i| i.events.iter().any(clipboard)) {
                self.shortcuts.rebinding = None;
                self.message = "복사·잘라내기·붙여넣기 키는 지정할 수 없습니다".to_owned();
                return;
            }
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*modifiers, *key)),
                    _ => None,
                })
            });
            if let Some((modifiers, key)) = pressed {
                ctx.input_mut(|i| i.consume_key(modifiers, key));
                self.shortcuts.rebinding = None;
                if key != egui::Key::Escape {
                    if let Some(lost) = self.shortcuts.map.bind(action, (modifiers, key)) {
                        self.message = format!("단축키 해제: {}", lost.label());
                    }
                    self.save_keys();
                }
            }
            return;
        }
        // egui ends a drag on Escape as if it was let go, which would keep it.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && (self.timeline.give_up_drag() || self.editor.dragging() && ctx.input(|i| i.pointer.any_down()))
        {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            self.editor.cancel_gesture();
            return;
        }
        // Before anything that holds keys back: leaving full screen must always work.
        if self.view.fullscreen && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.view.fullscreen = false;
        }
        // Escape in a text field or an open list is theirs first.
        if !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && self.close_window(ctx)
        {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        // An edit in the middle of a drag would be applied twice by the drag.
        if ctx.egui_wants_keyboard_input() || ctx.input(|i| i.pointer.primary_down()) {
            return;
        }
        // The window system turns Ctrl+C, Ctrl+V, Ctrl+X and (on Windows) Shift+Delete into events of their
        // own: they are those keys again here, with whether the key was held with Shift rather than Ctrl.
        let clipboard = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Copy => Some((egui::Key::C, false)),
                egui::Event::Paste(_) => Some((egui::Key::V, false)),
                egui::Event::Cut if i.modifiers.shift => Some((egui::Key::Delete, true)),
                egui::Event::Cut => Some((egui::Key::X, false)),
                _ => None,
            })
        });
        for (action, (modifiers, key)) in self.shortcuts.map.by_specificity() {
            // The timeline is out of sight in full screen: only watching keys work there.
            if self.view.fullscreen && !chrome::watches(action) {
                continue;
            }
            let held = |shift| {
                if shift {
                    modifiers.shift_only()
                } else {
                    modifiers.command_only()
                }
            };
            // Escape closes an open list before it leaves the source.
            if action == Action::CloseSource && (self.source.is_none() || egui::Popup::is_any_open(ctx)) {
                continue;
            }
            if ctx.input_mut(|i| i.consume_key(modifiers, key))
                || clipboard.is_some_and(|(k, shift)| k == key && held(shift))
            {
                self.run(action);
            }
        }
    }

    pub(crate) fn save_keys(&mut self) {
        if let Err(e) = self.shortcuts.map.save(&self.data) {
            self.fail(format!("단축키 저장 실패: {e}"));
        }
    }

    pub(crate) fn keys_ui(&mut self, ctx: &egui::Context) {
        if self.shortcuts.resetting {
            let lines = ["직접 지정한 키가 모두 처음 상태로 바뀌고 되돌릴 수 없습니다."];
            if let Some(yes) = crate::chrome::ask(ctx, "단축키 초기화", &lines, egui::Button::new("초기화")) {
                self.shortcuts.resetting = false;
                if yes {
                    self.shortcuts.map = Keymap::default();
                    self.save_keys();
                }
            }
        }
        if !self.shortcuts.window {
            self.shortcuts.rebinding = None;
            return;
        }
        let mut open = true;
        crate::chrome::dialog(ctx, "단축키").open(&mut open).show(ctx, |ui| {
            ui.weak("버튼을 누른 뒤 새 키 입력, Esc 취소");
            ui.add(
                egui::TextEdit::singleline(&mut self.shortcuts.search)
                    .hint_text("기능 검색")
                    .desired_width(f32::INFINITY),
            );
            let wanted = self.shortcuts.search.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                egui::Grid::new("keys").striped(true).show(ui, |ui| {
                    for &action in Action::ALL {
                        if !action.label().to_lowercase().contains(&wanted) {
                            continue;
                        }
                        ui.label(action.label());
                        let text = if self.shortcuts.rebinding == Some(action) {
                            "키를 누르세요".to_owned()
                        } else {
                            let names: Vec<String> =
                                self.shortcuts.map.of(action).into_iter().map(keys::shown).collect();
                            if names.is_empty() {
                                "없음".to_owned()
                            } else {
                                names.join(", ")
                            }
                        };
                        if ui.button(text).clicked() {
                            self.shortcuts.rebinding = Some(action);
                        }
                        ui.end_row();
                    }
                });
            });
            let reset = egui::RichText::new("초기화").color(crate::chrome::DANGER.of(ctx));
            self.shortcuts.resetting |= crate::chrome::footer(ui, |ui| ui.button(reset).clicked());
        });
        self.shortcuts.window = open;
    }
}
