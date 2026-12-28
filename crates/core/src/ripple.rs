//! What moves when a gap closes or opens: deleting with ripple, inserting and speed changes all ask here.
//!
//! The clips from the gap on are kept apart with one offset for them all, so that closing a gap touches only the
//! clips beside it: one pass over all clips for each of many gaps takes seconds for a long film.
use crate::{Generated, Project, Time, TrackKind};
use std::collections::HashSet;

/// A clip of an unlocked track.
struct Piece {
    id: u32,
    /// Where it starts. For one in [`Row::later`], before the offset is taken off.
    start: Time,
    length: Time,
    group: u32,
    track: usize,
    /// Whether it is a film or a still, for a picture that words can be about.
    film: Option<bool>,
    later: bool,
    gone: bool,
}

/// A track, its clips by their number. A locked one has none.
#[derive(Default)]
struct Row {
    video: bool,
    /// Those that start before the gap closed last ended, in order.
    here: Vec<usize>,
    /// The others, the first at the end.
    later: Vec<usize>,
    /// Of `later` the pictures that words can be about, and of those the films.
    pictures: [Vec<usize>; 2],
    /// Where the last such picture and the last such film end, on a locked track.
    locked: [Option<Time>; 2],
}

pub(crate) struct Ripple {
    pieces: Vec<Piece>,
    rows: Vec<Row>,
    /// The clips by their group, in order.
    groups: Vec<(u32, usize)>,
    /// How much earlier all in `later` are by now.
    offset: Time,
}

impl Ripple {
    pub fn new(p: &Project) -> Self {
        let shown = p.media.iter().filter(|m| {
            // Titles and adjustments say nothing.
            !matches!(m.generated, Some(Generated::Title(_) | Generated::Adjustment))
        });
        let shown: HashSet<u32> = shown.map(|m| m.id).collect();
        let mut ripple = Self {
            pieces: Vec::new(),
            rows: Vec::new(),
            groups: Vec::new(),
            offset: 0,
        };
        for (n, track) in p.tracks.iter().enumerate() {
            let mut row = Row {
                video: track.kind == TrackKind::Video,
                ..Row::default()
            };
            for c in &track.clips {
                let film = (row.video && shown.contains(&c.media)).then_some(c.speed != 0);
                if track.locked {
                    if let Some(film) = film {
                        row.locked[0] = Some(c.end());
                        if film {
                            row.locked[1] = Some(c.end());
                        }
                    }
                    continue;
                }
                let i = ripple.pieces.len();
                row.here.push(i);
                ripple.groups.push((c.group, i));
                ripple.pieces.push(Piece {
                    id: c.id,
                    start: c.start,
                    length: c.duration,
                    group: c.group,
                    track: n,
                    film,
                    later: false,
                    gone: false,
                });
            }
            ripple.rows.push(row);
        }
        // Nearly in order already, track by track, which this sort is quick with.
        ripple.groups.sort();
        ripple
    }

    fn linked(&self, group: u32) -> impl Iterator<Item = usize> {
        let from = self.groups.partition_point(|g| g.0 < group);
        self.groups[from..]
            .iter()
            .take_while(move |g| g.0 == group)
            .map(|g| g.1)
    }

    /// The numbers of the clips `ids`.
    pub fn numbers(&self, ids: &[u32]) -> Vec<usize> {
        (0..self.pieces.len())
            .filter(|&i| ids.contains(&self.pieces[i].id))
            .collect()
    }

    pub fn ids(&self, numbers: &[usize]) -> Vec<u32> {
        numbers.iter().map(|&i| self.pieces[i].id).collect()
    }

    fn start(&self, i: usize) -> Time {
        let p = &self.pieces[i];
        if p.later { p.start - self.offset } else { p.start }
    }

    fn end(&self, i: usize) -> Time {
        self.start(i) + self.pieces[i].length
    }

    /// Parts every row at `to`: `later` has the clips that start there or after it.
    pub fn part_at(&mut self, to: Time) {
        for n in 0..self.rows.len() {
            while let Some(&i) = self.rows[n].later.last().filter(|&&i| self.start(i) < to) {
                self.pieces[i].start = self.start(i);
                self.pieces[i].later = false;
                let row = &mut self.rows[n];
                row.later.pop();
                row.here.push(i);
                for pictures in &mut row.pictures {
                    pictures.pop_if(|last| *last == i);
                }
            }
            while let Some(&i) = self.rows[n].here.last().filter(|&&i| self.start(i) >= to) {
                let piece = &mut self.pieces[i];
                piece.start += self.offset;
                piece.later = true;
                let row = &mut self.rows[n];
                row.here.pop();
                row.later.push(i);
                if let Some(film) = piece.film {
                    row.pictures[0].push(i);
                    if film {
                        row.pictures[1].push(i);
                    }
                }
            }
        }
    }

    /// The clips that begin before `to`, where the rows are parted, but play with a linked one starting there or later,
    /// which an edit that moves the later one must move too: the sound of a film may begin before its picture. So must
    /// what plays with those in turn. Not those that end before `to` and have no room to go `later`, and not those of
    /// the ids `but`.
    pub fn carried(&self, to: Time, later: Time, but: &[u32]) -> Vec<usize> {
        let goes_on = |i: usize| {
            let mut linked = self.linked(self.pieces[i].group);
            linked.any(|o| self.pieces[o].later && self.start(o) < self.end(i))
        };
        let across = self.rows.iter().filter_map(|r| r.here.last().copied());
        let mut along: Vec<usize> = across
            .filter(|&i| self.end(i) > to && !but.contains(&self.pieces[i].id) && goes_on(i))
            .collect();
        // What comes along makes room for the one before it.
        let room = |o: usize, along: &[usize]| {
            let here = &self.rows[self.pieces[o].track].here;
            let after = here.get(here.partition_point(|&i| i <= o));
            after.is_none_or(|n| along.contains(n) || self.end(o).saturating_add(later) <= self.start(*n))
        };
        let mut next = 0;
        while let Some(&a) = along.get(next) {
            next += 1;
            for o in self.linked(self.pieces[a].group) {
                let p = &self.pieces[o];
                let beside = self.start(a) < self.end(o) && self.start(o) < self.end(a);
                let open = !p.later && !p.gone && beside && !but.contains(&p.id);
                if open && !along.contains(&o) && (later == 0 || room(o, &along)) {
                    along.push(o);
                    // One that had no room may have it now.
                    if later > 0 {
                        next = 0;
                    }
                }
            }
        }
        along
    }

    /// The words of a film belong to its lowest picture. For an edit of the stretch from `from` to where the rows are
    /// parted, on video track `lowest` (None for an edit of sound alone), that moves every clip after it and those
    /// `along`: how far the pictures below that track stay where they are, `from` when there are none, and where the
    /// first picture after that begins which moves, on that track or below. Titles and adjustments say nothing, and
    /// stills only where there is no film.
    pub fn staying(&self, lowest: Option<usize>, from: Time, along: &[usize]) -> (Time, Option<Time>) {
        let own = lowest.unwrap_or(self.rows.len());
        let rows = || self.rows.iter().take(own + 1);
        // Film or still, whether it stays, start and end.
        let mut near: Vec<(bool, bool, Time, Time)> = Vec::new();
        for (n, row) in rows().enumerate() {
            for (film, end) in [false, true].into_iter().zip(row.locked) {
                near.extend(end.filter(|&end| end > from).map(|end| (film, true, 0, end)));
            }
            for &i in row.here.iter().rev().take_while(|&&i| self.end(i) > from) {
                let stays = !along.contains(&i);
                if let Some(film) = self.pieces[i].film.filter(|_| !(stays && n == own)) {
                    near.push((film, stays, self.start(i), self.end(i)));
                }
            }
        }
        let film = near.iter().any(|p| p.0) || rows().any(|r| !r.pictures[1].is_empty());
        near.retain(|p| p.0 || !film);
        let until = near.iter().filter(|p| p.1).map(|p| p.3).max().unwrap_or(from);
        let after = rows().filter_map(|r| {
            let pictures = &r.pictures[usize::from(film)];
            let n = pictures.partition_point(|&i| self.start(i) >= until);
            Some(self.start(pictures[n.checked_sub(1)?]))
        });
        let moving = near.iter().filter(|p| !p.1 && p.2 >= until).map(|p| p.2);
        (until, moving.chain(after).min())
    }

    /// Moves everything from `to` on up by `to - from`, or by as much as every track has room for, and the clips `along`
    /// with it. The rows are parted at `to`. Nothing moves when no clip comes after `to`. By how much, and the stretch
    /// to take out of the subtitles and markers, if there is one: they stay with the pictures under `lowest`, the
    /// track the gap was made on (a title deleted over a longer recording leaves the words on that recording as they
    /// were), see [`Self::staying`].
    pub fn close(
        &mut self,
        (from, to): (Time, Time),
        lowest: Option<usize>,
        along: &[usize],
    ) -> (Time, Option<(Time, Time)>) {
        // `edge` is where what moves begins: words said in a clip that comes along are not those of the gap.
        let (mut shift, mut edge, mut any) = (to - from, to, false);
        // Where the clip before one that moves ends, if that one stays.
        let before = |here: &[usize]| match here.last() {
            Some(i) if along.contains(i) => None,
            Some(&i) => Some(self.end(i)),
            None => Some(0),
        };
        for row in &self.rows {
            if let Some(&i) = row.later.last() {
                any = true;
                if let Some(before) = before(&row.here) {
                    shift = shift.min(self.start(i) - before.max(from));
                }
            }
        }
        for &i in along {
            any = true;
            let here = &self.rows[self.pieces[i].track].here;
            let n = here.iter().rposition(|&o| o == i).unwrap_or(0);
            if let Some(before) = before(&here[..n]) {
                shift = shift.min(self.start(i) - before);
            }
            edge = edge.min(self.start(i));
        }
        let (until, next) = self.staying(lowest, from, along);
        if let Some(next) = next {
            shift = shift.min(next - until);
        }
        let shift = if any { shift.max(0) } else { 0 };
        let edge = edge.max(from + shift);
        for &i in along {
            self.pieces[i].start -= shift;
        }
        self.offset += shift;
        let cut = if until <= edge - shift {
            (edge - shift, edge)
        } else if next.is_some() {
            (until, until + shift)
        } else {
            (until, to)
        };
        (shift, Some(cut).filter(|c| c.0 < c.1))
    }

    /// Deletes a group and closes its gap. The stretch to take out of the subtitles and markers, if there is one.
    fn delete(&mut self, group: u32) -> Option<(Time, Time)> {
        let members: Vec<usize> = self.linked(group).collect();
        let from = members.iter().map(|&i| self.start(i)).min()?;
        let to = members.iter().map(|&i| self.end(i)).max()?;
        self.part_at(to);
        let mut lowest = None;
        for i in members {
            self.pieces[i].gone = true;
            let track = self.pieces[i].track;
            let here = &mut self.rows[track].here;
            if let Some(n) = here.iter().rposition(|&o| o == i) {
                here.remove(n);
            }
            if self.rows[track].video {
                lowest = Some(lowest.map_or(track, |l: usize| l.min(track)));
            }
        }
        let along = self.carried(to, 0, &[]);
        self.close((from, to), lowest, &along).1
    }

    /// Moves the clips of `p`, which this was made of, and takes out those that are gone.
    pub fn write(&self, p: &mut Project) {
        let mut numbers = 0..;
        for track in p.tracks.iter_mut().filter(|t| !t.locked) {
            let new: Vec<usize> = numbers.by_ref().take(track.clips.len()).collect();
            // Asked first: writing copies them.
            let same = |(c, &i): (&crate::Clip, &usize)| !self.pieces[i].gone && self.start(i) == c.start;
            if track.clips.iter().zip(&new).all(same) {
                continue;
            }
            let mut new = new.into_iter();
            track.clips.retain_mut(|c| {
                let Some(i) = new.next() else { return true };
                c.start = self.start(i);
                !self.pieces[i].gone
            });
        }
    }
}

impl Project {
    /// Takes `groups` out and closes the gap of each, in this order.
    pub(crate) fn ripple_delete(&mut self, groups: impl Iterator<Item = u32>) {
        let mut ripple = Ripple::new(self);
        // Stretches that go down the timeline are taken out together.
        let mut cuts: Vec<(Time, Time)> = Vec::new();
        for group in groups {
            let Some(cut) = ripple.delete(group) else { continue };
            if cuts.last().is_some_and(|last| cut.1 > last.0) {
                cuts.reverse();
                self.cut_time(&cuts, |_| true);
                cuts.clear();
            }
            cuts.push(cut);
        }
        cuts.reverse();
        self.cut_time(&cuts, |_| true);
        ripple.write(self);
    }
}
