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
    work: Job<Outcome>,
}

/// What decides which picture a clip shows; its place on the timeline may change.
fn shows_the_same(a: &Clip, b: &Clip) -> bool {
    (a.media, a.source_in, a.duration, a.speed, a.ramp) == (b.media, b.source_in, b.duration, b.speed, b.ramp)
}

impl App {
    /// "Movement" in the properties: stabilizing a video clip, or making an adjustment follow what is below it.
    pub(crate) fn motion_controls(&mut self, ui: &mut egui::Ui) {
        let p = &self.editor.project;
        let (id, kind) = if self.selected_adjustment() {
            (self.selected_clip(), Kind::Track)
        } else {
            (self.linked(one_core::TrackKind::Video).map(|c| c.0), Kind::Stabilize)
        };
        let Some(clip) = id.and_then(|id| p.clip(id)) else {
            return;
        };
        let Some(media) = p.media(clip.media) else { return };
        if kind == Kind::Stabilize && (media.generated.is_some() || media.is_still()) {
            return;
        }
        let (id, playable, busy) = (clip.id, clip.speed != 0, self.motion.is_some());
        self.section(ui, "움직임", "움직임", |app, ui| {
            ui.weak(match kind {
                Kind::Track => "클립 시작에서 블러·모자이크 영역을 대상에 맞추면, 아래 영상 속 대상을 따라 움직입니다.",
                Kind::Stabilize => "흔들림을 줄이고, 가장자리가 보이지 않게 조금 확대합니다. 키프레임은 바뀝니다.",
            });
            let why = if busy {
                "분석이 끝나면 할 수 있습니다"
            } else {
                "정지 화면이 아닌 클립만 됩니다"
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
        let project = self.editor.snapshot.clone();
        let Some(before) = project.clip(clip).cloned() else {
            return;
        };
        let job = Analysis {
            kind,
            before,
            project: project.clone(),
            done: Default::default(),
            work: Default::default(),
        };
        let (done, worker) = (job.done.clone(), job.work.worker());
        let (quitting, ctx) = (self.workers.quitting.clone(), self.ctx.clone());
        // Holds a decoder: waited for on exit, which the cancel makes quick.
        self.workers.decoding.push(std::thread::spawn(move || {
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

    /// The progress window while it runs, and the result once it is done.
    pub fn motion_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.motion else { return };
        let finished = job.work.take();
        if let Some(outcome) = finished {
            let job = self.motion.take().unwrap();
            return self.finish_motion(&job, outcome);
        }
        let (done, name) = (job.done.load(Relaxed), job.kind.name());
        let cancel = crate::chrome::progress(ctx, name, |ui| {
            ui.label("영상을 분석하고 있습니다");
            ui.add(egui::ProgressBar::new(done as f32 / 1000.0).show_percentage());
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
            Err(e) => return self.fail(format!("{name}에 실패했습니다: {e}")),
        };
        let id = job.before.id;
        if job.kind == Kind::Track && !Arc::ptr_eq(&job.project, &self.editor.snapshot) {
            return self.fail("분석하는 동안 프로젝트가 바뀌어서 대상 따라가기를 적용하지 않았습니다".to_owned());
        }
        if !self
            .editor
            .project
            .clip(id)
            .is_some_and(|c| shows_the_same(c, &job.before))
        {
            return self.fail(format!("분석하는 동안 클립이 바뀌어서 {name}을 적용하지 않았습니다"));
        }
        let kind = job.kind;
        self.editor.edit(|p| match kind {
            Kind::Stabilize => p.set_stabilized(id, keys),
            Kind::Track => p.set_keys(id, keys),
        });
        self.message = format!("{name}을 적용했습니다");
    }
}

#[cfg(test)]
#[path = "tests/motion.rs"]
mod tests;
