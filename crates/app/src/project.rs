//! Opening, saving and leaving projects, and closing windows.
use super::*;

impl App {
    pub(crate) fn save_frame(&mut self) {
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
        self.save_picture(path, move |project, path| one_media::still(project, t, path));
    }

    /// Writes a picture of the timeline as it is now, off the UI thread: it opens the videos again.
    pub(crate) fn save_picture(
        &mut self,
        path: PathBuf,
        write: impl FnOnce(&Project, &Path) -> anyhow::Result<()> + Send + 'static,
    ) {
        self.message = "그림 저장 중".to_owned();
        let (project, jobs, ctx) = (self.editor.snapshot.clone(), self.jobs.0.clone(), self.ctx.clone());
        // It holds video decoders, so it is waited for on exit.
        self.workers.keep(std::thread::spawn(move || {
            let result = crate::job::caught(|| write(&project, &path).map_err(|e| format!("{e:#}"))).and_then(|r| r);
            let _ = jobs.send(media_panel::Finished::Saved(path, result));
            ctx.request_repaint();
        }));
    }

    pub(crate) fn replace(&mut self, editor: Editor) {
        // Its media ids mean nothing in another project.
        self.copied = Default::default();
        self.returns.clear();
        // The take belongs to the project being left.
        if self.recording.is_some() {
            self.toggle_recording();
        }
        self.close_source();
        self.pause();
        self.close_angles();
        self.thumbnail = None;
        // The old project is saved before it is let go.
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            return self.fail(format!("저장에 실패해 프로젝트를 바꾸지 않았습니다: {e:#}"));
        }
        self.editor = editor;
        let (snapping, row) = (self.timeline.snapping, self.timeline.row);
        self.timeline = Timeline::default();
        (self.timeline.snapping, self.timeline.row) = (snapping, row);
        self.playhead = 0;
        self.requested = None;
        // A file of the same name may have been rendered again, and the pictures kept are by id.
        self.preview.clear();
        // Revisions start over with the new editor.
        self.silences = None;
        self.library.selected.clear();
        self.library.open_bins.clear();
        self.library.search.clear();
        self.library.tag_filter.clear();
        self.library.thumbnails.clear();
        self.library.peaks.clear();
        self.library.analyzed.clear();
        // Work still running for the old project answers to nobody: its media ids mean other files now.
        self.jobs = channel();
        self.proxy.ready = Default::default();
        self.proxy.making.clear();
        // What still waits was for the last project.
        self.end_lines();
        self.speech.listening = None;
        // Their results would be put on whatever has the same ids in the next project.
        self.motion = None;
        self.matting = None;
        self.speech.script = None;
        self.speech.ask_fetch = None;
        self.speech.ask_replace = None;
        // The download goes on, but what it was for was in the old project.
        if let Some(job) = &mut self.speech.fetching {
            job.then = None;
        }
    }

    pub(crate) fn project_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new().add_filter("one 프로젝트", &["json"])
    }

    pub(crate) fn new_project(&mut self) {
        if let Some(path) = self.project_dialog().set_file_name("새 프로젝트.one.json").save_file() {
            self.new_project_at(path);
        }
    }

    pub(crate) fn new_project_at(&mut self, path: PathBuf) {
        // Replace first: it saves the old project, and the new one must be written (and remembered) last.
        self.replace(Editor::new(Project::default(), path));
        self.save();
    }

    pub(crate) fn open_project(&mut self) {
        if let Some(path) = self.project_dialog().pick_file() {
            self.open_project_at(path);
        }
    }

    pub(crate) fn open_project_at(&mut self, path: PathBuf) {
        // Written first: it may be the very file that is opened.
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            return self.fail(format!("저장에 실패해 프로젝트를 바꾸지 않았습니다: {e:#}"));
        }
        match load(&path) {
            Ok(p) => {
                self.replace(Editor::new(p, path));
                if let Err(e) = self.editor.save_now(&self.data) {
                    self.fail(format!("{e:#}"));
                }
            }
            Err(e) => self.fail(format!("열기 실패: {e:#}")),
        }
    }

    pub(crate) fn save_as(&mut self) {
        if let Some(path) = self.project_dialog().set_file_name("project.one.json").save_file() {
            self.save_as_at(path);
        }
    }

    pub(crate) fn save_as_at(&mut self, path: PathBuf) {
        let old = std::mem::replace(&mut self.editor.path, path);
        if let Err(e) = self.editor.save_now(&self.data) {
            self.editor.path = old;
            self.fail(format!("저장 실패: {e:#}"));
        } else {
            self.message = format!("저장: {}", self.editor.path.display());
            if let Err(e) = self.editor.copy_versions(&old) {
                self.fail(format!("버전 복사 실패: {e}"));
            }
        }
    }

    /// Ends an undo step whose control was let go without saying so, as a colour picker does.
    pub(crate) fn release_gesture(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            self.editor.finish_gesture();
        }
    }

    pub(crate) fn save(&mut self) {
        match self.editor.save_now(&self.data) {
            Ok(()) => self.message = format!("저장: {}", self.editor.path.display()),
            Err(e) => self.fail(format!("저장 실패: {e:#}")),
        }
    }

    /// Holds the window open when closing it would lose an export or the last edits.
    pub(crate) fn ask_before_close(&mut self, ctx: &egui::Context) {
        if self.quit_confirmed || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        self.editor.finish_gesture();
        let mut why = Vec::new();
        if self.exporting.running.is_some() || !self.exporting.queue.is_empty() {
            why.push("내보내는 중입니다. 끝내면 내보내기가 취소됩니다.".to_owned());
        }
        for (running, what) in [
            (self.bundling.is_some(), "파일을 모으는 중"),
            (self.speech.listening.is_some(), "음성 인식 중"),
            (self.matting.is_some(), "배경을 분석하는 중"),
            (self.motion.is_some(), "영상을 분석하는 중"),
        ] {
            if running {
                why.push(format!("{what}입니다. 끝내면 작업이 취소됩니다."));
            }
        }
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            why.push(format!(
                "프로젝트를 저장하지 못했습니다. 끝내면 마지막 편집이 사라집니다: {e:#}"
            ));
        }
        if why.is_empty() {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        // Asked from the task bar, the window may be out of sight.
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.quit_question = Some(why.join("\n"));
    }

    pub(crate) fn quit_ui(&mut self, ctx: &egui::Context) {
        let Some(why) = self.quit_question.clone() else { return };
        let (mut quit, mut stay) = (false, false);
        chrome::dialog(ctx, "끝낼까요?").show(ctx, |ui| {
            ui.label(why);
            chrome::footer(ui, |ui| {
                stay = ui.add(chrome::primary("계속 작업")).clicked();
                quit = ui.button("그래도 끝내기").clicked();
            });
        });
        if quit {
            self.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if quit || stay {
            self.quit_question = None;
        }
    }

    /// Closes one dialog or tool window. False when none is open.
    /// Windows of running work are left out: a stray Escape must not cancel it.
    /// The one in front first.
    pub(crate) fn close_window(&mut self, ctx: &egui::Context) -> bool {
        // Back to front.
        let layers: Vec<egui::Id> = ctx.memory(|m| m.layer_ids().map(|l| l.id).collect());
        // Each window by its title, which is its id, and how to close it.
        type Close = fn(&mut App);
        let windows: [(&str, bool, Close); 12] = [
            ("끝낼까요?", self.quit_question.is_some(), |a| {
                a.quit_question = None
            }),
            ("내보내기", self.exporting.window.is_some(), |a| {
                a.exporting.window = None
            }),
            ("썸네일 만들기", self.thumbnail.is_some(), |a| a.thumbnail = None),
            ("무음 삭제", self.silence_window.is_some(), |a| {
                a.silence_window = None
            }),
            ("버전", self.versions_name.is_some(), |a| a.versions_name = None),
            ("음성 인식 구성 요소", self.speech.ask_fetch.is_some(), |a| {
                a.speech.ask_fetch = None
            }),
            ("자막 바꾸기", self.speech.ask_replace.is_some(), |a| {
                a.speech.ask_replace = None
            }),
            ("대본으로 편집", self.speech.script.is_some(), |a| {
                a.speech.script = None
            }),
            ("단축키", self.shortcuts.window, |a| a.shortcuts.window = false),
            ("믹서", self.view.mixer, |a| a.view.mixer = false),
            ("스코프", self.view.scopes, |a| a.view.scopes = false),
            ("멀티캠 각도", self.angles, |a| a.angles = false),
        ];
        // Reversed, so that of those not drawn yet the first in the list wins.
        let front = windows.iter().rev().filter(|w| w.1).max_by_key(|w| {
            layers
                .iter()
                .position(|&id| id == egui::Id::unique(Some(std::borrow::Cow::Borrowed(w.0))))
        });
        front.map(|w| w.2(self)).is_some()
    }
}
