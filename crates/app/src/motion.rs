//! Stabilization and tracking: the analysis runs on its own thread, its result is one undo step.
use crate::App;
use crate::job::Job;
use eframe::egui;
use one_core::{Clip, Keyframe, Project};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Stabilize,
    Track,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Stabilize => "손떨림 보정",
            Kind::Track => "대상 따라가기",
        }
    }
}

/// Keyframes, None when cancelled, or why it failed.
type Outcome = Result<Option<Vec<Keyframe>>, String>;

pub struct Analysis {
    kind: Kind,
    /// The clip as it was analysed: a result for a clip changed since then would be wrong.
    before: Clip,
    /// Tracking also depends on the layers below the adjustment throughout its range.
    project: Arc<Project>,
    /// Thousandths done.
    done: Arc<AtomicU32>,
    /// The sequences that were open when it started: the keys belong to that project.
    inside: Vec<u32>,
    work: Job<Outcome>,
}

/// What decides which picture a clip shows; its place on the timeline may change.
fn shows_the_same(a: &Clip, b: &Clip) -> bool {
    (a.media, a.source_in, a.duration, a.speed, a.ramp) == (b.media, b.source_in, b.duration, b.speed, b.ramp)
}

impl App {
    /// "Movement" in the properties: stabilizing a video clip, or making an adjustment follow what is below it.
    pub(crate) fn motion_controls(&mut self, ui: &mut egui::Ui) {
        let p = self.editor.project();
        let (id, kind) = if self.selected_adjustment() {
            (self.selected_clip(), Kind::Track)
        } else {
            (self.linked(one_core::TrackKind::Video).map(|c| c.0), Kind::Stabilize)
        };
        let Some(clip) = id.and_then(|id| p.clip(id)) else {
            return;
        };
        let Some(media) = p.media(clip.media) else { return };
        if kind == Kind::Stabilize && !media.is_footage() {
            return;
        }
        let (id, playable, busy) = (clip.id, clip.speed != 0, self.motion.is_some());
        self.section(ui, "움직임", "움직임", |app, ui| {
            ui.weak(match kind {
                Kind::Track => "클립 시작에서 영역을 대상에 맞추세요",
                Kind::Stabilize => "화면이 조금 확대되고 키프레임이 바뀝니다",
            });
            let why = if busy {
                "분석 중입니다"
            } else {
                "정지 화면은 지원하지 않습니다"
            };
            let button = ui
                .add_enabled(
                    !busy && (kind == Kind::Track || playable),
                    egui::Button::new(kind.name()),
                )
                .on_disabled_hover_text(why);
            if button.clicked() {
                app.analyze_motion(id, kind);
            }
        });
    }

    fn analyze_motion(&mut self, clip: u32, kind: Kind) {
        let project = self.editor.snapshot().clone();
        let Some(before) = project.clip(clip).cloned() else {
            return;
        };
        let job = Analysis {
            kind,
            before,
            project: project.clone(),
            done: Default::default(),
            inside: self.editor.open_chain(),
            work: Default::default(),
        };
        let (done, worker) = (job.done.clone(), job.work.worker());
        let (quitting, ctx) = (self.workers.quitting.clone(), self.ctx.clone());
        // Holds a decoder: waited for on exit, which the cancel makes quick.
        self.workers.keep(std::thread::spawn(move || {
            let mut progress = |part: f32| {
                done.store((part * 1000.0) as u32, Relaxed);
                !worker.cancelled() && !quitting.load(Relaxed)
            };
            worker.run(|| {
                match kind {
                    Kind::Stabilize => one_media::stabilize(&project, clip, &mut progress),
                    Kind::Track => one_media::track(&project, clip, &mut progress),
                }
                .map_err(|e| format!("{e:#}"))
            });
            ctx.request_repaint();
        }));
        self.motion = Some(job);
    }

    pub(crate) fn motion_done(&mut self) {
        // Another sequence is open: the result waits there rather than being thrown away.
        if let Some(job) = &self.motion
            && job.inside != self.editor.open_chain()
        {
            if self.editor.has_chain(&job.inside) {
                return;
            }
            // That sequence is gone, so the result can never be put anywhere.
            let name = job.kind.name();
            self.motion = None;
            return self.fail(format!("분석한 중첩 시퀀스가 없어져 {name}을 적용하지 않았습니다"));
        }
        if let Some(outcome) = self.motion.as_ref().and_then(|job| job.work.take())
            && let Some(job) = self.motion.take()
        {
            self.finish_motion(&job, outcome);
        }
    }

    /// The progress window while it runs, and the result once it is done.
    pub fn motion_ui(&mut self, ctx: &egui::Context) {
        self.motion_done();
        let Some(job) = &self.motion else { return };
        let (done, name, waiting) = (
            job.done.load(Relaxed),
            job.kind.name(),
            job.inside != self.editor.open_chain(),
        );
        let cancel = crate::chrome::progress(ctx, name, |ui| {
            if waiting {
                ui.label("분석한 중첩 시퀀스로 돌아가면 적용됩니다");
            } else {
                ui.label("영상 분석 중");
                ui.add(egui::ProgressBar::new(done as f32 / 1000.0).show_percentage());
            }
        });
        if cancel {
            self.motion = None;
        }
    }

    fn finish_motion(&mut self, job: &Analysis, outcome: Outcome) {
        let name = job.kind.name();
        let keys = match outcome {
            Ok(Some(keys)) => keys,
            Ok(None) => return,
            Err(e) => return self.fail(format!("{name} 실패: {e}")),
        };
        let id = job.before.id;
        // By what is in it, not which copy it is: opening a sequence and closing it again makes a new copy
        // of the same project, and the result still fits it.
        if job.kind == Kind::Track && job.project != *self.editor.snapshot() {
            return self.fail("분석 중 프로젝트가 바뀌어 대상 따라가기를 적용하지 않았습니다".to_owned());
        }
        if !self
            .editor
            .project()
            .clip(id)
            .is_some_and(|c| shows_the_same(c, &job.before))
        {
            return self.fail(format!("분석 중 클립이 바뀌어 {name}을 적용하지 않았습니다"));
        }
        let kind = job.kind;
        self.editor.edit(|p| match kind {
            Kind::Stabilize => p.set_stabilized(id, keys),
            Kind::Track => p.set_keys(id, keys),
        });
        self.message = format!("{name} 적용");
    }
}

#[cfg(test)]
#[path = "tests/motion.rs"]
mod tests;
