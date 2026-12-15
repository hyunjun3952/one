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
#[path = "tests/sync.rs"]
mod tests;
