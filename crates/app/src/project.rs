//! Opening, saving and leaving projects, and closing windows.
use super::*;

fn only_projects(dialog: rfd::FileDialog) -> rfd::FileDialog {
    dialog.add_filter("one 프로젝트", &["json"])
}

impl App {
    pub(crate) fn save_frame(&mut self) {
        let duration = self.editor.project().duration();
        if duration == 0 {
            return;
        }
        self.pause();
        let t = self.playhead.min(duration - 1);
        let name = format!("{}.png", crate::bundle::stem(&self.editor.path));
        self.ask_file(
            move |dialog| dialog.add_filter("PNG", &["png"]).set_file_name(name).save_file(),
            move |app, path| app.save_picture(path, move |project, path| one_media::still(project, t, path)),
        );
    }

    /// Writes a picture of the timeline as it is now, off the UI thread: it opens the videos again.
    pub(crate) fn save_picture(
        &mut self,
        path: PathBuf,
        write: impl FnOnce(&Project, &Path) -> anyhow::Result<()> + Send + 'static,
    ) {
        self.message = "그림 저장 중".to_owned();
        let (project, jobs, ctx) = (self.editor.snapshot().clone(), self.jobs.0.clone(), self.ctx.clone());
        // It holds video decoders, so it is waited for on exit.
        self.workers.keep(std::thread::spawn(move || {
            let result = crate::job::caught(|| write(&project, &path).map_err(|e| format!("{e:#}"))).flatten();
            let _ = jobs.send(media_panel::Finished::Saved(path, result));
            ctx.request_repaint();
        }));
    }

    pub(crate) fn replace(&mut self, editor: Editor) {
        // The take belongs to the project being left.
        if self.recording.is_some() {
            self.toggle_recording();
        }
        self.close_source();
        self.pause();
        self.close_angles();
        // The old project is saved before it is let go.
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            return self.fail(format!("저장 실패: {e:#}"));
        }
        self.remember_servers();
        // What still waits was for the last project.
        self.end_lines();
        self.start_over(editor);
    }

    /// Puts `editor` in and empties everything that was about the last project. Every field is named, with no `..`,
    /// so a new one does not compile until it is decided here whether it outlives the project. Work that runs in the
    /// background also belongs in `unfinished`.
    fn start_over(&mut self, next: Editor) {
        let Self {
            // Starts over.
            editor,
            timeline,
            playhead,
            followed,
            requested,
            preview,
            silences,
            jobs,
            proxy,
            library,
            speech,
            motion,
            matting,
            view,
            copied,
            returns,
            thumbnail,
            asking,
            // Stays: the window, the machine and the settings.
            data: _,
            source: _,
            player: _,
            resume: _,
            file_dialog: _,
            looping: _,
            quality: _,
            errors: _,
            ctx: _,
            message: _,
            message_since: _,
            workers: _,
            update: _,
            exporting: _,
            shortcuts: _,
            palette: _,
            palette_recent: _,
            microphone: _,
            recording_input: _,
            microphone_asked: _,
            recording: _,
            overlay: _,
            presets: _,
            preset_name: _,
            style_name: _,
            bundling: _,
            silence_window: _,
            versions_name: _,
            angles: _,
            angle_grid: _,
            quit_question: _,
            quit_confirmed: _,
            // Answered before the project is let go, so there is nothing of the old one left in them.
            leave_question: _,
            leave_confirmed: _,
            network,
        } = self;
        let state::Library {
            search,
            order: _,
            tag_filter,
            selected,
            typed,
            open_bins,
            analyzed,
            gone,
            analyses: _,
            thumbnails,
            peaks,
        } = library;
        let state::Speech {
            language: _,
            listening,
            fetching,
            ask_fetch,
            ask_replace,
            script,
        } = speech;

        *editor = next;
        let (snapping, row) = (timeline.snapping, timeline.row);
        *timeline = Timeline::default();
        (timeline.snapping, timeline.row) = (snapping, row);
        (*playhead, *followed) = (0, 0);
        *requested = None;
        *thumbnail = None;
        // What a dialog was opened for was in the old project.
        *asking = None;
        network.question = None;
        view.cue_find.clear();
        view.cue_replace.clear();
        // Media ids mean other files in another project, and a file of the same name may have been rendered again.
        *copied = Default::default();
        returns.clear();
        preview.clear();
        // Revisions start over with the new editor.
        *silences = None;
        search.clear();
        tag_filter.clear();
        selected.clear();
        typed.get_mut().clear();
        open_bins.clear();
        analyzed.clear();
        *gone = Default::default();
        thumbnails.clear();
        peaks.clear();
        // Work still running for the old project answers to nobody, and its results would be put on whatever has the
        // same ids in this one.
        *jobs = channel();
        proxy.ready = Default::default();
        proxy.making.clear();
        *listening = None;
        *motion = None;
        *matting = None;
        *script = None;
        *ask_fetch = None;
        *ask_replace = None;
        // The download goes on, but what it was for was in the old project.
        if let Some(job) = fetching {
            job.then = None;
        }
    }

    /// Holds back leaving this project while background work would be thrown away, and asks. True when the
    /// caller must stop: `leave_ui` runs `again` once the user agrees, and then this lets it through.
    fn ask_before_leaving(&mut self, again: impl FnOnce(&mut App) + Send + 'static) -> bool {
        if std::mem::take(&mut self.leave_confirmed) {
            return false;
        }
        let why: Vec<String> = self
            .unfinished()
            .map(|what| format!("{what}입니다. 다른 프로젝트를 열면 작업이 취소됩니다."))
            .collect();
        if why.is_empty() {
            return false;
        }
        // One asked about before gives way to what was chosen last.
        self.leave_question = Some((why.join("\n"), Box::new(again)));
        true
    }

    pub(crate) fn leave_ui(&mut self, ctx: &egui::Context) {
        let Some(why) = self.leave_question.as_ref().map(|(why, _)| why.clone()) else {
            return;
        };
        let (mut leave, mut stay) = (false, false);
        chrome::dialog(ctx, "프로젝트를 열까요?").show(ctx, |ui| {
            ui.label(why);
            chrome::footer(ui, |ui| {
                stay = ui.add(chrome::primary("계속 작업")).clicked();
                leave = ui.button("그래도 열기").clicked();
            });
        });
        if stay {
            self.leave_question = None;
        }
        if leave && let Some((_, then)) = self.leave_question.take() {
            self.leave_confirmed = true;
            then(self);
            // Nothing took it: the work would be asked about again on the next try.
            self.leave_confirmed = false;
        }
    }

    /// The background work that belongs to the open project.
    fn unfinished(&self) -> impl Iterator<Item = &'static str> {
        [
            (self.speech.listening.is_some(), "음성 인식 중"),
            (self.matting.is_some(), "배경을 분석하는 중"),
            (self.motion.is_some(), "영상을 분석하는 중"),
        ]
        .into_iter()
        .filter_map(|(running, what)| running.then_some(what))
    }

    pub(crate) fn new_project(&mut self) {
        self.ask_file(
            |dialog| only_projects(dialog).set_file_name("새 프로젝트.one.json").save_file(),
            Self::new_project_at,
        );
    }

    pub(crate) fn new_project_at(&mut self, path: PathBuf) {
        if self.is_source(&path) {
            return self.fail("저장 실패: 프로젝트가 쓰는 원본 파일입니다".to_owned());
        }
        let again = path.clone();
        if self.ask_before_leaving(move |app| app.new_project_at(again)) {
            return;
        }
        // Replace first: it saves the old project, and the new one must be written (and remembered) last.
        self.replace(Editor::new(Project::default(), path));
        self.save();
    }

    pub(crate) fn open_project(&mut self) {
        self.ask_file(|dialog| only_projects(dialog).pick_file(), Self::open_project_at);
    }

    /// Files dropped on the window or given to the program: a project is opened, anything else goes into the media list.
    /// shortcut: with a project the other files are left out, until someone drops both and wants them in it.
    pub(crate) fn open_files(&mut self, files: Vec<PathBuf>) {
        let named = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
        match files.iter().find(|p| named(p) && one_core::is_project(p)) {
            Some(project) => self.open_project_at(crate::stored_path(project.clone())),
            None => self.import(files),
        }
    }

    pub(crate) fn open_project_at(&mut self, path: PathBuf) {
        let again = path.clone();
        if self.ask_before_leaving(move |app| app.open_project_at(again)) {
            return;
        }
        // The take and the last edits are written first: it may be the very file that is opened.
        if self.recording() {
            self.toggle_recording();
        }
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            return self.fail(format!("저장 실패: {e:#}"));
        }
        match load(&path) {
            Ok(p) => self.reach(&crate::network::paths(&p), &path.clone(), |app| {
                app.replace(Editor::opened(p, path));
                if let Err(e) = app.editor.save_now(&app.data) {
                    app.fail(format!("{e:#}"));
                }
            }),
            Err(e) => self.fail(format!("열기 실패: {e:#}")),
        }
    }

    pub(crate) fn save_as(&mut self) {
        let name = format!("{}.one.json", crate::bundle::stem(&self.editor.path));
        self.ask_file(
            move |dialog| only_projects(dialog).set_file_name(name).save_file(),
            Self::save_as_at,
        );
    }

    pub(crate) fn save_as_at(&mut self, path: PathBuf) {
        if self.is_source(&path) {
            return self.fail("저장 실패: 프로젝트가 쓰는 원본 파일입니다".to_owned());
        }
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
        if !ctx.input(|i| i.pointer.any_down()) {
            self.editor.given_up = false;
        }
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            self.editor.finish_gesture();
        }
    }

    pub(crate) fn save(&mut self) {
        match self.editor.save_now(&self.data) {
            Ok(()) => self.message = format!("저장: {}", self.editor.path.display()),
            Err(e) => {
                self.editor.unsaved();
                self.fail(format!("저장 실패: {e:#}"));
            }
        }
    }

    /// Holds the window open when closing it would lose an export or the last edits.
    pub(crate) fn ask_before_close(&mut self, ctx: &egui::Context) {
        if self.quit_confirmed || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        // Its clip is saved below with the rest, and a failure to do so can still be told.
        if self.recording() {
            self.toggle_recording();
        }
        self.editor.finish_gesture();
        let mut why = Vec::new();
        if self.exporting.running.is_some() || !self.exporting.queue.is_empty() {
            why.push("내보내는 중입니다. 끝내면 내보내기가 취소됩니다.".to_owned());
        }
        // This one goes on while another project is open.
        let bundling = self.bundling.is_some().then_some("파일을 모으는 중");
        why.extend(
            bundling
                .into_iter()
                .chain(self.unfinished())
                .map(|what| format!("{what}입니다. 끝내면 작업이 취소됩니다.")),
        );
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
        let windows: [(&str, bool, Close); 15] = [
            ("끝낼까요?", self.quit_question.is_some(), |a| {
                a.quit_question = None;
            }),
            ("프로젝트를 열까요?", self.leave_question.is_some(), |a| {
                a.leave_question = None;
            }),
            (
                "네트워크 파일을 열까요?",
                self.network.question.is_some(),
                |a| {
                    a.network.question = None;
                },
            ),
            ("내보내기", self.exporting.window.is_some(), |a| {
                a.exporting.window = None;
            }),
            ("썸네일 만들기", self.thumbnail.is_some(), |a| a.thumbnail = None),
            ("무음 삭제", self.silence_window.is_some(), |a| {
                a.silence_window = None;
            }),
            ("버전", self.versions_name.is_some(), |a| a.versions_name = None),
            ("음성 인식 구성 요소", self.speech.ask_fetch.is_some(), |a| {
                a.speech.ask_fetch = None;
            }),
            ("자막 바꾸기", self.speech.ask_replace.is_some(), |a| {
                a.speech.ask_replace = None;
            }),
            // One window, headed by what it was opened for.
            (
                if self.speech.script.as_ref().is_some_and(|s| s.fillers) {
                    "군말 후보 확인"
                } else {
                    "대본으로 편집"
                },
                self.speech.script.is_some(),
                |a| {
                    a.speech.script = None;
                },
            ),
            ("단축키 초기화", self.shortcuts.resetting, |a| {
                a.shortcuts.resetting = false;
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
        // The windows of media bins have no fixed title: they close after the others.
        front.map(|w| w.2(self)).is_some() || self.library.open_bins.pop_first().is_some()
    }
}
