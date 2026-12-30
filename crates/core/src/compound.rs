//! Media that is not a file: titles, adjustment layers and nested sequences.
use crate::edit::cut_on_frames;
use crate::effects::scaled;
use crate::{Clip, Media, NORMAL, Project, Rate, SubtitleStyle, Time, Track, TrackKind, VideoInfo, same_path};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Generated {
    Title(Title),
    /// Its look applies to everything below it.
    Adjustment,
    /// A timeline of its own, used as one clip.
    Sequence(Box<Project>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub text: String,
    pub style: SubtitleStyle,
}

/// The longest text of a title, in bytes.
pub(crate) const TITLE_LENGTH: usize = 10_000;

impl Default for Title {
    fn default() -> Self {
        Self::templates()[0].1.clone()
    }
}

impl Title {
    /// Ready-made looks. `style.bottom` places the bottom of the text.
    pub fn templates() -> [(&'static str, Self); 4] {
        let title = |text: &str, size, bottom, background, color| Self {
            text: text.to_owned(),
            style: SubtitleStyle {
                size,
                bottom,
                background,
                color,
                ..SubtitleStyle::default()
            },
        };
        [
            ("큰 제목", title("제목", 0.16, 0.6, 0.0, [255, 255, 255])),
            ("강조", title("강조", 0.12, 0.55, 0.0, [255, 225, 60])),
            ("하단 이름표", title("이름", 0.07, 0.82, 0.7, [255, 255, 255])),
            ("작은 설명", title("설명", 0.05, 0.12, 0.5, [255, 255, 255])),
        ]
    }
}

/// Sequences inside each other that `nest` makes, and that a file can hold: JSON is read back only to a depth of
/// 128, and each sequence takes four.
const NEST_DEPTH: usize = 16;
pub(crate) const FILE_DEPTH: usize = 28;
/// The clips of a kind that a file may have, see [`Project::unfolded`]. A long film nested many times over is some hundred
/// thousand; sequences that each use the next many times are more than any memory holds, in a file of some kilobytes.
pub(crate) const FILE_CLIPS: usize = 1_000_000;

impl Project {
    /// How many sequences are inside each other.
    pub(crate) fn depth(&self) -> usize {
        let inside = self.media.iter().filter_map(|m| match &m.generated {
            Some(Generated::Sequence(inner)) => Some(1 + inner.depth()),
            _ => None,
        });
        inside.max().unwrap_or(0)
    }

    /// How many clips of a kind there are, those in a sequence counted wherever it is used: a picture shows the pictures
    /// in it, a sound plays the sounds.
    pub(crate) fn unfolded(&self, kind: TrackKind) -> usize {
        let inside = self.media.iter().filter_map(|m| match &m.generated {
            Some(Generated::Sequence(inner)) => Some((m.id, inner.unfolded(kind))),
            _ => None,
        });
        let inside: HashMap<u32, usize> = inside.collect();
        let clips = self.tracks.iter().filter(|t| t.kind == kind).flat_map(|t| &t.clips);
        clips.fold(0, |sum, c| {
            sum.saturating_add(1)
                .saturating_add(inside.get(&c.media).copied().unwrap_or(0))
        })
    }

    /// Forgets the titles, adjustment layers and sequences that no clip uses: nothing lists them, and what is in
    /// them would hold files back. Undo has the state from before.
    pub(crate) fn drop_unused(&mut self) {
        let used: HashSet<u32> = self.clips().map(|c| c.media).collect();
        let keep = |m: &Media| m.generated.is_none() || used.contains(&m.id);
        if !self.media.iter().all(keep) {
            self.media.retain(keep);
        }
    }

    /// The entry of a file from another timeline: the one here with the same path, or a new one. Anything made up
    /// gets a new one.
    pub(crate) fn adopt(&mut self, m: &Media) -> u32 {
        let known = |o: &&Media| o.generated.is_none() && same_path(&o.path, &m.path);
        if m.generated.is_none()
            && let Some(known) = self.media.iter().find(known)
        {
            return known.id;
        }
        let id = self.id();
        self.media.push(Media { id, ..m.clone() });
        id
    }

    pub fn title(&self, media: u32) -> Option<&Title> {
        match &self.media(media)?.generated {
            Some(Generated::Title(t)) => Some(t),
            _ => None,
        }
    }

    pub fn sequence(&self, media: u32) -> Option<&Project> {
        match &self.media(media)?.generated {
            Some(Generated::Sequence(p)) => Some(p),
            _ => None,
        }
    }

    pub fn set_title(&mut self, media: u32, mut title: Title) {
        title.style = title.style.clamped();
        while title.text.len() > TITLE_LENGTH {
            title.text.pop();
        }
        let held = self
            .tracks
            .iter()
            .any(|t| t.locked && t.clips.iter().any(|c| c.media == media));
        if !held
            && let Some(m) = self.media_mut(media)
            && matches!(m.generated, Some(Generated::Title(_)))
        {
            m.generated = Some(Generated::Title(title));
        }
    }

    fn add_generated(&mut self, generated: Generated, audio_streams: u32) -> u32 {
        let id = self.id();
        let video = Some(VideoInfo {
            width: self.size.0,
            height: self.size.1,
            rate: self.rate,
        });
        let length = match &generated {
            Generated::Sequence(inner) => inner.duration(),
            _ => 0,
        };
        self.media.push(Media {
            id,
            path: Default::default(),
            duration: length,
            video,
            audio_streams,
            bin: String::new(),
            tags: Vec::new(),
            generated: Some(generated),
            matte: None,
        });
        id
    }

    /// The lowest video track free over `from .. to` with nothing above it there, the first `below` left out.
    pub(crate) fn track_above(&mut self, from: Time, to: Time, below: usize) -> usize {
        let video = self.tracks_of(TrackKind::Video);
        let first_free = video
            .iter()
            .rposition(|&i| !self.free(i, from, to, 0))
            .map_or(0, |n| n + 1);
        video
            .get(first_free.max(below)..)
            .and_then(|above| {
                above
                    .iter()
                    .copied()
                    .find(|&i| !self.tracks[i].muted && !self.tracks[i].locked)
            })
            .unwrap_or_else(|| self.add_track(TrackKind::Video))
    }

    /// A still picture of any length on top of what is there. Returns the clip.
    fn put_on_top(&mut self, generated: Generated, at: Time, duration: Time) -> u32 {
        let start = self.on_timeline(at);
        let duration = self
            .rate
            .snap(duration.min(crate::TIMELINE_LIMIT / 4))
            .max(self.rate.frame_time(1));
        let media = self.add_generated(generated, 0);
        let (id, group) = (self.id(), self.id());
        let mut clip = Clip::new(id, media, 0, group, start, duration);
        // Frozen: there is no source to run out of, so either edge stretches without limit.
        clip.speed = 0;
        let track = self.track_above(start, start + duration, 0);
        self.insert(track, clip);
        id
    }

    pub fn add_title(&mut self, at: Time, duration: Time, title: Title) -> u32 {
        self.put_on_top(Generated::Title(title), at, duration)
    }

    pub fn add_adjustment(&mut self, at: Time, duration: Time) -> u32 {
        self.put_on_top(Generated::Adjustment, at, duration)
    }

    /// Gives every title clip its own text again, after a cut made two of one.
    pub(crate) fn separate_titles(&mut self) {
        let mut seen = std::collections::HashSet::new();
        // Locked clips claim their text first: they are not the ones to change.
        let locked = self.tracks.iter().filter(|t| t.locked).map(|t| (true, t));
        let again: Vec<(u32, u32)> = locked
            .chain(self.tracks.iter().filter(|t| !t.locked).map(|t| (false, t)))
            .flat_map(|(lock, t)| t.clips.iter().map(move |c| (lock, c)))
            .filter(|(_, c)| self.title(c.media).is_some() && !seen.insert(c.media))
            // Two locked clips of one text: no edit may change either, so they keep sharing it.
            .filter(|(lock, _)| !lock)
            .map(|(_, c)| (c.id, c.media))
            .collect();
        for (clip, media) in again {
            let title = self.title(media).unwrap().clone();
            let copy = self.add_generated(Generated::Title(title), 0);
            self.clip_mut(clip).unwrap().media = copy;
        }
    }

    /// Moves the groups of these clips into a sequence of their own and puts one clip of it in their
    /// place. Returns its group. None without clips, or when sequences are too deep in each other already.
    pub fn nest(&mut self, clips: &[u32]) -> Option<u32> {
        let groups = self.open_groups(clips);
        let picked = |c: &Clip| groups.contains(&c.group);
        let open = self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips);
        let open: Vec<&Clip> = open.filter(|c| picked(c)).collect();
        let from = open.iter().map(|c| c.start).min()?;
        let to = open.iter().map(|c| c.end()).max()?;
        let mut used: std::collections::HashSet<u32> = open.iter().map(|c| c.media).collect();
        let mut multicams = self.multicams.clone();
        multicams.retain(|set| set.iter().any(|a| used.contains(&a.media)));
        used.extend(multicams.iter().flatten().map(|a| a.media));
        let mut inner = Project {
            multicams,
            media: self.media.iter().filter(|m| used.contains(&m.id)).cloned().collect(),
            tracks: Vec::new(),
            markers: Default::default(),
            subtitles: Default::default(),
            ..self.clone()
        };
        if inner.depth() >= NEST_DEPTH {
            return None;
        }
        let (mut video, mut sounds, mut solo) = (Vec::new(), 0, false);
        for i in 0..self.tracks.len() {
            if self.tracks[i].locked {
                continue;
            }
            if !self.tracks[i].clips.iter().any(picked) {
                continue;
            }
            let mut track = self.tracks[i].clone();
            track.clips.retain(picked);
            // It silences the tracks beside it in there, and those outside through the track of the nested sound.
            solo |= track.kind == TrackKind::Audio && track.solo;
            for c in &mut track.clips {
                c.start -= from;
            }
            match track.kind {
                TrackKind::Video => video.push((i, inner.tracks.len())),
                TrackKind::Audio => sounds += 1,
            }
            inner.tracks.push(track);
            self.tracks[i].clips.retain(|c| !groups.contains(&c.group));
        }
        // The lowest that is seen: on a hidden track the whole sequence would be.
        let shown = video.iter().find(|v| !self.tracks[v.0].muted);
        let home = shown.or(video.first()).copied();
        // It comes in over the clip before it, which stays outside.
        let first = home.and_then(|(_, inside)| inner.tracks[inside].clips.first_mut());
        let transition = first.filter(|c| c.start == 0).and_then(|c| c.transition.take());
        let mut crossing = None;
        for track in inner.tracks.iter_mut().filter(|t| t.kind == TrackKind::Audio) {
            if let Some(c) = track.clips.first_mut().filter(|c| c.start == 0) {
                crossing = crossing.or(c.transition.take());
            }
        }
        let duration = to - from;
        let media = self.add_generated(Generated::Sequence(Box::new(inner)), (sounds > 0) as u32);
        let group = self.id();
        if let Some((lowest, _)) = home {
            let track = if self.free(lowest, from, to, group) {
                lowest
            } else {
                self.track_above(from, to, 0)
            };
            let mut clip = Clip::new(self.id(), media, 0, group, from, duration);
            clip.transition = transition;
            self.insert(track, clip);
        }
        if sounds > 0 {
            let mut clip = Clip::new(self.id(), media, 0, group, from, duration);
            clip.transition = crossing;
            self.put_sound(clip, solo);
        }
        self.drop_unused();
        Some(group)
    }

    /// Puts the sound of a nested sequence on a track that changes nothing about it: its sound is already
    /// mixed inside.
    fn put_sound(&mut self, clip: Clip, solo: bool) {
        let track = self
            .tracks_of(TrackKind::Audio)
            .into_iter()
            .find(|&i| {
                let t = &self.tracks[i];
                !t.muted
                    && !t.locked
                    && t.solo == solo
                    && t.mix == Default::default()
                    && self.free(i, clip.start, clip.end(), 0)
            })
            .unwrap_or_else(|| self.add_track(TrackKind::Audio));
        self.tracks[track].solo = solo;
        self.insert(track, clip);
    }

    /// A nested sequence as a project to edit by itself. `set_sequence` puts it back.
    pub fn open_sequence(&self, media: u32) -> Option<Project> {
        let mut inner = self.sequence(media)?.clone();
        // One counter for both, so that nothing made inside has an id that is taken outside.
        inner.next_id = inner.next_id.max(self.next_id);
        Some(inner)
    }

    /// Makes `inner` the content of a sequence. Its clips here are cut back to what is left of it, and go
    /// with it when nothing is.
    pub fn set_sequence(&mut self, media: u32, inner: Project) -> bool {
        if self.sequence(media).is_none() {
            return false;
        }
        let silent = self.media(media).is_some_and(|m| m.audio_streams == 0);
        self.next_id = self.next_id.max(inner.next_id);
        let length = inner.duration();
        let sound = inner
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && !t.clips.is_empty());
        let rate = self.rate;
        // A locked clip is not cut back: it shows nothing past the new end.
        for track in self.tracks.iter_mut().filter(|t| !t.locked) {
            if track.clips.iter().any(|c| c.media == media) {
                track
                    .clips
                    .retain_mut(|c| c.media != media || c.fit_source(length, rate));
            }
        }
        if silent && sound {
            let existing: std::collections::HashSet<_> = self
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio)
                .flat_map(|t| &t.clips)
                .filter(|c| c.media == media)
                .map(|c| c.group)
                .collect();
            let pictures: Vec<Clip> = self
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Video && !t.locked)
                .flat_map(|t| &t.clips)
                .filter(|c| c.media == media && c.speed != 0 && !existing.contains(&c.group))
                .cloned()
                .collect();
            for mut clip in pictures {
                clip.id = self.id();
                self.put_sound(clip, false);
            }
        }
        if let Some(m) = self.media_mut(media) {
            m.duration = length;
            m.audio_streams = sound as u32;
            m.video = Some(VideoInfo {
                width: inner.size.0,
                height: inner.size.1,
                rate: inner.rate,
            });
            m.generated = Some(Generated::Sequence(Box::new(inner)));
        }
        self.drop_unused();
        true
    }

    /// What `media` of a sequence is outside it. Files keep their ids from before; anything made up gets a new one,
    /// the same for each use.
    fn bring_media(&mut self, inner: &Project, media: u32, brought: &mut HashMap<u32, u32>) -> u32 {
        let m = inner.media(media).unwrap();
        // One that someone else wrote may give the id to another file here.
        let same = |o: &Media| o.generated.is_none() && same_path(&o.path, &m.path);
        if m.generated.is_none() && self.media(media).is_some_and(same) {
            return media;
        }
        // A file imported inside may be listed here already.
        *brought.entry(media).or_insert_with(|| self.adopt(m))
    }

    /// Puts the clips of a nested sequence back where its clip is, as far as that clip was trimmed.
    /// The clip's own transform, look and sound settings are lost, not its transition. Not for a changed speed.
    pub fn unnest(&mut self, group: u32) -> bool {
        let outer: Vec<(Clip, TrackKind, usize, Track)> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.locked)
            .flat_map(|(i, t)| {
                let nested = |c: &&Clip| c.group == group && self.sequence(c.media).is_some();
                let nested = t.clips.iter().filter(nested);
                nested.map(move |c| (c.clone(), t.kind, i, t.clone()))
            })
            .collect();
        if outer.is_empty() || outer.iter().any(|(c, ..)| c.speed != NORMAL || c.ramp.is_some()) {
            return false;
        }
        self.remove_open(|c| outer.iter().any(|o| o.0.id == c.id));
        let mut groups = HashMap::new();
        let mut medias = HashMap::new();
        let mut added: Vec<usize> = Vec::new();
        for (clip, kind, home, around) in outer {
            // A track put in below it moved it up.
            let home = added.iter().fold(home, |home, &at| home + usize::from(at <= home));
            let mut inner = self.sequence(clip.media).unwrap().clone();
            let (from, to) = (clip.source_in, clip.source_in + clip.duration);
            // All of it comes out: a lock inside holds for edits in there, and goes with its track.
            let locks: Vec<bool> = inner.tracks.iter_mut().map(|t| std::mem::take(&mut t.locked)).collect();
            inner.split_at(from, None);
            inner.split_at(to, None);
            let solo = kind == TrackKind::Audio && inner.tracks.iter().any(|t| t.kind == kind && t.solo);
            let mut next = home;
            for (track, &lock) in inner.tracks.iter().zip(&locks).filter(|(t, _)| t.kind == kind) {
                let shift = clip.start - from;
                let mut kept: Vec<Clip> = track
                    .clips
                    .iter()
                    .filter(|c| c.start >= from && c.end() <= to)
                    .map(|c| Clip {
                        start: c.start + shift,
                        ..c.clone()
                    })
                    .collect();
                // The sequence may have another frame rate.
                cut_on_frames(&mut kept, self.rate);
                if kept.is_empty() {
                    continue;
                }
                // What was heard went through both: the inside first, then the nested clip's track.
                let mix = track.mix.through(around.mix);
                // A solo inside that ends with the sequence leaves the tracks it silenced muted.
                let silenced = solo && !track.solo;
                let muted = track.muted || around.muted || silenced && !around.solo;
                let want = (muted, around.solo && !silenced, mix);
                let empty = |i: usize| kept.iter().all(|c| self.free(i, c.start, c.end(), 0));
                let fits = |i: usize| {
                    let t = &self.tracks[i];
                    let set = (t.muted, t.solo, t.mix);
                    // What the user set up on an empty track stays, except where the nested clip was.
                    let usable = set == want || t.clips.is_empty() && (i == home || set == Default::default());
                    // A lock comes onto a track of its own: it must not take other clips with it.
                    !t.locked && usable && (t.clips.is_empty() || !lock) && empty(i)
                };
                // A picture must not go over one that was above the sequence.
                let mut there = self.tracks_of(kind).into_iter().filter(|&i| i >= next);
                let index = there.find(|&i| fits(i) || kind == TrackKind::Video && !empty(i));
                let index = match index {
                    Some(i) if fits(i) => i,
                    None => self.add_track(kind),
                    Some(i) => {
                        self.tracks.insert(i, Track::new(kind));
                        added.push(i);
                        i
                    }
                };
                next = index + 1;
                let t = &mut self.tracks[index];
                (t.muted, t.solo, t.mix) = want;
                for mut c in kept {
                    // Back to the clip that comes in over its neighbour, and to every sound that crossed over in it.
                    if (index == home || kind == TrackKind::Audio) && c.start == clip.start {
                        c.transition = clip.transition.or(c.transition);
                        c.fit_ramps();
                    }
                    c.id = self.id();
                    c.group = *groups.entry(c.group).or_insert_with(|| self.id());
                    c.media = self.bring_media(&inner, c.media, &mut medias);
                    self.insert(index, c);
                }
                self.tracks[index].locked = lock;
            }
            for mut set in std::mem::take(&mut inner.multicams) {
                // A file from outside may name a camera that it does not list.
                set.retain(|a| inner.media(a.media).is_some());
                for a in &mut set {
                    a.media = self.bring_media(&inner, a.media, &mut medias);
                }
                self.bring_multicam(set);
            }
        }
        // Linked copies of the sequence took the same text out of it; each needs its own.
        self.separate_titles();
        self.drop_unused();
        true
    }
}

impl Clip {
    /// Cuts the clip back to the first `length` of its source, by whole frames. Whether anything of it is left.
    pub(crate) fn fit_source(&mut self, length: Time, rate: Rate) -> bool {
        if self.source_in >= length {
            return false;
        }
        // The nearest frame: a cut that was moved onto one may need up to half a frame more than there is.
        let excess = |c: &Self| {
            let speed = c.speed_at(c.duration).abs().max(1);
            let source = c.source_in + c.source_len() - length;
            rate.snap(scaled(source, NORMAL, speed))
        };
        if self.speed != 0 && excess(self) > 0 {
            // Without the ramp the clip uses less source, so what is too much is measured after.
            self.ramp = None;
            let delta = excess(self);
            if delta > 0 {
                // Backwards, the end of the source is what the clip shows first.
                if self.speed > 0 {
                    self.cut_end(delta);
                } else {
                    self.cut_start(delta);
                    // It no longer touches the clip that it came in over.
                    self.transition = None;
                }
            }
        }
        self.duration > 0
    }
}

/// A picture read from a file at one moment, however deeply it is nested.
pub struct FileLayer<'a> {
    pub media: &'a Media,
    /// Like [`Clip::speed`], through all the nesting.
    pub speed: i32,
    pub source: Time,
}

/// The first offset into a clip at which it has reached `source`.
pub(crate) fn offset_of(clip: &Clip, source: Time) -> Time {
    let forwards = clip.speed > 0;
    if clip.ramp.is_none() && clip.speed != 0 {
        // `source_at` the other way round, up to the first whole unit that gets there.
        let gone = if forwards {
            source - clip.source_in
        } else {
            clip.source_in + clip.source_len() - source
        };
        let speed = i128::from(clip.speed.unsigned_abs());
        let offset = (i128::from(gone) * i128::from(NORMAL) + speed - 1).div_euclid(speed);
        return offset.clamp(0, i128::from(clip.duration)) as Time;
    }
    let (mut low, mut high) = (0, clip.duration);
    while low < high {
        let middle = low + (high - low) / 2;
        let at = clip.source_at(middle);
        if if forwards { at < source } else { at > source } {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

impl Project {
    /// Every time at which a picture or sound begins or ends, those inside nested sequences included.
    pub fn cuts(&self) -> Vec<Time> {
        self.cuts_between(Time::MIN, Time::MAX - 1)
    }

    /// The `cuts` after `from` and up to `to`, in no order and maybe more than once. Looks only at the clips
    /// there, so it costs as much in a long film as in a short one.
    pub fn cuts_between(&self, from: Time, to: Time) -> Vec<Time> {
        self.cuts_of(&[TrackKind::Video, TrackKind::Audio], from, to)
    }

    /// The same for the tracks of these `kinds`. A picture shows only the pictures of its sequence, and a sound plays only
    /// the sounds: with both looked at in both, every level of nesting would double the work.
    fn cuts_of(&self, kinds: &[TrackKind], from: Time, to: Time) -> Vec<Time> {
        let within = |c: &Time| *c > from && *c <= to;
        let mut cuts = Vec::new();
        for track in self.tracks.iter().filter(|t| kinds.contains(&t.kind)) {
            for clip in track.between(from, to.saturating_add(1)) {
                cuts.extend([clip.start, clip.end()].into_iter().filter(within));
                let Some(inner) = self.sequence(clip.media).filter(|_| clip.speed != 0) else {
                    continue;
                };
                let used = clip.source_in..clip.source_in + clip.source_len();
                let inside = inner.cuts_of(&[track.kind], used.start, used.end - 1).into_iter();
                cuts.extend(inside.map(|c| clip.start + offset_of(clip, c)).filter(within));
            }
        }
        cuts
    }

    /// The pictures at `t` that need a decoder, bottom first.
    pub fn file_layers(&self, t: Time) -> Vec<FileLayer<'_>> {
        let mut files = Vec::new();
        for layer in self.layers(t) {
            let Some(media) = self.media(layer.clip.media) else {
                continue;
            };
            let speed = layer.clip.speed_at(t - layer.clip.start);
            match &media.generated {
                None => files.push(FileLayer {
                    media,
                    speed,
                    source: layer.source,
                }),
                Some(Generated::Sequence(inner)) => {
                    let at = self.sequence_time(layer.source);
                    files.extend(inner.file_layers(at).into_iter().map(|f| FileLayer {
                        speed: scaled(f.speed.into(), speed, NORMAL).clamp(i32::MIN.into(), i32::MAX.into()) as i32,
                        ..f
                    }));
                }
                Some(_) => {}
            }
        }
        files
    }
}
