//! One-click helpers from the clip menu: zoom animations, lining up sound and multicam.
use crate::App;
use crate::keys::Action;
use crate::timeline::Pick;
use one_core::{TrackKind, Zoom};

impl App {
    /// Does what the clip menu of the timeline was asked for.
    pub(crate) fn run_picked(&mut self) {
        match self.timeline.picked.take() {
            Some(Pick::Do(action)) => self.run(action),
            Some(Pick::Zoom(kind)) => self.zoom_clip(kind),
            Some(Pick::SyncSound) => self.sync_sound(),
            Some(Pick::CloseGap(t)) => self.close_gap(t),
            None => {}
        }
    }

    /// Animates the selected picture, or the one under the playhead.
    pub(crate) fn zoom_clip(&mut self, kind: Zoom) {
        let (Some(id), t) = (self.target(), self.playhead) else {
            return self.fail("확대할 영상 클립이 없습니다".to_owned());
        };
        let mut done = false;
        self.editor.edit(|p| done = p.zoom(id, kind, t));
        if !done {
            self.fail("잠기지 않은 영상 클립만 확대할 수 있습니다".to_owned());
        }
    }

    /// Of two selected sound clips, moves the one picked last to line up with the one picked first.
    pub(crate) fn sync_sound(&mut self) {
        let p = &self.editor.project;
        let sound = |id: u32| {
            p.tracks
                .iter()
                .any(|t| t.kind == TrackKind::Audio && t.clips.iter().any(|c| c.id == id))
        };
        let [still, mover] = self.timeline.selected[..] else {
            return self
                .fail("소리 클립 두 개를 고르세요. 먼저 고른 것이 기준이고, 나중에 고른 것이 움직입니다".to_owned());
        };
        if !sound(still) || !sound(mover) {
            return self.fail("소리 클립만 맞출 수 있습니다".to_owned());
        }
        if p.locked(mover) {
            return self.fail("움직일 클립이 잠긴 트랙에 있습니다. 잠금을 풀고 다시 해 보세요".to_owned());
        }
        let ready = [still, mover].iter().all(|&id| {
            p.clip(id)
                .is_some_and(|c| self.peaks.contains_key(&(c.media, c.stream)))
        });
        if !ready {
            return self.fail("파형을 분석하는 중입니다. 잠시 뒤에 다시 해 보세요".to_owned());
        }
        let peaks = &self.peaks;
        let mut result = None;
        self.editor
            .edit(|p| result = p.sync(still, mover, |m, s| peaks.get(&(m, s)).map(Vec::as_slice)));
        match result {
            None => self
                .fail("두 소리가 닮지 않았습니다. 같은 장면을 녹음한 클립인지, 속도가 100%인지 확인하세요".to_owned()),
            Some((wanted, used)) if wanted != used => {
                self.message = "맞추려는 자리가 비어 있지 않아 가장 가까운 곳에 두었습니다".to_owned()
            }
            Some((_, 0)) => self.message = "이미 맞아 있습니다".to_owned(),
            Some((_, used)) => {
                self.message = format!("{:+.3}초 옮겨 맞췄습니다", used as f64 / one_core::SECOND as f64)
            }
        }
    }
}

impl App {
    /// Makes the selected recordings one multicam, lined up by the sound of the one picked first.
    pub(crate) fn make_multicam(&mut self) {
        let picked = self.timeline.selected.clone();
        let peaks = &self.peaks;
        let mut made = Err("");
        self.editor
            .edit(|p| made = p.make_multicam(&picked, |m, s| peaks.get(&(m, s)).map(Vec::as_slice)));
        match made {
            Ok(id) => {
                let angles = self.editor.project.multicams.last().map_or(0, Vec::len);
                self.timeline.selected = vec![id];
                self.message =
                    format!("각도 {angles}개로 멀티캠을 만들었습니다. 숫자 키로 재생 위치부터 각도를 바꿉니다");
            }
            Err(why) => self.fail(why.to_owned()),
        }
    }

    /// Shows another camera of the multicam at the playhead: from the playhead on, or over the whole part.
    // shortcut: no grid shows every angle while playing, as that needs a decoder per camera; add a grid of stills while paused if picking an angle blind is slow.
    pub(crate) fn angle(&mut self, action: Action) {
        let Some((angle, whole)) = action.angle() else { return };
        let t = self.playhead;
        if self.editor.project.multicam_at(t).is_none() {
            self.message = "재생 위치에 멀티캠 클립이 없습니다".to_owned();
            return;
        }
        let mut done = false;
        self.editor.edit(|p| {
            done = if whole {
                p.multicam_at(t).map(|c| c.id).is_some_and(|id| p.set_angle(id, angle))
            } else {
                p.switch_angle(t, angle)
            }
        });
        if !done {
            self.message = format!(
                "{}번 각도로 바꾸지 않았습니다. 이미 그 각도이거나, 그 카메라가 이 구간을 다 찍지 않았거나, 트랙이 잠겼습니다",
                angle + 1
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;
    use one_core::{SECOND, VideoInfo};

    fn app(name: &str) -> App {
        let data = std::env::temp_dir().join(format!("one-quick-{name}-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        app.editor.edit(|p| {
            let video = Some(VideoInfo {
                width: 1920,
                height: 1080,
                rate: one_core::Rate { num: 60, den: 1 },
            });
            let id = p.add_media("a.mp4".into(), 10 * SECOND, video, 1);
            p.append(id);
        });
        app
    }

    #[test]
    fn zoom_animates_the_picture_under_the_playhead_in_one_undo_step() {
        let mut app = app("zoom");
        app.zoom_clip(Zoom::SlowIn);
        assert_eq!(app.editor.project.tracks[0].clips[0].keys.len(), 2);
        app.editor.undo();
        assert!(app.editor.project.tracks[0].clips[0].keys.is_empty());
    }

    #[test]
    fn a_choice_from_the_clip_menu_is_done_once() {
        let mut app = app("picked");
        app.timeline.picked = Some(Pick::Zoom(Zoom::SlowOut));
        app.run_picked();
        assert!(app.timeline.picked.is_none());
        assert_eq!(app.editor.project.tracks[0].clips[0].keys.len(), 2);
        app.timeline.picked = Some(Pick::Do(crate::keys::Action::Shortcuts));
        app.run_picked();
        assert!(app.keys_window);
    }

    #[test]
    fn number_keys_cut_between_the_cameras_of_a_multicam() {
        let mut app = app("multicam");
        let noise: Vec<u8> = (0..4000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let a = app.editor.project.tracks[0].clips[0].media;
        let mut b = 0;
        app.editor.edit(|p| {
            b = p.add_media("b.mp4".into(), 10 * SECOND, p.media(a).unwrap().video.clone(), 1);
            p.overlay(b, 2 * SECOND);
        });
        // `b` was started 0.7 s after `a`.
        app.peaks.insert((a, 0), noise.clone());
        app.peaks.insert((b, 0), noise[70..].to_vec());
        let p = &app.editor.project;
        app.timeline.selected = [a, b].map(|m| p.clips().find(|c| c.media == m).unwrap().id).to_vec();
        app.run(Action::MakeMulticam);
        app.playhead = 3 * SECOND;
        app.run(Action::Angle2);
        let shown = |app: &App, t| app.editor.project.visible(t).unwrap().media;
        assert_eq!((shown(&app, 2 * SECOND), shown(&app, 3 * SECOND)), (a, b));
        app.run(Action::WholeAngle1);
        assert_eq!(shown(&app, 3 * SECOND), a);
        app.editor.undo();
        assert_eq!(shown(&app, 3 * SECOND), b);
    }

    #[test]
    fn sound_is_only_lined_up_for_two_sound_clips() {
        let mut app = app("sync");
        let video = app.editor.project.tracks[0].clips[0].id;
        let sound = app.editor.project.tracks[1].clips[0].id;
        let before = app.editor.project.clone();
        app.timeline.selected = vec![sound];
        app.sync_sound();
        app.timeline.selected = vec![video, sound];
        app.sync_sound();
        assert_eq!(app.editor.project, before);
    }
}
