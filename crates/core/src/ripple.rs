//! Ripple deleting many groups at once.
//!
//! What it leaves is what deleting them one by one leaves, latest first, with [`Project::carried`],
//! [`Project::staying`] and [`Project::close_gap`]: a rule changed there changes here too, which a test compares.
//! One by one each reads and moves every clip, seconds for a long film. Here the clips from the gap on are kept apart
//! with one offset for them all, so that closing a gap touches only the clips beside it.
use crate::{Generated, Project, Time, TrackKind};
use std::collections::{HashMap, HashSet};

/// A clip of an unlocked track.
struct Piece {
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

struct Ripple {
    pieces: Vec<Piece>,
    rows: Vec<Row>,
    groups: HashMap<u32, Vec<usize>>,
    /// How much earlier all in `later` are by now.
    offset: Time,
}

impl Ripple {
    fn new(p: &Project) -> Self {
        let shown = p.media.iter().filter(|m| {
            // Titles and adjustments say nothing.
            !matches!(m.generated, Some(Generated::Title(_) | Generated::Adjustment))
        });
        let shown: HashSet<u32> = shown.map(|m| m.id).collect();
        let mut ripple = Self {
            pieces: Vec::new(),
            rows: Vec::new(),
            groups: HashMap::new(),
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
                ripple.groups.entry(c.group).or_default().push(i);
                ripple.pieces.push(Piece {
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
        ripple
    }

    fn start(&self, i: usize) -> Time {
        let p = &self.pieces[i];
        if p.later { p.start - self.offset } else { p.start }
    }

    fn end(&self, i: usize) -> Time {
        self.start(i) + self.pieces[i].length
    }

    /// Parts every row at `to`: `later` has the clips that start there or after it.
    fn part_at(&mut self, to: Time) {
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

    /// [`Project::carried`] at `to`, where the rows are parted, for clips that move earlier.
    fn carried(&self, to: Time) -> Vec<usize> {
        let linked = |i: usize| self.groups[&self.pieces[i].group].iter().copied();
        let goes_on = |i: usize| linked(i).any(|o| self.pieces[o].later && self.start(o) < self.end(i));
        let across = self.rows.iter().filter_map(|r| r.here.last().copied());
        let mut along: Vec<usize> = across.filter(|&i| self.end(i) > to && goes_on(i)).collect();
        let mut next = 0;
        while let Some(&a) = along.get(next) {
            next += 1;
            for o in linked(a) {
                let p = &self.pieces[o];
                let beside = self.start(a) < self.end(o) && self.start(o) < self.end(a);
                if !p.later && !p.gone && beside && !along.contains(&o) {
                    along.push(o);
                }
            }
        }
        along
    }

    /// [`Project::staying`] with the rows parted at the end of the gap that begins at `from`.
    fn staying(&self, lowest: Option<usize>, from: Time, along: &[usize]) -> (Time, Option<Time>) {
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

    /// Deletes a group and closes its gap. The stretch to take out of the subtitles and markers, if there is one.
    fn delete(&mut self, group: u32) -> Option<(Time, Time)> {
        let members = self.groups.get(&group)?.clone();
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
        let along = self.carried(to);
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
        for &i in &along {
            any = true;
            let here = &self.rows[self.pieces[i].track].here;
            let n = here.iter().rposition(|&o| o == i)?;
            if let Some(before) = before(&here[..n]) {
                shift = shift.min(self.start(i) - before);
            }
            edge = edge.min(self.start(i));
        }
        let (until, next) = self.staying(lowest, from, &along);
        if let Some(next) = next {
            shift = shift.min(next - until);
        }
        let shift = if any { shift.max(0) } else { 0 };
        let edge = edge.max(from + shift);
        for i in along {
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
        Some(cut).filter(|c| c.0 < c.1)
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
        let mut numbers = 0..;
        for track in self.tracks.iter_mut().filter(|t| !t.locked) {
            let new: Vec<usize> = numbers.by_ref().take(track.clips.len()).collect();
            // Asked first: writing copies them.
            let same = |(c, &i): (&crate::Clip, &usize)| !ripple.pieces[i].gone && ripple.start(i) == c.start;
            if track.clips.iter().zip(&new).all(same) {
                continue;
            }
            let mut new = new.into_iter();
            track.clips.retain_mut(|c| {
                let Some(i) = new.next() else { return true };
                c.start = ripple.start(i);
                !ripple.pieces[i].gone
            });
        }
    }
}
