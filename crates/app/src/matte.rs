//! Background removal: the model is fetched and the person found on a thread of its own; the result is one undo step.
use crate::App;
use anyhow::Context as _;
use eframe::egui;
use one_core::{Look, Matte};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The mattes, None when cancelled, or why it failed.
type Outcome = Result<Option<Matte>, String>;

pub struct Removing {
    media: u32,
    /// The file that is analysed: the media may be given another meanwhile.
    path: PathBuf,
    /// What it does now, and thousandths of it done.
    stage: Arc<Mutex<(String, u32)>>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Outcome>>>,
}

impl Drop for Removing {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

impl App {
    /// "Background removal" among the chroma key and mask of a video clip.
    pub(crate) fn matte_controls(
        &mut self,
        ui: &mut egui::Ui,
        responses: &mut Vec<egui::Response>,
        look: &mut Look,
        clip: u32,
    ) {
        let p = &self.editor.project;
        let Some(media) = p.clip(clip).and_then(|c| p.media(c.media)) else {
            return;
        };
        if media.generated.is_some() || media.is_still() {
            return;
        }
        let fetched = self.data.join("matting/modnet.onnx").is_file();
        let label = if fetched {
            "배경 제거 (사람만 남기기)"
        } else {
            "배경 제거 (사람만 남기기, 처음에 모델 26 MB를 받습니다)"
        };
        let range = p
            .clip(clip)
            .map(|c| (c.source_in, c.source_in + c.source_len()))
            .unwrap_or_default();
        let analysed = media.matte.as_ref().is_some_and(|m| m.covers(range));
        let toggled = ui.checkbox(&mut look.matte, label);
        // The box ticked now is not in the project yet.
        let missing = look.matte && !analysed;
        if toggled.changed() && missing && self.matting.is_none() {
            self.remove_background(clip);
        } else if missing {
            ui.weak("찾지 않은 부분은 배경이 그대로 보입니다.");
            let button = ui
                .add_enabled(self.matting.is_none(), egui::Button::new("사람 찾기"))
                .on_disabled_hover_text("분석이 끝나면 할 수 있습니다");
            if button.clicked() {
                self.remove_background(clip);
            }
        }
        responses.push(toggled);
    }

    fn remove_background(&mut self, clip: u32) {
        let project = self.editor.project.clone();
        let Some(media) = project.clip(clip).and_then(|c| project.media(c.media)) else {
            return;
        };
        let job = Removing {
            media: media.id,
            path: media.path.clone(),
            stage: Default::default(),
            cancel: Default::default(),
            result: Default::default(),
        };
        let (stage, cancel, result) = (job.stage.clone(), job.cancel.clone(), job.result.clone());
        let (data, quitting, ctx) = (self.data.clone(), self.quitting.clone(), self.ctx.clone());
        // Holds a decoder: waited for on exit, which the cancel makes quick.
        self.decoding.push(std::thread::spawn(move || {
            let cancelled = || cancel.load(Relaxed) || quitting.load(Relaxed);
            let outcome = (|| {
                let (from, at, repaint) = (data.clone(), stage.clone(), ctx.clone());
                let (stop, quit) = (cancel.clone(), quitting.clone());
                let fetch = move || {
                    let mut fetching = |label: &str, done: u64, total: Option<u64>| {
                        let part = total.map_or(0, |t| (done * 1000 / t.max(1)) as u32);
                        *at.lock().unwrap() = (format!("{label}을 받고 있습니다"), part);
                        repaint.request_repaint();
                    };
                    one_media::install_matting(
                        &from,
                        (one_media::MATTE_MODEL_URL, one_media::MATTE_MODEL_SHA256),
                        &mut fetching,
                        &|| stop.load(Relaxed) || quit.load(Relaxed),
                    )
                };
                let model = apart(fetch, &cancelled).context("취소했습니다")??;
                *stage.lock().unwrap() = ("사람을 찾고 있습니다".to_owned(), 0);
                let net = one_media::Modnet::load(&model)?;
                let mut progress = |part: f32| {
                    stage.lock().unwrap().1 = (part * 1000.0) as u32;
                    !cancelled()
                };
                one_media::find_person(
                    &project,
                    clip,
                    &data.join("mattes"),
                    &|i, s| net.run(i, s),
                    &mut progress,
                )
            })();
            let cancelled = outcome.as_ref().is_err_and(|_| cancelled());
            *result.lock().unwrap() = Some(if cancelled {
                Ok(None)
            } else {
                outcome.map_err(|e| format!("{e:#}"))
            });
            ctx.request_repaint();
        }));
        self.matting = Some(job);
    }

    /// The progress window while it runs, and the result once it is done.
    pub fn matting_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.matting else { return };
        let finished = job.result.lock().unwrap().take();
        if let Some(outcome) = finished {
            let (media, path) = (job.media, job.path.clone());
            self.matting = None;
            return self.finish_matte(media, &path, outcome);
        }
        let (text, done) = job.stage.lock().unwrap().clone();
        let mut cancel = false;
        crate::chrome::dialog(ctx, "배경 제거").show(ctx, |ui| {
            ui.label(if text.is_empty() {
                "준비하고 있습니다"
            } else {
                &text
            });
            ui.add(egui::ProgressBar::new(done as f32 / 1000.0).show_percentage());
            cancel = crate::chrome::footer(ui, |ui| ui.button("취소").clicked());
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        if cancel {
            self.matting = None;
        }
    }

    fn finish_matte(&mut self, media: u32, path: &Path, outcome: Outcome) {
        match outcome {
            Ok(Some(_)) if self.editor.project.media(media).is_none_or(|m| m.path != path) => {
                self.fail("분석하는 동안 파일이 바뀌어서 배경 제거를 적용하지 않았습니다".to_owned());
            }
            Ok(Some(matte)) => {
                self.editor.edit(|p| p.set_matte(media, matte));
                self.message = "배경을 지웠습니다".to_owned();
            }
            Ok(None) => {}
            Err(e) => self.fail(format!("배경을 지우지 못했습니다: {e}")),
        }
    }
}

/// The result of `work`, done on a thread of its own, or None as soon as `cancelled`: a server that has
/// gone silent then holds nobody, and what was downloaded so far is gone on from next time.
fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, cancelled: &impl Fn() -> bool) -> Option<T> {
    let (send, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(work()));
    loop {
        match done.recv_timeout(Duration::from_millis(100)) {
            Ok(result) => return Some(result),
            Err(RecvTimeoutError::Timeout) if !cancelled() => {}
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use one_core::SECOND;

    #[test]
    fn cancelling_does_not_wait_for_work_that_hangs() {
        assert_eq!(apart(|| 7, &|| false), Some(7));
        let began = std::time::Instant::now();
        let hung = || std::thread::sleep(Duration::from_secs(30));
        assert!(apart(hung, &|| true).is_none());
        assert!(began.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_search_ends_with_its_project_and_its_result_stays_with_its_file() {
        let data = std::env::temp_dir().join(format!("one-matte-stale-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data.clone());
        app.editor.edit(|p| {
            let m = p.add_media("a.mp4".into(), 4 * SECOND, None, 1);
            p.append(m);
        });
        let media = app.editor.project.media[0].id;
        let job = Removing {
            media,
            path: "a.mp4".into(),
            stage: Default::default(),
            cancel: Default::default(),
            result: Default::default(),
        };
        let cancel = job.cancel.clone();
        app.matting = Some(job);
        app.replace(crate::editor::Editor::new(Default::default(), data.join("b.one.json")));
        assert!(app.matting.is_none() && cancel.load(Relaxed));
        // The same id is another file here.
        app.editor.edit(|p| {
            p.add_media("b.mp4".into(), 4 * SECOND, None, 1);
        });
        app.finish_matte(media, "a.mp4".as_ref(), Ok(Some(Matte::default())));
        assert!(app.editor.project.media[0].matte.is_none());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_search_window_shows_its_stage_and_can_be_cancelled_or_finish() {
        let data = std::env::temp_dir().join(format!("one-matte-window-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        app.editor.edit(|p| {
            p.add_media("a.mp4".into(), 4 * SECOND, None, 1);
        });
        let media = app.editor.project.media[0].id;
        let running = || Removing {
            media,
            path: "a.mp4".into(),
            stage: Default::default(),
            cancel: Default::default(),
            result: Default::default(),
        };
        let mut probe = crate::probe::Probe::default();
        let job = running();
        let (cancel, stage) = (job.cancel.clone(), job.stage.clone());
        app.matting = Some(job);
        assert!(probe.shows("준비하고 있습니다", |ui| app.matting_ui(ui.ctx())));
        *stage.lock().unwrap() = ("사람을 찾고 있습니다".to_owned(), 500);
        assert!(probe.shows("50%", |ui| app.matting_ui(ui.ctx())));
        probe.click("취소", |ui| app.matting_ui(ui.ctx()));
        assert!(app.matting.is_none() && cancel.load(Relaxed));
        let job = running();
        *job.result.lock().unwrap() = Some(Ok(Some(Matte::default())));
        app.matting = Some(job);
        probe.words(|ui| app.matting_ui(ui.ctx()));
        assert!(app.matting.is_none());
        assert_eq!(app.editor.project.media[0].matte, Some(Matte::default()));
        assert_eq!(app.message, "배경을 지웠습니다");
    }

    #[test]
    fn the_background_switch_is_offered_for_video_and_says_what_is_not_searched_yet() {
        let data = std::env::temp_dir().join(format!("one-matte-switch-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        app.editor.edit(|p| {
            let video = one_core::VideoInfo {
                width: 640,
                height: 360,
                rate: one_core::Rate { num: 30, den: 1 },
            };
            let m = p.add_media("a.mp4".into(), 4 * SECOND, Some(video), 0);
            p.append(m);
        });
        let clip = app.editor.project.clips().next().unwrap().id;
        let mut look = Look::default();
        let mut probe = crate::probe::Probe::default();
        assert!(probe.shows("26 MB", |ui| app.matte_controls(ui, &mut Vec::new(), &mut look, clip)));
        look.matte = true;
        assert!(probe.shows("사람 찾기", |ui| {
            app.matte_controls(ui, &mut Vec::new(), &mut look, clip)
        }));
        assert!(!probe.shows("배경", |ui| app.matte_controls(ui, &mut Vec::new(), &mut look, 999)));
        // Only drawing the switch starts no search.
        assert!(app.matting.is_none());
    }

    #[test]
    fn found_mattes_are_one_undo_step_and_a_failure_changes_nothing() {
        let data = std::env::temp_dir().join(format!("one-matte-app-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data.clone());
        app.editor.edit(|p| {
            let m = p.add_media("a.mp4".into(), 4 * SECOND, None, 1);
            p.append(m);
        });
        let media = app.editor.project.media[0].id;
        app.finish_matte(media, "a.mp4".as_ref(), Err("모델 없음".to_owned()));
        assert!(app.editor.project.media[0].matte.is_none());
        let matte = Matte {
            path: "m.zip".into(),
            ..Matte::default()
        }
        .with((0, 4 * SECOND));
        app.finish_matte(media, "a.mp4".as_ref(), Ok(Some(matte.clone())));
        assert_eq!(app.editor.project.media[0].matte, Some(matte));
        app.editor.undo();
        assert!(app.editor.project.media[0].matte.is_none());
        let _ = std::fs::remove_dir_all(data);
    }
}
