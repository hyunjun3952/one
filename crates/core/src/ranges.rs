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
        self.markers.retain(|&m| m < from || m >= to);
        for m in &mut self.markers {
            *m = map(*m);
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

    /// YouTube chapter lines: the start, then every marker.
    pub fn chapters(&self) -> String {
        std::iter::once(0)
            .chain(self.markers.iter().copied().filter(|&m| m > 0 && m < self.duration()))
            .enumerate()
            .map(|(i, t)| {
                let s = t / SECOND;
                let clock = if s >= 3600 {
                    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                } else {
                    format!("{:02}:{:02}", s / 60, s % 60)
                };
                format!("{clock} 챕터 {}\n", i + 1)
            })
            .collect()
    }
}
