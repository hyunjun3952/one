//! Edits that change where cuts fall or how clips are grouped, and layering.
use crate::effects::clamp_sides;
use crate::{Clip, ClipEdits, Edge, MAX_TRACKS, Project, Time, Track, TrackKind, Transform, within};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

impl Transform {
    /// The nearest usable value. Not-a-number falls back to the default.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            x: within(self.x, 0.0, -2.0, 2.0),
            y: within(self.y, 0.0, -2.0, 2.0),
            scale: within(self.scale, 1.0, 0.05, 10.0),
            rotate: within(self.rotate, 0.0, -180.0, 180.0),
            crop: clamp_sides(self.crop),
        }
    }
}

impl Project {
    pub(crate) fn track_index(&self, clip: u32) -> Option<usize> {
        self.tracks.iter().position(|t| t.clips.iter().any(|c| c.id == clip))
    }

    pub(crate) fn clip_mut(&mut self, id: u32) -> Option<&mut Clip> {
        self.open_clips_where(move |c| c.id == id).next()
    }

    pub(crate) fn source_length(&self, media: u32) -> Time {
        self.media(media).map_or(Time::MAX / 2, |m| m.duration)
    }

    /// Gives every clip of these groups its own, so picture and sound move apart.
    pub fn unlink(&mut self, groups: &[u32]) -> bool {
        let mut members: HashMap<u32, usize> = groups.iter().map(|&g| (g, 0)).collect();
        for c in self.clips() {
            if let Some(n) = members.get_mut(&c.group) {
                *n += 1;
            }
        }
        // A locked member keeps the old group, so one other clip is enough to part from it.
        members.retain(|_, n| *n > 1);
        let mut next = self.next_id;
        for c in self.open_clips_where(|c| members.contains_key(&c.group)) {
            c.group = next;
            next += 1;
        }
        std::mem::replace(&mut self.next_id, next) != next
    }

    /// The groups of those of `clips` that edits may change.
    pub(crate) fn open_groups(&self, clips: &[u32]) -> HashSet<u32> {
        let ids: HashSet<u32> = clips.iter().copied().collect();
        let open = self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips);
        open.filter(|c| ids.contains(&c.id)).map(|c| c.group).collect()
    }

    /// Joins the groups of these clips into one.
    pub fn link(&mut self, clips: &[u32]) -> bool {
        let groups = self.open_groups(clips);
        if groups.len() < 2 {
            return false;
        }
        let Some(first) = clips.iter().find_map(|&id| Some(self.unlocked(id)?.group)) else {
            return false;
        };
        let groups = &groups;
        for c in self.open_clips_where(move |c| groups.contains(&c.group)) {
            c.group = first;
        }
        true
    }

    /// Moves the cut at one edge of a clip: one side gets longer as the other gets shorter.
    pub fn roll(&mut self, clip: u32, edge: Edge, to: Time) -> bool {
        let edits = self.rolled(clip, edge, to);
        self.place(edits)
    }

    /// `roll` as a result: both sides of every cut that moves.
    pub fn rolled(&self, clip: u32, edge: Edge, to: Time) -> ClipEdits {
        let Some(target) = self.unlocked(clip) else {
            return Vec::new();
        };
        let (group, at) = match edge {
            Edge::Start => (target.group, target.start),
            Edge::End => (target.group, target.end()),
        };
        let frame = self.rate.frame_time(1);
        let (mut low, mut high) = (0, Time::MAX);
        let mut pairs = Vec::new();
        for (index, track) in self.tracks.iter().enumerate().filter(|(_, t)| !t.locked) {
            let clip_at = |i: usize| track.clips.get(i).map(|c| (i, c));
            let left = clip_at(track.clips.partition_point(|c| c.end() < at)).filter(|(_, c)| c.end() == at);
            let right = clip_at(track.clips.partition_point(|c| c.start < at)).filter(|(_, c)| c.start == at);
            if !left.iter().chain(&right).any(|(_, c)| c.group == group) {
                continue;
            }
            // A linked track without a clip on both sides has no cut to move.
            let (Some((i, l)), Some((j, r))) = (left, right) else {
                continue;
            };
            // Footage need not end on a frame, but a cut does.
            let first = self.rate.ceil(at - r.head_room(self.source_length(r.media))).min(at);
            let last = at.saturating_add(l.tail_room(self.source_length(l.media)));
            low = low.max(l.start + frame).max(first);
            high = high.min(r.end() - frame).min(self.rate.floor(last).max(at));
            pairs.push((index, (i, l), (j, r)));
        }
        if pairs.is_empty() || low > high {
            return Vec::new();
        }
        let to = self.rate.snap(to).clamp(low, high);
        let mut edits = Vec::new();
        for (track, (i, l), (j, r)) in pairs {
            let (mut l, mut r) = (l.clone(), r.clone());
            if to != at {
                l.cut_end(l.end() - to);
                r.cut_start(to - r.start);
            }
            edits.extend([(track, i, l), (track, j, r)]);
        }
        edits
    }

    /// The clip, unless its track is locked.
    pub(crate) fn unlocked(&self, clip: u32) -> Option<&Clip> {
        let mut open = self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips);
        open.find(|c| c.id == clip)
    }

    /// Shows an earlier or later part of the source without moving the clip.
    pub fn slip(&mut self, clip: u32, delta: Time) -> bool {
        let edits = self.slipped(clip, delta);
        self.place(edits)
    }

    /// `slip` as a result: every member that has a source to slip.
    pub fn slipped(&self, clip: u32, delta: Time) -> ClipEdits {
        let Some(group) = self.unlocked(clip).map(|c| c.group) else {
            return Vec::new();
        };
        let (mut low, mut high) = (Time::MIN, Time::MAX);
        // A frozen member (title, still) shows one picture and has no source to slip.
        for c in self.open_group(group).filter(|c| c.speed != 0) {
            low = low.max(-c.source_in);
            high = high.min((self.source_length(c.media) - c.source_len() - c.source_in).max(0));
        }
        let delta = self.rate.snap(delta).clamp(low.min(0), high.max(0));
        let mut edits = Vec::new();
        for (track, t) in self.tracks.iter().enumerate().filter(|(_, t)| !t.locked) {
            let members = t.clips.iter().enumerate();
            for (i, c) in members.filter(|(_, c)| c.group == group && c.speed != 0) {
                let mut slipped = Clip {
                    source_in: c.source_in + delta,
                    ..c.clone()
                };
                // A frame of the drag that is back where it started changes nothing, keys included.
                if delta != 0 {
                    slipped.unsteady();
                }
                edits.push((track, i, slipped));
            }
        }
        edits
    }

    /// Moves a clip along its track; touching neighbours stretch and shrink to make room.
    pub fn slide(&mut self, clip: u32, delta: Time) -> bool {
        let edits = self.slid(clip, delta);
        self.place(edits)
    }

    /// `slide` as a result: every member and the neighbours that touch it.
    pub fn slid(&self, clip: u32, delta: Time) -> ClipEdits {
        let Some(group) = self.unlocked(clip).map(|c| c.group) else {
            return Vec::new();
        };
        let frame = self.rate.frame_time(1);
        let (mut low, mut high) = (Time::MIN, Time::MAX);
        // (track, clip, previous that touches it, next that touches it), as indices
        let mut moved = Vec::new();
        for (index, track) in self.tracks.iter().enumerate().filter(|(_, t)| !t.locked) {
            for (i, c) in track.clips.iter().enumerate().filter(|(_, c)| c.group == group) {
                let other = |(_, o): &(usize, &Clip)| o.group != group;
                let previous = track.clips[..i].iter().enumerate().rfind(other);
                let next = (i + 1..).zip(&track.clips[i + 1..]).find(other);
                low = low.max(-c.start);
                high = high.min(crate::TIMELINE_LIMIT - 1 - c.end());
                let previous = previous.and_then(|(p, o)| {
                    if o.end() < c.start {
                        low = low.max(o.end() - c.start);
                        return None;
                    }
                    low = low.max(o.start + frame - o.end());
                    high = high.min(o.tail_room(self.source_length(o.media)));
                    Some(p)
                });
                let next = next.and_then(|(n, o)| {
                    if o.start > c.end() {
                        high = high.min(o.start - c.end());
                        return None;
                    }
                    high = high.min(o.duration - frame);
                    low = low.max(-o.head_room(self.source_length(o.media)));
                    Some(n)
                });
                moved.push((index, i, previous, next));
            }
        }
        // Whole frames inside the limits, which come from source lengths that need not be.
        let low = if low == Time::MIN { low } else { self.rate.ceil(low) };
        let high = if high == Time::MAX { high } else { self.rate.floor(high) };
        let delta = self.rate.snap(delta).clamp(low.min(0), high.max(0));
        // By place: one neighbour may lie between two members and is then cut at both ends.
        let mut edits = std::collections::BTreeMap::new();
        for (track, i, previous, next) in moved {
            let clips = &self.tracks[track].clips;
            let mut edit = |i: usize, change: &dyn Fn(&mut Clip)| {
                change(edits.entry((track, i)).or_insert_with(|| clips[i].clone()));
            };
            edit(i, &|c| c.start += delta);
            if let Some(p) = previous {
                edit(p, &|o| {
                    if delta != 0 {
                        o.cut_end(-delta);
                    }
                });
            }
            if let Some(n) = next {
                edit(n, &|o| {
                    if delta != 0 {
                        o.cut_start(delta);
                    }
                });
            }
        }
        edits.into_iter().map(|((track, i), c)| (track, i, c)).collect()
    }

    /// Removes everything between `t` and the nearest cut before (`Start`) or after (`End`) it, on every track.
    /// Returns where the removed stretch began.
    pub fn ripple_trim(&mut self, t: Time, side: Edge) -> Option<Time> {
        let t = self.rate.snap(t);
        let open = || self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips);
        let cuts = open().flat_map(|c| [c.start, c.end()]).chain([0]);
        let (from, to) = match side {
            Edge::Start => (cuts.filter(|&c| c < t).max(), Some(t)),
            Edge::End => (Some(t), cuts.filter(|&c| c > t).min()),
        };
        let (from, to) = (from?, to?);
        // Nothing under the playhead means a gap, which is not what these keys are for.
        if !open().any(|c| c.start < to && c.end() > from) {
            return None;
        }
        // Exactly there: a cut between frames must not drag its neighbour into the removed stretch.
        self.remove_ranges(&[(from, to)]);
        Some(from)
    }

    /// Whether a new clip can go between `from` and `to` and be seen or heard.
    fn open_for(&self, track: usize, from: Time, to: Time, group: u32) -> bool {
        let t = &self.tracks[track];
        !t.muted && !t.locked && self.free(track, from, to, group)
    }

    /// Whether nothing on the track is between `from` and `to`.
    pub(crate) fn free(&self, track: usize, from: Time, to: Time, ignore: u32) -> bool {
        self.tracks[track].between(from, to).iter().all(|c| c.group == ignore)
    }

    pub fn tracks_of(&self, kind: TrackKind) -> Vec<usize> {
        (0..self.tracks.len())
            .filter(|&i| self.tracks[i].kind == kind)
            .collect()
    }

    pub fn add_track(&mut self, kind: TrackKind) -> usize {
        self.tracks.push(Track::new(kind));
        self.tracks.len() - 1
    }

    /// Drops every track without clips except the first video track, and except a track the user set up
    /// (a mix, mute, solo or lock): that is work, not clutter. Whether anything went.
    pub fn remove_empty_tracks(&mut self) -> bool {
        let first = self.tracks_of(TrackKind::Video).first().copied();
        let before = self.tracks.len();
        let mut i = 0;
        self.tracks.retain(|t| {
            i += 1;
            let set = t.muted || t.solo || t.locked || t.mix != Default::default();
            !t.clips.is_empty() || Some(i - 1) == first || set
        });
        self.tracks.len() != before
    }

    pub(crate) fn insert(&mut self, track: usize, clip: Clip) {
        let clips = &mut self.tracks[track].clips;
        let i = clips.partition_point(|c| c.start < clip.start);
        clips.insert(i, clip);
    }

    /// Puts the media at `at` over what is there: picture on a free video track above V1 and every picture there.
    pub fn overlay(&mut self, media: u32, at: Time) -> Option<u32> {
        let m = self.media(media)?.clone();
        let start = self.on_timeline(at);
        let duration = self.rate.whole_frames(m.new_clip().0);
        let end = start + duration;
        if end >= crate::TIMELINE_LIMIT {
            return None;
        }
        let group = self.id();
        let clip = |p: &mut Project, stream| p.file_clip(&m, stream, group, start, duration);
        if m.video.is_some() {
            let c = clip(self, 0);
            let track = self.track_above(start, end, 1);
            self.insert(track, c);
        }
        let mut used = Vec::new();
        for stream in 0..m.audio_streams {
            let c = clip(self, stream);
            let track = self
                .tracks_of(TrackKind::Audio)
                .into_iter()
                // Not under the music: a track that ducks would turn the new sound down.
                .find(|i| !used.contains(i) && self.tracks[*i].mix.duck == 0.0 && self.open_for(*i, start, end, group))
                .unwrap_or_else(|| self.add_track(TrackKind::Audio));
            used.push(track);
            self.insert(track, c);
        }
        Some(group)
    }

    /// Moves the pictures of each group one video track up (`by` = 1) or down (-1), in this order: one may need the
    /// place that another leaves. A group without room stays. Whether any moved.
    pub fn shift_track(&mut self, groups: &[u32], by: i32) -> bool {
        /// Where a clip ends, its group, and the track and index it had.
        type Place = (Time, u32, usize, usize);
        let mut video = self.tracks_of(TrackKind::Video);
        // Only places move until all is decided: moving clips about in long tracks takes far longer.
        let places = |&i: &usize| {
            let clips = self.tracks[i].clips.iter().enumerate();
            clips.map(|(n, c)| (c.start, (c.end(), c.group, i, n))).collect()
        };
        let mut rows: Vec<BTreeMap<Time, Place>> = video.iter().map(places).collect();
        // The row and start of each picture of a group.
        let mut members: HashMap<u32, Vec<(usize, Time)>> = groups.iter().map(|&g| (g, Vec::new())).collect();
        for (n, &i) in video.iter().enumerate().filter(|(_, i)| !self.tracks[**i].locked) {
            for c in &self.tracks[i].clips {
                if let Some(places) = members.get_mut(&c.group) {
                    places.push((n, c.start));
                }
            }
        }
        let mut changed = BTreeSet::new();
        for group in groups {
            let Some(places) = members.get_mut(group).filter(|p| !p.is_empty()) else {
                continue;
            };
            let to = |n: usize| n.checked_add_signed(by as isize);
            let fits = |&(n, start): &(usize, Time)| {
                let (Some(to), end) = (to(n), rows[n][&start].0) else {
                    return false;
                };
                let Some(row) = rows.get(to) else {
                    return rows.len() < MAX_TRACKS;
                };
                let mut there = row.range(..end).rev().map(|(_, p)| p).take_while(|p| p.0 > start);
                let open = video.get(to).is_none_or(|&i| !self.tracks[i].locked);
                open && there.all(|p| p.1 == *group)
            };
            if !places.iter().all(fits) {
                continue;
            }
            // All out first: two of one group may start together, one above the other.
            let taken: Vec<Option<Place>> = places.iter().map(|(n, start)| rows[*n].remove(start)).collect();
            for ((n, start), place) in places.iter_mut().zip(taken) {
                changed.insert(*n);
                *n = to(*n).unwrap_or(*n);
                changed.insert(*n);
                rows.resize_with(rows.len().max(*n + 1), BTreeMap::new);
                rows[*n].extend(place.map(|p| (*start, p)));
            }
        }
        let before: Vec<_> = self.tracks.iter().map(|t| t.clips.clone()).collect();
        while video.len() < rows.len() {
            video.push(self.add_track(TrackKind::Video));
        }
        for &n in &changed {
            let clips = rows[n].values().map(|&(.., track, i)| before[track][i].clone());
            self.tracks[video[n]].clips = clips.collect();
        }
        !changed.is_empty()
    }
}
