//! The source viewer: one file of the media list in the preview in place of the timeline, to pick a part
//! of it. It is watched as a project of its own (`Project::source`), so preview, player and transport
//! work on it as on the timeline, and the timeline keeps its playhead and marks.

use crate::timeline::Marks;
use crate::{Action, App, chrome};
use eframe::egui::{self, vec2};
use one_core::to_seconds;
use one_core::{Project, SECOND, Time};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Source {
    pub media: u32,
    /// The file it showed when opened: another under the same id closes it.
    path: PathBuf,
    pub project: Arc<Project>,
    pub playhead: Time,
    pub marks: Marks,
    /// The bar under it is being dragged.
    scrubbing: bool,
}

impl App {
    pub(crate) fn open_source(&mut self, media: u32) {
        // A still has no time to pick from, and a take is spoken over the timeline.
        let Some(m) = self.editor.project.media(media).filter(|m| !m.is_still()) else {
            return;
        };
        let path = m.path.clone();
        if self.recording.is_some() {
            return;
        }
        let Some(project) = self.editor.project.source(media) else {
            return;
        };
        self.pause();
        self.source = Some(Source {
            media,
            path,
            project: Arc::new(project),
            playhead: 0,
            marks: Default::default(),
            scrubbing: false,
        });
        self.requested = None;
    }

    /// The playhead of what is watched is being dragged: the preview may show a nearby picture until it stops.
    pub(crate) fn scrubbing(&self) -> bool {
        match &self.source {
            Some(s) => s.scrubbing,
            None => self.timeline.scrubbing(),
        }
    }

    /// Back to the timeline, which is where it was left.
    pub(crate) fn close_source(&mut self) {
        if self.source.is_some() {
            self.pause();
            self.source = None;
            self.requested = None;
        }
    }

    /// Closes the source when its file left the media list or was swapped for another.
    pub(crate) fn keep_source(&mut self) {
        let project = &self.editor.project;
        let gone = |s: &Source| project.media(s.media).is_none_or(|m| m.path != s.path);
        if self.source.as_ref().is_some_and(gone) {
            self.close_source();
        }
    }

    /// What preview, player and transport show: the open source, else the timeline.
    pub(crate) fn watched(&self) -> &Project {
        self.source.as_ref().map_or(&self.editor.project, |s| &s.project)
    }

    pub(crate) fn watched_snapshot(&self) -> Arc<Project> {
        self.source
            .as_ref()
            .map_or(&self.editor.snapshot, |s| &s.project)
            .clone()
    }

    pub(crate) fn head(&self) -> Time {
        self.source.as_ref().map_or(self.playhead, |s| s.playhead)
    }

    pub(crate) fn head_mut(&mut self) -> &mut Time {
        match &mut self.source {
            Some(s) => &mut s.playhead,
            None => &mut self.playhead,
        }
    }

    /// The in and out points: of the source to take, or of the timeline to loop and export.
    pub(crate) fn marks(&self) -> Marks {
        self.source.as_ref().map_or(self.timeline.marks, |s| s.marks)
    }

    pub(crate) fn marks_mut(&mut self) -> &mut Marks {
        match &mut self.source {
            Some(s) => &mut s.marks,
            None => &mut self.timeline.marks,
        }
    }

    /// Puts the marked part of the source on the timeline: at its playhead, or at its end. Without a mark
    /// the part runs from the start, or to the end.
    pub(crate) fn take_source(&mut self, at_playhead: bool) {
        let Some(s) = &self.source else { return };
        let (media, at) = (s.media, self.playhead);
        let (from, to) = (s.marks.0.unwrap_or(0), s.marks.1.unwrap_or(s.project.duration()));
        let mut group = None;
        self.editor.edit(|p| {
            group = if at_playhead {
                p.insert_range(media, from, to, at)
            } else {
                p.append_range(media, from, to)
            };
        });
        let Some(group) = group else { return };
        if at_playhead {
            // The next part goes after this one.
            let end = self.editor.project.group(group).map(|c| c.end()).max();
            self.playhead = end.unwrap_or(at);
            self.message = "원본 구간을 재생 위치에 넣었습니다".to_owned();
        } else {
            self.message = "원본 구간을 끝에 붙였습니다".to_owned();
        }
    }

    pub(crate) fn monitor_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(source) = &self.source {
                ui.heading("원본 미리보기");
                if ui
                    .button("타임라인으로")
                    .on_hover_text(self.keys_text(Action::CloseSource))
                    .clicked()
                {
                    self.run(Action::CloseSource);
                } else {
                    let name = source.path.file_name().unwrap_or_default().to_string_lossy();
                    ui.add(egui::Label::new(egui::RichText::new(name).weak()).truncate())
                        .on_hover_text(source.path.display().to_string());
                }
            } else {
                ui.heading("타임라인 미리보기");
            }
        });
    }

    /// Over the transport while a source is open: where in the file we are, what is marked, and what to do
    /// with it.
    pub(crate) fn source_bar(&mut self, ui: &mut egui::Ui) {
        if self.source.is_none() {
            return;
        }
        self.scrubber(ui);
        let Some(s) = &self.source else { return };
        let second = |t: Time| chrome::min_sec(t / SECOND);
        let range = format!(
            "{} – {}",
            second(s.marks.0.unwrap_or(0)),
            second(s.marks.1.unwrap_or(s.project.duration()))
        );
        ui.horizontal_wrapped(|ui| {
            for (text, action) in [
                ("시작점", Action::MarkIn),
                ("끝점", Action::MarkOut),
                ("재생 위치에 넣기", Action::InsertSource),
                ("끝에 붙이기", Action::AppendSource),
            ] {
                let key = self.keys_text(action);
                let hint = if key.is_empty() {
                    action.label().to_owned()
                } else {
                    format!("{} ({key})", action.label())
                };
                if ui.button(text).on_hover_text(hint).clicked() {
                    self.run(action);
                }
            }
            if self.view.fullscreen && ui.button("타임라인으로").clicked() {
                self.run(Action::CloseSource);
            }
            chrome::digits(ui, &range, 13.0, ui.visuals().text_color());
        });
    }

    /// The whole file from left to right: click or drag to move through it, the marked part filled.
    fn scrubber(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.source else { return };
        let (duration, head, marks) = (s.project.duration().max(1), s.playhead, s.marks);
        let size = vec2(ui.available_width(), 16.0);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::slider(true, to_seconds(head), "원본 재생 위치"));
        let x = |t: Time| rect.left() + rect.width() * (t as f64 / duration as f64) as f32;
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, chrome::WELL);
        if marks != (None, None) {
            let range =
                egui::Rect::from_x_y_ranges(x(marks.0.unwrap_or(0))..=x(marks.1.unwrap_or(duration)), rect.y_range());
            painter.rect_filled(range, 0.0, chrome::ACCENT.gamma_multiply(0.55));
        }
        painter.vline(x(head), rect.y_range(), egui::Stroke::new(2.0_f32, chrome::PLAYHEAD));
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(1.0_f32, chrome::LINE),
            egui::StrokeKind::Inside,
        );
        if let Some(s) = &mut self.source {
            s.scrubbing = response.dragged();
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let along = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
            // Stopped while dragged, so that the audio device is not reopened on every frame.
            self.pause();
            let t = self.watched().rate.snap((along * duration as f64) as Time);
            *self.head_mut() = t.min(duration);
        }
    }
}

#[cfg(test)]
#[path = "tests/source.rs"]
mod tests;
