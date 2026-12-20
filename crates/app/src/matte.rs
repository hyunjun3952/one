//! Background removal: the model is fetched and the person found on a thread of its own; the result is one undo step.
use crate::App;
use crate::job::Job;
use crate::sync::Locked;
use anyhow::Context as _;
use eframe::egui;
use one_core::Look;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The mattes, None when cancelled, or why it failed. Mattes not settled into the project delete their file
/// when dropped, wherever that is: a cancelled job's result is never taken.
type Outcome = Result<Option<one_media::Found>, String>;

pub struct Removing {
    media: u32,
    /// The file that is analysed: the media may be given another meanwhile.
    path: PathBuf,
    /// What it does now, and thousandths of it done.
    stage: Arc<Mutex<(String, u32)>>,
    work: Job<Outcome>,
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
        let analysed = p.matte_analysed(clip);
        // A build without the model can still show and turn off what another build found.
        if !one_media::MATTING && !look.matte && !analysed {
            return;
        }
        let fetched = self.data.join("matting/modnet.onnx").is_file();
        let label = if fetched || analysed || !one_media::MATTING {
            "배경 제거 (사람만 남기기)"
        } else {
            "배경 제거 (사람만 남기기, 처음에 모델 26 MB를 받습니다)"
        };
        let toggled = ui.checkbox(&mut look.matte, label);
        // The box ticked now is not in the project yet.
        let missing = look.matte && !analysed;
        if !one_media::MATTING {
            if missing {
                ui.weak("이 빌드에는 배경 제거 분석이 들어 있지 않습니다.");
            }
        } else if toggled.changed() && missing && self.matting.is_none() {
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
            work: Default::default(),
        };
        let (stage, worker) = (job.stage.clone(), job.work.worker());
        let (data, quitting, ctx) = (self.data.clone(), self.workers.quitting.clone(), self.ctx.clone());
        // Holds a decoder: waited for on exit, which the cancel makes quick.
        self.workers.keep(std::thread::spawn(move || {
            let cancelled = || worker.cancelled() || quitting.load(Relaxed);
            worker.run(|| {
                let outcome = (|| {
                    let (from, at, repaint) = (data.clone(), stage.clone(), ctx.clone());
                    let (stop, quit) = (worker.clone(), quitting.clone());
                    let fetch = move || {
                        let mut fetching = |label: &str, done: u64, total: Option<u64>| {
                            let part = total.map_or(0, |t| (done * 1000 / t.max(1)) as u32);
                            *at.locked() = (format!("{label}을 받고 있습니다"), part);
                            repaint.request_repaint();
                        };
                        one_media::install_matting(
                            &from,
                            (one_media::MATTE_MODEL_URL, one_media::MATTE_MODEL_SHA256),
                            &mut fetching,
                            &|| stop.cancelled() || quit.load(Relaxed),
                        )
                    };
                    let model = unless_cancelled(fetch, &cancelled).context("취소했습니다")??;
                    *stage.locked() = ("사람을 찾고 있습니다".to_owned(), 0);
                    let net = one_media::Modnet::load(&model)?;
                    let mut progress = |part: f32| {
                        stage.locked().1 = (part * 1000.0) as u32;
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
                if outcome.as_ref().is_err_and(|_| cancelled()) {
                    Ok(None)
                } else {
                    outcome.map_err(|e| format!("{e:#}"))
                }
            });
            ctx.request_repaint();
        }));
        self.matting = Some(job);
    }

    /// The progress window while it runs, and the result once it is done.
    pub fn matting_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.matting else { return };
        let finished = job.work.take();
        if let Some(outcome) = finished {
            let (media, path) = (job.media, job.path.clone());
            self.matting = None;
            return self.finish_matte(media, &path, outcome);
        }
        let (text, done) = job.stage.locked().clone();
        let cancel = crate::chrome::progress(ctx, "배경 제거", |ui| {
            ui.label(if text.is_empty() {
                "준비하고 있습니다"
            } else {
                &text
            });
            ui.add(egui::ProgressBar::new(done as f32 / 1000.0).show_percentage());
        });
        if cancel {
            self.matting = None;
        }
    }

    fn finish_matte(&mut self, media: u32, path: &Path, outcome: Outcome) {
        match outcome {
            Ok(Some(_)) if self.editor.project.media(media).is_none_or(|m| m.path != path) => {
                self.fail("분석하는 동안 파일이 바뀌어서 배경 제거를 적용하지 않았습니다".to_owned());
            }
            Ok(Some(found)) => {
                let matte = found.settle();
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
fn unless_cancelled<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    cancelled: &impl Fn() -> bool,
) -> Option<T> {
    let (send, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(catch_unwind(AssertUnwindSafe(work))));
    loop {
        match done.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(result)) => return Some(result),
            // The panic goes on in the thread that waited, which reports it.
            Ok(Err(panic)) => resume_unwind(panic),
            Err(RecvTimeoutError::Timeout) if !cancelled() => {}
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
#[path = "tests/matte.rs"]
mod tests;
