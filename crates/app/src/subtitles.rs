//! Subtitles: the text and look of the selected cue, files, speech recognition, and the preview.
use crate::App;
use crate::inspector::finished;
use crate::job::Job;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, vec2};
use one_core::{Cue, Project, SubtitleStyle, Time, load, srt};
use one_media::{Bitmap, Whisper};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// What a recognition result depends on: where every clip sits and what part of its file it plays.
fn timing(p: &Project) -> Vec<(u32, u32, Time, Time, Time, i32)> {
    let clips = p.tracks.iter().flat_map(|t| &t.clips);
    clips
        .map(|c| (c.media, c.stream, c.start, c.source_in, c.duration, c.speed))
        .collect()
}

/// What speech recognition was asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Purpose {
    /// Make subtitles.
    Subtitles,
    /// Find the hesitations and cut them.
    Fillers,
    /// Show every word, to pick what to cut.
    Script,
}

type Recognised = Result<Vec<Cue>, String>;

/// Speech recognition running in the background.
pub struct Listening {
    /// The timeline that is being listened to.
    heard: Arc<Project>,
    work: Job<Recognised>,
    purpose: Purpose,
}

/// The speech recognition program and model being downloaded.
pub struct Fetching {
    /// What is being fetched, bytes so far, bytes in all.
    progress: Arc<Mutex<(String, u64, Option<u64>)>>,
    work: Job<Result<(), String>>,
    /// What to do once it is there.
    /// None once the project it was asked for is gone.
    pub(crate) then: Option<Purpose>,
}

/// The words of the speech, to read and cut out: the timeline they were heard on, and which are marked.
pub struct Script {
    heard: Arc<Project>,
    words: Vec<Cue>,
    marked: Vec<bool>,
}

/// The preview's copy of the subtitle bitmap on the GPU.
#[derive(Default)]
pub struct Overlay {
    renderer: one_media::Subtitles,
    texture: Option<(Arc<Bitmap>, egui::TextureHandle)>,
}

/// The downloaded fonts with Korean letters, under their Korean names. Other files go by their own name.
const KOREAN: &[(&str, &str)] = &[
    ("Pretendard-Regular", "프리텐다드"),
    ("Pretendard-SemiBold", "프리텐다드 SemiBold"),
    ("Pretendard-Bold", "프리텐다드 Bold"),
    ("Pretendard-ExtraBold", "프리텐다드 ExtraBold"),
    ("SUIT-Bold", "수트 Bold"),
    ("GmarketSansMedium", "G마켓 산스"),
    ("GmarketSansBold", "G마켓 산스 Bold"),
    ("Paperlogy-7Bold", "페이퍼로지 Bold"),
    ("Paperlogy-9Black", "페이퍼로지 Black"),
    ("SCDreamMedium", "에스코어 드림"),
    ("SCDreamExtraBold", "에스코어 드림 ExtraBold"),
    ("NanumSquareNeoEB", "나눔스퀘어 네오"),
    ("NanumGothicBold", "나눔고딕 Bold"),
    ("NanumMyeongjoBold", "나눔명조 Bold"),
    ("MaruBuri-Bold", "마루 부리"),
    ("RIDIBatang", "리디바탕"),
    ("NanumPen", "나눔손글씨 펜"),
    ("Cafe24Ssurround", "카페24 써라운드"),
    ("Cafe24SsurroundAir", "카페24 써라운드 에어"),
    ("BMJUA", "배민 주아"),
    ("BMDOHYEON", "배민 도현"),
    ("BMHANNAPro", "배민 한나 Pro"),
    ("BMEULJIRO", "배민 을지로"),
    ("BMKIRANGHAERANG", "배민 기랑해랑"),
    ("Jalnan", "여기어때 잘난체"),
    ("TmonMonsori", "티몬 몬소리"),
    ("AggroB", "어그로체"),
    ("CookieRun-Bold", "쿠키런"),
    ("Maplestory-Bold", "메이플스토리"),
    ("DungGeunMo", "둥근모 (도트)"),
    ("TheJamsilBold", "더잠실"),
    ("LINESeedKR-Bold", "라인 시드"),
    ("NEXONLv2Gothic-Bold", "넥슨 Lv.2 고딕"),
    ("KCC-Ganpan", "KCC 간판체"),
    ("GyeonggiTitle-Bold", "경기 제목"),
    ("BlackHanSans-Regular", "검은고딕"),
    ("Gugi-Regular", "구기"),
    ("SongMyung-Regular", "송명"),
    ("EastSeaDokdo-Regular", "동해 독도"),
    ("Gaegu-Bold", "개구"),
    ("SingleDay-Regular", "싱글데이"),
    ("YeonSung-Regular", "연성"),
    ("PoorStory-Regular", "서툰 이야기"),
    ("GowunDodum-Regular", "고운돋움"),
];

/// The downloaded fonts without Korean letters.
const LATIN: &[(&str, &str)] = &[
    ("Anton-Regular", "Anton"),
    ("BebasNeue-Regular", "Bebas Neue"),
    ("Poppins-Bold", "Poppins"),
    ("ArchivoBlack-Regular", "Archivo Black"),
    ("AlfaSlabOne-Regular", "Alfa Slab One"),
    ("AbrilFatface-Regular", "Abril Fatface"),
    ("Bangers-Regular", "Bangers"),
    ("Lobster-Regular", "Lobster"),
    ("Pacifico-Regular", "Pacifico"),
    ("PermanentMarker-Regular", "Permanent Marker"),
    ("PressStart2P-Regular", "Press Start 2P (도트)"),
    ("Creepster-Regular", "Creepster"),
];

fn latin_only(font: &str) -> bool {
    let stem = font.rsplit_once('.').map_or(font, |f| f.0);
    LATIN.iter().any(|n| n.0 == stem)
}

fn font_label(font: &str) -> String {
    let file = font.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |f| f.0);
    match KOREAN.iter().chain(LATIN).find(|n| n.0 == stem) {
        Some(n) => n.1.to_owned(),
        None if stem.is_empty() => "기본 글꼴".to_owned(),
        None => stem.to_owned(),
    }
}

/// What `chrome::footer` with one button takes under the content.
fn footer_height(ui: &egui::Ui) -> f32 {
    4.0 + 6.0 + ui.spacing().interact_size.y + 3.0 * ui.spacing().item_spacing.y
}

/// What would replace the subtitles.
pub(crate) enum Replace {
    Import(std::path::PathBuf),
    Recognise,
}

/// The egui family that draws with a project's font.
fn face(font: &str) -> egui::FontFamily {
    egui::FontFamily::Name(font.into())
}

/// Gives each font its family, from the next frame on. A file that is no font gets the UI's faces,
/// so that it is not read again every frame.
fn load_faces(ctx: &egui::Context, fonts: &[String]) {
    let new: Vec<&String> = ctx.fonts(|f| {
        let families = &f.definitions().families;
        fonts.iter().filter(|n| !families.contains_key(&face(n))).collect()
    });
    if new.is_empty() {
        return;
    }
    let mut definitions = ctx.fonts(|f| f.definitions().clone());
    let fallback = definitions.families[&egui::FontFamily::Proportional].clone();
    for font in new {
        let mut faces = fallback.clone();
        if let Some(bytes) = one_media::font_bytes(font) {
            let key = format!("face:{font}");
            let data = egui::FontData::from_owned(bytes);
            definitions.font_data.insert(key.clone(), data.into());
            faces.insert(0, key);
        }
        definitions.families.insert(face(font), faces);
    }
    ctx.set_fonts(definitions);
    ctx.request_repaint();
}

/// A font's name, written in that font once it is loaded.
fn face_label(ui: &egui::Ui, font: &str) -> egui::RichText {
    let text = egui::RichText::new(font_label(font)).size(15.0);
    let family = face(font);
    match ui.ctx().fonts(|f| f.definitions().families.contains_key(&family)) {
        true => text.family(family),
        false => text,
    }
}

/// The list of fonts, with a way to any other file. Returns the new choice.
pub(crate) fn font_picker(ui: &mut egui::Ui, salt: &str, font: &str) -> Option<String> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.label("글꼴");
        load_faces(ui.ctx(), &[font.to_owned()]);
        egui::ComboBox::from_id_salt(salt)
            .selected_text(face_label(ui, font))
            .width(180.0)
            .height(320.0)
            .show_ui(ui, |ui| {
                let mut names: Vec<String> = std::iter::once(String::new()).chain(one_media::fonts()).collect();
                load_faces(ui.ctx(), &names);
                // Korean ones first: the list is long.
                names.sort_by_key(|n| latin_only(n));
                let mut heading = true;
                for name in names {
                    if heading && latin_only(&name) {
                        heading = false;
                        ui.separator();
                        ui.weak("영문 (한글은 기본 글꼴)");
                    }
                    if ui.selectable_label(name == font, face_label(ui, &name)).clicked() {
                        chosen = Some(name);
                    }
                }
            });
        if ui.button("파일…").on_hover_text("다른 글꼴 파일 고르기").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("글꼴", &["ttf", "otf", "ttc"])
                .pick_file()
        {
            chosen = Some(file.to_string_lossy().into_owned());
        }
    });
    if !font.is_empty() && one_media::font_file(font).is_none() {
        ui.colored_label(Color32::LIGHT_RED, "글꼴 파일이 없어 기본 글꼴로 보입니다");
    }
    chosen.filter(|c| c != font)
}

impl App {
    pub fn subtitle_controls(&mut self, ui: &mut egui::Ui) {
        let Some(start) = self.timeline.cue else { return };
        let Some(cue) = self.editor.project.subtitles.iter().find(|c| c.start == start) else {
            return;
        };
        let text = cue.text.clone();
        // Folded away, there would be no box to type in.
        if self.timeline.type_cue {
            self.view.closed.retain(|c| c != "자막");
        }
        self.section(ui, "자막", "자막", |app, ui| {
            let mut text = text;
            let mut edit = egui::TextEdit::multiline(&mut text).desired_rows(3).show(ui);
            let field = edit.response.response;
            // Asked for after the field is drawn: the key that added the cue is not typed into it.
            if std::mem::take(&mut app.timeline.type_cue) {
                field.request_focus();
                let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
                edit.state.cursor.set_char_range(Some(all));
                edit.state.store(ui.ctx(), field.id);
            }
            if field.changed() {
                app.set_cue_text(start, &text);
            }
            if field.lost_focus() {
                app.editor.finish_gesture();
            }
            if ui.button("자막 지우기").clicked() {
                app.delete_cue();
            }
        });
        self.section(ui, "자막 모양", "모양 (모든 자막)", |app, ui| {
            app.style_presets(ui);
            let mut style = app.editor.project.style.clone();
            ui.horizontal_wrapped(|ui| {
                for (name, preset) in SubtitleStyle::presets() {
                    if ui.button(name).clicked() {
                        let font = std::mem::take(&mut style.font);
                        app.editor.edit(|p| p.style = SubtitleStyle { font, ..preset });
                        style = app.editor.project.style.clone();
                    }
                }
            });
            if let Some(font) = font_picker(ui, "subtitle font", &app.editor.project.style.font) {
                app.editor.edit(|p| p.style.font = font);
                style = app.editor.project.style.clone();
            }
            let mut responses = Vec::new();
            for (value, range, name) in [
                (&mut style.size, 0.03..=0.15, "크기 %"),
                (&mut style.bottom, 0.1..=1.0, "높이 %"),
                (&mut style.outline, 0.0..=0.15, "외곽선 %"),
                (&mut style.shadow, 0.0..=0.15, "그림자 %"),
                (&mut style.background, 0.0..=1.0, "배경 %"),
            ] {
                crate::inspector::slider(ui, &mut responses, value, range, name, 100.0);
            }
            let mut coloured = false;
            for (value, name) in [(&mut style.color, "글자색"), (&mut style.outline_color, "외곽선색")] {
                ui.horizontal(|ui| {
                    coloured |= ui.color_edit_button_srgb(value).changed();
                    ui.label(name);
                });
            }
            ui.horizontal(|ui| {
                let mut on = style.highlight.is_some();
                let toggled = ui
                    .checkbox(&mut on, "말하는 단어 강조")
                    .on_hover_text("말하는 순서에 맞춰 단어 색을 바꿉니다. 글자 수로 시간을 나눠 추정합니다")
                    .changed();
                if toggled {
                    let highlight = on.then_some([255, 225, 60]);
                    app.editor.edit(|p| p.style.highlight = highlight);
                    style.highlight = highlight;
                }
                if let Some(colour) = &mut style.highlight {
                    coloured |= ui.color_edit_button_srgb(colour).changed();
                }
            });
            let held = ui.input(|i| i.pointer.any_down());
            app.pick(coloured.then(|| style.clone()), held);
            if responses.iter().any(|r| r.changed()) {
                let style = style.clamped();
                app.adjust(|p| p.style = style);
            }
            if responses.iter().any(finished) {
                app.editor.finish_gesture();
            }
        });
    }

    /// Only the text: times from files and speech fall between frames and must not move.
    pub(crate) fn set_cue_text(&mut self, start: Time, text: &str) {
        self.adjust(|p| {
            if let Some(c) = p.subtitles.iter_mut().find(|c| c.start == start && c.text != text) {
                // The heard word times were of the old words.
                (c.text, c.words) = (text.to_owned(), Vec::new());
            }
        });
    }

    /// The colour picker reports changes but no end of a drag: the step ends when the button is up.
    pub(crate) fn pick(&mut self, style: Option<SubtitleStyle>, held: bool) {
        if let Some(style) = style {
            self.view.picking = true;
            self.adjust(|p| p.style = style);
        }
        if self.view.picking && !held {
            self.view.picking = false;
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
        self.request_subtitles(Replace::Import(path), &self.ctx.clone());
    }

    /// Brings new subtitles, asking first when there are some that would go.
    pub(crate) fn request_subtitles(&mut self, what: Replace, ctx: &egui::Context) {
        if self.editor.project.subtitles.is_empty() {
            self.bring_subtitles(what, ctx);
        } else {
            self.speech.ask_replace = Some(what);
        }
    }

    fn bring_subtitles(&mut self, what: Replace, ctx: &egui::Context) {
        match what {
            Replace::Import(path) => self.import_srt(&path),
            Replace::Recognise => self.listen(ctx, Purpose::Subtitles),
        }
    }

    pub fn ask_replace_ui(&mut self, ctx: &egui::Context) {
        if self.speech.ask_replace.is_none() {
            return;
        }
        let mut answer = None;
        crate::chrome::dialog(ctx, "자막 바꾸기").show(ctx, |ui| {
            ui.label("지금 있는 자막은 손본 것까지 모두 새 자막으로 바뀝니다.");
            ui.label("바꾼 뒤에도 실행 취소로 되돌릴 수 있습니다.");
            crate::chrome::footer(ui, |ui| {
                if ui.add(crate::chrome::primary("바꾸기")).clicked() {
                    answer = Some(true);
                }
                if ui.button("취소").clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer
            && let Some(what) = self.speech.ask_replace.take()
            && yes
        {
            self.bring_subtitles(what, ctx);
        }
    }

    fn read_srt(path: &std::path::Path) -> anyhow::Result<Vec<Cue>> {
        let bytes = std::fs::read(path)?;
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            // Korean Windows tools write CP949, or UTF-16 with a mark at the start.
            Err(e) => {
                let (text, _, broken) = encoding_rs::EUC_KR.decode(e.as_bytes());
                anyhow::ensure!(
                    !broken,
                    "글자 인코딩을 알 수 없습니다 (UTF-8, UTF-16, CP949를 읽습니다)"
                );
                text.into_owned()
            }
        };
        srt::parse(&text)
    }

    pub(crate) fn import_srt(&mut self, path: &std::path::Path) {
        match Self::read_srt(path) {
            Ok(cues) => {
                self.message = format!("자막 {}개를 가져왔습니다", cues.len());
                self.timeline.cue = None;
                self.editor.edit(|p| p.set_cues(cues));
            }
            Err(e) => self.fail(format!("자막을 가져올 수 없습니다: {e:#}")),
        }
    }

    pub fn import_translation(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("자막", &["srt"]).pick_file() else {
            return;
        };
        self.add_translation_from(&path);
    }

    pub(crate) fn add_translation_from(&mut self, path: &std::path::Path) {
        let lines = match Self::read_srt(path) {
            Ok(lines) => lines,
            Err(e) => return self.fail(format!("번역을 가져올 수 없습니다: {e:#}")),
        };
        // Checked on a copy first, so a wrong count leaves no undo step.
        if let Err(e) = self.editor.project.clone().add_translation(&lines) {
            return self.fail(format!("번역을 붙일 수 없습니다: {e:#}"));
        }
        self.editor.edit(|p| {
            let _ = p.add_translation(&lines);
        });
        self.message = "번역을 자막 아래 줄에 붙였습니다".into();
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

    /// The speech recognition program. When it is missing, asks to download it and then does `request`.
    fn find_whisper(&mut self, request: Purpose) -> Option<Whisper> {
        let exe = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned()));
        let roots: Vec<_> = exe.into_iter().chain([self.data.clone()]).collect();
        let found = Whisper::find(&roots);
        if found.is_none() {
            match &mut self.speech.fetching {
                // Already coming: only what follows changes.
                Some(job) => job.then = Some(request),
                None => self.speech.ask_fetch = Some(request),
            }
        }
        found
    }

    fn listen(&mut self, ctx: &egui::Context, request: Purpose) {
        if let Some(whisper) = self.find_whisper(request) {
            self.start_listening(whisper, ctx, request);
        }
    }

    pub fn recognise_speech(&mut self, ctx: &egui::Context) {
        self.request_subtitles(Replace::Recognise, ctx);
    }

    /// Finds the "음" and "어" of the speech, to cut them out.
    pub fn find_fillers(&mut self, ctx: &egui::Context) {
        self.listen(ctx, Purpose::Fillers);
    }

    /// Listens for every word, then shows them to pick the ones to cut.
    pub fn open_script(&mut self, ctx: &egui::Context) {
        self.listen(ctx, Purpose::Script);
    }

    pub fn script_ui(&mut self, ctx: &egui::Context) {
        let Some(script) = &mut self.speech.script else { return };
        let (mut open, mut seek, mut cut) = (true, None, false);
        crate::chrome::dialog(ctx, "대본으로 편집")
            .resizable(true)
            .open(&mut open)
            .default_size([420.0, 320.0])
            .show(ctx, |ui| {
                ui.label("단어를 누르면 그 자리로 가고, 지울 단어는 Ctrl+클릭으로 표시합니다.");
                egui::ScrollArea::vertical()
                    // Room for the footer: its gap and line, the button and the spacing between them.
                    .max_height((ui.available_height() - footer_height(ui)).max(0.0))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (i, w) in script.words.iter().enumerate() {
                                let text = egui::RichText::new(w.text.trim());
                                let text = if script.marked[i] {
                                    text.strikethrough().color(Color32::LIGHT_RED)
                                } else {
                                    text
                                };
                                let r = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
                                if r.clicked() {
                                    if ui.input(|i| i.modifiers.command) {
                                        script.marked[i] = !script.marked[i];
                                    } else {
                                        seek = Some(w.start);
                                    }
                                }
                            }
                        });
                    });
                let count = script.marked.iter().filter(|&&m| m).count();
                cut = crate::chrome::footer(ui, |ui| {
                    let text = format!("표시한 {count}개 자르기");
                    let button = crate::chrome::primary(&text);
                    ui.add_enabled(count > 0, button)
                        .on_disabled_hover_text("지울 단어를 Ctrl+클릭으로 표시하세요")
                        .clicked()
                });
            });
        if let Some(t) = seek {
            self.seek(t);
        }
        if cut {
            self.cut_script();
        }
        if !open {
            self.speech.script = None;
        }
    }

    /// Cuts the marked words out of everything and keeps the rest of the script in step with the timeline.
    fn cut_script(&mut self) {
        let Some(script) = self.speech.script.take() else {
            return;
        };
        if timing(&script.heard) != timing(&self.editor.project) {
            return self.fail("대본을 만든 뒤 타임라인이 바뀌어 자르지 않았습니다. 다시 열어 주세요".to_owned());
        }
        let picked: Vec<Cue> = script
            .words
            .iter()
            .zip(&script.marked)
            .filter(|p| *p.1)
            .map(|p| p.0.clone())
            .collect();
        let ranges = script.heard.word_ranges(&picked);
        if ranges.is_empty() {
            self.speech.script = Some(script);
            self.message = "자를 구간이 없습니다. 표시한 단어가 너무 짧습니다".to_owned();
            return;
        }
        let total: Time = ranges.iter().map(|r| r.1 - r.0).sum();
        self.cut_ranges(&ranges);
        let words = one_core::after_cut(&script.words, &ranges);
        self.message = format!(
            "{:.1}초를 잘랐습니다. 실행 취소로 되돌릴 수 있습니다",
            total as f64 / one_core::SECOND as f64
        );
        self.speech.script = Some(Script {
            heard: self.editor.snapshot.clone(),
            marked: vec![false; words.len()],
            words,
        });
    }

    pub(crate) fn start_listening(&mut self, mut whisper: Whisper, ctx: &egui::Context, purpose: Purpose) {
        whisper.language = self.speech.language.clone();
        let job = Listening {
            heard: self.editor.snapshot.clone(),
            work: Default::default(),
            purpose,
        };
        let worker = job.work.worker();
        let (project, work) = (job.heard.clone(), self.data.join("speech"));
        let (quitting, ctx) = (self.workers.quitting.clone(), ctx.clone());
        // Joined on exit, so that the program is not left running.
        self.workers.decoding.push(std::thread::spawn(move || {
            let cancelled = || worker.cancelled() || quitting.load(Relaxed);
            let outcome = if purpose != Purpose::Subtitles {
                whisper.words(&project, &work, cancelled)
            } else {
                whisper.transcribe(&project, &work, cancelled)
            };
            worker.finish(outcome.map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        }));
        self.speech.listening = Some(job);
    }

    /// Puts the recognised cues on the timeline, unless its cuts or places changed meanwhile:
    /// then they are kept in a file, because they would be out of sync.
    pub(crate) fn recognised(&mut self, heard: &Project, cues: Vec<Cue>) {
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

    /// Cuts the hesitations out of everything, unless the timeline changed meanwhile: they would be in the wrong place.
    fn cut_fillers(&mut self, heard: &Project, words: Vec<Cue>) {
        if timing(heard) != timing(&self.editor.project) {
            return self.fail("찾는 동안 타임라인이 바뀌어 자르지 않았습니다. 다시 찾아 주세요".to_owned());
        }
        let found = heard.fillers(&words);
        if found.is_empty() {
            self.message = "군말을 찾지 못했습니다".to_owned();
            return;
        }
        let total: Time = found.iter().map(|r| r.1 - r.0).sum();
        self.cut_ranges(&found);
        self.message = format!(
            "군말 {}곳, {:.1}초를 잘랐습니다. 실행 취소로 되돌릴 수 있습니다",
            found.len(),
            total as f64 / one_core::SECOND as f64
        );
    }

    /// Downloads the speech recognition program and model into the data folder, in the background.
    pub fn fetch_whisper(&mut self, ctx: &egui::Context, then: Purpose) {
        let program = (one_media::PROGRAM_URL, one_media::PROGRAM_SHA256);
        let model = (one_media::MODEL_URL, one_media::MODEL_SHA256);
        self.fetch_whisper_from(ctx, then, program, model);
    }

    /// `program` and `model` are each (address, SHA-256).
    fn fetch_whisper_from(
        &mut self,
        ctx: &egui::Context,
        then: Purpose,
        program: (&'static str, &'static str),
        model: (&'static str, &'static str),
    ) {
        let job = Fetching {
            progress: Default::default(),
            work: Default::default(),
            then: Some(then),
        };
        let (progress, worker) = (job.progress.clone(), job.work.worker());
        let (data, quitting, ctx) = (self.data.clone(), self.workers.quitting.clone(), ctx.clone());
        // Not joined on exit: it holds no decoder, and a stalled network must not keep the app open. What it
        // leaves half done is a `.part` file or an `unpack` folder, both written over next time.
        std::thread::spawn(move || {
            let cancelled = || worker.cancelled() || quitting.load(Relaxed);
            let mut report = |label: &str, done, total| {
                *progress.lock().unwrap() = (label.to_owned(), done, total);
                ctx.request_repaint();
            };
            let outcome = one_media::install_whisper(&data, program, model, &mut report, &cancelled);
            worker.finish(outcome.map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
        self.speech.fetching = Some(job);
    }

    /// Asks before downloading about 1 GB.
    pub fn ask_fetch_ui(&mut self, ctx: &egui::Context) {
        let Some(request) = self.speech.ask_fetch else { return };
        let mut answer = None;
        crate::chrome::dialog(ctx, "음성 인식 구성 요소").show(ctx, |ui| {
            ui.label("자동 자막에 쓸 음성 인식 프로그램과 모델이 없습니다.");
            ui.label("지금 받을까요? (약 1 GB, 처음 한 번만. 끝나면 이어서 실행합니다.)");
            crate::chrome::footer(ui, |ui| {
                if ui.add(crate::chrome::primary("받기")).clicked() {
                    answer = Some(true);
                }
                if ui.button("취소").clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            self.speech.ask_fetch = None;
            if yes {
                self.fetch_whisper(ctx, request);
            }
        }
    }

    pub fn fetching_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.speech.fetching else { return };
        let result = job.work.take();
        if let Some(result) = result {
            let then = job.then;
            self.speech.fetching = None;
            match result {
                Ok(()) => match then {
                    Some(request) => self.listen(ctx, request),
                    None => self.message = "음성 인식 구성 요소를 받았습니다".to_owned(),
                },
                Err(e) => self.fail(format!("음성 인식 구성 요소를 받지 못했습니다: {e}")),
            }
            return;
        }
        let (label, done, total) = job.progress.lock().unwrap().clone();
        let cancel = crate::chrome::progress(ctx, "음성 인식 구성 요소", |ui| {
            let mb = |n: u64| n as f64 / 1e6;
            let (fraction, text) = match total {
                Some(t) if t > 0 => (
                    done as f32 / t as f32,
                    format!("{label} {:.0} / {:.0} MB", mb(done), mb(t)),
                ),
                _ => (0.0, format!("{label} {:.0} MB", mb(done))),
            };
            ui.add(egui::ProgressBar::new(fraction).text(text).desired_width(280.0));
        });
        if cancel {
            self.speech.fetching = None;
        }
    }

    pub fn listening_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.speech.listening else { return };
        let result = job.work.take();
        if let Some(result) = result {
            let (heard, purpose) = (job.heard.clone(), job.purpose);
            self.speech.listening = None;
            match result {
                Ok(cues) if cues.is_empty() => self.message = "알아들은 말이 없습니다".to_owned(),
                Ok(words) if purpose == Purpose::Script => {
                    self.speech.script = Some(Script {
                        heard,
                        marked: vec![false; words.len()],
                        words,
                    });
                }
                Ok(cues) if purpose == Purpose::Fillers => self.cut_fillers(&heard, cues),
                Ok(cues) => self.recognised(&heard, cues),
                Err(e) => self.fail(format!("자동 자막을 만들지 못했습니다: {e}")),
            }
            return;
        }
        let (title, text) = match job.purpose {
            Purpose::Script => (
                "대본으로 편집",
                "말을 단어로 받아 적는 중입니다. 끝나면 대본 창이 열립니다.",
            ),
            Purpose::Fillers => (
                "군말 삭제",
                "군말을 찾는 중입니다. 끝나면 모든 트랙에서 잘라내고 당깁니다.",
            ),
            Purpose::Subtitles => ("자동 자막", "음성을 인식하는 중입니다. 끝나면 지금 자막을 바꿉니다."),
        };
        let cancel = crate::chrome::progress(ctx, title, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(text);
            });
        });
        if cancel {
            self.speech.listening = None;
        }
    }

    /// Draws the cue at the playhead over the preview, from the same bitmap as the export.
    pub fn paint_subtitle(&mut self, ui: &egui::Ui, canvas: egui::Rect) -> Option<egui::Rect> {
        let p = &self.editor.project;
        let size = p.size;
        let cue = p.subtitle_at(self.playhead)?;
        let word = Some(cue.word_at(self.playhead - cue.start));
        let bitmap = match self.overlay.renderer.bitmap_at(&cue.text, &p.style, size, word) {
            Ok(Some(b)) => b,
            Ok(None) => return None,
            Err(e) => {
                self.fail(format!("자막을 그릴 수 없습니다: {e:#}"));
                return None;
            }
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
        Some(rect)
    }

    /// Selects the cue that is on screen and puts the keyboard in its text.
    pub(crate) fn edit_cue_at_playhead(&mut self, ctx: &egui::Context) {
        let Some(start) = self.editor.project.subtitle_at(self.playhead).map(|c| c.start) else {
            return;
        };
        self.pause();
        (self.timeline.cue, self.timeline.type_cue) = (Some(start), true);
        self.timeline.selected.clear();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::Purpose;
    use super::Replace;
    use eframe::egui;

    fn app(name: &str) -> crate::App {
        let data = crate::test_support::data_dir(name);
        crate::App::new(&egui::Context::default(), data)
    }

    #[test]
    fn only_the_fonts_without_korean_letters_are_taken_as_latin() {
        for korean in [
            "GmarketSansMedium.otf",
            "GmarketSansBold.otf",
            "KCC-Ganpan.ttf",
            "Pretendard-Bold.otf",
        ] {
            assert!(!super::latin_only(korean), "{korean}");
        }
        assert!(super::latin_only("Anton-Regular.ttf"));
    }

    #[test]
    fn asking_again_while_downloading_only_changes_what_follows() {
        let data = crate::test_support::data_dir("fetch-again");
        let mut app = crate::App::new(&egui::Context::default(), data);
        let dead = ("http://127.0.0.1:1/x", "");
        app.fetch_whisper_from(&egui::Context::default(), Purpose::Subtitles, dead, dead);
        // Its thread holds no decoder: a stalled download must not keep the app from closing.
        assert!(app.workers.decoding.is_empty());
        app.recognise_speech(&egui::Context::default());
        app.find_fillers(&egui::Context::default());
        assert_eq!(app.speech.ask_fetch, None);
        assert_eq!(app.speech.fetching.as_ref().unwrap().then, Some(Purpose::Fillers));
        // Another project: the download goes on, nothing runs on it afterwards.
        app.replace(crate::editor::Editor::new(
            Default::default(),
            app.data.join("b.one.json"),
        ));
        assert_eq!(app.speech.fetching.as_ref().unwrap().then, None);
    }

    fn scripted(name: &str) -> crate::App {
        let data = crate::test_support::data_dir(name);
        let mut app = crate::App::new(&egui::Context::default(), data);
        app.speech.script = Some(super::Script {
            heard: app.editor.snapshot.clone(),
            words: Vec::new(),
            marked: Vec::new(),
        });
        app
    }

    #[test]
    fn escape_closes_the_script_and_the_download_question() {
        let mut app = scripted("esc-script");
        let ctx = app.ctx.clone();
        assert!(app.close_window(&ctx) && app.speech.script.is_none());
        app.speech.ask_fetch = Some(Purpose::Subtitles);
        assert!(app.close_window(&ctx) && app.speech.ask_fetch.is_none());
        assert!(!app.close_window(&ctx));
    }

    #[test]
    fn the_script_window_keeps_its_height_with_the_button_under_it() {
        let mut app = scripted("script-size");
        let ctx = egui::Context::default();
        crate::chrome::theme(&ctx);
        let mut heights = Vec::new();
        for _ in 0..20 {
            let mut out = ctx.run_ui(Default::default(), |ui| app.script_ui(&ui.ctx().clone()));
            out.textures_delta.clear();
            heights.extend(ctx.memory(|m| m.layer_ids().find_map(|l| m.area_rect(l.id)).map(|r| r.height())));
        }
        assert_eq!(heights[5], heights[heights.len() - 1], "{heights:?}");
    }

    #[test]
    fn a_subtitle_file_from_a_korean_windows_tool_is_read() {
        let mut app = app("cp949");
        let file = app.data.join("a.srt");
        std::fs::create_dir_all(&app.data).unwrap();
        std::fs::write(&file, b"1\r\n00:00:00,000 --> 00:00:01,000\r\n\xbe\xc8\xb3\xe7\r\n").unwrap();
        app.import_srt(&file);
        assert_eq!(app.editor.project.subtitles[0].text, "안녕");
    }

    #[test]
    fn subtitles_that_are_there_are_replaced_only_after_asking() {
        let mut app = app("replace-subtitles");
        let file = app.data.join("a.srt");
        std::fs::create_dir_all(&app.data).unwrap();
        std::fs::write(&file, "1\n00:00:00,000 --> 00:00:01,000\n새것\n").unwrap();
        let ctx = app.ctx.clone();
        app.request_subtitles(Replace::Import(file.clone()), &ctx);
        assert_eq!(
            app.editor.project.subtitles[0].text, "새것",
            "nothing there: no question"
        );
        app.set_cue_text(0, "손본 것");
        app.request_subtitles(Replace::Import(file), &ctx);
        assert_eq!(app.editor.project.subtitles[0].text, "손본 것");
        assert!(app.close_window(&ctx) && app.speech.ask_replace.is_none());
    }

    fn cue(at: i64, text: &str) -> one_core::Cue {
        one_core::Cue {
            start: at * one_core::SECOND,
            duration: one_core::SECOND,
            text: text.to_owned(),
            words: Vec::new(),
        }
    }

    /// An app with 10 s of sound on the timeline.
    fn talking(name: &str) -> crate::App {
        let mut app = app(name);
        app.editor.edit(|p| {
            let m = p.add_media("a.mp4".into(), 10 * one_core::SECOND, None, 1);
            p.append(m);
        });
        app
    }

    fn heard(app: &crate::App, purpose: super::Purpose, result: Option<super::Recognised>) -> super::Listening {
        let work = crate::job::Job::default();
        if let Some(result) = result {
            work.worker().finish(result);
        }
        super::Listening {
            heard: app.editor.snapshot.clone(),
            work,
            purpose,
        }
    }

    #[test]
    fn what_was_heard_becomes_subtitles_a_script_or_cuts() {
        use super::Purpose::{Fillers, Subtitles};
        let mut app = talking("heard");
        let mut probe = crate::probe::Probe::default();
        let ten = 10 * one_core::SECOND;
        for (purpose, result, said) in [
            (Subtitles, Ok(Vec::new()), "알아들은 말이 없습니다"),
            (Subtitles, Ok(vec![cue(1, "안녕")]), "자막 1개"),
            (Fillers, Ok(vec![cue(1, "안녕")]), "군말을 찾지 못했습니다"),
            (Fillers, Ok(vec![cue(2, "음")]), "군말 1곳"),
        ] {
            app.speech.listening = Some(heard(&app, purpose, Some(result)));
            probe.words(|ui| app.listening_ui(ui.ctx()));
            assert!(app.speech.listening.is_none());
            assert!(app.message.contains(said), "{}", app.message);
        }
        assert_eq!(app.editor.project.duration(), ten - one_core::SECOND);
        app.speech.listening = Some(heard(&app, super::Purpose::Script, Some(Ok(vec![cue(1, "하나")]))));
        probe.words(|ui| app.listening_ui(ui.ctx()));
        assert_eq!(app.speech.script.as_ref().unwrap().words.len(), 1);
        app.speech.listening = Some(heard(&app, super::Purpose::Subtitles, Some(Err("고장".to_owned()))));
        probe.words(|ui| app.listening_ui(ui.ctx()));
        assert!(crate::probe::failure(&app).contains("고장"));
    }

    #[test]
    fn listening_says_what_it_is_for_and_can_be_cancelled() {
        use super::Purpose::{Fillers, Script, Subtitles};
        let mut app = talking("listening");
        for (purpose, title) in [
            (Subtitles, "자동 자막"),
            (Fillers, "군말 삭제"),
            (Script, "대본으로 편집"),
        ] {
            let job = heard(&app, purpose, None);
            let worker = job.work.worker();
            app.speech.listening = Some(job);
            let mut probe = crate::probe::Probe::default();
            assert!(probe.shows(title, |ui| app.listening_ui(ui.ctx())));
            probe.click("취소", |ui| app.listening_ui(ui.ctx()));
            assert!(app.speech.listening.is_none() && worker.cancelled());
        }
    }

    #[test]
    fn hesitations_are_not_cut_from_a_timeline_that_changed_meanwhile() {
        let mut app = talking("stale-fillers");
        let before = app.editor.snapshot.clone();
        app.editor.edit(|p| {
            p.split(5 * one_core::SECOND, None);
        });
        app.cut_fillers(&before, vec![cue(2, "음")]);
        assert_eq!(app.editor.project.duration(), 10 * one_core::SECOND);
        assert!(crate::probe::failure(&app).contains("바뀌어"));
    }

    #[test]
    fn a_word_of_the_script_is_jumped_to_marked_and_cut_out() {
        let mut app = talking("script-cut");
        app.speech.script = Some(super::Script {
            heard: app.editor.snapshot.clone(),
            words: vec![cue(2, "하나"), cue(6, "두울")],
            marked: vec![false; 2],
        });
        let mut probe = crate::probe::Probe::default();
        probe.click("두울", |ui| app.script_ui(ui.ctx()));
        assert_eq!(app.playhead, 6 * one_core::SECOND);
        probe.click_with(egui::Modifiers::COMMAND, "하나", |ui| app.script_ui(ui.ctx()));
        assert_eq!(app.speech.script.as_ref().unwrap().marked, [true, false]);
        probe.click("표시한 1개 자르기", |ui| app.script_ui(ui.ctx()));
        assert_eq!(app.editor.project.duration(), 9 * one_core::SECOND);
        // The script stays, in step with the shorter timeline.
        let script = app.speech.script.as_ref().unwrap();
        assert_eq!(script.words.len(), 1);
        assert_eq!(script.words[0].start, 5 * one_core::SECOND);
    }

    #[test]
    fn a_download_shows_how_far_it_is_and_ends_in_a_message() {
        let mut app = app("download-window");
        let running = |result| {
            let work = crate::job::Job::default();
            if let Some(result) = result {
                work.worker().finish(result);
            }
            super::Fetching {
                progress: std::sync::Arc::new(std::sync::Mutex::new(("모델".to_owned(), 5_000_000, Some(10_000_000)))),
                work,
                then: None,
            }
        };
        let mut probe = crate::probe::Probe::default();
        let job = running(None);
        let worker = job.work.worker();
        app.speech.fetching = Some(job);
        assert!(probe.shows("모델 5 / 10 MB", |ui| app.fetching_ui(ui.ctx())));
        probe.click("취소", |ui| app.fetching_ui(ui.ctx()));
        assert!(app.speech.fetching.is_none() && worker.cancelled());
        for (result, said) in [(Ok(()), "받았습니다"), (Err("끊김".to_owned()), "끊김")] {
            app.speech.fetching = Some(running(Some(result)));
            probe.words(|ui| app.fetching_ui(ui.ctx()));
            assert!(app.speech.fetching.is_none());
            let told = crate::probe::failure(&app) + &app.message;
            assert!(told.contains(said), "{told}");
        }
        app.speech.ask_fetch = Some(Purpose::Subtitles);
        probe.click("취소", |ui| app.ask_fetch_ui(ui.ctx()));
        assert_eq!(app.speech.ask_fetch, None);
    }

    #[test]
    fn the_question_before_replacing_subtitles_is_answered_either_way() {
        let mut app = app("replace-answer");
        std::fs::create_dir_all(&app.data).unwrap();
        let file = app.data.join("a.srt");
        std::fs::write(&file, "1\n00:00:00,000 --> 00:00:01,000\n새것\n").unwrap();
        app.editor.edit(|p| p.set_cues(vec![cue(0, "지금 것")]));
        let mut probe = crate::probe::Probe::default();
        for (answer, text) in [("취소", "지금 것"), ("바꾸기", "새것")] {
            app.speech.ask_replace = Some(Replace::Import(file.clone()));
            probe.click(answer, |ui| app.ask_replace_ui(ui.ctx()));
            assert!(app.speech.ask_replace.is_none());
            assert_eq!(app.editor.project.subtitles[0].text, text);
        }
    }

    #[test]
    fn a_translation_goes_under_the_lines_and_text_is_not_written_over_a_source() {
        let mut app = talking("translation");
        std::fs::create_dir_all(&app.data).unwrap();
        app.editor.edit(|p| p.set_cues(vec![cue(1, "안녕")]));
        let file = app.data.join("en.srt");
        std::fs::write(&file, "1\n00:00:01,000 --> 00:00:02,000\nhello\n").unwrap();
        app.add_translation_from(&file);
        assert_eq!(app.editor.project.subtitles[0].text, "안녕\nhello");
        // Lines that do not match leave the subtitles as they are.
        std::fs::write(&file, "").unwrap();
        app.add_translation_from(&file);
        assert!(crate::probe::failure(&app).contains("번역"));
        app.add_translation_from(&app.data.join("none.srt"));
        assert!(crate::probe::failure(&app).contains("가져올 수 없습니다"));
        let out = app.data.join("out.txt");
        app.save_text(&out, "글");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "글");
        app.save_text("a.mp4".as_ref(), "글");
        assert!(crate::probe::failure(&app).contains("원본"));
    }

    #[test]
    fn typing_over_a_heard_cue_drops_its_word_times() {
        let mut app = app("retyped");
        let heard = one_core::Cue {
            start: 0,
            duration: 2 * one_core::SECOND,
            text: "안녕 여러분".to_owned(),
            words: vec![0, one_core::SECOND],
        };
        app.editor.edit(|p| p.set_cues(vec![heard]));
        app.set_cue_text(0, "안녕 여러분");
        assert_eq!(
            app.editor.project.subtitles[0].words,
            [0, one_core::SECOND],
            "same words"
        );
        app.set_cue_text(0, "안녕하세요 여러분");
        assert!(app.editor.project.subtitles[0].words.is_empty());
    }
}
