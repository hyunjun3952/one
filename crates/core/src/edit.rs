use crate::file::SIDES;
use crate::subtitle::CUE_LIMIT;
use crate::{
    Clip, ClipEdits, Cue, Generated, MAX_CLIP_VOLUME, Marker, Media, Project, Rate, Time, Track, TrackKind, Transform,
    VideoInfo, same_path,
};
use anyhow::{Result, ensure};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Start,
    End,
}

impl Project {
    pub fn add_media(&mut self, path: PathBuf, duration: Time, video: Option<VideoInfo>, audio_streams: u32) -> u32 {
        if let Some(m) = self.media.iter().find(|m| same_path(&m.path, &path)) {
            return m.id;
        }
        let id = self.id();
        self.media.push(Media {
            id,
            path,
            duration,
            video,
            audio_streams,
            bin: String::new(),
            tags: Vec::new(),
            generated: None,
            matte: None,
        });
        id
    }

    /// Whether a clip shows it or could be switched to it, here or in a nested sequence.
    pub fn media_in_use(&self, media: u32) -> bool {
        let file = self.media(media).filter(|m| m.generated.is_none());
        self.uses(media, file.map(|m| m.path.as_path()))
    }

    /// `media_in_use` for a file at `path`: imported inside a sequence it has an id of its own there.
    fn uses(&self, media: u32, path: Option<&Path>) -> bool {
        self.media.iter().any(|m| {
            if let Some(Generated::Sequence(inner)) = &m.generated
                && inner.uses(media, path)
            {
                return true;
            }
            let angles = self.angles(m.id).unwrap_or_default();
            (m.id == media || m.generated.is_none() && path.is_some_and(|p| same_path(&m.path, p)))
                && (self.clips()).any(|c| c.media == m.id || angles.iter().any(|a| a.media == c.media))
        })
    }

    pub fn remove_media(&mut self, media: u32) -> bool {
        if self.media_in_use(media) {
            return false;
        }
        for set in &mut self.multicams {
            set.retain(|a| a.media != media);
        }
        self.multicams.retain(|set| set.len() > 1);
        let before = self.media.len();
        self.media.retain(|m| m.id != media);
        self.media.len() != before
    }

    /// Clips keep their times, but for cuts that go to the nearest frame of another rate.
    pub fn set_format(&mut self, size: (u32, u32), rate: Rate) {
        (self.size, self.format_chosen) = (canvas(size), true);
        self.set_rate(rate);
    }

    fn set_rate(&mut self, rate: Rate) {
        if rate == self.rate {
            return;
        }
        self.rate = rate;
        for track in self.tracks.iter_mut().filter(|t| !t.locked) {
            cut_on_frames(&mut track.clips, rate);
        }
    }

    /// Puts the media at the end of the timeline: picture on V1, each audio stream on its own track.
    pub fn append(&mut self, media: u32) -> Option<u32> {
        let length = self.media(media)?.new_clip().0;
        self.append_range(media, 0, length)
    }

    /// Like `append`, with only `from..to` of the source.
    pub fn append_range(&mut self, media: u32, from: Time, to: Time) -> Option<u32> {
        let m = self.media(media)?.clone();
        let (from, length) = inside(&m, from, to)?;
        self.take_format(&m);
        let start = self.end_frame();
        self.lay(&m, start, from, length)
    }

    /// Puts `from..to` of the source at `at`. What is there and after moves on, all tracks by the same
    /// amount so they stay in sync.
    pub fn insert_range(&mut self, media: u32, from: Time, to: Time, at: Time) -> Option<u32> {
        let m = self.media(media)?.clone();
        let (from, length) = inside(&m, from, to)?;
        // The gap pushes everything after it back by its length: that must still be a time a project holds.
        let gap = self.rate.whole_frames(length);
        if self.reach().checked_add(gap).is_none_or(|end| end >= CUE_LIMIT) {
            return None;
        }
        self.take_format(&m);
        let at = self.on_timeline(at);
        let start = if at >= self.duration() { self.end_frame() } else { at };
        self.split_at(start, None);
        self.open_gap(start, self.rate.whole_frames(length), &[]);
        self.lay(&m, start, from, length)
    }

    /// A project of this one file, whole, to look at before putting a part of it on the timeline. The
    /// media keeps its id.
    pub fn source(&self, media: u32) -> Option<Project> {
        let mut p = Project {
            media: vec![self.media(media)?.clone()].into(),
            next_id: self.next_id,
            ..Project::default()
        };
        p.append(media)?;
        Some(p)
    }

    /// The first picture on the timeline decides the output format.
    fn take_format(&mut self, m: &Media) {
        let filmed = (self.pictures()).any(|c| self.media(c.media).is_some_and(Media::is_footage));
        if !self.format_chosen
            && !filmed
            && !m.is_still()
            && let Some(v) = &m.video
        {
            self.set_rate(v.rate);
            self.size = canvas((v.width & !1, v.height & !1));
        }
    }

    /// The frame boundary nearest to `at` where something new can be put, whatever is asked for.
    pub(crate) fn on_timeline(&self, at: Time) -> Time {
        self.rate.snap(at.clamp(0, crate::TIMELINE_LIMIT / 2))
    }

    /// Where the last clip, subtitle or marker ends: what an edit that pushes everything back must leave in range.
    pub(crate) fn reach(&self) -> Time {
        let cues = self.subtitles.last().map_or(0, Cue::end);
        self.duration().max(cues).max(self.markers.last().map_or(0, |m| m.at))
    }

    /// The first frame boundary at or after the end: rounding to the nearest would overlap.
    fn end_frame(&self) -> Time {
        self.rate.ceil(self.duration())
    }

    /// A clip of one stream of a file, at the speed a new clip of it has.
    pub(crate) fn file_clip(&mut self, m: &Media, stream: u32, group: u32, start: Time, duration: Time) -> Clip {
        let mut c = Clip::new(self.id(), m.id, stream, group, start, duration);
        c.speed = m.new_clip().1;
        c
    }

    fn lay(&mut self, m: &Media, start: Time, from: Time, length: Time) -> Option<u32> {
        let duration = self.rate.whole_frames(length);
        // Nothing is laid where the project could not hold it: its length is a sum of such times.
        if start
            .checked_add(duration)
            .is_none_or(|end| end >= crate::TIMELINE_LIMIT)
        {
            return None;
        }
        let group = self.id();
        let clip = |p: &mut Project, stream| {
            let mut c = p.file_clip(m, stream, group, start, duration);
            c.source_in = from;
            c
        };
        if m.video.is_some() {
            let c = clip(self, 0);
            let v = self.track_of(TrackKind::Video, 0);
            self.insert(v, c);
        }
        for stream in 0..m.audio_streams {
            let c = clip(self, stream);
            let a = self.track_of(TrackKind::Audio, stream as usize);
            self.insert(a, c);
        }
        Some(group)
    }

    /// Index of the n-th track of a kind, creating tracks as needed.
    fn track_of(&mut self, kind: TrackKind, n: usize) -> usize {
        loop {
            let open = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.kind == kind && !t.locked);
            if let Some((i, _)) = { open }.nth(n) {
                return i;
            }
            self.tracks.push(Track::new(kind));
        }
    }

    pub fn group(&self, group: u32) -> impl Iterator<Item = &Clip> {
        self.clips().filter(move |c| c.group == group)
    }

    /// Cuts every clip under `t`, or only those of one group. Right halves form new groups, with what is linked to
    /// them and starts after the cut.
    pub fn split(&mut self, t: Time, only: Option<u32>) -> bool {
        self.split_at(self.rate.snap(t), only)
    }

    /// Like `split`, at exactly `t`.
    pub(crate) fn split_at(&mut self, t: Time, only: Option<u32>) -> bool {
        // A right half would start where no project can hold a clip.
        if t >= crate::TIMELINE_LIMIT {
            return false;
        }
        let mut new_groups: Vec<(u32, u32)> = Vec::new();
        let mut next_id = self.next_id;
        let mut take = || {
            next_id += 1;
            next_id - 1
        };
        for track in self.tracks.iter_mut().filter(|t| !t.locked) {
            let Some(i) = track.index_at(t) else { continue };
            let c = &track.clips[i];
            if c.start == t || only.is_some_and(|g| c.group != g) {
                continue;
            }
            let left = &mut track.clips[i];
            let mut right = left.cut_at(t);
            right.id = take();
            right.group = match new_groups.iter().find(|(old, _)| *old == left.group) {
                Some(&(_, new)) => new,
                None => {
                    let new = take();
                    new_groups.push((left.group, new));
                    new
                }
            };
            track.clips.insert(i + 1, right);
        }
        self.next_id = next_id;
        let right = |group| new_groups.iter().find(|(old, _)| *old == group).map(|&(_, new)| new);
        for c in self.open_clips_where(|c| c.start >= t && right(c.group).is_some()) {
            c.group = right(c.group).unwrap_or(c.group);
        }
        if !new_groups.is_empty() {
            self.separate_titles();
        }
        !new_groups.is_empty()
    }

    /// Removes groups. With `ripple`, later clips close each gap, all tracks by the same amount so they stay in sync.
    pub fn delete(&mut self, groups: &[u32], ripple: bool) -> bool {
        let gone: HashSet<u32> = groups.iter().copied().collect();
        let mut spans = HashMap::<u32, (Time, Time)>::new();
        for c in self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips) {
            if gone.contains(&c.group) {
                let span = spans.entry(c.group).or_insert((c.start, c.end()));
                *span = (span.0.min(c.start), span.1.max(c.end()));
            }
        }
        if spans.is_empty() {
            return false;
        }
        let mut spans: Vec<(Time, Time, u32)> = spans.into_iter().map(|(g, (from, to))| (from, to, g)).collect();
        spans.sort_unstable();
        if ripple {
            // Latest first, so that closing one gap does not move the ones still to go.
            self.ripple_delete(spans.into_iter().rev().map(|s| s.2));
        } else {
            self.remove_open(|c| gone.contains(&c.group));
        }
        self.drop_unused();
        true
    }

    /// The clips that begin before `at` but play with a linked one starting there or later, which an edit that moves
    /// the later one must move too: the sound of a film may begin before its picture. So must what plays with those in
    /// turn. Not those that end before `at` and have no room to go `later`, and not those in `but`.
    pub(crate) fn carried(&self, at: Time, later: Time, but: &[u32]) -> Vec<u32> {
        let open = || self.tracks.iter().filter(|t| !t.locked);
        let goes_on = |c: &Clip| {
            open().any(|t| {
                let mut there = t.between(at, c.end()).iter();
                there.any(|o| o.group == c.group && o.start >= at)
            })
        };
        let mut along: Vec<&Clip> = open()
            .filter_map(|t| t.clip_at(at))
            .filter(|c| c.start < at && !but.contains(&c.id) && goes_on(c))
            .collect();
        let mut found = 0;
        while found < along.len() {
            found = along.len();
            for track in open() {
                // From the last one, which makes room for the one before it.
                let mut free = Time::MAX;
                for c in track.clips.iter().rev().filter(|c| c.start < at) {
                    let with = |a: &&Clip| a.group == c.group && a.start < c.end() && c.start < a.end();
                    let mut goes = along.iter().any(|a| a.id == c.id);
                    if !goes && !but.contains(&c.id) && c.end().saturating_add(later) <= free && along.iter().any(with)
                    {
                        along.push(c);
                        goes = true;
                    }
                    free = if goes { Time::MAX } else { c.start };
                }
            }
        }
        along.iter().map(|c| c.id).collect()
    }

    /// Moves everything from `to` on up by `to - from`, or by as much as every track has room for, and the clips
    /// `along` with it, see [`Self::carried`].
    /// Nothing moves when no clip comes after `to`. Subtitles and markers stay with the pictures under `lowest`, the
    /// track the gap was made on (a title deleted over a longer recording leaves the words on that recording as
    /// they were), see [`Self::staying`].
    pub(crate) fn close_gap(&mut self, from: Time, to: Time, lowest: Option<usize>, along: &[u32]) -> Time {
        let moves = |c: &Clip| c.start >= to || along.contains(&c.id);
        let mut shift = to - from;
        let mut later_any = false;
        // Where what moves begins: words said in a clip that comes along are not those of the gap.
        let mut edge = to;
        for track in self.tracks.iter().filter(|t| !t.locked) {
            // Where the last clip ends that stays, for the one after it.
            let mut before = Some(0);
            for c in &track.clips {
                if !moves(c) {
                    before = Some(c.end());
                } else if let Some(before) = before.take() {
                    later_any = true;
                    let floor = if c.start < to { before } else { before.max(from) };
                    shift = shift.min(c.start - floor);
                    edge = edge.min(c.start);
                }
            }
        }
        let (until, next) = self.staying(lowest, from, to, along);
        if let Some(next) = next {
            shift = shift.min(next - until);
        }
        let shift = if later_any { shift.max(0) } else { 0 };
        let edge = edge.max(from + shift);
        let said = |_: &str| true;
        if until <= edge - shift {
            self.cut_time(&[(edge - shift, edge)], said);
        } else if next.is_some() {
            self.cut_time(&[(until, until + shift)], said);
        } else if until < to {
            self.cut_time(&[(until, to)], said);
        }
        for clip in self.open_clips_where(moves) {
            clip.start -= shift;
        }
        shift
    }

    /// Moves everything from `at` on, and the clips `along`, later by `by`. Subtitles and markers stay with the
    /// pictures that do, and so do later ones when no other picture follows, see [`Self::staying`].
    pub(crate) fn open_gap(&mut self, at: Time, by: Time, along: &[u32]) {
        let lowest = self.lowest_picture(|c| c.start >= at);
        let (until, next) = self.staying(lowest, at, at, along);
        let mut open = self.tracks.iter().filter(|t| !t.locked);
        let goes_on = open.any(|t| t.clips.iter().any(|c| c.start == at));
        for clip in self.open_clips_where(|c| c.start >= at || along.contains(&c.id)) {
            clip.start += by;
        }
        if until > at && next.is_none() {
            return;
        }
        // Asked first: writing copies them, and most edits near the end move none.
        if self.markers.last().is_some_and(|m| m.at >= until) {
            for m in self.markers.iter_mut().filter(|m| m.at >= until) {
                m.at += by;
            }
        }
        // What is said across the gap ends at it, and goes on after it if what is heard there does.
        let across = self.subtitles.iter().position(|c| c.start < at && c.end() > at);
        if let Some(i) = across.filter(|_| until == at) {
            let mut rest = self.subtitles[i].clone();
            let said = at - rest.start;
            self.subtitles[i].duration = said;
            if goes_on {
                (rest.start, rest.duration) = (at, rest.duration - said);
                rest.words.iter_mut().for_each(|w| *w -= said);
                self.subtitles.insert(i + 1, rest);
            }
        }
        if self.subtitles.last().is_some_and(|c| c.start >= until) {
            for c in self.subtitles.iter_mut().filter(|c| c.start >= until) {
                c.start += by;
            }
        }
    }

    pub fn toggle_marker(&mut self, t: Time) {
        let t = self.on_timeline(t);
        // A marker need not stand on a frame: speed and rate changes move them.
        match self.marker_at(t) {
            Some(i) => drop(self.markers.remove(i)),
            None => {
                let i = self.markers.partition_point(|m| m.at < t);
                self.markers.insert(i, Marker::new(t));
            }
        }
    }

    /// The first free place for `clips` (each with its track) at `delta` or further `later` or earlier. Each step
    /// goes past what is in the way, so a track without a gap is walked once.
    fn free_place(clips: &[(&Track, &Clip)], groups: &BTreeSet<u32>, delta: Time, later: bool) -> Option<Time> {
        let (start, end) = extent(clips)?;
        let (low, high) = (-start, crate::TIMELINE_LIMIT - 1 - end);
        let mut delta = delta;
        while (low..=high).contains(&delta) {
            let past = clips.iter().filter_map(|(track, c)| {
                let mut there = track.between(c.start + delta, c.end() + delta).iter();
                // What is between two clips in the way is too short, so the furthest of them counts.
                if later {
                    there.rfind(|o| !groups.contains(&o.group)).map(|o| o.end() - c.start)
                } else {
                    there.find(|o| !groups.contains(&o.group)).map(|o| o.start - c.end())
                }
            });
            match if later { past.max() } else { past.min() } {
                Some(next) => delta = next,
                None => return Some(delta),
            }
        }
        None
    }

    /// Writes the clips of a `trimmed`, `rolled`, `slipped`, `slid` or `moved` result, made from this project
    /// or from an earlier state of the same drag. True when that changed anything.
    pub fn place(&mut self, edits: ClipEdits) -> bool {
        let mut changed = false;
        let mut unordered = Vec::new();
        for (track, hint, clip) in edits {
            let clips = &self.tracks[track].clips;
            // An earlier frame of a move may have taken the clip past others.
            let there = match clips.get(hint) {
                Some(c) if c.id == clip.id => Some(hint),
                _ => clips.iter().position(|c| c.id == clip.id),
            };
            let Some(i) = there else {
                let Some(from) = self.track_index(clip.id) else {
                    continue;
                };
                self.tracks[from].clips.retain(|c| c.id != clip.id);
                self.tracks[track].clips.push(clip);
                unordered.push(track);
                changed = true;
                continue;
            };
            if clips[i] != clip {
                if clips[i].start != clip.start && !unordered.contains(&track) {
                    unordered.push(track);
                }
                self.tracks[track].clips[i] = clip;
                changed = true;
            }
        }
        for track in unordered {
            let clips = &mut self.tracks[track].clips;
            if !clips.is_sorted_by_key(|c| c.start) {
                clips.sort_by_key(|c| c.start);
            }
        }
        changed
    }

    /// Moves a group by `delta`, or to the free position nearest to that. Returns the delta used.
    pub fn move_group(&mut self, group: u32, delta: Time) -> Time {
        let (best, edits) = self.moved(&[group], delta, None);
        self.place(edits);
        best
    }

    /// Where the clips of each track go when `clip` goes on `track`: the members of `groups` on tracks of that kind go
    /// up or down by as many. None when one would get to a locked track or past the last one.
    fn lanes(&self, groups: &BTreeSet<u32>, clip: u32, track: usize) -> Option<Vec<usize>> {
        let from = self.track_index(clip)?;
        let same = self.tracks_of(self.tracks[from].kind);
        let place = |track| same.iter().position(|&i| i == track);
        let by = place(track)?.cast_signed() - place(from)?.cast_signed();
        let mut lanes: Vec<usize> = (0..self.tracks.len()).collect();
        for (n, &i) in same.iter().enumerate() {
            let t = &self.tracks[i];
            if !t.locked && t.clips.iter().any(|c| groups.contains(&c.group)) {
                let to = *same.get(n.checked_add_signed(by)?)?;
                if self.tracks[to].locked {
                    return None;
                }
                lanes[i] = to;
            }
        }
        Some(lanes)
    }

    /// `move_group` for several groups at once, as a result: the delta used and every member, moved by it.
    /// `onto` is a clip and the track it is to go on, see [`Self::lanes`]: what is linked to it of the other kind stays
    /// on its own track, and so does everything where they cannot all go.
    pub fn moved(&self, groups: &[u32], delta: Time, onto: Option<(u32, usize)>) -> (Time, ClipEdits) {
        // Asked for every clip on every frame of a drag, mostly about one group: hashing took longer than the rest.
        let groups: BTreeSet<u32> = groups.iter().copied().collect();
        let lanes = onto
            .and_then(|(clip, track)| self.lanes(&groups, clip, track))
            .unwrap_or_else(|| (0..self.tracks.len()).collect());
        let open = self.tracks.iter().zip(&lanes).filter(|(t, _)| !t.locked);
        let members: Vec<(usize, usize, &Clip)> = open
            .flat_map(|(t, &to)| t.clips.iter().enumerate().map(move |(i, c)| (to, i, c)))
            .filter(|(.., c)| groups.contains(&c.group))
            .collect();
        let clips: Vec<(&Track, &Clip)> = members.iter().map(|&(to, _, c)| (&self.tracks[to], c)).collect();
        let Some((start, end)) = extent(&clips) else {
            return (0, Vec::new());
        };
        // Further than a project can hold is right after everything.
        let delta = if delta < crate::TIMELINE_LIMIT - end {
            delta.max(-start)
        } else {
            self.duration() - start
        };
        let places = [false, true].map(|later| Self::free_place(&clips, &groups, delta, later));
        let best = places
            .into_iter()
            .flatten()
            .min_by_key(|d| (d - delta).abs())
            .unwrap_or(0);
        let moved = |c: &Clip| Clip {
            start: c.start + best,
            ..c.clone()
        };
        (best, members.into_iter().map(|(to, i, c)| (to, i, moved(c))).collect())
    }

    /// Drags one edge of a clip to `to`. Group members sharing that edge follow.
    pub fn trim(&mut self, clip: u32, edge: Edge, to: Time) -> bool {
        let edits = self.trimmed(clip, edge, to);
        self.place(edits)
    }

    /// Trim results by track and clip index, including the originals when dragged back to the starting edge.
    pub fn trimmed(&self, clip: u32, edge: Edge, to: Time) -> ClipEdits {
        let Some(target) = self.unlocked(clip) else {
            return Vec::new();
        };
        let at = |c: &Clip| match edge {
            Edge::Start => c.start,
            Edge::End => c.end(),
        };
        let edge_at = at(target);
        let sample = match edge {
            Edge::Start => edge_at,
            Edge::End => edge_at.saturating_sub(1),
        };
        let frame = self.rate.frame_time(1);
        let mut members = Vec::new();
        // Allowed range for the edge: the tightest limit among all members.
        let (mut low, mut high) = (0, Time::MAX);
        for (track_index, track) in self.tracks.iter().enumerate().filter(|(_, t)| !t.locked) {
            let Some(i) = track.index_at(sample) else { continue };
            let c = &track.clips[i];
            if c.group != target.group || at(c) != edge_at {
                continue;
            }
            members.push((track_index, i, c.clone()));
            let source = self.source_length(c.media);
            match edge {
                Edge::Start => {
                    let previous = i.checked_sub(1).map_or(0, |p| track.clips[p].end());
                    // Footage need not end on a frame, but a cut does.
                    let first = self.rate.ceil(c.start - c.head_room(source)).min(c.start);
                    low = low.max(previous).max(first);
                    high = high.min(c.end() - frame);
                }
                Edge::End => {
                    let next = track.clips.get(i + 1).map(|o| o.start);
                    low = low.max(c.start + frame);
                    // The last source frame may be partial: never force a clip shorter than it already is.
                    let last = self
                        .rate
                        .floor(c.end().saturating_add(c.tail_room(source)))
                        .max(c.end());
                    high = high
                        .min(next.unwrap_or(Time::MAX))
                        .min(last)
                        // A frozen clip stretches as far as asked, but not past what a project can hold.
                        .min(crate::TIMELINE_LIMIT - 1);
                }
            }
        }
        if low > high {
            return Vec::new();
        }
        let to = self.rate.snap(to).clamp(low, high);
        if to == edge_at {
            return members;
        }
        for (_, _, c) in &mut members {
            match edge {
                Edge::Start => c.cut_start(to - c.start),
                Edge::End => c.cut_end(c.end() - to),
            }
        }
        members
    }

    pub fn set_sound(&mut self, clip: u32, volume: f32, fade_in: Time, fade_out: Time) {
        if let Some(c) = self.clip_mut(clip) {
            c.volume = crate::within(volume, 1.0, 0.0, MAX_CLIP_VOLUME);
            c.fade_in = fade_in.clamp(0, c.duration);
            c.fade_out = fade_out.clamp(0, c.duration);
        }
    }

    /// The nearest clip edge or `extra` point within `within` of `t`, else `t`.
    /// Looks only at the clips and markers near `t`: a clip with an edge in reach overlaps the reach.
    pub fn snap(&self, t: Time, within: Time, skip_groups: &[u32], extra: &[Time]) -> Time {
        let (from, to) = (t.saturating_sub(within), t.saturating_add(within));
        let markers = &self.markers[self.markers.partition_point(|m| m.at < from)..];
        self.tracks
            .iter()
            .flat_map(|track| track.between(from, to.saturating_add(1)))
            .filter(|c| !skip_groups.contains(&c.group))
            .flat_map(|c| [c.start, c.end()])
            .chain(extra.iter().copied())
            .chain(markers.iter().take_while(|m| m.at <= to).map(|m| m.at))
            .chain([0])
            .filter(|p| (p - t).abs() <= within)
            .min_by_key(|p| (p - t).abs())
            .unwrap_or(t)
    }
}

impl Project {
    pub fn set_transform(&mut self, clip: u32, to: Transform) {
        if let Some(c) = self.clip_mut(clip) {
            c.transform = to.clamped();
        }
    }

    pub fn set_bin(&mut self, media: u32, bin: &str) {
        if let Some(m) = self.media_mut(media) {
            m.bin = bin.trim().to_owned();
        }
    }

    pub fn set_media_tags(&mut self, media: u32, tags: &str) {
        if let Some(m) = self.media_mut(media) {
            let mut seen = HashSet::new();
            m.tags = tags
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty() && seen.insert(tag.to_lowercase()))
                .map(str::to_owned)
                .collect();
        }
    }

    /// Points a media entry at another file, which must have everything the clips use, nested ones
    /// included. Refused, it changes nothing.
    pub fn relink(
        &mut self,
        media: u32,
        path: PathBuf,
        duration: Time,
        video: Option<VideoInfo>,
        audio_streams: u32,
    ) -> Result<()> {
        let was = self.media(media).map_or_default(|m| m.path.clone());
        let mut relinked = self.clone();
        relinked.point_at(media, &was, path, duration, video, audio_streams)?;
        *self = relinked;
        Ok(())
    }

    /// `was` is the file being left: the same one imported inside a nested sequence has an id of its own
    /// there, and a relink that left it behind would point one project at two files.
    fn point_at(
        &mut self,
        media: u32,
        was: &Path,
        path: PathBuf,
        duration: Time,
        video: Option<VideoInfo>,
        audio_streams: u32,
    ) -> Result<()> {
        let pointed: Vec<u32> = self
            .media
            .iter()
            .filter(|m| m.id == media || m.generated.is_none() && same_path(&m.path, was))
            .map(|m| m.id)
            .collect();
        for track in &self.tracks {
            for c in track.clips.iter().filter(|c| pointed.contains(&c.media)) {
                // A cut moved to a frame of another rate may lie past the end of its file, which that file must not fail.
                let used = c.source_in.saturating_add(c.source_len());
                ensure!(
                    used.min(self.source_length(c.media)) <= duration,
                    "파일이 클립보다 짧습니다"
                );
                match track.kind {
                    TrackKind::Video => ensure!(video.is_some(), "파일에 영상이 없습니다"),
                    TrackKind::Audio => ensure!(c.stream < audio_streams, "파일의 소리 트랙이 모자랍니다"),
                }
            }
        }
        for id in pointed {
            if let Some(m) = self.media_mut(id) {
                // Mattes are of the old pictures. A file that was only moved keeps them.
                if (m.duration, &m.video) != (duration, &video) {
                    m.matte = None;
                }
                (m.path, m.duration, m.video, m.audio_streams) = (path.clone(), duration, video.clone(), audio_streams);
            }
        }
        for m in &mut self.media {
            if let Some(Generated::Sequence(inner)) = &mut m.generated {
                inner.point_at(media, was, path.clone(), duration, video.clone(), audio_streams)?;
            }
        }
        Ok(())
    }

    /// Media whose file name contains `query`, ignoring case. An empty query matches everything.
    pub fn search_media<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a Media> {
        let query = query.trim().to_lowercase();
        self.media
            .iter()
            .filter(move |m| m.generated.is_none())
            .filter(move |m| {
                m.path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&query))
            })
    }
}

/// The nearest size a project file may hold.
fn canvas(size: (u32, u32)) -> (u32, u32) {
    let side = |v: u32| v.clamp(*SIDES.start(), *SIDES.end());
    (side(size.0), side(size.1))
}

/// Where the first of `clips` starts and the last one ends.
fn extent(clips: &[(&Track, &Clip)]) -> Option<(Time, Time)> {
    let start = clips.iter().map(|(_, c)| c.start).min()?;
    Some((start, clips.iter().map(|(_, c)| c.end()).max()?))
}

/// Moves the cuts of the clips of one track to the nearest frames of `rate`. What plays at a moment stays: a clip shows
/// a little more or less of its source at its ends. One shorter than a frame gets a whole one, at the cost of the next.
pub(crate) fn cut_on_frames(clips: &mut [Clip], rate: Rate) {
    let mut free = 0;
    for c in clips {
        let start = rate.snap(c.start).max(free);
        free = rate.snap(c.end()).max(start + rate.frame_time(1));
        // The end first: the start may move past where it was.
        c.cut_end(c.end() - free);
        c.cut_start(start - c.start);
        c.fit_speeds();
    }
}

/// Where `from..to` starts in the source and how long it is, kept inside the file. None when nothing is left.
/// A still has no source time: any length of it will do.
fn inside(m: &Media, from: Time, to: Time) -> Option<(Time, Time)> {
    let from = from.max(0);
    let to = if m.is_still() { to } else { to.min(m.duration) };
    (to > from).then_some((if m.is_still() { 0 } else { from }, to - from))
}
