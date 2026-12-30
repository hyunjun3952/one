//! Playing, pausing and moving the playhead.
use super::*;

impl App {
    /// Stops playing. Every edit and jump of the user's that stops the timeline comes here, and a take that went on
    /// after it would no longer lie where it was spoken: it ends too.
    pub(crate) fn pause(&mut self) {
        self.end_take();
        self.stop_player();
    }

    fn stop_player(&mut self) {
        // The clock stops between two frames: stay on the one on screen, where a cut or a mark lands.
        if self.player.take().is_some() {
            let at = self.watched().rate.floor(self.head());
            *self.head_mut() = at;
        }
        self.resume = None;
    }

    /// Playback holds a copy of the project: an edit made while playing that can be heard restarts it.
    pub(crate) fn follow_edits(&mut self) {
        self.keep_source();
        if std::mem::take(&mut self.editor.steadied_away) {
            self.message =
                "손떨림 보정 키프레임을 지웠습니다. 그 클립에 직접 넣은 키프레임도 함께 사라졌습니다.".to_owned();
        }
        if self.followed != self.editor.revision() {
            self.followed = self.editor.revision();
            self.playhead = self.editor.clamp(self.playhead);
            // A source plays a project of its own, which no edit changes.
            let changed = self.player.as_ref().filter(|p| !p.sounds_like(self.editor.project()));
            let speed = changed.map(|p| p.speed).or(self.resume);
            let speed = speed.filter(|_| self.source.is_none());
            // A take is lined up with the playback it started with: that plays on, as it was.
            if speed.is_some() && self.recording.is_none() {
                self.pause();
                self.resume = speed;
            }
        }
        // A drag changes the project on every frame: do not reopen the audio device each time.
        if !self.editor.dragging()
            && let Some(speed) = self.resume.take()
            && (speed < 0 || !self.at_end())
        {
            self.play(speed);
        }
    }

    /// Moves the playhead with playback. Returns whether it is still playing.
    pub(crate) fn follow_player(&mut self) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        let (t, speed, lost) = (player.now(), player.speed, player.device_lost());
        // During a take the timeline may be made longer: what plays ends where it did.
        let duration = self.watched().duration().min(player.end());
        // Not the user's doing: a take goes on past the end of the film.
        if lost {
            self.stop_player();
        } else if t >= duration || t <= 0 && speed < 0 {
            *self.head_mut() = t.clamp(0, duration);
            self.stop_player();
        } else {
            *self.head_mut() = t;
            return true;
        }
        false
    }

    pub(crate) fn play(&mut self, speed: i32) {
        if self.watched().duration() == 0 {
            return;
        }
        if speed > 0 && self.at_end() {
            *self.head_mut() = 0;
        }
        let cycle = self.cycle_for(self.head(), speed, self.recording.is_some());
        self.player = Some(Player::start(
            self.watched_snapshot(),
            self.head(),
            speed,
            cycle,
            self.errors.clone(),
        ));
    }

    /// A take is one straight clip, so the picture it is spoken over does not go round.
    pub(crate) fn cycle_for(&self, start: Time, speed: i32, recording: bool) -> Option<(Time, Time)> {
        let looping = self.looping && !recording;
        cycle(looping, self.marks(), self.watched().duration(), start, speed)
    }

    pub(crate) fn restart_loop(&mut self) {
        if self.looping {
            self.restart();
        }
    }

    /// Starts playing again from here, so that a changed loop or in and out point takes hold.
    pub(crate) fn restart(&mut self) {
        // A take does not go round, so there is nothing new to take hold of.
        if self.player.is_some() && !self.recording() {
            self.seek(self.head());
        }
    }

    pub(crate) fn speed(&self) -> i32 {
        self.player.as_ref().map_or(0, |p| p.speed)
    }

    pub(crate) fn toggle_play(&mut self) {
        if self.player.is_some() || self.recording() {
            self.pause();
        } else {
            self.play(1);
        }
    }

    /// On the last frame or past it: playing forwards from here would start over.
    pub(crate) fn at_end(&self) -> bool {
        self.head() >= self.watched().duration() - self.watched().rate.frame_time(1)
    }

    pub(crate) fn seek(&mut self, t: Time) {
        let speed = self.speed();
        self.pause();
        let p = self.watched();
        let at = p.rate.snap(t.max(0)).clamp(0, p.duration());
        *self.head_mut() = at;
        if speed < 0 || speed > 0 && !self.at_end() {
            self.play(speed);
        }
    }

    pub(crate) fn step(&mut self, frames: i64) {
        let rate = self.watched().rate;
        self.pause();
        let at = rate.frame_time(rate.frame_at(self.head()) + frames);
        *self.head_mut() = at.clamp(0, self.watched().duration());
    }

    /// The nearest point before or after the playhead.
    pub(crate) fn jump(&mut self, points: impl Iterator<Item = Time>, forward: bool) {
        let (here, rate) = (self.head(), self.watched().rate);
        // Where `seek` stops: a point between two frames would be ahead of the playhead for ever.
        let points = points.map(|t| rate.snap(t));
        let found = if forward {
            points.filter(|&t| t > here).min()
        } else {
            points.filter(|&t| t < here).max()
        };
        if let Some(t) = found {
            self.seek(t);
        }
    }
}

/// J and L: start at normal speed, then double up to four times. The other key turns around.
pub(crate) fn faster(speed: i32, direction: i32) -> i32 {
    if speed.signum() == direction {
        (speed * 2).clamp(-4, 4)
    } else {
        direction
    }
}

/// The in and out point to go round while playing from `start`, when looping. No out point, an out point
/// before the in point, or nothing left between `start` and the end it is going towards: nothing to go round.
/// Only an out point: round from the start.
pub(crate) fn cycle(
    looping: bool,
    marks: (Option<Time>, Option<Time>),
    duration: Time,
    start: Time,
    speed: i32,
) -> Option<(Time, Time)> {
    let out = marks.1?.min(duration);
    let from = marks.0.unwrap_or(0);
    let ahead = if speed > 0 { start < out } else { start > from };
    (looping && from < out && ahead).then_some((from, out))
}
