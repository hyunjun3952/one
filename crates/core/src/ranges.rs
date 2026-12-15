//! Edits over stretches of time: cutting them out of everything, finding silent ones, chapter lists.
use crate::compound::offset_of;
use crate::to_seconds;
use crate::{Clip, MarkerColor, Project, SECOND, Time, TrackKind};

impl Project {
    /// Takes `from .. to` out of the subtitles and markers; later ones move earlier.
    pub(crate) fn cut_time(&mut self, from: Time, to: Time) {
        let map = |t: Time| {
            if t < from {
                t
            } else if t < to {
                from
            } else {
                t - (to - from)
            }
        };
        self.markers.retain(|m| m.at < from || m.at >= to);
        for m in &mut self.markers {
            m.at = map(m.at);
        }
        for c in &mut self.subtitles {
            let (start, end) = (map(c.start), map(c.end()));
            for w in &mut c.words {
                *w = map(c.start + *w) - start;
            }
            (c.start, c.duration) = (start, end - start);
        }
        self.subtitles.retain(|c| c.duration > 0);
    }

    /// The empty stretch around `t` that can be closed: no clip on an unlocked track and no subtitle is in it,
    /// and something comes after it.
    pub fn gap_at(&self, t: Time) -> Option<(Time, Time)> {
        let clips = self.tracks.iter().filter(|x| !x.locked).flat_map(|x| &x.clips);
        let taken = clips
            .map(|c| (c.start, c.end()))
            .chain(self.subtitles.iter().map(|c| (c.start, c.end())));
        let (mut from, mut to) = (0, None);
        for (start, end) in taken {
            if end <= t {
                from = from.max(end);
            } else if start > t {
                to = Some(to.map_or(start, |x: Time| x.min(start)));
            } else {
                return None;
            }
        }
        to.filter(|_| t >= 0).map(|to| (from, to))
    }

    /// Removes the stretches from every track and closes the gaps. They must not overlap.
    pub fn remove_ranges(&mut self, ranges: &[(Time, Time)]) -> bool {
        let mut ranges: Vec<(Time, Time)> = ranges.iter().copied().filter(|r| r.0 >= 0 && r.1 > r.0).collect();
        // Latest first, so that closing one gap does not move the ones still to go.
        ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
        let before = self.clone();
        for (from, to) in ranges {
            self.split_at(from, None);
            self.split_at(to, None);
            for track in self.tracks.iter_mut().filter(|t| !t.locked) {
                track.clips.retain(|c| c.end() <= from || c.start >= to);
                for c in track.clips.iter_mut().filter(|c| c.start >= to) {
                    c.start -= to - from;
                }
            }
            self.cut_time(from, to);
        }
        *self != before
    }

    /// Stretches of an audio track that stay below `threshold` (0..255) for at least `shortest`,
    /// less `keep` on each side. `peaks(media, stream)` is the loudest sample of every 10 ms.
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
                if peak.is_some_and(|p| p >= threshold) {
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
                let from = self.rate.frame_time(self.rate.frame_at(from + keep - 1) + 1);
                let to = self.rate.frame_time(self.rate.frame_at((to - keep).max(0)));
                if to > from {
                    found.push((from, to));
                }
            }
        }
        found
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
        let seconds = (self.duration() + SECOND - 1) / SECOND;
        let span = (length / SECOND).max(1);
        if seconds < span {
            return Vec::new();
        }
        let second = |t: Time| (t / SECOND).clamp(0, seconds - 1) as usize;
        // How loud each second is, the mean of its 10 ms peaks over every voice track.
        let (mut sum, mut bins) = (vec![0.0; seconds as usize], vec![0u32; seconds as usize]);
        let voices = self
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio && !t.muted && !t.mix.duck);
        for clip in voices.flat_map(|t| &t.clips) {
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
        for c in self.subtitles.iter().filter(|c| c.duration > 0) {
            let each = c.text.split_whitespace().count() as f64 / c.duration as f64;
            let (first, last) = (second(c.start), second(c.end() - 1));
            for (s, said) in words.iter_mut().enumerate().take(last + 1).skip(first) {
                let (a, b) = (s as Time * SECOND, (s as Time + 1) * SECOND);
                *said += each * (b.min(c.end()) - a.max(c.start)) as f64;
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
        let at = |s: usize| self.rate.snap((s as Time * SECOND).min(self.duration()));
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
        let mut found: Vec<(Time, Time)> = Vec::new();
        for w in words.iter().filter(|w| w.duration > 0) {
            let from = self
                .rate
                .frame_time(self.rate.frame_at(w.start + self.rate.frame_time(1) - 1));
            let to = self.rate.frame_time(self.rate.frame_at(w.end()));
            match found.last_mut() {
                Some(last) if last.1 >= from => last.1 = last.1.max(to),
                _ if to > from => found.push((from, to)),
                _ => {}
            }
        }
        found
    }

    /// Every chapter: its start and its name. The first starts at the beginning; the others are the markers inside
    /// the timeline, named by their notes.
    fn chapter_list(&self) -> Vec<(Time, String)> {
        let inside = self.markers.iter().filter(|m| m.at > 0 && m.at < self.duration());
        std::iter::once((0, ""))
            .chain(inside.map(|m| (m.at, m.note.as_str())))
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
    pub fn chapter_problem(&self) -> Option<String> {
        let starts: Vec<Time> = self.chapter_list().into_iter().map(|c| c.0).collect();
        if starts.len() < 3 {
            return Some("챕터가 3개 이상이어야 유튜브가 목차로 인식합니다. 마커를 더 넣으세요".to_owned());
        }
        let ends = starts.iter().skip(1).copied().chain([self.duration()]);
        let short = starts.iter().zip(ends).position(|(&a, b)| b - a < 10 * SECOND)?;
        Some(format!(
            "챕터 {}이(가) 10초보다 짧습니다. 유튜브는 챕터를 10초 이상으로 봅니다",
            short + 1
        ))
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
            let mut count = std::collections::HashMap::<String, f64>::new();
            let said = self.subtitles.iter().filter(|c| c.start >= from && c.start < to);
            for word in said.flat_map(|c| c.text.split_whitespace()).filter_map(stem) {
                *count.entry(word).or_default() += 1.0;
            }
            count
        };
        // A cue may run a little into the pause that the silence detection found.
        let (before, after) = (near(a - AROUND, a), near(b - SECOND, b + AROUND));
        let length = |m: &std::collections::HashMap<String, f64>| m.values().map(|v| v * v).sum::<f64>().sqrt();
        let both = length(&before) * length(&after);
        if both == 0.0 {
            return 0.5;
        }
        let shared: f64 = before.iter().filter_map(|(k, v)| Some(v * after.get(k)?)).sum();
        1.0 - shared / both
    }
    /// YouTube chapter lines: the start, then every marker.
    pub fn chapters(&self) -> String {
        self.chapter_list()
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
    const BIN: Time = SECOND / 100;
    let end = clip.source_in + clip.source_len();
    let bins = clip.source_in / BIN..(end + BIN - 1) / BIN;
    let bins: Box<dyn Iterator<Item = Time>> = match (clip.audible(), clip.speed < 0) {
        (false, _) => Box::new(std::iter::empty()),
        (true, true) => Box::new(bins.rev()),
        (true, false) => Box::new(bins),
    };
    // Where a source time is heard on the timeline, whichever way and however fast the clip runs.
    let heard = move |source: Time| clip.start + offset_of(clip, source);
    bins.map(move |bin| {
        let (a, b) = (heard(bin * BIN), heard((bin + 1) * BIN));
        let (from, to) = (a.min(b).max(clip.start), a.max(b).min(clip.end()));
        (from, to, peaks.get(bin as usize).copied())
    })
}

/// Only the sounds of hesitating, once punctuation and brackets are gone.
fn is_filler(text: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_is_empty_on_every_unlocked_track_and_holds_no_subtitle() {
        let mut p = Project::default();
        let media = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
        p.append(media);
        p.remove_ranges(&[(0, SECOND)]);
        // Clips at 3..5 s and 7..9 s of what is left.
        for t in [3, 5, 7] {
            p.split(t * SECOND, None);
        }
        for start in [0, 5 * SECOND] {
            let group = p.clips().find(|c| c.start == start).unwrap().group;
            p.delete(group, false);
        }
        assert_eq!(p.gap_at(SECOND), Some((0, 3 * SECOND)));
        assert_eq!(p.gap_at(6 * SECOND), Some((5 * SECOND, 7 * SECOND)));
        assert_eq!(p.gap_at(4 * SECOND), None, "a clip is there");
        assert_eq!(p.gap_at(20 * SECOND), None, "nothing follows");
        p.add_cue(SECOND, SECOND, "안녕");
        let cue = p.subtitles[0].clone();
        assert_eq!(p.gap_at(cue.start), None);
        assert_eq!(p.gap_at(0), Some((0, cue.start)));
    }
}
