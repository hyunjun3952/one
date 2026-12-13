//! Lining up two recordings of the same sound, such as a camera's own microphone and a separate one.
use crate::{Clip, Project, SECOND, Time};

/// The peaks are one per 10 ms.
const BIN: Time = SECOND / 100;
/// How much of each recording is compared (5 minutes), and how far apart they may be.
const WINDOW: usize = 30_000;
const MAX_LAG: isize = 30_000;
/// Overlap that is always enough to judge by (30 s), however long the recordings are.
const ENOUGH: usize = 3000;
/// The first pass compares blocks of this many bins, then the best of its shifts are looked at closely.
const COARSE: usize = 10;
const CANDIDATES: usize = 8;
/// Below this the two do not sound alike enough to trust.
const CONFIDENT: f32 = 0.3;

/// The shifts of `lags` scored by how alike the overlapping loudness is, those with too little overlap left out.
fn scores<'a>(
    a: &'a [f32],
    b: &'a [f32],
    least: usize,
    lags: std::ops::RangeInclusive<isize>,
) -> impl Iterator<Item = (isize, f32)> + 'a {
    lags.filter_map(move |lag| {
        // Bin i of the reference meets bin i - lag of the other.
        let from = lag.max(0) as usize;
        let to = a.len().min((b.len() as isize + lag).max(0) as usize);
        if to < from + least {
            return None;
        }
        let (x, y) = (&a[from..to], &b[(from as isize - lag) as usize..]);
        let (mut dot, mut energy_a, mut energy_b) = (0.0f32, 0.0f32, 0.0f32);
        for (&x, &y) in x.iter().zip(y) {
            dot += x * y;
            energy_a += x * x;
            energy_b += y * y;
        }
        Some((lag, dot / (energy_a * energy_b).sqrt().max(f32::EPSILON)))
    })
}

/// `other` shifted later by the returned number of bins lines up best with `reference`, and how well (0..1).
/// Loudness over time is compared, so the two may differ in tone and level.
pub(crate) fn best_lag(reference: &[u8], other: &[u8]) -> Option<(isize, f32)> {
    let centred = |v: &[u8]| -> Vec<f32> {
        let v = &v[..v.len().min(WINDOW)];
        let mean = v.iter().map(|&x| x as f32).sum::<f32>() / v.len().max(1) as f32;
        v.iter().map(|&x| x as f32 - mean).collect()
    };
    let (a, b) = (centred(reference), centred(other));
    let least = (a.len().min(b.len()) / 2).min(ENOUGH);
    if least < 100 {
        return None;
    }
    let best = |found: &mut dyn Iterator<Item = (isize, f32)>| found.max_by(|x, y| x.1.total_cmp(&y.1));
    let found = if least < 100 * COARSE {
        best(&mut scores(&a, &b, least, -MAX_LAG..=MAX_LAG))
    } else {
        let blocks = |v: &[f32]| -> Vec<f32> {
            v.chunks(COARSE)
                .map(|c| c.iter().sum::<f32>() / c.len() as f32)
                .collect()
        };
        let (small_a, small_b) = (blocks(&a), blocks(&b));
        let wide = MAX_LAG / COARSE as isize;
        let mut rough: Vec<(isize, f32)> = scores(&small_a, &small_b, least / COARSE, -wide..=wide).collect();
        rough.sort_by(|x, y| y.1.total_cmp(&x.1));
        best(&mut rough.iter().take(CANDIDATES).flat_map(|&(lag, _)| {
            let at = lag * COARSE as isize;
            scores(&a, &b, least, at - COARSE as isize..=at + COARSE as isize)
        }))
    };
    found.filter(|&(_, s)| s >= CONFIDENT)
}

impl Project {
    /// Moves the group of `mover` so that its sound lines up with that of `still`. `peaks(media, stream)` is the
    /// loudest sample of every 10 ms. Returns how far it was wanted to move and how far it could, or None
    /// when the two do not match or one of them is not plain sound at normal speed.
    pub fn sync<'a>(
        &mut self,
        still: u32,
        mover: u32,
        peaks: impl Fn(u32, u32) -> Option<&'a [u8]>,
    ) -> Option<(Time, Time)> {
        let (a, b) = (self.clip(still)?.clone(), self.clip(mover)?.clone());
        let plain = |c: &Clip| c.speed == 100 && c.ramp.is_none();
        if !plain(&a) || !plain(&b) || a.group == b.group {
            return None;
        }
        let wanted = offset(&a, &b, &peaks)?;
        Some((wanted, self.move_group(b.group, wanted)))
    }
}

/// How far `mover` has to move for its sound to line up with that of `still`. None when a peak list is
/// missing or the two do not sound alike.
pub(crate) fn offset<'a>(still: &Clip, mover: &Clip, peaks: &impl Fn(u32, u32) -> Option<&'a [u8]>) -> Option<Time> {
    // Both start at their first used sample, so that bins are comparable.
    let from = |c: &Clip| (c.source_in / BIN) as usize;
    let slice = |c: &Clip| peaks(c.media, c.stream).map(|p| p.get(from(c)..).unwrap_or_default().to_vec());
    let (lag, _) = best_lag(&slice(still)?, &slice(mover)?)?;
    // Where bin 0 of each slice is on the timeline.
    let origin = |c: &Clip| c.start + from(c) as Time * BIN - c.source_in;
    Some(origin(still) + lag as Time * BIN - origin(mover))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 40 s of quiet with a clap-like burst every 1.7 s, the first at bin `first`.
    fn claps(first: usize, length: usize) -> Vec<u8> {
        let mut v = vec![3u8; length];
        for n in 0..20 {
            let at = first + n * 170 + (n * n * 7) % 40;
            for (i, level) in [200, 120, 60, 30].into_iter().enumerate() {
                if let Some(slot) = v.get_mut(at + i) {
                    *slot = level;
                }
            }
        }
        v
    }

    #[test]
    fn the_shift_between_two_recordings_of_the_same_claps_is_found() {
        let reference = claps(100, 4000);
        // The same sound heard 0.5 s later in `other`, at another level.
        let other: Vec<u8> = claps(150, 4000).iter().map(|&x| x / 2).collect();
        let (lag, score) = best_lag(&reference, &other).unwrap();
        // Moving `other` 50 bins earlier lines it up.
        assert_eq!(lag, -50);
        assert!(score > 0.9, "{score}");
    }

    /// Loudness with no rhythm to it, so that only one shift fits.
    fn noise(mut x: u32, length: usize) -> Vec<u8> {
        (0..length)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn recordings_started_minutes_apart_are_still_matched() {
        let long = noise(12345, 40_000);
        for apart in [9_003, 25_007] {
            // `other` was started later: what it has first, the reference has `apart` bins in.
            assert_eq!(best_lag(&long, &long[apart..]).map(|b| b.0), Some(apart as isize));
            assert_eq!(best_lag(&long[apart..], &long).map(|b| b.0), Some(-(apart as isize)));
        }
    }

    #[test]
    fn unrelated_sounds_are_not_matched() {
        let random = |mut x: u32| -> Vec<u8> {
            (0..4000)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    (x >> 24) as u8
                })
                .collect()
        };
        let (noise, other) = (random(12345), random(987_654_321));
        assert_eq!(best_lag(&noise, &other), None);
        assert_eq!(best_lag(&[1, 2, 3], &[1, 2, 3]), None);
    }

    #[test]
    fn the_second_clip_is_moved_to_line_up_with_the_first() {
        let mut p = Project::default();
        let a = p.add_media("a.wav".into(), 40 * SECOND, None, 1);
        let b = p.add_media("b.wav".into(), 40 * SECOND, None, 1);
        p.append(a);
        // `b` sits 5 s in and hears every clap 0.7 s earlier than `a`, so it belongs 0.7 s later.
        p.overlay(b, 5 * SECOND);
        let (first, second) = (p.tracks[1].clips[0].id, p.tracks[2].clips[0].id);
        let (pa, pb) = (claps(300, 4000), claps(230, 4000));
        let peaks = |media: u32, _| Some(if media == a { pa.as_slice() } else { pb.as_slice() });
        let moved = p.sync(first, second, peaks).unwrap();
        assert_eq!(p.tracks[2].clips[0].start, 7 * SECOND / 10);
        assert_eq!(moved.0, moved.1);
        // Clips that are already one recording have nothing to line up.
        assert_eq!(p.sync(first, first, peaks), None);
    }
}
