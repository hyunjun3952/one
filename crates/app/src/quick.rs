//! One-click helpers from the clip menu: zoom animations, lining up sound and multicam.
use crate::App;
use crate::keys::Action;
use crate::timeline::Pick;
use one_core::{TrackKind, Zoom};

impl App {
    /// Does what the clip menu of the timeline was asked for.
    pub(crate) fn run_picked(&mut self) {
        // The timeline is not what is on screen: nothing may edit it unseen. `run` keeps that gate itself.
        let shown = self.source.is_none();
        match self.timeline.picked.take() {
            Some(Pick::Do(action)) => self.run(action),
            Some(Pick::Zoom(kind)) if shown => self.zoom_clip(kind),
            Some(Pick::SyncSound) if shown => self.sync_sound(),
            Some(Pick::CloseGap(t)) if shown => self.close_gap(t),
            _ => {}
        }
    }

    /// Animates the selected picture, or the one under the playhead.
    pub(crate) fn zoom_clip(&mut self, kind: Zoom) {
        let (Some(id), t) = (self.target(), self.playhead) else {
            return self.fail("영상 클립이 없습니다".to_owned());
        };
        let mut done = false;
        self.editor.edit(|p| done = p.zoom(id, kind, t));
        if !done {
            let why = if self.editor.project.locked(id) {
                "영상 클립의 트랙 잠금을 푸세요"
            } else {
                "영상 클립을 선택하세요"
            };
            self.fail(why.to_owned());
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
            return self.fail("기준이 될 소리 클립부터 두 개를 선택하세요".to_owned());
        };
        if !sound(still) || !sound(mover) {
            return self.fail("소리 클립만 맞출 수 있습니다".to_owned());
        }
        if p.locked(mover) {
            return self.fail("옮길 클립의 트랙 잠금을 푸세요".to_owned());
        }
        let ready = [still, mover].iter().all(|&id| {
            p.clip(id)
                .is_some_and(|c| self.library.peaks.contains_key(&(c.media, c.stream)))
        });
        if !ready {
            return self.fail("파형 분석 중입니다".to_owned());
        }
        let peaks = &self.library.peaks;
        let mut result = None;
        self.editor
            .edit(|p| result = p.sync(still, mover, |m, s| peaks.get(&(m, s)).map(Vec::as_slice)));
        match result {
            None => self.fail("소리가 일치하지 않으니 같은 장면인지와 속도 100%를 확인하세요".to_owned()),
            Some((wanted, used)) if wanted != used => self.message = "자리가 겹쳐 가장 가까운 곳에 배치".to_owned(),
            Some((_, 0)) => self.message = "이미 맞춰져 있습니다".to_owned(),
            Some((_, used)) => self.message = format!("{:+.3}초 이동", used as f64 / one_core::SECOND as f64),
        }
    }
}

impl App {
    /// Makes the selected recordings one multicam, lined up by the sound of the one picked first.
    pub(crate) fn make_multicam(&mut self) {
        let picked = self.timeline.selected.clone();
        let peaks = &self.library.peaks;
        let mut made = Err("");
        self.editor
            .edit(|p| made = p.make_multicam(&picked, |m, s| peaks.get(&(m, s)).map(Vec::as_slice)));
        match made {
            Ok(id) => {
                let angles = self.editor.project.multicams.last().map_or(0, Vec::len);
                self.timeline.selected = vec![id];
                self.message = format!("멀티캠 생성: 각도 {angles}개");
            }
            Err(why) => self.fail(why.to_owned()),
        }
    }

    /// Shows another camera of the multicam at the playhead: from the playhead on, or over the whole part.
    pub(crate) fn angle(&mut self, action: Action) {
        if let Some((angle, whole)) = action.angle() {
            self.show_angle(angle, whole);
        }
    }

    pub(crate) fn show_angle(&mut self, angle: usize, whole: bool) {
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
                "{}번 각도로 전환 불가: 현재 각도, 촬영 안 된 구간, 잠긴 트랙 중 하나입니다",
                angle + 1
            );
        }
    }
}
#[cfg(test)]
#[path = "tests/quick.rs"]
mod tests;
