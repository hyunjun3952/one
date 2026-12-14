//! The source viewer: one file of the media list in the preview in place of the timeline, to pick a part
//! of it. It is watched as a project of its own (`Project::source`), so preview, player and transport
//! work on it as on the timeline, and the timeline keeps its playhead and marks.

use crate::timeline::Marks;
use crate::{Action, App, chrome};
use eframe::egui::{self, vec2};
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
        });
        self.requested = None;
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

    /// Over the transport while a source is open: where in the file we are, what is marked, and what to do
    /// with it.
    pub(crate) fn source_bar(&mut self, ui: &mut egui::Ui) {
        if self.source.is_none() {
            return;
        }
        self.scrubber(ui);
        let Some(s) = &self.source else { return };
        let name = s.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let second = |t: Time| chrome::min_sec(t / SECOND);
        let range = format!(
            "{} – {}",
            second(s.marks.0.unwrap_or(0)),
            second(s.marks.1.unwrap_or(s.project.duration()))
        );
        ui.horizontal_wrapped(|ui| {
            for (text, action) in [
                ("재생 위치에 넣기", Action::InsertSource),
                ("끝에 붙이기", Action::AppendSource),
                ("타임라인으로", Action::CloseSource),
            ] {
                let key = self.keys.of(action).first().copied().map(crate::keys::shown);
                let hint = format!("{} ({})", action.label(), key.unwrap_or_default());
                if ui.button(text).on_hover_text(hint).clicked() {
                    self.run(action);
                }
            }
            chrome::digits(ui, &range, 13.0, ui.visuals().text_color());
            ui.add(egui::Label::new(egui::RichText::new(name).weak()).truncate());
        });
    }

    /// The whole file from left to right: click or drag to move through it, the marked part filled.
    fn scrubber(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.source else { return };
        let (duration, head, marks) = (s.project.duration().max(1), s.playhead, s.marks);
        let size = vec2(ui.available_width(), 16.0);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::slider(true, head as f64 / SECOND as f64, "원본 재생 위치"));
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
mod tests {
    use crate::{Action, App};
    use eframe::egui;
    use one_core::{Project, SECOND, Time, VideoInfo};

    /// A 10 s file, on the timeline once.
    fn app(name: &str) -> (App, u32) {
        let data = std::env::temp_dir().join(format!("one-src-{name}-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        let mut media = 0;
        app.editor.edit(|p| {
            *p = Project::default();
            let info = VideoInfo {
                width: 640,
                height: 360,
                rate: one_core::Rate { num: 30, den: 1 },
            };
            media = p.add_media("v.mp4".into(), 10 * SECOND, Some(info), 1);
            p.append(media);
        });
        (app, media)
    }

    fn mark(app: &mut App, from: Time, to: Time) {
        app.seek(from);
        app.run(Action::MarkIn);
        app.seek(to);
        app.run(Action::MarkOut);
    }

    /// Start, length and source start of the picture clips, in seconds.
    fn picture(app: &App) -> Vec<(Time, Time, Time)> {
        let clips = &app.editor.project.tracks[0].clips;
        clips
            .iter()
            .map(|c| (c.start / SECOND, c.duration / SECOND, c.source_in / SECOND))
            .collect()
    }

    fn press(app: &mut App, key: egui::Key) {
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = egui::Context::default().run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
        output.textures_delta.clear();
    }

    #[test]
    fn the_marked_part_of_a_source_goes_in_at_the_timeline_playhead_as_one_step() {
        let (mut app, media) = app("insert");
        app.playhead = 4 * SECOND;
        app.open_source(media);
        mark(&mut app, 2 * SECOND, 5 * SECOND);
        assert_eq!(app.timeline.marks, (None, None), "the export range is not touched");
        assert_eq!(app.playhead, 4 * SECOND, "seeking in the source leaves the timeline");
        press(&mut app, egui::Key::B);
        assert_eq!(picture(&app), [(0, 4, 0), (4, 3, 2), (7, 6, 4)]);
        assert_eq!(app.playhead, 7 * SECOND, "the next one goes after it");
        assert!(app.source.is_some(), "for another part of the same file");
        app.run(Action::Undo);
        assert_eq!(picture(&app), [(0, 10, 0)]);
    }

    #[test]
    fn the_marked_part_of_a_source_is_appended() {
        let (mut app, media) = app("append");
        app.open_source(media);
        mark(&mut app, SECOND, 3 * SECOND);
        press(&mut app, egui::Key::A);
        assert_eq!(picture(&app), [(0, 10, 0), (10, 2, 1)]);
    }

    #[test]
    fn the_right_click_menu_says_that_the_source_is_in_the_way() {
        let (mut app, media) = app("menu-reason");
        app.open_source(media);
        let split = app.menu_state().into_iter().find(|a| a.0 == Action::Split).unwrap();
        assert!(!split.2);
        assert!(split.3.is_some_and(|why| why.contains("원본 보기")), "{:?}", split.3);
    }

    #[test]
    fn a_source_cannot_be_edited_by_timeline_keys_and_escape_goes_back() {
        let (mut app, media) = app("escape");
        app.playhead = 4 * SECOND;
        app.open_source(media);
        press(&mut app, egui::Key::S);
        assert_eq!(picture(&app), [(0, 10, 0)]);
        assert!(!app.can(Action::Split));
        app.run(Action::End);
        assert_eq!(app.head(), 10 * SECOND);
        press(&mut app, egui::Key::Escape);
        assert!(app.source.is_none());
        assert_eq!((app.head(), app.playhead), (4 * SECOND, 4 * SECOND));
    }

    #[test]
    fn a_source_plays_on_its_own_and_an_edit_does_not_restart_it() {
        let (mut app, media) = app("play");
        app.open_source(media);
        app.run(Action::PlayPause);
        assert_eq!(app.speed(), 1);
        let seen = app.editor.revision;
        app.editor.edit(|p| p.toggle_marker(SECOND));
        app.follow_edits(seen);
        assert!(app.player.is_some() && app.resume.is_none());
    }

    #[test]
    fn a_source_taken_out_of_the_list_is_closed() {
        let (mut app, _) = app("gone");
        let mut other = 0;
        app.editor
            .edit(|p| other = p.add_media("b.wav".into(), 5 * SECOND, None, 1));
        app.open_source(other);
        app.editor.undo();
        app.follow_edits(app.editor.revision);
        assert!(app.source.is_none());
    }

    #[test]
    fn the_match_frame_key_opens_the_file_of_the_clip() {
        let (mut app, media) = app("match");
        press(&mut app, egui::Key::V);
        assert_eq!(app.source.as_ref().map(|s| s.media), Some(media));
    }

    #[test]
    fn dragging_the_bar_under_a_source_scrubs_it() {
        let (mut app, media) = app("scrub");
        app.open_source(media);
        let ctx = egui::Context::default();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.source_bar(ui));
            output.textures_delta.clear();
            app.head()
        };
        let (from, to) = (egui::pos2(100.0, 8.0), egui::pos2(300.0, 8.0));
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
        let at = frame(vec![egui::Event::PointerMoved(to)]);
        frame(vec![button(to, false)]);
        assert!((7 * SECOND..8 * SECOND).contains(&at), "{}", at / SECOND);
    }
}
