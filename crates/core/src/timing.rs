//! Edits that change where cuts fall or how clips are grouped, and layering.
use crate::{Clip, Edge, Project, Time, Track, TrackKind, Transform};

impl Transform {
    /// The nearest usable value. Not-a-number falls back to the default.
    pub fn clamped(self) -> Self {
        let or = |v: f32, default: f32, low: f32, high: f32| if v.is_finite() { v.clamp(low, high) } else { default };
        let crop = self.crop.map(|c| or(c, 0.0, 0.0, 0.95));
        // Opposite sides together must leave something of the picture.
        let pair = |a: f32, b: f32| if a + b > 0.95 { (a, 0.95 - a) } else { (a, b) };
        let ((left, right), (top, bottom)) = (pair(crop[0], crop[2]), pair(crop[1], crop[3]));
        Self {
            x: or(self.x, 0.0, -2.0, 2.0),
            y: or(self.y, 0.0, -2.0, 2.0),
            scale: or(self.scale, 1.0, 0.05, 10.0),
            rotate: or(self.rotate, 0.0, -180.0, 180.0),
            crop: [left, top, right, bottom],
        }
    }
}

impl Project {
    fn track_index(&self, clip: u32) -> Option<usize> {
        self.tracks.iter().position(|t| t.clips.iter().any(|c| c.id == clip))
    }

    fn clip_mut(&mut self, id: u32) -> Option<&mut Clip> {
        self.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id)
    }

    fn source_length(&self, media: u32) -> Time {
        self.media(media).map_or(Time::MAX / 2, |m| m.duration)
    }

    /// Gives every clip of a group its own, so picture and sound move apart.
    pub fn unlink(&mut self, group: u32) -> bool {
        let ids: Vec<u32> = self.group(group).map(|c| c.id).collect();
        if ids.len() < 2 {
            return false;
        }
        for id in ids {
            let group = self.id();
            self.clip_mut(id).unwrap().group = group;
        }
        true
    }

    /// Joins the groups of these clips into one.
    pub fn link(&mut self, clips: &[u32]) -> bool {
        let groups: Vec<u32> = clips.iter().filter_map(|&id| Some(self.clip(id)?.group)).collect();
        let Some(&first) = groups.first() else { return false };
        if groups.iter().all(|&g| g == first) {
            return false;
        }
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            if groups.contains(&c.group) {
                c.group = first;
            }
        }
        true
    }

    /// Moves the cut at one edge of a clip: one side gets longer as the other gets shorter.
    pub fn roll(&mut self, clip: u32, edge: Edge, to: Time) -> bool {
        let Some(target) = self.clip(clip) else { return false };
        let (group, at) = match edge {
            Edge::Start => (target.group, target.start),
            Edge::End => (target.group, target.end()),
        };
        let frame = self.rate.frame_time(1);
        let (mut low, mut high) = (0, Time::MAX);
        let mut pairs = Vec::new();
        for track in &self.tracks {
            let left = track.clips.iter().find(|c| c.end() == at);
            let right = track.clips.iter().find(|c| c.start == at);
            if !left.iter().chain(&right).any(|c| c.group == group) {
                continue;
            }
            let (Some(l), Some(r)) = (left, right) else {
                return false;
            };
            low = low.max(l.start + frame).max(r.start - r.source_in);
            let left_source_end = (l.start + self.source_length(l.media) - l.source_in).max(at);
            high = high.min(r.end() - frame).min(left_source_end);
            pairs.push((l.id, r.id));
        }
        let to = self.rate.snap(to);
        if pairs.is_empty() || low > high || to.clamp(low, high) == at {
            return false;
        }
        let to = to.clamp(low, high);
        for (l, r) in pairs {
            let c = self.clip_mut(l).unwrap();
            c.duration = to - c.start;
            c.fade_out = c.fade_out.min(c.duration);
            c.fade_in = c.fade_in.min(c.duration);
            let c = self.clip_mut(r).unwrap();
            let delta = to - c.start;
            c.start = to;
            c.source_in += delta;
            c.duration -= delta;
            c.fade_out = c.fade_out.min(c.duration);
            c.fade_in = c.fade_in.min(c.duration);
        }
        true
    }

    /// Shows an earlier or later part of the source without moving the clip.
    pub fn slip(&mut self, clip: u32, delta: Time) -> bool {
        let Some(group) = self.clip(clip).map(|c| c.group) else {
            return false;
        };
        let (mut low, mut high) = (Time::MIN, Time::MAX);
        for c in self.group(group) {
            low = low.max(-c.source_in);
            high = high.min((self.source_length(c.media) - c.duration - c.source_in).max(0));
        }
        let delta = self.rate.snap(delta).clamp(low.min(0), high.max(0));
        if delta == 0 {
            return false;
        }
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            if c.group == group {
                c.source_in += delta;
            }
        }
        true
    }

    /// Moves a clip along its track; touching neighbours stretch and shrink to make room.
    pub fn slide(&mut self, clip: u32, delta: Time) -> bool {
        let Some(group) = self.clip(clip).map(|c| c.group) else {
            return false;
        };
        let frame = self.rate.frame_time(1);
        let (mut low, mut high) = (Time::MIN, Time::MAX);
        // (clip, previous that touches it, next that touches it)
        let mut moved = Vec::new();
        for track in &self.tracks {
            for c in track.clips.iter().filter(|c| c.group == group) {
                let others = || track.clips.iter().filter(|o| o.group != group);
                let previous = others().filter(|o| o.end() <= c.start).max_by_key(|o| o.start);
                let next = others().filter(|o| o.start >= c.end()).min_by_key(|o| o.start);
                low = low.max(-c.start);
                let previous = previous.and_then(|o| {
                    if o.end() < c.start {
                        low = low.max(o.end() - c.start);
                        return None;
                    }
                    low = low.max(o.start + frame - o.end());
                    high = high.min((self.source_length(o.media) - o.source_in - o.duration).max(0));
                    Some(o.id)
                });
                let next = next.and_then(|o| {
                    if o.start > c.end() {
                        high = high.min(o.start - c.end());
                        return None;
                    }
                    high = high.min(o.duration - frame);
                    low = low.max(-o.source_in);
                    Some(o.id)
                });
                moved.push((c.id, previous, next));
            }
        }
        // Whole frames inside the limits, which come from source lengths that need not be.
        let up = |t: Time| self.rate.frame_time(self.rate.frame_at(t - 1) + 1);
        let low = if low == Time::MIN { low } else { up(low) };
        let high = if high == Time::MAX {
            high
        } else {
            self.rate.frame_time(self.rate.frame_at(high))
        };
        let delta = self.rate.snap(delta).clamp(low.min(0), high.max(0));
        if delta == 0 {
            return false;
        }
        for (id, previous, next) in moved {
            self.clip_mut(id).unwrap().start += delta;
            if let Some(o) = previous.and_then(|id| self.clip_mut(id)) {
                o.duration += delta;
                o.fade_in = o.fade_in.min(o.duration);
                o.fade_out = o.fade_out.min(o.duration);
            }
            if let Some(o) = next.and_then(|id| self.clip_mut(id)) {
                o.start += delta;
                o.source_in += delta;
                o.duration -= delta;
                o.fade_in = o.fade_in.min(o.duration);
                o.fade_out = o.fade_out.min(o.duration);
            }
        }
        true
    }

    /// Removes everything between `t` and the nearest cut before (`Start`) or after (`End`) it, on every track.
    /// Returns where the removed stretch began.
    pub fn ripple_trim(&mut self, t: Time, side: Edge) -> Option<Time> {
        let t = self.rate.snap(t);
        let cuts = self.clips().flat_map(|c| [c.start, c.end()]).chain([0]);
        let (from, to) = match side {
            Edge::Start => (cuts.filter(|&c| c < t).max(), Some(t)),
            Edge::End => (Some(t), cuts.filter(|&c| c > t).min()),
        };
        let (from, to) = (from?, to?);
        // Nothing under the playhead means a gap, which is not what these keys are for.
        if !self.clips().any(|c| c.start < to && c.end() > from) {
            return None;
        }
        // Exactly there: a cut between frames must not drag its neighbour into the removed stretch.
        self.split_at(from, None);
        self.split_at(to, None);
        for track in &mut self.tracks {
            track.clips.retain(|c| c.end() <= from || c.start >= to);
            for c in track.clips.iter_mut().filter(|c| c.start >= to) {
                c.start -= to - from;
            }
        }
        self.shift_markers(to, to - from);
        Some(from)
    }

    /// Whether a new clip can go between `from` and `to` and be seen or heard.
    fn open_for(&self, track: usize, from: Time, to: Time, group: u32) -> bool {
        !self.tracks[track].muted && self.free(track, from, to, group)
    }

    /// Whether nothing on the track is between `from` and `to`.
    fn free(&self, track: usize, from: Time, to: Time, ignore: u32) -> bool {
        self.tracks[track]
            .clips
            .iter()
            .all(|c| c.group == ignore || c.end() <= from || c.start >= to)
    }

    fn tracks_of(&self, kind: TrackKind) -> Vec<usize> {
        (0..self.tracks.len())
            .filter(|&i| self.tracks[i].kind == kind)
            .collect()
    }

    fn new_track(&mut self, kind: TrackKind) -> usize {
        self.tracks.push(Track {
            kind,
            muted: false,
            clips: Vec::new(),
        });
        self.tracks.len() - 1
    }

    fn insert(&mut self, track: usize, clip: Clip) {
        let clips = &mut self.tracks[track].clips;
        let i = clips.partition_point(|c| c.start < clip.start);
        clips.insert(i, clip);
    }

    /// Puts the media at `at` over what is there: picture on a free video track above V1.
    pub fn overlay(&mut self, media: u32, at: Time) -> Option<u32> {
        let m = self.media(media)?.clone();
        let start = self.rate.snap(at.max(0));
        let duration = self
            .rate
            .frame_time(self.rate.frame_at(m.duration))
            .max(self.rate.frame_time(1));
        let end = start + duration;
        let group = self.id();
        let clip = |p: &mut Project, stream| Clip {
            id: p.id(),
            media,
            stream,
            group,
            start,
            source_in: 0,
            duration,
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transform: Transform::default(),
        };
        if m.video.is_some() {
            let c = clip(self, 0);
            let track = self
                .tracks_of(TrackKind::Video)
                .into_iter()
                .skip(1)
                .find(|&i| self.open_for(i, start, end, group))
                .unwrap_or_else(|| self.new_track(TrackKind::Video));
            self.insert(track, c);
        }
        let mut used = Vec::new();
        for stream in 0..m.audio_streams {
            let c = clip(self, stream);
            let track = self
                .tracks_of(TrackKind::Audio)
                .into_iter()
                .find(|i| !used.contains(i) && self.open_for(*i, start, end, group))
                .unwrap_or_else(|| self.new_track(TrackKind::Audio));
            used.push(track);
            self.insert(track, c);
        }
        Some(group)
    }

    /// Moves the picture of a group one video track up (`by` = 1) or down (-1).
    pub fn shift_track(&mut self, group: u32, by: i32) -> bool {
        let mut video = self.tracks_of(TrackKind::Video);
        let mut moves = Vec::new();
        for c in self.group(group) {
            let from = self.track_index(c.id).unwrap();
            let Some(n) = video.iter().position(|&i| i == from) else {
                continue;
            };
            let Some(to) = n.checked_add_signed(by as isize) else {
                return false;
            };
            if to < video.len() && !self.free(video[to], c.start, c.end(), group) {
                return false;
            }
            moves.push((c.id, from, to));
        }
        if moves.is_empty() {
            return false;
        }
        for (id, from, to) in moves {
            while to >= video.len() {
                video.push(self.new_track(TrackKind::Video));
            }
            let i = self.tracks[from].clips.iter().position(|c| c.id == id).unwrap();
            let clip = self.tracks[from].clips.remove(i);
            self.insert(video[to], clip);
        }
        // Empty video tracks on top are of no use.
        while self.tracks_of(TrackKind::Video).len() > 1 {
            let top = *self.tracks_of(TrackKind::Video).last().unwrap();
            if !self.tracks[top].clips.is_empty() {
                break;
            }
            self.tracks.remove(top);
        }
        true
    }
}
