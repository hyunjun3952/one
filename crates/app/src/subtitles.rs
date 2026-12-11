//! Subtitles: the text and look of the selected cue, files, speech recognition, and the preview.
use crate::App;
use crate::inspector::finished;
use eframe::egui::{self, Color32, vec2};
use one_core::{Cue, Project, SubtitleStyle, Time, load, srt};
use one_media::{Bitmap, Whisper};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

type Recognised = Result<Vec<Cue>, String>;

/// Speech recognition running in the background.
pub struct Listening {
    /// The timeline that is being listened to.
    heard: Arc<Project>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Recognised>>>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

/// The preview's copy of the subtitle bitmap on the GPU.
#[derive(Default)]
pub struct Overlay {
    renderer: one_media::Subtitles,
    texture: Option<(Arc<Bitmap>, egui::TextureHandle)>,
}

impl App {
    pub fn subtitle_controls(&mut self, ui: &mut egui::Ui) {
        let Some(start) = self.timeline.cue else { return };
        let Some(cue) = self.editor.project.subtitles.iter().find(|c| c.start == start) else {
            return;
        };
        let mut text = cue.text.clone();
        ui.heading("자막");
        let field = ui.add(egui::TextEdit::multiline(&mut text).desired_rows(3));
        if field.changed() {
            self.set_cue_text(start, &text);
        }
        if field.lost_focus() {
            self.editor.finish_gesture();
        }
        if ui.button("자막 지우기").clicked() {
            self.delete_cue();
        }

        ui.separator();
        ui.heading("모양 (모든 자막)");
        let mut style = self.editor.project.style.clone();
        ui.horizontal_wrapped(|ui| {
            for (name, preset) in SubtitleStyle::presets() {
                if ui.button(name).clicked() {
                    let font = std::mem::take(&mut style.font);
                    self.editor.edit(|p| p.style = SubtitleStyle { font, ..preset });
                    style = self.editor.project.style.clone();
                }
            }
        });
        let mut responses = Vec::new();
        {
            let mut slider = |value: &mut f32, range: std::ops::RangeInclusive<f32>, name: &str| {
                let mut shown = *value * 100.0;
                let range = range.start() * 100.0..=range.end() * 100.0;
                let r = ui.add(egui::Slider::new(&mut shown, range).text(name).fixed_decimals(1));
                if r.changed() {
                    *value = shown / 100.0;
                }
                responses.push(r);
            };
            slider(&mut style.size, 0.03..=0.15, "크기 %");
            slider(&mut style.bottom, 0.1..=1.0, "높이 %");
            slider(&mut style.outline, 0.0..=0.15, "외곽선 %");
            slider(&mut style.shadow, 0.0..=0.15, "그림자 %");
            slider(&mut style.background, 0.0..=1.0, "배경 %");
        }
        let mut coloured = false;
        for (value, name) in [(&mut style.color, "글자색"), (&mut style.outline_color, "외곽선색")] {
            ui.horizontal(|ui| {
                coloured |= ui.color_edit_button_srgb(value).changed();
                ui.label(name);
            });
        }
        let held = ui.input(|i| i.pointer.any_down());
        self.pick(coloured.then(|| style.clone()), held);
        if responses.iter().any(|r| r.changed()) {
            let style = style.clamped();
            self.adjust(|p| p.style = style);
        }
        if responses.iter().any(finished) {
            self.editor.finish_gesture();
        }
        ui.horizontal(|ui| {
            if ui.button("글꼴 고르기").clicked()
                && let Some(file) = rfd::FileDialog::new()
                    .add_filter("글꼴", &["ttf", "otf", "ttc"])
                    .pick_file()
            {
                let font = file.to_string_lossy().into_owned();
                self.editor.edit(|p| p.style.font = font);
            }
            let font = &self.editor.project.style.font;
            if !font.is_empty() && !std::path::Path::new(font).is_file() {
                ui.colored_label(Color32::LIGHT_RED, "글꼴 파일이 없어 기본 글꼴로 보입니다");
            }
            if !self.editor.project.style.font.is_empty() && ui.button("기본 글꼴").clicked() {
                self.editor.edit(|p| p.style.font.clear());
            }
        });
        ui.separator();
    }

    /// Only the text: times from files and speech fall between frames and must not move.
    pub(crate) fn set_cue_text(&mut self, start: Time, text: &str) {
        self.adjust(|p| {
            if let Some(c) = p.subtitles.iter_mut().find(|c| c.start == start) {
                c.text = text.to_owned();
            }
        });
    }

    /// The colour picker reports changes but no end of a drag: the step ends when the button is up.
    pub(crate) fn pick(&mut self, style: Option<SubtitleStyle>, held: bool) {
        if let Some(style) = style {
            self.picking = true;
            self.adjust(|p| p.style = style);
        }
        if self.picking && !held {
            self.picking = false;
            self.editor.finish_gesture();
        }
    }

    pub fn delete_cue(&mut self) {
        let Some(start) = self.timeline.cue.take() else { return };
        self.editor.edit(|p| {
            if let Some(i) = p.subtitles.iter().position(|c| c.start == start) {
                p.remove_cue(i);
            }
        });
    }

    pub fn import_subtitles(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("자막", &["srt"]).pick_file() else {
            return;
        };
        self.import_srt(&path);
    }

    pub(crate) fn import_srt(&mut self, path: &std::path::Path) {
        // Files from Korean tools are often not UTF-8.
        let read = std::fs::read(path)
            .map_err(anyhow::Error::from)
            .and_then(|b| String::from_utf8(b).map_err(|_| anyhow::anyhow!("UTF-8 파일이 아닙니다")))
            .and_then(|text| srt::parse(&text));
        match read {
            Ok(cues) => {
                self.message = format!("자막 {}개를 가져왔습니다", cues.len());
                self.timeline.cue = None;
                self.editor.edit(|p| p.set_cues(cues));
            }
            Err(e) => self.fail(format!("자막을 가져올 수 없습니다: {e:#}")),
        }
    }

    pub fn export_subtitles(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("자막", &["srt"])
            .set_file_name("subtitles.srt")
            .save_file()
        {
            self.save_text(&path, &srt::format(&self.editor.project.subtitles));
        }
    }

    /// Writes a text export, never over a media file or a project.
    pub(crate) fn save_text(&mut self, path: &std::path::Path, text: &str) {
        let is_source = self.editor.project.media.iter().any(|m| m.path == path);
        let result = if is_source || load(path).is_ok() {
            Err(std::io::Error::other("원본이나 프로젝트 파일입니다"))
        } else {
            std::fs::write(path, text)
        };
        match result {
            Ok(()) => self.message = format!("저장했습니다: {}", path.display()),
            Err(e) => self.fail(format!("저장하지 못했습니다: {e}")),
        }
    }

    pub fn recognise_speech(&mut self, ctx: &egui::Context) {
        let exe = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned()));
        let roots: Vec<_> = exe.into_iter().chain([self.data.clone()]).collect();
        let Some(whisper) = Whisper::find(&roots) else {
            return self.fail(format!(
                "음성 인식 프로그램이 없습니다. {} 에 whisper-cli와 모델(.bin)을 넣으세요",
                roots.last().unwrap().join("whisper").display()
            ));
        };
        self.start_listening(whisper, ctx);
    }

    pub(crate) fn start_listening(&mut self, whisper: Whisper, ctx: &egui::Context) {
        let job = Listening {
            heard: self.editor.snapshot.clone(),
            cancel: Default::default(),
            result: Default::default(),
        };
        let (cancel, result) = (job.cancel.clone(), job.result.clone());
        let (project, work) = (job.heard.clone(), self.data.join("speech"));
        let (quitting, ctx) = (self.quitting.clone(), ctx.clone());
        // Joined on exit, so that the program is not left running.
        self.decoding.push(std::thread::spawn(move || {
            let cancelled = || cancel.load(Relaxed) || quitting.load(Relaxed);
            let outcome = whisper.transcribe(&project, &work, cancelled);
            *result.lock().unwrap() = Some(outcome.map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        }));
        self.listening = Some(job);
    }

    /// Puts the recognised cues on the timeline, unless its cuts or places changed meanwhile:
    /// then they are kept in a file, because they would be out of sync.
    pub(crate) fn recognised(&mut self, heard: &Project, cues: Vec<Cue>) {
        let timing = |p: &Project| {
            let clips = p.tracks.iter().flat_map(|t| &t.clips);
            clips
                .map(|c| (c.media, c.stream, c.start, c.source_in, c.duration, c.speed))
                .collect::<Vec<_>>()
        };
        if timing(heard) == timing(&self.editor.project) {
            self.message = format!("자막 {}개를 만들었습니다", cues.len());
            self.timeline.cue = None;
            self.editor.edit(|p| p.set_cues(cues));
            return;
        }
        let path = self.data.join("speech.srt");
        let saved = std::fs::create_dir_all(&self.data).and_then(|()| std::fs::write(&path, srt::format(&cues)));
        self.fail(match saved {
            Ok(()) => format!(
                "인식하는 동안 타임라인이 바뀌어 자막을 넣지 않았습니다. {} 에 저장했습니다",
                path.display()
            ),
            Err(e) => format!("인식하는 동안 타임라인이 바뀌었고, 자막을 저장하지 못했습니다: {e}"),
        });
    }

    pub fn listening_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.listening else { return };
        let result = job.result.lock().unwrap().take();
        if let Some(result) = result {
            let heard = job.heard.clone();
            self.listening = None;
            match result {
                Ok(cues) if cues.is_empty() => self.message = "알아들은 말이 없습니다".to_owned(),
                Ok(cues) => self.recognised(&heard, cues),
                Err(e) => self.fail(format!("자동 자막을 만들지 못했습니다: {e}")),
            }
            return;
        }
        let mut cancel = false;
        egui::Window::new("자동 자막")
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("음성을 인식하는 중입니다. 끝나면 지금 자막을 바꿉니다.");
                });
                cancel = ui.button("취소").clicked();
            });
        if cancel {
            self.listening = None;
        }
    }

    /// Draws the cue at the playhead over the preview, from the same bitmap as the export.
    pub fn paint_subtitle(&mut self, ui: &egui::Ui, canvas: egui::Rect) {
        let p = &self.editor.project;
        let size = p.size;
        let Some(cue) = p.subtitle_at(self.playhead) else {
            return;
        };
        let bitmap = match self.overlay.renderer.bitmap(&cue.text, &p.style, size) {
            Ok(Some(b)) => b,
            Ok(None) => return,
            Err(e) => return self.fail(format!("자막을 그릴 수 없습니다: {e:#}")),
        };
        if self
            .overlay
            .texture
            .as_ref()
            .is_none_or(|t| !Arc::ptr_eq(&t.0, &bitmap))
        {
            let image = egui::ColorImage::from_rgba_unmultiplied([bitmap.width, bitmap.height], &bitmap.rgba);
            let texture = ui.ctx().load_texture("subtitle", image, Default::default());
            self.overlay.texture = Some((bitmap.clone(), texture));
        }
        let scale = canvas.width() / size.0 as f32;
        let at = canvas.min + vec2(bitmap.x as f32, bitmap.y as f32) * scale;
        let rect = egui::Rect::from_min_size(at, vec2(bitmap.width as f32, bitmap.height as f32) * scale);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let texture = self.overlay.texture.as_ref().unwrap().1.id();
        ui.painter()
            .with_clip_rect(canvas)
            .image(texture, rect, uv, Color32::WHITE);
    }
}
