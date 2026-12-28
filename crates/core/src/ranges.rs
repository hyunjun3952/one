//! Edits over stretches of time: cutting them out of everything, finding silent ones, chapter lists.
use crate::compound::offset_of;
use crate::{Clip, Generated, MarkerColor, PEAK, Project, SECOND, Time, Track, TrackKind, to_seconds};
use std::collections::{BTreeSet, HashMap};

impl Project {
    /// Takes `ranges`, in order and apart, out of the subtitles and markers; later ones move earlier. The words said in
    /// them for which `gone` holds leave the subtitles.
    pub(crate) fn cut_time(&mut self, ranges: &[(Time, Time)], gone: impl Fn(&str) -> bool) {
        let Some(&(first, _)) = ranges.first() else { return };
        let before = cut_before(ranges);
        // Asked first: writing copies them, and a cut after the last one changes none.
        if self.markers.last().is_some_and(|m| m.at >= first) {
            let near = self.markers.partition_point(|m| m.at < first);
            let mut tail = self.markers.split_off(near);
            tail.retain_mut(|m| {
                let n = ranges.partition_point(|r| r.1 <= m.at);
                let stays = ranges.get(n).is_none_or(|r| m.at < r.0);
                m.at -= before[n];
                stays
            });
            self.markers.extend(tail);
        }
        if self.subtitles.last().is_some_and(|c| c.end() > first) {
            let near = self.subtitles.partition_point(|c| c.end() <= first);
            let mut tail = self.subtitles.split_off(near);
            tail.retain_mut(|c| {
                let n = ranges.partition_point(|r| r.1 <= c.start);
                let over = &ranges[n..ranges.partition_point(|r| r.0 < c.end()).max(n)];
                // Latest first, so that one does not move the words of those still to go.
                for &(from, to) in over.iter().rev() {
                    if !c.cut_words(from, to, &gone) {
                        return false;
                    }
                    c.remap(|t| if t < from { t } else { (t - (to - from)).max(from) });
                }
                c.start -= before[n];
                c.duration > 0
            });
            self.subtitles.extend(tail);
        }
    }

    /// The lowest unlocked video track with a clip for which `is` holds.
    pub(crate) fn lowest_picture(&self, is: impl Fn(&Clip) -> bool) -> Option<usize> {
        self.tracks
            .iter()
            .position(|t| t.kind == TrackKind::Video && !t.locked && t.clips.iter().any(&is))
    }

    /// The words of a film belong to its lowest picture. For an edit of `from .. to` on video track `lowest` (None
    /// for an edit of sound alone) that moves every clip starting at `to` or later and those `along`: how far the
    /// pictures below that track stay where they are, `from` when there are none, and where the first picture after
    /// that begins which moves, on that track or below. Titles and adjustments say nothing, and stills only where
    /// there is no film.
    pub(crate) fn staying(&self, lowest: Option<usize>, from: Time, to: Time, along: &[u32]) -> (Time, Option<Time>) {
        let stays = |t: &Track, c: &Clip| t.locked || c.start < to && !along.contains(&c.id);
        let own = lowest.unwrap_or(self.tracks.len());
        let pictures = (self.tracks.iter().enumerate())
            .filter(|(n, t)| *n <= own && t.kind == TrackKind::Video)
            .flat_map(|(n, t)| t.clips.iter().map(move |c| (c, stays(t, c), n)))
            .filter(|(c, stays, n)| c.end() > from && !(*stays && *n == own))
            .map(|(c, stays, _)| (c, stays))
            .filter(|(c, _)| {
                self.media(c.media)
                    .is_some_and(|m| !matches!(m.generated, Some(Generated::Title(_) | Generated::Adjustment)))
            });
        let film = pictures.clone().any(|(c, _)| c.speed != 0);
        let pictures = pictures.filter(|(c, _)| c.speed != 0 || !film);
        let stay = pictures.clone().filter(|p| p.1).map(|(c, _)| c.end());
        let until = stay.max().unwrap_or(from);
        let moving = pictures.filter(|p| !p.1).map(|(c, _)| c.start);
        (until, moving.filter(|&start| start >= until).min())
    }

    /// The empty stretch around `t` that can be closed: no clip on an unlocked track and no subtitle is in it,
    /// and something comes after it.
    pub fn gap_at(&self, t: Time) -> Option<(Time, Time)> {
        // Each line is sorted and its spans apart, so only the spans either side of `t` matter.
        let (mut from, mut to) = (0, None);
        let lines = self
            .tracks
            .iter()
            .filter(|x| !x.locked)
            .map(|x| around(&x.clips, t, |c| (c.start, c.end())));
        for (before, after) in lines.chain([around(&self.subtitles, t, |c| (c.start, c.end()))]) {
            from = from.max(before.unwrap_or(0));
            match after {
                Some(start) if start <= t => return None,
                Some(start) => to = Some(to.map_or(start, |x: Time| x.min(start))),
                None => {}
            }
        }
        to.filter(|_| t >= 0).map(|to| (from, to))
    }

    /// Removes the stretches from every track and closes the gaps. They must not overlap.
    pub fn remove_ranges(&mut self, ranges: &[(Time, Time)]) -> bool {
        self.remove_ranges_saying(ranges, |_| true)
    }

    /// `remove_ranges` where only the words for which `gone` holds were said: a pause next to a word may count as
    /// that word in the subtitles, which must not lose it with the pause.
    pub fn remove_ranges_saying(&mut self, ranges: &[(Time, Time)], gone: impl Fn(&str) -> bool) -> bool {
        let mut sorted: Vec<(Time, Time)> = ranges.iter().copied().filter(|r| r.0 >= 0 && r.1 > r.0).collect();
        sorted.sort_unstable();
        // Those that touch are one, or a clip would be cut where nothing is left on either side.
        sorted.dedup_by(|next, last| {
            let touch = next.0 <= last.1;
            if touch {
                last.1 = last.1.max(next.1);
            }
            touch
        });
        let before = self.clone();
        self.cut_clips(&sorted);
        self.cut_time(&sorted, gone);
        self.drop_unused();
        *self != before
    }

    /// Takes `ranges`, in order and apart, out of the clips of every unlocked track in one pass, for a long recording
    /// has thousands of pauses. The groups are those that [`Self::split_at`] at every end would make: a cut through a
    /// member parts what starts after it from the rest.
    fn cut_clips(&mut self, ranges: &[(Time, Time)]) {
        let Some(&(first, _)) = ranges.first() else { return };
        let before = cut_before(ranges);
        let ends: Vec<Time> = ranges.iter().flat_map(|r| [r.0, r.1]).collect();
        let through = |c: &Clip| {
            let from = ends.partition_point(|&t| t <= c.start);
            &ends[from..ends.partition_point(|&t| t < c.end()).max(from)]
        };
        let mut parted = HashMap::<u32, BTreeSet<Time>>::new();
        for c in self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips) {
            let cuts = through(c);
            if !cuts.is_empty() {
                parted.entry(c.group).or_default().extend(cuts);
            }
        }
        let mut groups = HashMap::new();
        let mut tracks = std::mem::take(&mut self.tracks);
        for track in tracks.iter_mut().filter(|t| !t.locked) {
            // Asked first: writing copies them.
            if track.clips.last().is_none_or(|c| c.end() <= first) {
                continue;
            }
            let mut left = Vec::new();
            for mut clip in std::mem::take(&mut track.clips) {
                let cuts = through(&clip);
                // Each from the whole clip: a piece of a piece of a ramp would add up what every cut rounds.
                let piece = |(i, &t): (usize, &Time)| {
                    let mut c = clip.clone().cut_at(t);
                    if let Some(&next) = cuts.get(i + 1) {
                        c.cut_at(next);
                    }
                    (true, c)
                };
                let later: Vec<(bool, Clip)> = cuts.iter().enumerate().map(piece).collect();
                if let Some(&t) = cuts.first() {
                    clip.cut_at(t);
                }
                for (new, mut c) in std::iter::once((false, clip)).chain(later) {
                    let n = ranges.partition_point(|r| r.1 <= c.start);
                    if ranges.get(n).is_some_and(|r| r.0 < c.end()) {
                        continue;
                    }
                    if new {
                        c.id = self.id();
                    }
                    if let Some(&cut) = parted.get(&c.group).and_then(|cuts| cuts.range(..=c.start).next_back()) {
                        c.group = *groups.entry((c.group, cut)).or_insert_with(|| self.id());
                    }
                    c.start -= before[n];
                    left.push(c);
                }
            }
            track.clips = left.into();
        }
        self.tracks = tracks;
        if !parted.is_empty() {
            self.separate_titles();
        }
    }

    /// Stretches of an audio track that stay below `threshold` (0..255) for at least `shortest`,
    /// less `keep` on each side. `peaks(media, stream)` is the loudest sample of every [`PEAK`](crate::PEAK).
    pub fn silences<'a>(
        &self,
        track: usize,
        peaks: impl Fn(u32, u32) -> Option<&'a [u8]>,
        threshold: u8,
        shortest: Time,
        keep: Time,
    ) -> Vec<(Time, Time)> {
        let mut found = Vec::new();
        let Some(track) = self.tracks.get(track) else {
            return found;
        };
        // Quiet runs in timeline time; touching ones across a cut are one.
        let mut runs: Vec<(Time, Time)> = Vec::new();
        for clip in &track.clips {
            let Some(peaks) = peaks(clip.media, clip.stream) else {
                continue;
            };
            for (from, to, peak) in heard_peaks(clip, peaks) {
                if peak.is_none_or(|p| p >= threshold) {
                    continue;
                }
                match runs.last_mut() {
                    Some(run) if run.1 >= from => run.1 = to,
                    _ => runs.push((from, to)),
                }
            }
        }
        for (from, to) in runs {
            if to - from >= shortest {
                // Inward to whole frames.
                let from = self.rate.ceil(from + keep);
                let to = self.rate.floor((to - keep).max(0));
                if to > from {
                    found.push((from, to));
                }
            }
        }
        found
    }

    /// Tracks whose waveforms contribute to highlight suggestions.
    pub fn highlight_tracks(&self) -> impl Iterator<Item = &Track> {
        self.heard_tracks().map(|(_, t)| t).filter(|t| !t.mix.duck)
    }

    /// The `count` stretches of `length` most likely to be highlights, best first and never overlapping: where
    /// the voice is louder than it usually is (laughing, shouting) and, if there are subtitles, where the most
    /// words are said. Background tracks (those that duck) and muted ones are not the voice. A recording that
    /// stays even gives none. `peaks` is as for `silences`.
    pub fn highlights<'a>(
        &self,
        peaks: impl Fn(u32, u32) -> Option<&'a [u8]>,
        length: Time,
        count: usize,
    ) -> Vec<(Time, Time)> {
        let duration = self.duration();
        let seconds = (duration + SECOND - 1) / SECOND;
        let span = (length / SECOND).max(1);
        if seconds < span {
            return Vec::new();
        }
        let second = |t: Time| (t / SECOND).clamp(0, seconds - 1) as usize;
        // How loud each second is, the mean of its 10 ms peaks over every voice track.
        let (mut sum, mut bins) = (vec![0.0; seconds as usize], vec![0u32; seconds as usize]);
        for clip in self.highlight_tracks().flat_map(|t| &t.clips) {
            let Some(peaks) = peaks(clip.media, clip.stream) else {
                continue;
            };
            for (from, _, peak) in heard_peaks(clip, peaks) {
                sum[second(from)] += f64::from(peak.unwrap_or(0));
                bins[second(from)] += 1;
            }
        }
        let loud: Vec<f64> = sum.iter().zip(&bins).map(|(s, &n)| s / f64::from(n.max(1))).collect();
        // Louder than the voice usually is; pauses are not the usual voice.
        let mut heard: Vec<f64> = loud.iter().copied().filter(|&l| l > 0.0).collect();
        heard.sort_by(f64::total_cmp);
        let usual = heard.get(heard.len() / 2).copied().unwrap_or(0.0);
        let above: Vec<f64> = loud.iter().map(|l| (l - usual).max(0.0)).collect();
        // Words said each second, a cue's words spread evenly over it.
        let mut words = vec![0.0; seconds as usize];
        for c in self
            .subtitles
            .iter()
            .take_while(|c| c.start < duration)
            .filter(|c| c.duration > 0)
        {
            let each = c.text.split_whitespace().count() as f64 / c.duration as f64;
            let end = c.end().min(duration);
            let (first, last) = (second(c.start), second(end - 1));
            for (s, said) in words.iter_mut().enumerate().take(last + 1).skip(first) {
                let (a, b) = (s as Time * SECOND, (s as Time + 1) * SECOND);
                *said += each * (b.min(end) - a.max(c.start)) as f64;
            }
        }
        let scaled = |v: &[f64]| {
            let top = v.iter().copied().fold(0.0, f64::max);
            v.iter()
                .map(|x| if top > 0.0 { x / top } else { 0.0 })
                .collect::<Vec<_>>()
        };
        let (above, words) = (scaled(&above), scaled(&words));
        // Plenty of words alone is talk; a reaction weighs twice as much.
        let mut total = vec![0.0];
        for (a, w) in above.iter().zip(&words) {
            total.push(total.last().unwrap() + a + w / 2.0);
        }
        let span = span as usize;
        let score = |s: usize| total[s + span] - total[s];
        let mut found: Vec<usize> = Vec::new();
        while found.len() < count {
            let free = (0..=total.len() - 1 - span).filter(|&s| found.iter().all(|&f| s + span <= f || f + span <= s));
            // The earliest of equals, so the same recording always gives the same.
            let best = free.max_by(|&a, &b| score(a).total_cmp(&score(b)).then(b.cmp(&a)));
            match best {
                Some(s) if score(s) > 0.0 => found.push(s),
                _ => break,
            }
        }
        let at = |s: usize| self.rate.snap((s as Time * SECOND).min(duration));
        found.into_iter().map(|s| (at(s), at(s + span))).collect()
    }

    /// A red marker at both ends of each of the `ranges`, named "하이라이트 1" and "하이라이트 1 끝" in order. An end
    /// that already has a marker keeps it. Returns how many ranges got a new marker.
    pub fn mark_highlights(&mut self, ranges: &[(Time, Time)]) -> usize {
        let mut marked = 0;
        for (i, &(from, to)) in ranges.iter().enumerate() {
            let mut added = false;
            for (at, note) in [
                (from, format!("하이라이트 {}", i + 1)),
                (to, format!("하이라이트 {} 끝", i + 1)),
            ] {
                if self.marker_at(at).is_none() {
                    self.toggle_marker(at);
                    self.set_marker(at, MarkerColor::Red, &note);
                    added = true;
                }
            }
            marked += usize::from(added);
        }
        marked
    }

    /// Stretches of the timeline where one of the `words` (one cue each) is only a hesitation: "음", "어" and
    /// the like. Touching ones are joined, and the ends move inward to whole frames.
    pub fn fillers(&self, words: &[crate::Cue]) -> Vec<(Time, Time)> {
        let hesitations: Vec<_> = words.iter().filter(|w| is_filler(&w.text)).cloned().collect();
        self.word_ranges(&hesitations)
    }

    /// Stretches of the timeline the `words` (sorted, one cue each) fill. Touching ones are joined, and the ends
    /// move inward to whole frames.
    pub fn word_ranges(&self, words: &[crate::Cue]) -> Vec<(Time, Time)> {
        let mut said: Vec<(Time, Time)> = Vec::new();
        for w in words.iter().filter(|w| w.duration > 0) {
            match said.last_mut() {
                Some(last) if last.1 >= w.start => last.1 = last.1.max(w.end()),
                _ => said.push((w.start, w.end())),
            }
        }
        // After joining: two words that touch between two frames would leave the one between them.
        let inward = said
            .into_iter()
            .map(|(from, to)| (self.rate.ceil(from), self.rate.floor(to)));
        inward.filter(|(from, to)| to > from).collect()
    }

    /// Every chapter of a video of `from .. to`: its start in that video and its name. The first starts at the
    /// beginning; the others are the markers inside. A note names the chapter that starts at its marker.
    fn chapter_list(&self, (from, to): (Time, Time)) -> Vec<(Time, String)> {
        let first = self.marker_at(from);
        let inside = self.markers.iter().enumerate();
        let inside = inside.filter(|(i, m)| Some(*i) != first && m.at > from && m.at < to);
        std::iter::once((0, first.map_or("", |i| self.markers[i].note.as_str())))
            .chain(inside.map(|(_, m)| (m.at - from, m.note.as_str())))
            .enumerate()
            .map(|(i, (at, note))| {
                let name = if note.is_empty() {
                    format!("챕터 {}", i + 1)
                } else {
                    note.to_owned()
                };
                (at, name)
            })
            .collect()
    }

    /// Why YouTube would not show these chapters, if it would not: it wants three, each 10 seconds or longer.
    pub fn chapter_problem(&self, range: (Time, Time)) -> Option<String> {
        let starts: Vec<Time> = self.chapter_list(range).into_iter().map(|c| c.0).collect();
        if starts.len() < 3 {
            return Some("유튜브 목차에는 챕터가 3개 이상 필요합니다".to_owned());
        }
        let ends = starts.iter().skip(1).copied().chain([range.1 - range.0]);
        let short = starts.iter().zip(ends).position(|(&a, b)| b - a < 10 * SECOND)?;
        Some(format!("챕터 {}이(가) 유튜브 최소 길이 10초보다 짧습니다", short + 1))
    }

    /// Puts a marker where speech resumes after the `pauses` (start, end) most likely to change the subject,
    /// none closer than `gap` to another marker, the start or the end. Returns how many were added.
    /// Long pauses count, and with subtitles so does how little the words after one share with those before.
    /// The words said as the chapter begins become its name.
    pub fn suggest_chapters(&mut self, pauses: &[(Time, Time)], gap: Time) -> usize {
        // A pause twice as long is not twice the sign: its length counts by the fourth root.
        let score = |&(a, b): &(Time, Time)| {
            let change = self.change_of_subject(a, b);
            to_seconds(b - a).powf(0.25) * (0.1 + change * change)
        };
        let mut likely: Vec<(f64, (Time, Time))> = pauses.iter().map(|p| (score(p), *p)).collect();
        likely.sort_by(|a, b| b.0.total_cmp(&a.0));
        let end = self.duration();
        let mut added = 0;
        for (_, (a, b)) in likely {
            // Just before the voice returns, but never before the pause began.
            let at = self.rate.snap((b - SECOND / 2).max(a));
            let near = |t: Time| (t - at).abs() < gap;
            if near(0) || end - at < gap || self.markers.iter().any(|m| near(m.at)) {
                continue;
            }
            self.toggle_marker(at);
            let said = self.subtitles.iter().find(|c| c.end() > at && c.start <= b + SECOND);
            if let Some(name) = said.map(|c| c.text.split_whitespace().take(5).collect::<Vec<_>>().join(" ")) {
                self.set_marker(at, Default::default(), &name);
            }
            added += 1;
        }
        added
    }

    /// How different the words of the minute before the pause `a .. b` are from those of the minute after it,
    /// 0 to 1. Half without words on both sides, which leaves the choice to the length of the pause.
    fn change_of_subject(&self, a: Time, b: Time) -> f64 {
        const AROUND: Time = 60 * SECOND;
        let near = |from: Time, to: Time| {
            let mut count = HashMap::<String, f64>::new();
            let at = |t: Time| self.subtitles.partition_point(|c| c.start < t);
            for word in self.subtitles[at(from)..at(to)]
                .iter()
                .flat_map(|c| c.text.split_whitespace())
                .filter_map(stem)
            {
                *count.entry(word).or_default() += 1.0;
            }
            count
        };
        // A cue may run a little into the pause that the silence detection found.
        let (before, after) = (near(a - AROUND, a), near(b - SECOND, b + AROUND));
        let length = |m: &HashMap<String, f64>| m.values().map(|v| v * v).sum::<f64>().sqrt();
        let both = length(&before) * length(&after);
        if both == 0.0 {
            return 0.5;
        }
        let shared: f64 = before.iter().filter_map(|(k, v)| Some(v * after.get(k)?)).sum();
        1.0 - shared / both
    }

    /// YouTube chapter lines for a video of the stretch `range`: the start, then every marker in it.
    pub fn chapters(&self, range: (Time, Time)) -> String {
        self.chapter_list(range)
            .into_iter()
            .map(|(t, name)| {
                let s = t / SECOND;
                let clock = if s >= 3600 {
                    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                } else {
                    format!("{:02}:{:02}", s / 60, s % 60)
                };
                format!("{clock} {name}\n")
            })
            .collect()
    }
}

/// How much goes before each of `ranges`, and at the end all of them.
fn cut_before(ranges: &[(Time, Time)]) -> Vec<Time> {
    let lengths = ranges.iter().scan(0, |sum, r| {
        *sum += r.1 - r.0;
        Some(*sum)
    });
    std::iter::once(0).chain(lengths).collect()
}

/// The front of a word, which stays when particles and endings change: two letters of Korean, five of others.
fn stem(word: &str) -> Option<String> {
    let letters = word
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase);
    let take = if word.is_ascii() { 5 } else { 2 };
    let stem: String = letters.take(take).collect();
    (stem.chars().count() > 1).then_some(stem)
}

/// Every 10 ms of `clip`'s sound in the order it is heard: where on the timeline, and its loudest sample if the
/// waveform reaches that far. A frozen clip is a picture put there on purpose and gives nothing.
fn heard_peaks<'a>(clip: &'a Clip, peaks: &'a [u8]) -> impl Iterator<Item = (Time, Time, Option<u8>)> + 'a {
    let end = clip.source_in + clip.source_len();
    let backwards = clip.speed < 0;
    let bins = clip.source_in / PEAK..(end + PEAK - 1) / PEAK;
    let bins: Box<dyn Iterator<Item = Time>> = match (clip.audible(), backwards) {
        (false, _) => Box::new(std::iter::empty()),
        (true, true) => Box::new(bins.rev()),
        (true, false) => Box::new(bins),
    };
    // Where a source time is heard on the timeline, whichever way and however fast the clip runs.
    let heard = move |source: Time| clip.start + offset_of(clip, source);
    // Each piece begins where the one before it ended: with a ramp, finding a place is a search.
    let mut edge = None;
    bins.map(move |bin| {
        let (first, last) = if backwards { (bin + 1, bin) } else { (bin, bin + 1) };
        let from = edge.unwrap_or_else(|| heard(first * PEAK));
        let to = heard(last * PEAK);
        edge = Some(to);
        (from, to, peaks.get(bin as usize).copied())
    })
}

/// Only the sounds of hesitating, once punctuation and brackets are gone.
pub fn is_filler(text: &str) -> bool {
    let sound = |c: char| "음어으아에흠".contains(c);
    let mut letters = text.chars().filter(|c| c.is_alphanumeric()).peekable();
    // A caption such as "[음악]" is music, not a hesitation: it has letters outside the set.
    letters.peek().is_some() && letters.all(sound)
}

/// The `words` as they are once the sorted `ranges` are cut out and the rest pulled together: words that touch a
/// range are gone, the others move up by the length cut before them.
pub fn after_cut(words: &[crate::Cue], ranges: &[(Time, Time)]) -> Vec<crate::Cue> {
    words
        .iter()
        .filter(|w| !ranges.iter().any(|r| w.start < r.1 && w.end() > r.0))
        .map(|w| {
            let gone: Time = ranges.iter().filter(|r| r.1 <= w.start).map(|r| r.1 - r.0).sum();
            crate::Cue {
                start: w.start - gone,
                ..w.clone()
            }
        })
        .collect()
}

/// In a sorted line of spans that do not overlap: where the last one ending at or before `t` ends, and where
/// the next one starts (at or before `t` if it covers `t`).
fn around<T>(line: &[T], t: Time, span: impl Fn(&T) -> (Time, Time)) -> (Option<Time>, Option<Time>) {
    let at = line.partition_point(|x| span(x).1 <= t);
    let before = at.checked_sub(1).map(|i| span(&line[i]).1);
    (before, line.get(at).map(|x| span(x).0))
}

#[cfg(test)]
#[path = "tests/ranges.rs"]
mod tests;
