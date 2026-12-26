//! Speech recognition: fetching it, listening to the timeline, and what is made of the words.
use super::*;
use crate::sync::Locked;
use std::sync::atomic::AtomicU8;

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

pub(super) type Recognised = Result<Vec<Cue>, String>;

/// Speech recognition running in the background.
pub struct Listening {
    /// The timeline that is being listened to.
    pub(super) heard: Arc<Project>,
    pub(super) work: Job<Recognised>,
    pub(super) purpose: Purpose,
    pub(super) progress: Arc<AtomicU8>,
    /// The sequences that were open when it started: what was heard belongs to that timeline.
    pub(super) inside: Vec<u32>,
}

/// The speech recognition program and model being downloaded.
pub struct Fetching {
    /// What is being fetched, bytes so far, bytes in all.
    pub(super) progress: Arc<Mutex<(String, u64, Option<u64>)>>,
    pub(super) work: Job<Result<(), String>>,
    /// What to do once it is there.
    /// None once the project it was asked for is gone.
    pub(crate) then: Option<Purpose>,
}

/// The words of the speech, to read and cut out: the timeline they were heard on, and which are marked.
pub struct Script {
    pub(super) heard: Arc<Project>,
    pub(super) words: Vec<Cue>,
    pub(super) marked: Vec<bool>,
    /// The word clicked last: Shift+click marks from here.
    pub(super) last: usize,
    pub(crate) fillers: bool,
}

impl App {
    /// The speech recognition program. When it is missing, asks to download it and then does `request`.
    pub(crate) fn find_whisper(&mut self, request: Purpose) -> Option<Whisper> {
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

    pub(crate) fn listen(&mut self, ctx: &egui::Context, request: Purpose) {
        // The download it waited for may end inside a sequence.
        if request == Purpose::Subtitles && self.editor.nested() {
            return self.fail("자막은 중첩 밖에서 넣습니다".to_owned());
        }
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
        let fillers = script.fillers;
        let (mut open, mut seek, mut cut) = (true, None, false);
        crate::chrome::dialog(
            ctx,
            if fillers {
                "군말 후보 확인"
            } else {
                "대본으로 편집"
            },
        )
        .resizable(true)
        .open(&mut open)
        .default_size([420.0, 320.0])
        .show(ctx, |ui| {
            ui.label(if fillers {
                "클릭: 재생 · Ctrl+클릭: 삭제 선택 · Shift+클릭: 여기까지 선택"
            } else {
                "클릭: 이동 · Ctrl+클릭: 삭제 선택 · Shift+클릭: 여기까지 선택"
            });
            egui::ScrollArea::vertical()
                // Room for the footer: its gap and line, the button and the spacing between them.
                .max_height((ui.available_height() - footer_height(ui)).max(0.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (i, w) in script.words.iter().enumerate() {
                            let text = egui::RichText::new(w.text.trim());
                            let text = if script.marked[i] {
                                text.strikethrough().color(crate::chrome::DANGER)
                            } else {
                                text
                            };
                            let r = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
                            if r.clicked() {
                                let held = ui.input(|i| i.modifiers);
                                if held.shift {
                                    let range = &mut script.marked[script.last.min(i)..=script.last.max(i)];
                                    let on = range.contains(&false);
                                    range.fill(on);
                                } else if held.command {
                                    script.marked[i] = !script.marked[i];
                                } else {
                                    seek = Some(w.start);
                                }
                                script.last = i;
                            }
                        }
                    });
                });
            let count = script.marked.iter().filter(|&&m| m).count();
            cut = crate::chrome::footer(ui, |ui| {
                let text = format!("표시한 {count}개 삭제");
                let button = crate::chrome::primary(&text);
                ui.add_enabled(count > 0, button)
                    .on_disabled_hover_text("Ctrl+클릭으로 단어를 선택하세요")
                    .clicked()
            });
        });
        if let Some(t) = seek {
            if !same_timing(&script.heard, &self.editor.project) {
                self.fail("타임라인이 바뀌었으니 음성 인식을 다시 실행하세요".to_owned());
            } else {
                self.close_source();
                if fillers {
                    self.pause();
                }
                self.close_source();
                self.seek(t);
                if fillers {
                    self.play(1);
                }
            }
        }
        if cut {
            self.cut_script();
        }
        if !open {
            self.speech.script = None;
        }
    }

    /// Cuts the marked words out of everything and keeps the rest of the script in step with the timeline.
    pub(crate) fn cut_script(&mut self) {
        let Some(script) = self.speech.script.take() else {
            return;
        };
        if !same_timing(&script.heard, &self.editor.project) {
            return self.fail("타임라인이 바뀌어 자르지 않았으니 대본을 다시 여세요".to_owned());
        }
        // The tracks that were listened to: a word cut from the script only would still be heard.
        let voice = |t: &one_core::Track| t.kind == one_core::TrackKind::Audio && !t.muted && !t.mix.duck;
        if self.editor.project.tracks.iter().any(|t| voice(t) && t.locked) {
            self.speech.script = Some(script);
            return self.fail("소리 트랙의 잠금을 푸세요".to_owned());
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
            self.message = "선택한 단어가 너무 짧아 자를 수 없습니다".to_owned();
            return;
        }
        let total: Time = ranges.iter().map(|r| r.1 - r.0).sum();
        let gone = if script.fillers {
            one_core::is_filler
        } else {
            |_: &str| true
        };
        self.cut_ranges(&ranges, gone);
        let words = one_core::after_cut(&script.words, &ranges);
        self.message = format!("{:.1}초 삭제", one_core::to_seconds(total));
        if !words.is_empty() {
            self.speech.script = Some(Script {
                heard: self.editor.snapshot.clone(),
                marked: vec![false; words.len()],
                last: 0,
                words,
                fillers: script.fillers,
            });
        }
    }

    pub(crate) fn start_listening(&mut self, mut whisper: Whisper, ctx: &egui::Context, purpose: Purpose) {
        whisper.language = self.speech.language.clone();
        let job = Listening {
            heard: self.editor.snapshot.clone(),
            work: Default::default(),
            purpose,
            progress: Default::default(),
            inside: self.editor.open_chain(),
        };
        let worker = job.work.worker();
        let progress = job.progress.clone();
        let (project, work) = (job.heard.clone(), self.data.join("speech"));
        let (quitting, ctx) = (self.workers.quitting.clone(), ctx.clone());
        // Joined on exit, so that the program is not left running.
        self.workers.keep(std::thread::spawn(move || {
            let cancelled = || worker.cancelled() || quitting.load(Relaxed);
            worker.run(|| {
                whisper
                    .recognise(&project, &work, purpose != Purpose::Subtitles, cancelled, |value| {
                        progress.store(value, Relaxed);
                        ctx.request_repaint();
                    })
                    .map_err(|e| format!("{e:#}"))
            });
            ctx.request_repaint();
        }));
        self.speech.listening = Some(job);
    }

    /// Puts the recognised cues on the timeline, unless its cuts or places changed meanwhile:
    /// then they are kept in a file, because they would be out of sync.
    pub(crate) fn recognised(&mut self, heard: &Project, cues: Vec<Cue>) {
        if same_timing(heard, &self.editor.project) {
            self.message = format!("자막 {}개 생성", cues.len());
            self.timeline.cue = None;
            self.editor.edit(|p| p.set_cues(cues));
            return;
        }
        // One that came late before was kept for the user too.
        let names = std::iter::once("speech.srt".to_owned()).chain((2..).map(|n| format!("speech-{n}.srt")));
        let path = names
            .map(|name| self.data.join(name))
            .find(|p| !p.exists())
            .expect("a free number");
        let saved = std::fs::create_dir_all(&self.data).and_then(|()| one_core::write_whole(&path, srt::format(&cues)));
        self.fail(match saved {
            Ok(()) => format!("타임라인이 바뀌어 자막을 {} 에 따로 저장했습니다", path.display()),
            Err(e) => format!("타임라인이 바뀌었고 자막 저장에 실패했습니다: {e}"),
        });
    }

    /// Opens the detected hesitations for review before they change the timeline.
    pub(crate) fn review_fillers(&mut self, heard: &Project, words: Vec<Cue>) {
        if !same_timing(heard, &self.editor.project) {
            return self.fail("타임라인이 바뀌어 자르지 않았으니 다시 찾으세요".to_owned());
        }
        let found = heard.fillers(&words);
        if found.is_empty() {
            self.message = "군말 없음".to_owned();
            return;
        }
        self.message = format!("군말 {}곳 발견", found.len());
        self.speech.script = Some(Script {
            heard: self.editor.snapshot.clone(),
            marked: vec![true; found.len()],
            last: 0,
            words: found
                .into_iter()
                .map(|(start, end)| Cue {
                    start,
                    duration: end - start,
                    text: format!("{:.2}초", one_core::to_seconds(start)),
                    ..Default::default()
                })
                .collect(),
            fillers: true,
        });
    }

    /// Downloads the speech recognition program and model into the data folder, in the background.
    fn fetch_whisper(&mut self, ctx: &egui::Context, then: Purpose, cuda: bool) {
        let program = if cuda {
            (one_media::PROGRAM_URL, one_media::PROGRAM_SHA256)
        } else {
            (one_media::CPU_PROGRAM_URL, one_media::CPU_PROGRAM_SHA256)
        };
        let model = (one_media::MODEL_URL, one_media::MODEL_SHA256);
        self.fetch_whisper_from(ctx, then, program, model);
    }

    /// `program` and `model` are each (address, SHA-256).
    pub(crate) fn fetch_whisper_from(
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
                *progress.locked() = (label.to_owned(), done, total);
                ctx.request_repaint();
            };
            worker.run(|| {
                one_media::install_whisper(&data, program, model, &mut report, &cancelled).map_err(|e| format!("{e:#}"))
            });
            ctx.request_repaint();
        });
        self.speech.fetching = Some(job);
    }

    /// Asks before downloading about 1 GB.
    pub fn ask_fetch_ui(&mut self, ctx: &egui::Context) {
        let Some(request) = self.speech.ask_fetch else { return };
        let mut open = true;
        let mut download = None;
        crate::chrome::dialog(ctx, "음성 인식 구성 요소")
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("처음 한 번 음성 인식 프로그램과 모델을 받습니다");
                crate::chrome::footer(ui, |ui| {
                    if ui.button("취소").clicked() {
                        download = Some(None);
                    }
                    if ui.add(crate::chrome::primary("CPU로 받기")).clicked() {
                        download = Some(Some(false));
                    }
                    // whisper.cpp publishes a CUDA build for Windows only.
                    if cfg!(windows) && ui.button("NVIDIA GPU용 받기").clicked() {
                        download = Some(Some(true));
                    }
                });
            });
        if !open || download.is_some() {
            self.speech.ask_fetch = None;
            if let Some(Some(cuda)) = download {
                self.fetch_whisper(ctx, request, cuda);
            }
        }
    }

    pub(crate) fn fetching_done(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.speech.fetching else { return };
        let (Some(result), then) = (job.work.take(), job.then) else {
            return;
        };
        self.speech.fetching = None;
        match result {
            Ok(()) => match then {
                Some(request) => self.listen(ctx, request),
                None => self.message = "음성 인식 구성 요소 받음".to_owned(),
            },
            Err(e) => self.fail(format!("음성 인식 구성 요소 다운로드 실패: {e}")),
        }
    }

    pub fn fetching_ui(&mut self, ctx: &egui::Context) {
        self.fetching_done(ctx);
        let Some(job) = &self.speech.fetching else { return };
        let (label, done, total) = job.progress.locked().clone();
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

    pub(crate) fn listening_done(&mut self) {
        let Some(job) = &self.speech.listening else { return };
        // Another sequence is open: the result waits rather than being thrown away.
        if job.inside != self.editor.open_chain() {
            if !self.editor.has_chain(&job.inside) {
                self.speech.listening = None;
                self.fail("음성을 인식한 중첩 시퀀스가 없어져 결과를 적용하지 않았습니다".to_owned());
            }
            return;
        }
        let (Some(result), heard, purpose) = (job.work.take(), job.heard.clone(), job.purpose) else {
            return;
        };
        self.speech.listening = None;
        self.call_back();
        match result {
            Ok(cues) if cues.is_empty() => {
                let language = crate::layout::LANGUAGES.iter().find(|l| l.0 == self.speech.language);
                let language = language.map_or("", |l| l.1);
                self.message = format!("인식된 말이 없으니 말소리 트랙과 인식 언어({language})를 확인하세요");
            }
            Ok(words) if purpose == Purpose::Script => {
                self.speech.script = Some(Script {
                    heard,
                    marked: vec![false; words.len()],
                    last: 0,
                    words,
                    fillers: false,
                });
            }
            Ok(cues) if purpose == Purpose::Fillers => self.review_fillers(&heard, cues),
            Ok(cues) => self.recognised(&heard, cues),
            Err(e) => self.fail(format!("자동 자막 실패: {e}")),
        }
    }

    pub fn listening_ui(&mut self, ctx: &egui::Context) {
        self.listening_done();
        let Some(job) = &self.speech.listening else { return };
        let (title, text) = match job.purpose {
            Purpose::Script => ("대본으로 편집", "대본 생성 중"),
            Purpose::Fillers => ("군말 삭제", "군말 찾는 중"),
            Purpose::Subtitles => ("자동 자막", "음성 인식 중. 끝나면 현재 자막을 바꿉니다"),
        };
        let waiting = job.inside != self.editor.open_chain();
        let cancel = crate::chrome::progress(ctx, title, |ui| {
            if waiting {
                ui.label("시작한 시퀀스로 돌아가면 적용됩니다");
                return;
            }
            let percent = job.progress.load(Relaxed);
            ui.label(text);
            if percent == 0 {
                ui.spinner();
            } else {
                ui.add(egui::ProgressBar::new(f32::from(percent) / 100.0).show_percentage());
            }
        });
        if cancel {
            self.speech.listening = None;
        }
    }
}

#[cfg(test)]
impl Listening {
    /// As its thread does at the end.
    pub(crate) fn done(&self, cues: Vec<Cue>) {
        self.work.worker().finish(Ok(cues));
    }

    /// A job no thread works on.
    pub(crate) fn idle(project: &Arc<Project>) -> Self {
        Self {
            heard: project.clone(),
            work: Default::default(),
            purpose: Purpose::Subtitles,
            progress: Default::default(),
            inside: Vec::new(),
        }
    }
}
