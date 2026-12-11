#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod editor;
mod gpu;
mod playback;
mod timeline;

use editor::Editor;
use eframe::egui::{self, Color32, Key, Modifiers, vec2};
use one_core::{Project, SECOND, Time, TrackKind, load};
use one_media::{Codec, Export, fit};
use playback::{Errors, Player, Preview};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use timeline::{Peaks, Timeline};

/// Results of background work on imported media.
enum Job {
    Thumbnail(u32, egui::ColorImage),
    Peaks(u32, u32, Vec<u8>),
}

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
    preview: Preview,
    /// What the preview was last asked for.
    requested: Option<(u64, i64)>,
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
            data,
            editor,
            timeline: Timeline::default(),
            playhead: 0,
            player: None,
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

    /// Adds files to the media list. The first file of an empty timeline goes straight onto it.
    fn import(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let path = stored_path(path);
            match one_media::probe(&path) {
                Ok(info) => self.editor.edit(|p| {
                    let empty = p.duration() == 0;
                    let id = p.add_media(path, info.duration, info.video, info.audio_streams);
                    if empty {
                        p.append(id);
                    }
                }),
                Err(e) => self.fail(format!("가져올 수 없습니다: {e:#}")),
            }
        }
    }

    /// Thumbnails and waveforms are made in the background, once per file.
    fn analyze(&mut self, ctx: &egui::Context) {
        for m in &self.editor.project.media {
            if !self.analyzed.insert((m.id, m.path.clone())) {
                continue;
            }
            let (m, jobs, ctx, errors) = (m.clone(), self.jobs.0.clone(), ctx.clone(), self.errors.clone());
            std::thread::spawn(move || {
                if !m.path.exists() {
                    *errors.lock().unwrap() = Some(format!("파일이 없습니다: {}", m.path.display()));
                    return;
                }
                if m.video.is_some()
                    && let Ok((w, h, rgb)) = one_media::thumbnail(&m.path)
                {
                    let _ = jobs.send(Job::Thumbnail(
                        m.id,
                        egui::ColorImage::from_rgb([w as usize, h as usize], &rgb),
                    ));
                    ctx.request_repaint();
                }
                for stream in 0..m.audio_streams {
                    if let Ok(peaks) = one_media::peaks(&m.path, stream) {
                        let _ = jobs.send(Job::Peaks(m.id, stream, peaks));
                        ctx.request_repaint();
                    }
                }
            });
        }
        while let Ok(job) = self.jobs.1.try_recv() {
            match job {
                Job::Thumbnail(id, image) => {
                    self.thumbnails
                        .insert(id, ctx.load_texture(format!("thumb{id}"), image, Default::default()));
                }
                Job::Peaks(media, stream, peaks) => {
                    self.peaks.insert((media, stream), peaks);
                }
            }
        }
    }

    fn pause(&mut self) {
        self.player = None;
    }

    fn play(&mut self) {
        if self.editor.project.duration() == 0 {
            return;
        }
        if self.playhead >= self.editor.project.duration() - self.editor.project.rate.frame_time(1) {
            self.playhead = 0;
        }
        self.player = Some(Player::start(
            self.editor.snapshot.clone(),
            self.playhead,
            self.errors.clone(),
        ));
    }

    fn seek(&mut self, t: Time) {
        let playing = self.player.is_some();
        self.pause();
        self.playhead = self.editor.clamp(self.editor.project.rate.snap(t.max(0)));
        if playing {
            self.play();
        }
    }

    fn step(&mut self, frames: i64) {
        let rate = self.editor.project.rate;
        self.pause();
        self.playhead = self
            .editor
            .clamp(rate.frame_time(rate.frame_at(self.playhead) + frames));
    }

    fn selected_group(&self) -> Option<u32> {
        self.timeline
            .selected
            .and_then(|id| self.editor.project.clip(id))
            .map(|c| c.group)
    }

    fn split(&mut self) {
        let t = self.playhead;
        self.editor.edit(|p| {
            p.split(t, None);
        });
    }

    fn delete(&mut self, ripple: bool) {
        let Some(group) = self.selected_group() else { return };
        let start = self.editor.project.group(group).map(|c| c.start).min();
        self.editor.edit(|p| {
            p.delete(group, ripple);
        });
        self.timeline.selected = None;
        if let Some(start) = start.filter(|_| ripple) {
            self.seek(start);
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
        if ctx.egui_wants_keyboard_input() || self.export.is_some() {
            return;
        }
        let key = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        // Shift variants first: a plain shortcut also matches with Shift held.
        if key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || key(Modifiers::COMMAND, Key::Y) {
            self.pause();
            self.editor.redo();
        }
        if key(Modifiers::COMMAND, Key::Z) {
            self.pause();
            self.editor.undo();
        }
        if key(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        if key(Modifiers::NONE, Key::Space) {
            if self.player.is_some() {
                self.pause()
            } else {
                self.play()
            }
        }
        if key(Modifiers::NONE, Key::S) {
            self.split();
        }
        if key(Modifiers::SHIFT, Key::Delete) || key(Modifiers::SHIFT, Key::Backspace) {
            self.delete(false);
        }
        if key(Modifiers::NONE, Key::Delete) || key(Modifiers::NONE, Key::Backspace) {
            self.delete(true);
        }
        let second = (self.editor.project.rate.num / self.editor.project.rate.den) as i64;
        for (k, direction) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1)] {
            if key(Modifiers::SHIFT, k) {
                self.step(direction * second);
            }
            if key(Modifiers::NONE, k) {
                self.step(direction);
            }
        }
        if key(Modifiers::NONE, Key::Home) {
            self.seek(0);
        }
        if key(Modifiers::NONE, Key::End) {
            self.seek(self.editor.project.duration());
        }
        if key(Modifiers::NONE, Key::Equals) || key(Modifiers::NONE, Key::Plus) {
            self.timeline.zoom_by(1.25);
        }
        if key(Modifiers::NONE, Key::Minus) {
            self.timeline.zoom_by(0.8);
        }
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
            if ui.button("실행 취소").on_hover_text("Ctrl+Z").clicked() {
                self.pause();
                self.editor.undo();
            }
            if ui.button("다시 실행").on_hover_text("Ctrl+Y").clicked() {
                self.pause();
                self.editor.redo();
            }
            ui.separator();
            if ui
                .button("자르기")
                .on_hover_text("S: 재생 위치에서 모든 트랙 자르기")
                .clicked()
            {
                self.split();
            }
            let selected = self.selected_group().is_some();
            if ui
                .add_enabled(selected, egui::Button::new("삭제"))
                .on_hover_text("Delete: 지우고 뒤를 당기기, Shift+Delete: 빈자리 남기기")
                .clicked()
            {
                self.delete(true);
            }
        });
    }

    fn media_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("미디어");
        if self.editor.project.media.is_empty() {
            ui.label("영상을 창에 끌어다 놓거나 \"가져오기\"를 누르세요.");
        }
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("이름 검색"));
        let mut add = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for m in self.editor.project.search_media(&self.search) {
                ui.group(|ui| {
                    if let Some(t) = self.thumbnails.get(&m.id) {
                        ui.add(egui::Image::new(t).max_width(160.0));
                    }
                    let seconds = m.duration / SECOND;
                    ui.add(egui::Label::new(m.path.file_name().unwrap_or_default().to_string_lossy()).truncate());
                    ui.horizontal(|ui| {
                        ui.label(format!("{}:{:02}", seconds / 60, seconds % 60));
                        if ui.button("타임라인에 추가").clicked() {
                            add = Some(m.id);
                        }
                    });
                });
            }
        });
        if let Some(id) = add {
            self.editor.edit(|p| {
                p.append(id);
            });
        }
    }

    /// Volume and fades of the selected audio clip.
    fn sound_controls(&mut self, ui: &mut egui::Ui) {
        let Some(group) = self.selected_group() else { return };
        let p = &self.editor.project;
        // The selected clip if it is audio, else the first audio clip linked to it.
        let audio: Vec<u32> = p
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .flat_map(|t| &t.clips)
            .filter(|c| c.group == group)
            .map(|c| c.id)
            .collect();
        let Some(id) = self
            .timeline
            .selected
            .filter(|id| audio.contains(id))
            .or_else(|| audio.first().copied())
        else {
            return;
        };
        let c = p.clip(id).unwrap();
        let number = p
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .position(|t| t.clips.iter().any(|c| c.id == id))
            .unwrap_or(0)
            + 1;
        let (mut percent, mut fade_in, mut fade_out) = (
            c.volume * 100.0,
            c.fade_in as f32 / SECOND as f32,
            c.fade_out as f32 / SECOND as f32,
        );
        let longest = (c.duration as f32 / SECOND as f32).min(30.0);
        ui.separator();
        ui.label(format!("A{number}"));
        let responses = [
            ui.add(
                egui::Slider::new(&mut percent, 0.0..=200.0)
                    .suffix("%")
                    .text("볼륨")
                    .fixed_decimals(0),
            ),
            ui.add(
                egui::DragValue::new(&mut fade_in)
                    .range(0.0..=longest)
                    .speed(0.05)
                    .prefix("페이드 인 ")
                    .suffix("초"),
            ),
            ui.add(
                egui::DragValue::new(&mut fade_out)
                    .range(0.0..=longest)
                    .speed(0.05)
                    .prefix("페이드 아웃 ")
                    .suffix("초"),
            ),
        ];
        if responses.iter().any(|r| r.changed()) {
            self.pause();
            let ticks = |s: f32| (s as f64 * SECOND as f64) as Time;
            self.editor
                .gesture(|p| p.set_sound(id, percent / 100.0, ticks(fade_in), ticks(fade_out)));
        }
        if responses
            .iter()
            .any(|r| r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus()))
        {
            self.editor.finish_gesture();
        }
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
                .on_hover_text("Space")
                .clicked()
            {
                if self.player.is_some() {
                    self.pause()
                } else {
                    self.play()
                }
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
            self.sound_controls(ui);
        });
    }

    fn viewer(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let (w, h) = self.editor.project.size;
        let scale = (area.width() / w as f32).min(area.height() / h as f32);
        let canvas = egui::Rect::from_center_size(area.center(), vec2(w as f32, h as f32) * scale);
        ui.painter().rect_filled(canvas, 0.0, Color32::BLACK);
        if let Some(frame) = self.preview.frame() {
            // Same placement as the export.
            let (x, y, fw, fh) = fit((frame.nv12.width(), frame.nv12.height()), (w, h));
            let inside = egui::Rect::from_min_size(
                canvas.min + vec2(x as f32, y as f32) * scale,
                vec2(fw as f32, fh as f32) * scale,
            );
            gpu::paint(ui.painter(), inside, frame);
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
            if t >= self.editor.project.duration() {
                self.playhead = self.editor.project.duration();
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
        egui::CentralPanel::default().show(ui, |ui| self.viewer(ui));
        self.export_ui(&ctx);

        // Playback holds a copy of the project: an edit made while playing restarts it.
        if revision != self.editor.revision {
            self.playhead = self.editor.clamp(self.playhead);
            if self.player.is_some() {
                self.pause();
                // A drag changes the project on every frame: do not reopen the audio device each time.
                if !self.editor.dragging() {
                    self.play();
                }
            }
        }
        // Ask for the picture one frame ahead while playing, it is on screen by then.
        let rate = self.editor.project.rate;
        let wanted = rate.frame_at(self.playhead) + self.player.is_some() as i64;
        let wanted = wanted.min(rate.frame_at((self.editor.project.duration() - 1).max(0)));
        if self.requested != Some((self.editor.revision, wanted)) {
            self.requested = Some((self.editor.revision, wanted));
            self.preview.request(
                self.editor.snapshot.clone(),
                rate.frame_time(wanted),
                self.player.is_some(),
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
}
