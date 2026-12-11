#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod editor;
mod gpu;
mod inspector;
mod keys;
mod media_panel;
mod playback;
mod timeline;

use editor::Editor;
use eframe::egui::{self, Color32, vec2};
use keys::{Action, Keymap};
use media_panel::Job;
use one_core::{Edge, Project, SECOND, Time, TrackKind, load};
use one_media::{Codec, Export};
use playback::{Errors, Player, Preview, Proxies};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use timeline::{Peaks, Timeline};

struct Running {
    done: Arc<AtomicI64>,
    total: Arc<AtomicI64>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct App {
    data: PathBuf,
    editor: Editor,
    timeline: Timeline,
    playhead: Time,
    player: Option<Player>,
    /// Speed to go back to once a drag that stopped playback ends.
    resume: Option<i32>,
    preview: Preview,
    /// What the preview was last asked for.
    requested: Option<(u64, i64)>,
    keys: Keymap,
    /// The action waiting for its new shortcut.
    rebinding: Option<Action>,
    keys_window: bool,
    proxies: Proxies,
    use_proxies: bool,
    /// Media whose proxy is being made.
    making: std::collections::HashSet<u32>,
    /// Threads that hold video decoders, waited for on exit.
    decoding: Vec<std::thread::JoinHandle<()>>,
    quitting: Arc<AtomicBool>,
    errors: Errors,
    message: String,
    jobs: (Sender<Job>, Receiver<Job>),
    thumbnails: HashMap<u32, egui::TextureHandle>,
    peaks: Peaks,
    search: String,
    /// Media whose thumbnail and waveform were already asked for.
    analyzed: std::collections::HashSet<(u32, PathBuf)>,
    export_window: Option<(Codec, f32)>,
    export: Option<Running>,
}

impl App {
    fn new(ctx: &egui::Context, data: PathBuf) -> Self {
        let (editor, error) = Editor::restore(&data);
        let errors: Errors = Arc::new(Mutex::new(error));
        Self {
            keys: Keymap::load(&data),
            rebinding: None,
            keys_window: false,
            proxies: Default::default(),
            use_proxies: true,
            making: Default::default(),
            decoding: Vec::new(),
            quitting: Default::default(),
            data,
            editor,
            timeline: Timeline::default(),
            playhead: 0,
            player: None,
            resume: None,
            preview: Preview::new(ctx.clone(), errors.clone()),
            requested: None,
            errors,
            message: String::new(),
            jobs: channel(),
            thumbnails: HashMap::new(),
            peaks: Peaks::new(),
            search: String::new(),
            analyzed: Default::default(),
            export_window: None,
            export: None,
        }
    }

    fn fail(&self, message: String) {
        *self.errors.lock().unwrap() = Some(message);
    }

    fn pause(&mut self) {
        self.player = None;
        self.resume = None;
    }

    /// Playback holds a copy of the project: an edit made while playing restarts it.
    fn follow_edits(&mut self, seen: u64) {
        if seen != self.editor.revision {
            self.playhead = self.editor.clamp(self.playhead);
            let speed = self.player.as_ref().map(|p| p.speed).or(self.resume);
            if speed.is_some() {
                self.pause();
                self.resume = speed;
            }
        }
        // A drag changes the project on every frame: do not reopen the audio device each time.
        if !self.editor.dragging()
            && let Some(speed) = self.resume.take()
        {
            self.play(speed);
        }
    }

    fn play(&mut self, speed: i32) {
        let duration = self.editor.project.duration();
        if duration == 0 {
            return;
        }
        if speed > 0 && self.playhead >= duration - self.editor.project.rate.frame_time(1) {
            self.playhead = 0;
        }
        self.player = Some(Player::start(
            self.editor.snapshot.clone(),
            self.playhead,
            speed,
            self.errors.clone(),
        ));
    }

    fn speed(&self) -> i32 {
        self.player.as_ref().map_or(0, |p| p.speed)
    }

    fn toggle_play(&mut self) {
        if self.player.is_some() {
            self.pause()
        } else {
            self.play(1)
        }
    }

    fn seek(&mut self, t: Time) {
        let speed = self.speed();
        self.pause();
        self.playhead = self.editor.clamp(self.editor.project.rate.snap(t.max(0)));
        if speed != 0 {
            self.play(speed);
        }
    }

    fn step(&mut self, frames: i64) {
        let rate = self.editor.project.rate;
        self.pause();
        self.playhead = self
            .editor
            .clamp(rate.frame_time(rate.frame_at(self.playhead) + frames));
    }

    /// The clip clicked or chosen last.
    fn selected_clip(&self) -> Option<u32> {
        let p = &self.editor.project;
        self.timeline
            .selected
            .iter()
            .rev()
            .copied()
            .find(|&id| p.clip(id).is_some())
    }

    fn selected_group(&self) -> Option<u32> {
        self.selected_clip()
            .and_then(|id| self.editor.project.clip(id))
            .map(|c| c.group)
    }

    /// What slip, slide and roll act on: the selection, else the picture under the playhead.
    fn target(&self) -> Option<u32> {
        self.selected_clip()
            .or_else(|| self.editor.project.visible(self.playhead).map(|c| c.id))
    }

    /// Selects the clips under the playhead one after another, top picture first.
    fn select_at_playhead(&mut self) {
        let p = &self.editor.project;
        let video = p.layers(self.playhead).into_iter().rev();
        let audio = p
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .filter_map(|t| t.clip_at(self.playhead));
        let mut groups = Vec::new();
        let under: Vec<(u32, u32)> = video
            .chain(audio)
            .filter(|c| {
                let new = !groups.contains(&c.group);
                groups.push(c.group);
                new
            })
            .map(|c| (c.id, c.group))
            .collect();
        let next = under
            .iter()
            .position(|c| Some(c.1) == self.selected_group())
            .map_or(0, |i| i + 1);
        self.timeline.selected = under.get(next % under.len().max(1)).map(|c| c.0).into_iter().collect();
    }

    fn delete(&mut self, ripple: bool) {
        let p = &self.editor.project;
        let mut groups: Vec<u32> = self
            .timeline
            .selected
            .iter()
            .filter_map(|&id| Some(p.clip(id)?.group))
            .collect();
        groups.sort_unstable();
        groups.dedup();
        // Latest first, so that closing one gap does not move the ones still to go.
        groups.sort_by_key(|&g| std::cmp::Reverse(p.group(g).map(|c| c.start).min()));
        let Some(start) = groups.last().and_then(|&g| p.group(g).map(|c| c.start).min()) else {
            return;
        };
        self.editor.edit(|p| {
            for group in groups {
                p.delete(group, ripple);
            }
        });
        self.timeline.selected.clear();
        if ripple {
            self.seek(start);
        }
    }

    /// The nearest point before or after the playhead.
    fn jump(&mut self, points: impl Iterator<Item = Time>, forward: bool) {
        let here = self.playhead;
        let found = if forward {
            points.filter(|&t| t > here).min()
        } else {
            points.filter(|&t| t < here).max()
        };
        if let Some(t) = found {
            self.seek(t);
        }
    }

    /// Moves the cut of the target clip that is nearest to the playhead onto it.
    fn roll_here(&mut self) {
        let t = self.playhead;
        let Some(clip) = self.target().and_then(|id| self.editor.project.clip(id)) else {
            return;
        };
        let (id, start, end) = (clip.id, clip.start, clip.end());
        let edge = if (t - start).abs() <= (t - end).abs() {
            Edge::Start
        } else {
            Edge::End
        };
        self.editor.edit(|p| {
            p.roll(id, edge, t);
        });
    }

    /// Everything a shortcut or a button can do.
    fn run(&mut self, action: Action) {
        let t = self.playhead;
        let rate = self.editor.project.rate;
        let frame = rate.frame_time(1);
        let second = ((rate.num + rate.den / 2) / rate.den) as i64;
        let (group, target) = (self.selected_group(), self.target());
        let cuts = || self.editor.project.clips().flat_map(|c| [c.start, c.end()]);
        match action {
            Action::PlayPause => self.toggle_play(),
            Action::Forward | Action::Backward => {
                let speed = faster(self.speed(), if action == Action::Forward { 1 } else { -1 });
                if self.player.is_some() {
                    self.pause();
                }
                self.play(speed);
            }
            Action::Stop => self.pause(),
            Action::StepBack => self.step(-1),
            Action::StepForward => self.step(1),
            Action::SecondBack => self.step(-second),
            Action::SecondForward => self.step(second),
            Action::PreviousCut | Action::NextCut => {
                let points: Vec<Time> = cuts().chain([0]).collect();
                self.jump(points.into_iter(), action == Action::NextCut);
            }
            Action::PreviousMarker | Action::NextMarker => {
                let points = self.editor.project.markers.clone();
                self.jump(points.into_iter(), action == Action::NextMarker);
            }
            Action::Home => self.seek(0),
            Action::End => self.seek(self.editor.project.duration()),
            Action::Split => self.editor.edit(|p| {
                p.split(t, None);
            }),
            Action::TrimStart | Action::TrimEnd => {
                let side = if action == Action::TrimStart {
                    Edge::Start
                } else {
                    Edge::End
                };
                let mut from = None;
                self.pause();
                self.editor.edit(|p| from = p.ripple_trim(t, side));
                if let Some(from) = from {
                    self.timeline.selected.clear();
                    self.seek(from);
                }
            }
            Action::SelectAtPlayhead => self.select_at_playhead(),
            Action::RippleDelete => self.delete(true),
            Action::Delete => self.delete(false),
            Action::Roll => self.roll_here(),
            Action::SlipBack | Action::SlipForward => {
                let by = if action == Action::SlipBack { -frame } else { frame };
                if let Some(id) = target {
                    self.editor.edit(|p| {
                        p.slip(id, by);
                    });
                }
            }
            Action::SlideBack | Action::SlideForward => {
                let by = if action == Action::SlideBack { -frame } else { frame };
                if let Some(id) = target {
                    self.editor.edit(|p| {
                        p.slide(id, by);
                    });
                }
            }
            Action::LayerUp | Action::LayerDown => {
                let by = if action == Action::LayerUp { 1 } else { -1 };
                if let Some(group) = group {
                    self.editor.edit(|p| {
                        p.shift_track(group, by);
                    });
                }
            }
            Action::Link => {
                let clips = self.timeline.selected.clone();
                self.editor.edit(|p| {
                    p.link(&clips);
                });
            }
            Action::Unlink => {
                if let Some(group) = group {
                    self.editor.edit(|p| {
                        p.unlink(group);
                    });
                }
            }
            Action::Marker => self.editor.edit(|p| p.toggle_marker(t)),
            Action::ZoomIn => self.timeline.zoom_by(1.25),
            Action::ZoomOut => self.timeline.zoom_by(0.8),
            Action::Undo => {
                self.pause();
                self.editor.undo();
            }
            Action::Redo => {
                self.pause();
                self.editor.redo();
            }
            Action::Save => self.save(),
            Action::SaveFrame => self.save_frame(),
        }
    }

    fn save_frame(&mut self) {
        let duration = self.editor.project.duration();
        if duration == 0 {
            return;
        }
        self.pause();
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("frame.png")
            .save_file()
        else {
            return;
        };
        let t = self.playhead.min(duration - 1);
        match one_media::still(&self.editor.project, t, &path) {
            Ok(()) => self.message = format!("저장했습니다: {}", path.display()),
            Err(e) => self.fail(format!("저장하지 못했습니다: {e:#}")),
        }
    }

    fn replace(&mut self, editor: Editor) {
        self.pause();
        // The old project is saved before it is let go.
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            return self.fail(format!("저장하지 못해 프로젝트를 바꾸지 않았습니다: {e:#}"));
        }
        self.editor = editor;
        self.timeline = Timeline::default();
        self.playhead = 0;
        self.requested = None;
        self.thumbnails.clear();
        self.peaks.clear();
        self.analyzed.clear();
        self.proxies = Default::default();
        self.making.clear();
    }

    fn project_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new().add_filter("one 프로젝트", &["json"])
    }

    fn new_project(&mut self) {
        if let Some(path) = self.project_dialog().set_file_name("새 프로젝트.one.json").save_file() {
            self.new_project_at(path);
        }
    }

    fn new_project_at(&mut self, path: PathBuf) {
        // Replace first: it saves the old project, and the new one must be written (and remembered) last.
        self.replace(Editor::new(Project::default(), path));
        self.save();
    }

    fn open_project(&mut self) {
        let Some(path) = self.project_dialog().pick_file() else {
            return;
        };
        match load(&path) {
            Ok(p) => {
                self.replace(Editor::new(p, path));
                if let Err(e) = self.editor.save_now(&self.data) {
                    self.fail(format!("{e:#}"));
                }
            }
            Err(e) => self.fail(format!("열 수 없습니다: {e:#}")),
        }
    }

    fn save_as(&mut self) {
        if let Some(path) = self.project_dialog().set_file_name("project.one.json").save_file() {
            self.editor.path = path;
            self.save();
        }
    }

    fn save(&mut self) {
        match self.editor.save_now(&self.data) {
            Ok(()) => self.message = format!("저장했습니다: {}", self.editor.path.display()),
            Err(e) => self.fail(format!("저장하지 못했습니다: {e:#}")),
        }
    }

    fn start_export(&mut self, codec: Codec, mbps: f32, path: PathBuf, ctx: &egui::Context) {
        self.pause();
        let project = self.editor.snapshot.clone();
        let (done, total, cancel) = (
            Arc::new(AtomicI64::new(0)),
            Arc::new(AtomicI64::new(1)),
            Arc::new(AtomicBool::new(false)),
        );
        let result = Arc::new(Mutex::new(None));
        let (d, t, c, r, ctx) = (done.clone(), total.clone(), cancel.clone(), result.clone(), ctx.clone());
        let thread = std::thread::spawn(move || {
            let settings = Export {
                path: path.clone(),
                codec,
                bit_rate: (mbps * 1e6) as usize,
            };
            let outcome = one_media::export(&project, &settings, |n, all| {
                d.store(n, Relaxed);
                t.store(all, Relaxed);
                ctx.request_repaint();
                !c.load(Relaxed)
            });
            *r.lock().unwrap() = Some(outcome.map(|()| path).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
        self.export = Some(Running {
            done,
            total,
            cancel,
            result,
            thread: Some(thread),
        });
    }

    fn export_ui(&mut self, ctx: &egui::Context) {
        let finished = self
            .export
            .as_ref()
            .and_then(|r| Some((r.result.lock().unwrap().take()?, r.cancel.load(Relaxed))));
        if let Some((result, cancelled)) = finished {
            match result {
                Ok(path) => self.message = format!("내보냈습니다: {}", path.display()),
                Err(e) if cancelled => self.message = format!("내보내기를 취소했습니다 ({e})"),
                Err(e) => self.fail(format!("내보내지 못했습니다: {e}")),
            }
            self.export = None;
            self.export_window = None;
            return;
        }
        let Some((mut codec, mut mbps)) = self.export_window else {
            return;
        };
        let mut open = true;
        let mut start = false;
        egui::Window::new("내보내기")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                if let Some(running) = &self.export {
                    let (done, total) = (running.done.load(Relaxed), running.total.load(Relaxed));
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                            .show_percentage()
                            .desired_width(320.0),
                    );
                    if ui.button("취소").clicked() {
                        running.cancel.store(true, Relaxed);
                    }
                    return;
                }
                let p = &self.editor.project;
                ui.label(format!(
                    "{}x{}, {:.2}fps, MP4 (AAC 320kbps)",
                    p.size.0,
                    p.size.1,
                    p.rate.num as f64 / p.rate.den as f64
                ));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut codec, Codec::H264, "H.264");
                    ui.radio_value(&mut codec, Codec::Hevc, "HEVC");
                });
                ui.add(
                    egui::Slider::new(&mut mbps, 4.0..=80.0)
                        .suffix(" Mbps")
                        .text("비트레이트"),
                );
                start = ui.button("저장 위치 고르고 시작").clicked();
            });
        // Closing the window does not stop a running export.
        self.export_window = (open || self.export.is_some()).then_some((codec, mbps));
        if start
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("MP4", &["mp4"])
                .set_file_name("video.mp4")
                .save_file()
        {
            self.start_export(codec, mbps, path, ctx);
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.rebinding {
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
                self.rebinding = None;
                if key != egui::Key::Escape {
                    self.keys.bind(action, (modifiers, key));
                    self.save_keys();
                }
            }
            return;
        }
        // An edit in the middle of a drag would be applied twice by the drag.
        if ctx.egui_wants_keyboard_input() || self.export.is_some() || ctx.input(|i| i.pointer.primary_down()) {
            return;
        }
        for (action, (modifiers, key)) in self.keys.by_specificity() {
            if ctx.input_mut(|i| i.consume_key(modifiers, key)) {
                self.run(action);
            }
        }
    }

    fn save_keys(&mut self) {
        if let Err(e) = self.keys.save(&self.data) {
            self.fail(format!("단축키를 저장하지 못했습니다: {e}"));
        }
    }

    fn keys_ui(&mut self, ctx: &egui::Context) {
        if !self.keys_window {
            self.rebinding = None;
            return;
        }
        let mut open = true;
        egui::Window::new("단축키")
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.weak("버튼을 누른 뒤 새 키를 누르세요. Esc는 취소.");
                if ui.button("처음 값으로").clicked() {
                    self.keys = Keymap::default();
                    self.save_keys();
                }
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    egui::Grid::new("keys").striped(true).show(ui, |ui| {
                        for &action in Action::ALL {
                            ui.label(action.label());
                            let text = if self.rebinding == Some(action) {
                                "키를 누르세요".to_owned()
                            } else {
                                let names: Vec<String> = self.keys.of(action).into_iter().map(keys::name).collect();
                                if names.is_empty() {
                                    "없음".to_owned()
                                } else {
                                    names.join(", ")
                                }
                            };
                            if ui.button(text).clicked() {
                                self.rebinding = Some(action);
                            }
                            ui.end_row();
                        }
                    });
                });
            });
        self.keys_window = open;
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("새 프로젝트").clicked() {
                self.new_project();
            }
            if ui.button("열기").clicked() {
                self.open_project();
            }
            if ui.button("다른 이름으로 저장").clicked() {
                self.save_as();
            }
            ui.separator();
            if ui.button("가져오기").clicked()
                && let Some(files) = rfd::FileDialog::new().pick_files()
            {
                self.import(files);
            }
            if ui
                .add_enabled(self.editor.project.duration() > 0, egui::Button::new("내보내기"))
                .clicked()
                && self.export_window.is_none()
            {
                let usual = Export::youtube(&self.editor.project, PathBuf::new());
                self.export_window = Some((usual.codec, usual.bit_rate as f32 / 1e6));
            }
            ui.separator();
            let selected = self.selected_group().is_some();
            for (text, action, enabled) in [
                ("실행 취소", Action::Undo, true),
                ("다시 실행", Action::Redo, true),
                ("자르기", Action::Split, true),
                ("삭제", Action::RippleDelete, selected),
                ("묶기", Action::Link, self.timeline.selected.len() > 1),
                ("풀기", Action::Unlink, selected),
                ("위 트랙", Action::LayerUp, selected),
                ("아래 트랙", Action::LayerDown, selected),
                ("마커", Action::Marker, true),
                ("장면 저장", Action::SaveFrame, self.editor.project.duration() > 0),
            ] {
                let keys: Vec<String> = self.keys.of(action).into_iter().map(keys::name).collect();
                let hint = format!("{} ({})", action.label(), keys.join(", "));
                if ui
                    .add_enabled(enabled, egui::Button::new(text))
                    .on_hover_text(hint)
                    .clicked()
                {
                    self.run(action);
                }
            }
            ui.separator();
            if ui
                .checkbox(&mut self.use_proxies, "프록시 보기")
                .on_hover_text("만들어 둔 프록시로 미리보기. 내보내기는 항상 원본.")
                .changed()
            {
                self.refresh_proxies();
            }
            if ui.button("단축키").clicked() {
                self.keys_window ^= true;
            }
        });
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("처음").clicked() {
                self.seek(0);
            }
            if ui
                .button(if self.player.is_some() {
                    "일시정지"
                } else {
                    "재생"
                })
                .on_hover_text("Space, J, K, L")
                .clicked()
            {
                self.toggle_play();
            }
            let rate = self.editor.project.rate;
            let code = |t: Time| {
                let seconds = t / SECOND;
                format!(
                    "{:02}:{:02}:{:02}.{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60,
                    rate.frame_at(t % SECOND)
                )
            };
            ui.monospace(format!(
                "{} / {}",
                code(self.playhead),
                code(self.editor.project.duration())
            ));
            if !matches!(self.speed(), 0 | 1) {
                ui.monospace(format!("{}x", self.speed()));
            }
        });
    }

    fn viewer(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let (w, h) = self.editor.project.size;
        let scale = (area.width() / w as f32).min(area.height() / h as f32);
        let canvas = egui::Rect::from_center_size(area.center(), vec2(w as f32, h as f32) * scale);
        ui.painter().rect_filled(canvas, 0.0, Color32::BLACK);
        let layers = self.preview.layers();
        if !layers.is_empty() {
            gpu::paint(ui.painter(), canvas, (w, h), layers);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        if !dropped.is_empty() {
            self.import(dropped);
        }
        self.keyboard(&ctx);
        self.analyze(&ctx);

        let revision = self.editor.revision;
        if let Some(player) = &self.player {
            let t = player.now();
            if t >= self.editor.project.duration() || t <= 0 && player.speed < 0 {
                self.playhead = self.editor.clamp(t);
                self.pause();
            } else {
                self.playhead = t;
                ctx.request_repaint();
            }
        }

        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show(ui, |ui| {
            let error = self.errors.lock().unwrap().clone();
            ui.horizontal(|ui| match error {
                Some(e) => {
                    if ui.button("닫기").clicked() {
                        *self.errors.lock().unwrap() = None;
                    }
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
                None => {
                    ui.weak(&self.message);
                }
            });
        });
        egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size(220.0)
            .show(ui, |ui| {
                let before = self.playhead;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .scroll_source(egui::containers::scroll_area::ScrollSource::SCROLL_BAR)
                    .show(ui, |ui| {
                        self.timeline.show(
                            ui,
                            &mut self.editor,
                            &self.peaks,
                            &mut self.playhead,
                            self.player.is_some(),
                        );
                    });
                // The user dragged the playhead.
                if self.playhead != before {
                    self.pause();
                }
            });
        egui::Panel::bottom("transport").show(ui, |ui| self.transport(ui));
        egui::Panel::left("media")
            .default_size(190.0)
            .show(ui, |ui| self.media_list(ui));
        if self.selected_group().is_some() {
            egui::Panel::right("inspector")
                .default_size(220.0)
                .show(ui, |ui| self.inspector(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| self.viewer(ui));
        self.keys_ui(&ctx);
        self.export_ui(&ctx);

        self.follow_edits(revision);
        // Ask for the picture one frame ahead while playing, it is on screen by then.
        let rate = self.editor.project.rate;
        let wanted = rate.frame_at(self.playhead) + self.speed().signum() as i64;
        let wanted = wanted.clamp(0, rate.frame_at((self.editor.project.duration() - 1).max(0)));
        if self.requested != Some((self.editor.revision, wanted)) {
            self.requested = Some((self.editor.revision, wanted));
            self.preview.request(
                self.editor.snapshot.clone(),
                self.proxies.clone(),
                rate.frame_time(wanted),
                self.speed() > 0,
            );
        }

        if let Err(e) = self.editor.autosave(&self.data) {
            self.fail(format!("자동 저장 실패: {e:#}"));
        }
        if self.editor.pending_save() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }

    fn on_exit(&mut self) {
        self.quitting.store(true, Relaxed);
        for thread in self.decoding.drain(..) {
            let _ = thread.join();
        }
        if let Some(mut running) = self.export.take() {
            // Let the export remove its partial file.
            running.cancel.store(true, Relaxed);
            if let Some(thread) = running.thread.take() {
                let _ = thread.join();
            }
        }
        self.editor.finish_gesture();
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            eprintln!("save: {e:#}");
        }
    }
}

/// J and L: start at normal speed, then double up to four times. The other key turns around.
fn faster(speed: i32, direction: i32) -> i32 {
    if speed.signum() == direction {
        (speed * 2).clamp(-4, 4)
    } else {
        direction
    }
}

/// The path kept in the project for an imported file.
fn stored_path(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

fn data_dir() -> PathBuf {
    let var = |k| std::env::var_os(k).map(PathBuf::from);
    var("ONE_DATA_DIR")
        .or_else(|| var("APPDATA").map(|d| d.join("one")))
        .or_else(|| var("XDG_DATA_HOME").map(|d| d.join("one")))
        .or_else(|| var("HOME").map(|d| d.join(".local/share/one")))
        .unwrap_or_else(|| PathBuf::from("one-data"))
}

fn korean_font(ctx: &egui::Context) {
    let candidates = [
        "C:/Windows/Fonts/malgun.ttf",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    ];
    let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(Path::new(p)).ok()) else {
        eprintln!("no Korean font found");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("ko".into(), egui::FontData::from_owned(bytes).into());
    for family in fonts.families.values_mut() {
        family.push("ko".into());
    }
    ctx.set_fonts(fonts);
}

fn main() -> anyhow::Result<()> {
    one_media::init()?;
    let mut files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // --shot FILE saves the window as a picture after a few seconds and quits (for checking the UI).
    let mut shot = None;
    if let Some(i) = files.iter().position(|a| a == "--shot") {
        let mut rest = files.split_off(i);
        shot = (rest.len() > 1).then(|| rest.remove(1));
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_title(concat!("one ", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    };
    eframe::run_native(
        "one",
        options,
        Box::new(move |cc| {
            korean_font(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            let rs = cc.wgpu_render_state.as_ref().ok_or("wgpu renderer required")?;
            rs.renderer
                .write()
                .callback_resources
                .insert(gpu::Nv12::new(&rs.device, rs.target_format));
            let mut app = App::new(&cc.egui_ctx, data_dir());
            app.import(files);
            if let Some(file) = shot {
                let ctx = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    let inner = ctx.clone();
                    ctx.request_screenshot(move |image| {
                        let mut ppm = format!("P6 {} {} 255\n", image.width(), image.height()).into_bytes();
                        ppm.extend(image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]));
                        let _ = std::fs::write(&file, ppm);
                        inner.send_viewport_cmd(egui::ViewportCommand::Close);
                    });
                    // An idle window does not redraw, and the picture arrives only with a redraw.
                    loop {
                        ctx.request_repaint();
                        std::thread::sleep(Duration::from_millis(50));
                    }
                });
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `canonicalize` rewrites the path (on Windows into a `\\\\?\\` form FFmpeg may refuse).
    #[cfg(unix)]
    #[test]
    fn an_import_keeps_the_path_the_user_picked() {
        let dir = std::env::temp_dir().join(format!("one-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("real.mp4"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("real.mp4"), dir.join("picked.mp4")).unwrap();
        assert_eq!(stored_path(dir.join("picked.mp4")), dir.join("picked.mp4"));
        assert!(stored_path("relative.mp4".into()).is_absolute());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_project_is_the_one_opened_next_time() {
        let data = std::env::temp_dir().join(format!("one-new-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data.clone());
        // An edit that autosave has not written yet.
        app.editor.edit(|p| {
            p.add_media("a.mp4".into(), SECOND, None, 1);
        });
        app.new_project_at(data.join("second.one.json"));
        let (next, _) = Editor::restore(&data);
        assert_eq!(next.path, data.join("second.one.json"));
        assert_eq!(
            load(&data.join("project.one.json")).unwrap().media.len(),
            1,
            "the old work is saved"
        );
        std::fs::remove_dir_all(data).unwrap();
    }

    fn app(name: &str) -> App {
        let data = std::env::temp_dir().join(format!("one-{name}-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        app.editor.edit(|p| {
            let id = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
            p.append(id);
        });
        app
    }

    #[test]
    fn a_cut_edit_needs_only_the_keyboard() {
        let mut app = app("keys");
        app.playhead = 4 * SECOND;
        app.run(Action::Split);
        app.playhead = 7 * SECOND;
        app.run(Action::TrimStart);
        assert_eq!((app.playhead, app.editor.project.duration()), (4 * SECOND, 7 * SECOND));
        app.run(Action::PreviousCut);
        assert_eq!(app.playhead, 0);
        app.run(Action::SelectAtPlayhead);
        app.run(Action::RippleDelete);
        assert_eq!(app.editor.project.duration(), 3 * SECOND);
        app.run(Action::Marker);
        assert_eq!(app.editor.project.markers.len(), 1);
    }

    #[test]
    fn jkl_changes_speed_in_steps() {
        assert_eq!(faster(0, 1), 1);
        assert_eq!(faster(1, 1), 2);
        assert_eq!(faster(4, 1), 4);
        assert_eq!(faster(4, -1), -1);
        assert_eq!(faster(-1, -1), -2);
    }

    #[test]
    fn shortcuts_wait_while_the_mouse_is_held() {
        let mut app = app("held");
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![
                egui::Event::PointerButton {
                    pos: egui::pos2(5.0, 5.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Key {
                    key: egui::Key::M,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
        output.textures_delta.clear();
        assert!(app.editor.project.markers.is_empty());
    }

    #[test]
    fn playback_resumes_after_a_drag() {
        let mut app = app("resume");
        app.play(1);
        let before = app.editor.revision;
        app.editor.gesture(|p| p.toggle_marker(SECOND));
        app.follow_edits(before);
        assert_eq!(app.speed(), 0, "no sound device churn during the drag");
        app.editor.finish_gesture();
        app.follow_edits(app.editor.revision);
        assert_eq!(app.speed(), 1);
    }

    #[test]
    fn a_second_is_thirty_frames_at_ntsc_rate() {
        let mut app = app("ntsc");
        app.editor.edit(|p| p.rate = one_core::Rate { num: 30000, den: 1001 });
        app.run(Action::SecondForward);
        assert_eq!(app.editor.project.rate.frame_at(app.playhead), 30);
    }
}
