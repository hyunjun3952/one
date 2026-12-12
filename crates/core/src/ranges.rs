//! Edits over stretches of time: cutting them out of everything, finding silent ones, chapter lists.
use crate::compound::offset_of;
use crate::{Project, SECOND, Time};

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
            (c.start, c.duration) = (start, end - start);
        }
        self.subtitles.retain(|c| c.duration > 0);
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
            for track in &mut self.tracks {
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
        const BIN: Time = SECOND / 100;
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
            // A frozen clip is a picture put there on purpose, not a pause to cut.
            if !clip.audible() {
                continue;
            }
            let end = clip.source_in + clip.source_len();
            // Where a source time is heard on the timeline, whichever way and however fast the clip runs.
            let heard = |source: Time| clip.start + offset_of(clip, source);
            let mut bins: Vec<Time> = (clip.source_in / BIN..(end + BIN - 1) / BIN).collect();
            if clip.speed < 0 {
                bins.reverse();
            }
            for bin in bins {
                if peaks.get(bin as usize).is_some_and(|&p| p >= threshold) {
                    continue;
                }
                let (a, b) = (heard(bin * BIN), heard((bin + 1) * BIN));
                let (from, to) = (a.min(b).max(clip.start), a.max(b).min(clip.end()));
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

    /// Puts a marker where speech resumes after the longest `pauses` (start, end), none closer than `gap` to
    /// another marker, the start or the end. Returns how many were added.
    // shortcut: a long pause is the only sign of a new topic; use the transcript when chapters should follow the words.
    pub fn suggest_chapters(&mut self, pauses: &[(Time, Time)], gap: Time) -> usize {
        let mut longest = pauses.to_vec();
        longest.sort_by_key(|&(a, b)| std::cmp::Reverse(b - a));
        let end = self.duration();
        let mut added = 0;
        for (a, b) in longest {
            // Just before the voice returns, but never before the pause began.
            let at = self.rate.snap((b - SECOND / 2).max(a));
            let near = |t: Time| (t - at).abs() < gap;
            if near(0) || end - at < gap || self.markers.iter().any(|m| near(m.at)) {
                continue;
            }
            self.toggle_marker(at);
            added += 1;
        }
        added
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
