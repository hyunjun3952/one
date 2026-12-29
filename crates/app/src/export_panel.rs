//! The export window, the queue of exports, and chapter text.
use crate::App;
use crate::inspector::{rate_name, row, size_name};
use crate::job::caught;
use crate::sync::Locked;
use eframe::egui;
use one_core::{Project, Time};
use one_media::{Codec, Export, ProresProfile, YOUTUBE_LOUDNESS};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Running {
    pub path: PathBuf,
    pub done: Arc<AtomicI64>,
    pub total: Arc<AtomicI64>,
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Finished>>>,
    pub thread: Option<std::thread::JoinHandle<()>>,
    /// The sound is measured first, in the first sixth of the steps and far faster than the rest.
    pub levelled: bool,
    /// When the pictures began, and the steps done by then: what the time left is worked out from.
    pub pace: Option<(Instant, i64)>,
}

impl Running {
    /// The time left, once enough is done to tell.
    pub(crate) fn left(&self, now: Instant) -> Option<Duration> {
        let (since, from) = self.pace?;
        let (done, total) = (self.done.load(Relaxed), self.total.load(Relaxed));
        let spent = now.duration_since(since);
        (done > from && spent >= Duration::from_secs(5))
            .then(|| spent.mul_f64((total - done).max(0) as f64 / (done - from) as f64))
    }

    fn keep_pace(&mut self, now: Instant) {
        let (done, total) = (self.done.load(Relaxed), self.total.load(Relaxed));
        // Another encoder starts over.
        self.pace = self.pace.filter(|p| p.1 <= done);
        if self.pace.is_none() && done > 0 && (!self.levelled || done >= total / 6) {
            self.pace = Some((now, done));
        }
    }
}

/// The bit rates that can be asked for.
pub const MBPS: std::ops::RangeInclusive<f32> = 4.0..=80.0;

#[derive(Clone, Copy, PartialEq)]
pub struct Form {
    codec: Codec,
    prores: ProresProfile,
    mbps: f32,
    level: bool,
    transparent: bool,
    pub(crate) marked_only: bool,
}

impl Form {
    /// The stretch of the timeline that the file will hold.
    fn range(self, project: &Project, marks: crate::timeline::Marks) -> (Time, Time) {
        ranged(project, if self.marked_only { marks } else { (None, None) })
    }
}

/// One export waiting its turn, with the timeline as it was when it was added.
pub struct Queued {
    pub(crate) project: Arc<Project>,
    pub(crate) settings: Export,
}

pub type Queue = VecDeque<Queued>;

/// The stretch between the marks, or all of it.
pub fn ranged(project: &Project, (from, to): (Option<Time>, Option<Time>)) -> (Time, Time) {
    let end = project.duration();
    // On frames, so picture and sound start together: marks set during playback fall between them.
    let to = to.map_or(end, |t| project.rate.snap(t)).min(end);
    (from.map_or(0, |t| project.rate.snap(t)).min(to), to)
}

fn format_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "H.264 · MP4, MKV, MOV",
        Codec::Hevc => "HEVC · MP4, MKV, MOV",
        Codec::ProRes => "ProRes 422 · MOV",
        Codec::Vp9 => "VP9 · WebM, 느림",
        Codec::Gif => "GIF · 640px, 15fps, 소리 없음",
        Codec::Mp3 => "MP3 · 소리만",
        Codec::Wav => "WAV · 소리만",
    }
}

fn profile_name(profile: ProresProfile) -> &'static str {
    match profile {
        ProresProfile::Hq => "HQ · 최고 화질",
        ProresProfile::Lt => "LT · 작은 파일, 1.3배 빠름",
        ProresProfile::Proxy => "Proxy · 가장 작음, 2.5배 빠름",
    }
}

fn encoder_note(codec: Codec, encoder: Option<&str>) -> Option<&'static str> {
    match (codec, encoder) {
        (Codec::ProRes, Some(name)) if name != "prores_ks_vulkan" => {
            Some("GPU 인코더(Vulkan) 사용 불가. CPU 인코딩은 느릴 수 있으며, 품질을 낮추면 빨라집니다")
        }
        (Codec::H264, Some(name)) if one_media::on_processor(name) => {
            Some("GPU 인코더 사용 불가. CPU 인코딩은 느릴 수 있습니다")
        }
        (Codec::Hevc, None) => Some("이 GPU는 HEVC를 지원하지 않으니 H.264를 선택하세요"),
        _ => None,
    }
}

fn can_export(codec: Codec, encoder: Option<&str>) -> bool {
    !codec.has_picture() || encoder.is_some()
}

/// The note and whether the export can start, from what is known of the encoder (`one_media::encoder_known`).
/// While it is still being found nothing is said and the export may start: the export tries the encoders itself.
fn encoder_state(codec: Codec, known: Option<Option<&str>>) -> (Option<&'static str>, bool) {
    match known {
        Some(encoder) => (encoder_note(codec, encoder), can_export(codec, encoder)),
        None => (None, true),
    }
}

/// How an export ended: the file and the encoder note, or what went wrong.
pub type Finished = Result<(PathBuf, Option<String>), String>;

/// What the status line says of a finished export: where it is, and the encoder that was passed over, if one was.
fn exported_message(path: &Path, note: Option<&str>) -> String {
    let done = format!("{}{}", crate::chrome::EXPORTED, path.display());
    match note {
        Some(why) => format!("{done} (CPU로 인코딩, GPU 인코더 실패: {why})"),
        None => done,
    }
}

/// One filter for each extension the format can go in. A name typed without one gets the usual.
fn save_dialog(dialog: rfd::FileDialog, project: &str, codec: Codec) -> Option<PathBuf> {
    let extensions = codec.extensions();
    let mut dialog = dialog.set_file_name(format!("{project}.{}", extensions[0]));
    for extension in extensions {
        dialog = dialog.add_filter(extension.to_uppercase(), &[extension]);
    }
    Some(named(dialog.save_file()?, codec))
}

/// The chosen path with an extension of the format. "v1.2" is a name, not a format, and a file that the
/// dialog did not ask about is not overwritten.
fn named(path: PathBuf, codec: Codec) -> PathBuf {
    let extensions = codec.extensions();
    let given = path.extension().and_then(|e| e.to_str());
    if given.is_some_and(|g| extensions.iter().any(|e| e.eq_ignore_ascii_case(g))) {
        return path;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut full = path.with_file_name(format!("{name}.{}", extensions[0]));
    let mut n = 2;
    while full.exists() {
        full = path.with_file_name(format!("{name} ({n}).{}", extensions[0]));
        n += 1;
    }
    full
}

impl App {
    pub fn open_export(&mut self) {
        if self.exporting.window.is_some() {
            return;
        }
        self.exporting.queued = None;
        self.leave_sequences();
        let usual = Export::youtube(self.editor.project(), PathBuf::new());
        self.exporting.window = Some(Form {
            codec: self.exporting.codec,
            prores: usual.prores,
            mbps: self.exporting.mbps.unwrap_or(usual.bit_rate as f32 / 1e6),
            level: usual.loudness.is_some(),
            transparent: usual.transparent,
            marked_only: self.timeline.marks != (None, None),
        });
    }

    /// The window with a format already chosen, to take a picture of.
    pub(crate) fn open_export_as(&mut self, codec: Codec) {
        self.open_export();
        if let Some(form) = &mut self.exporting.window {
            form.codec = codec;
        }
    }

    /// What is exported: the whole project and its marks, also while a sequence in it is open.
    fn exported(&self) -> (Arc<Project>, crate::timeline::Marks) {
        let marks = self.returns.first().map_or(self.timeline.marks, |r| r.2);
        if self.editor.nested() {
            (Arc::new(self.editor.root()), marks)
        } else {
            (self.editor.snapshot().clone(), marks)
        }
    }

    pub(crate) fn queue_export(&mut self, form: Form, path: PathBuf) {
        // Now, and not when its turn comes: by then something else may be playing or a take running.
        self.pause();
        // The whole timeline goes along, so that transitions and fades at the marks look as they do here.
        let (project, marks) = self.exported();
        let range = form.marked_only.then(|| form.range(&project, marks));
        let settings = Export {
            path,
            range,
            codec: form.codec,
            prores: form.prores,
            bit_rate: (form.mbps * 1e6) as usize,
            loudness: form.level.then_some(YOUTUBE_LOUDNESS),
            transparent: form.transparent,
        };
        let running = self.exporting.running.iter().map(|r| &r.path);
        let mut taken = running.chain(self.exporting.queue.iter().map(|q| &q.settings.path));
        if taken.any(|p| one_core::same_path(p, &settings.path)) {
            return self.fail("같은 파일로 내보내는 작업이 이미 있습니다".to_owned());
        }
        // What fits the size of the picture is worked out for each project: only another choice is remembered.
        let usual = Export::youtube(&project, PathBuf::new()).bit_rate;
        if form.codec.has_bit_rate() {
            self.exporting.mbps = (settings.bit_rate != usual).then_some(form.mbps);
        }
        self.exporting.codec = form.codec;
        self.exporting.queued = Some(form);
        self.exporting.queue.push_back(Queued { project, settings });
    }

    /// Tries the H.264, HEVC and ProRes encoders behind the window, about 0.4 s each, so that the export window never
    /// waits for them. The thread opens a GPU encoder, so it is joined on exit with the decoders.
    pub(crate) fn find_encoders(&mut self) {
        let ctx = self.ctx.clone();
        self.workers.keep(std::thread::spawn(move || {
            // Makes a Vulkan device, so it belongs on this thread rather than the window's.
            one_media::note_hardware();
            for codec in [Codec::H264, Codec::Hevc, Codec::ProRes] {
                one_media::encoder_for(codec);
            }
            ctx.request_repaint();
        }));
    }

    fn start_next(&mut self, ctx: &egui::Context) {
        if self.exporting.running.is_some() {
            return;
        }
        let Some(Queued { project, settings }) = self.exporting.queue.pop_front() else {
            return;
        };
        let (done, total, cancel) = (
            Arc::new(AtomicI64::new(0)),
            Arc::new(AtomicI64::new(1)),
            Arc::new(AtomicBool::new(false)),
        );
        let result = Arc::new(Mutex::new(None));
        let (path, levelled) = (settings.path.clone(), settings.loudness.is_some());
        let (d, t, c, r, ctx) = (done.clone(), total.clone(), cancel.clone(), result.clone(), ctx.clone());
        let thread = std::thread::spawn(move || {
            let outcome = caught(|| {
                one_media::export(&project, &settings, |n, all| {
                    d.store(n, Relaxed);
                    t.store(all, Relaxed);
                    ctx.request_repaint();
                    !c.load(Relaxed)
                })
                .map(|note| (settings.path.clone(), note))
                .map_err(|e| format!("{e:#}"))
            })
            .flatten();
            *r.locked() = Some(outcome);
            ctx.request_repaint();
        });
        self.exporting.running = Some(Running {
            path,
            done,
            total,
            cancel,
            result,
            thread: Some(thread),
            levelled,
            pace: None,
        });
    }

    fn collect_finished(&mut self) {
        let finished = self
            .exporting
            .running
            .as_ref()
            .and_then(|r| Some((r.result.locked().take()?, r.cancel.load(Relaxed))));
        if let Some((result, cancelled)) = finished {
            let failed = result.is_err() && !cancelled;
            if failed || self.exporting.queue.is_empty() && !cancelled {
                self.call_back();
            }
            match result {
                Ok((path, note)) => {
                    self.message = exported_message(&path, note.as_deref());
                    self.exporting.finished = Some(path);
                }
                Err(_) if cancelled => self.message = "내보내기 취소".to_owned(),
                Err(e) => self.fail(format!("내보내기 실패: {e}")),
            }
            self.exporting.running = None;
            // Not while the next export is being set up in it.
            let done_with = self.exporting.window == self.exporting.queued && self.asking.is_none();
            if self.exporting.queue.is_empty() && !failed && done_with {
                self.exporting.window = None;
            }
        }
    }

    /// Shows the folder of the last export in the file manager.
    pub(crate) fn open_exported_folder(&self) {
        let Some(folder) = self.exporting.finished.as_deref().and_then(Path::parent) else {
            return;
        };
        #[cfg(windows)]
        let spawned = {
            use std::os::windows::process::CommandExt;
            // Quoted by hand: `explorer` also splits at a comma, and `arg` only quotes around spaces.
            let quoted = format!("\"{}\"", folder.display());
            // By its whole path: by name alone it is first looked for beside this program.
            let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default());
            std::process::Command::new(windows.join("explorer.exe"))
                .raw_arg(quoted)
                .spawn()
        };
        #[cfg(not(windows))]
        let spawned = std::process::Command::new("xdg-open").arg(folder).spawn();
        if let Err(e) = spawned {
            self.fail(format!("폴더 열기 실패: {e}"));
        }
    }

    /// The whole timeline for another editor.
    pub(crate) fn export_otio(&mut self) {
        let name = crate::bundle::stem(&self.editor.path);
        let file = format!("{name}.otio");
        let text = self.exported().0.otio(&name);
        self.ask_file(
            move |dialog| {
                let dialog = dialog.add_filter("OpenTimelineIO", &["otio"]);
                dialog.set_file_name(file).save_file()
            },
            move |app, path| app.save_text(&path, &text),
        );
    }

    fn save_chapters(&mut self, text: String) {
        let name = format!("{}-챕터.txt", crate::bundle::stem(&self.editor.path));
        self.ask_file(
            move |dialog| dialog.add_filter("텍스트", &["txt"]).set_file_name(name).save_file(),
            move |app, path| app.save_text(&path, &text),
        );
    }

    /// Takes in a finished export and starts the next one.
    pub(crate) fn export_tick(&mut self, ctx: &egui::Context) {
        if let Some(running) = &mut self.exporting.running {
            running.keep_pace(Instant::now());
        }
        self.collect_finished();
        self.start_next(ctx);
    }

    pub fn export_ui(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.exporting.window else {
            return;
        };
        let mut open = true;
        let (mut start, mut chapters, mut copy, mut clear) = (false, false, false, false);
        let mut remove = None;
        // The window stays open while a sequence is opened and closed.
        let (project, marks) = self.exported();
        crate::chrome::dialog(ctx, "내보내기").open(&mut open).show(ctx, |ui| {
            let (label, startable, why) = crate::chrome::dialog_body(ui, |ui| {
                if let Some(running) = &self.exporting.running {
                    let (done, total) = (running.done.load(Relaxed), running.total.load(Relaxed));
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                            .show_percentage()
                            .desired_width(320.0),
                    );
                    if ui.button("취소").clicked() {
                        running.cancel.store(true, Relaxed);
                    }
                    ui.separator();
                }
                if !self.exporting.queue.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(format!("대기 {}개", self.exporting.queue.len()));
                        clear = ui.button("대기열 비우기").clicked();
                    });
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        for (index, job) in self.exporting.queue.iter().enumerate() {
                            let path = &job.settings.path;
                            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("대기 취소").clicked() {
                                    remove = Some(index);
                                }
                                ui.label(name).on_hover_text(path.display().to_string());
                                ui.weak(format_name(job.settings.codec));
                            });
                        }
                    });
                    ui.separator();
                }
                let p = &project;
                ui.label(format!("{}, {}", size_name(p.size), rate_name(p.rate)));
                row(ui, "형식", |ui| {
                    egui::ComboBox::from_id_salt("format")
                        .selected_text(format_name(form.codec))
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            for codec in Codec::ALL {
                                ui.selectable_value(&mut form.codec, codec, format_name(codec));
                            }
                        });
                });
                if form.codec == Codec::ProRes && !form.transparent {
                    row(ui, "품질", |ui| {
                        egui::ComboBox::from_id_salt("prores")
                            .selected_text(profile_name(form.prores))
                            .width(260.0)
                            .show_ui(ui, |ui| {
                                for profile in ProresProfile::ALL {
                                    ui.selectable_value(&mut form.prores, profile, profile_name(profile));
                                }
                            });
                    });
                }
                if matches!(form.codec, Codec::ProRes | Codec::Gif) {
                    let clear = crate::chrome::check(ui, &mut form.transparent, "투명 배경");
                    clear.on_hover_text("클립이 없는 곳을 비워 둔다. ProRes는 4444로 저장한다");
                }
                // Asked without waiting: the trial encodes run on a thread of their own (`App::find_encoders`).
                let (note, startable) = encoder_state(form.codec, one_media::encoder_known(form.codec));
                if let Some(note) = note {
                    ui.weak(note);
                }
                if form.codec.has_bit_rate() {
                    let slider = egui::Slider::new(&mut form.mbps, MBPS).suffix(" Mbps");
                    crate::inspector::labelled(ui, "비트레이트", slider);
                }
                if form.codec.has_sound() {
                    crate::chrome::check(ui, &mut form.level, "유튜브 음량(-14 LUFS)에 맞추기");
                }
                if marks == (None, None) {
                    form.marked_only = false;
                    ui.weak("구간 내보내기: 타임라인에서 I, O로 표시");
                } else {
                    crate::chrome::check(ui, &mut form.marked_only, "표시한 구간만");
                }
                let label = if self.exporting.running.is_some() {
                    "대기열에 추가"
                } else {
                    "저장 위치 선택"
                };
                if !project.markers.is_empty()
                    && let Some(problem) = project.chapter_problem(form.range(&project, marks))
                {
                    ui.weak(problem);
                }
                let (from, to) = form.range(&project, marks);
                let empty = (from >= to).then_some(if form.marked_only {
                    "타임라인 안에 구간을 표시하세요"
                } else {
                    "타임라인에 영상을 추가하세요"
                });
                (label, startable && empty.is_none(), empty.or(note))
            });
            crate::chrome::footer(ui, |ui| {
                start = ui
                    .add_enabled(startable, crate::chrome::primary(label))
                    .on_disabled_hover_text(why.unwrap_or("인코더를 확인하는 중입니다"))
                    .clicked();
                let marked = !project.markers.is_empty();
                chapters = ui
                    .add_enabled(marked, egui::Button::new("챕터 텍스트 저장"))
                    .on_hover_text("마커로 만든 유튜브 목차")
                    .on_disabled_hover_text("마커를 추가하세요")
                    .clicked();
                copy = ui
                    .add_enabled(marked, egui::Button::new("챕터 복사"))
                    .on_hover_text("유튜브 목차를 클립보드에 복사")
                    .on_disabled_hover_text("마커를 추가하세요")
                    .clicked();
            });
        });
        // Closing the window does not stop a running export.
        self.exporting.window = open.then_some(form);
        if clear {
            self.exporting.queue.clear();
        } else if let Some(index) = remove {
            self.exporting.queue.remove(index);
        }
        if chapters {
            self.save_chapters(project.chapters(form.range(&project, marks)));
        }
        if copy {
            ctx.copy_text(project.chapters(form.range(&project, marks)));
            self.message = "챕터 복사됨".to_owned();
        }
        if start {
            let name = crate::bundle::stem(&self.editor.path);
            self.ask_file(
                move |dialog| save_dialog(dialog, &name, form.codec),
                move |app, path| app.queue_export(form, path),
            );
        }
    }
}

#[cfg(test)]
#[path = "tests/export_panel.rs"]
mod tests;
