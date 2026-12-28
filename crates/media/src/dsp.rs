//! Sound processing of the mixer: equalizer, compressor, ducking, limiter and loudness.
//! Everything works on interleaved stereo.
use one_core::TrackMix;
use std::collections::VecDeque;
use std::f32::consts::PI;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    state: [[f32; 2]; 2],
}

impl Biquad {
    fn new([b0, b1, b2]: [f32; 3], [a0, a1, a2]: [f32; 3]) -> Self {
        Self {
            b: [b0 / a0, b1 / a0, b2 / a0],
            a: [a1 / a0, a2 / a0],
            state: Default::default(),
        }
    }

    fn run(&mut self, x: f32, channel: usize) -> f32 {
        let s = &mut self.state[channel];
        let y = self.b[0] * x + s[0];
        s[0] = self.b[1] * x - self.a[0] * y + s[1];
        s[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    /// The shelf and peak filters of the Audio EQ Cookbook.
    fn peak(rate: f32, f: f32, q: f32, db: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * f / rate;
        let alpha = w.sin() / (2.0 * q);
        Self::new(
            [1.0 + alpha * a, -2.0 * w.cos(), 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * w.cos(), 1.0 - alpha / a],
        )
    }

    fn shelf(rate: f32, f: f32, q: f32, db: f32, high: bool) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * f / rate;
        let (cos, k) = (w.cos(), a.sqrt() * w.sin() / q);
        // The high shelf is the low shelf with the cosine terms turned over.
        let s = if high { -1.0 } else { 1.0 };
        let c = s * cos;
        Self::new(
            [
                a * ((a + 1.0) - (a - 1.0) * c + k),
                s * 2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                a * ((a + 1.0) - (a - 1.0) * c - k),
            ],
            [
                (a + 1.0) + (a - 1.0) * c + k,
                s * -2.0 * ((a - 1.0) + (a + 1.0) * c),
                (a + 1.0) + (a - 1.0) * c - k,
            ],
        )
    }
}

/// Follows the level up quickly and down slowly.
#[derive(Clone, Copy)]
struct Envelope {
    value: f32,
    up: f32,
    down: f32,
}

impl Envelope {
    fn new(rate: f32, attack: f32, release: f32) -> Self {
        Self {
            value: 0.0,
            up: (-1.0 / (attack * rate)).exp(),
            down: (-1.0 / (release * rate)).exp(),
        }
    }

    fn follow(&mut self, x: f32) -> f32 {
        let k = if x > self.value { self.up } else { self.down };
        self.value = x + (self.value - x) * k;
        self.value
    }
}

fn amplitude(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// The equalizer and compressor of one track.
pub(crate) struct Strip {
    mix: TrackMix,
    eq: Vec<Biquad>,
    level: Envelope,
}

impl Strip {
    pub fn new(rate: u32, mix: TrackMix) -> Self {
        let r = rate as f32;
        let mut eq = Vec::new();
        if mix.low != 0.0 {
            eq.push(Biquad::shelf(r, 200.0, 0.707, mix.low, false));
        }
        if mix.mid != 0.0 {
            eq.push(Biquad::peak(r, 1500.0, 0.8, mix.mid));
        }
        if mix.high != 0.0 {
            eq.push(Biquad::shelf(r, 5000.0, 0.707, mix.high, true));
        }
        Self {
            mix,
            eq,
            level: Envelope::new(r, 0.005, 0.15),
        }
    }

    pub fn run(&mut self, samples: &mut [f32]) {
        let mix = self.mix;
        // 3:1 above -18 dB, with 4 dB of make-up, at the usual strength.
        let threshold = amplitude(-18.0);
        let makeup = amplitude(4.0 * mix.compress);
        let slope = 1.0 / (1.0 + 2.0 * mix.compress) - 1.0;
        let sides = [(1.0 - mix.pan).min(1.0), (1.0 + mix.pan).min(1.0)].map(|g| g * mix.volume);
        for frame in samples.as_chunks_mut::<2>().0 {
            for (channel, x) in frame.iter_mut().enumerate() {
                for filter in &mut self.eq {
                    *x = filter.run(*x, channel);
                }
            }
            let mut gain = 1.0;
            if mix.compress > 0.0 {
                let level = self.level.follow(frame[0].abs().max(frame[1].abs()));
                if level > threshold {
                    gain = (level / threshold).powf(slope);
                }
                gain *= makeup;
            }
            frame[0] *= gain * sides[0];
            frame[1] *= gain * sides[1];
        }
    }
}

/// What ducking takes from the background at the strength `duck`: 12 dB at the usual one.
pub(crate) fn ducked(duck: f32) -> f32 {
    1.0 - amplitude(-12.0 * duck)
}

/// Turns the background down while the voice is above -35 dB.
pub(crate) struct Ducker {
    voice: Envelope,
    gain: Envelope,
}

impl Ducker {
    pub fn new(rate: u32) -> Self {
        let r = rate as f32;
        Self {
            voice: Envelope::new(r, 0.005, 0.4),
            gain: Envelope::new(r, 0.08, 0.5),
        }
    }

    /// `cut` is the sum of what `ducked` takes from each background track, as they need not be equally strong.
    pub fn run(&mut self, voice: &[f32], background: &mut [f32], cut: &[f32]) {
        let sounds = background.as_chunks_mut::<2>().0.iter_mut().zip(cut.as_chunks::<2>().0);
        for (v, (b, cut)) in voice.as_chunks::<2>().0.iter().zip(sounds) {
            let talking = self.voice.follow(v[0].abs().max(v[1].abs())) > amplitude(-35.0);
            let part = self.gain.follow(f32::from(talking));
            b[0] -= part * cut[0];
            b[1] -= part * cut[1];
        }
    }
}

/// Holds peaks under `ceiling`: down smoothly over the 5 ms before a peak, back up over 100 ms. It
/// hands sound back that much later than it takes it in, so the caller feeds it that far ahead.
pub(crate) struct Limiter {
    ceiling: f32,
    /// How much of the way back up one sample goes.
    release: f32,
    pending: Vec<f32>,
    gain: f32,
    /// The gains of the last 5 ms, whose mean is applied.
    recent: VecDeque<f32>,
    lookahead: usize,
}

impl Limiter {
    pub fn new(rate: u32, ceiling: f32) -> Self {
        Self {
            ceiling,
            release: 1.0 - (-1.0 / (0.1 * rate as f32)).exp(),
            pending: Vec::new(),
            gain: 1.0,
            recent: VecDeque::new(),
            lookahead: rate as usize / 200,
        }
    }

    pub fn ceiling(&self) -> f32 {
        self.ceiling
    }

    pub fn lookahead(&self) -> usize {
        self.lookahead
    }

    /// Takes in stereo samples and returns those that now have `lookahead` more behind them.
    pub fn run(&mut self, samples: &[f32]) -> Vec<f32> {
        self.pending.extend_from_slice(samples);
        let ceiling = self.ceiling;
        let wanted: Vec<f32> = self
            .pending
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| (ceiling / f[0].abs().max(f[1].abs()).max(ceiling)).min(1.0))
            .collect();
        let ready = wanted.len().saturating_sub(self.lookahead);
        let mut out = Vec::with_capacity(ready * 2);
        let mut sum: f32 = self.recent.iter().sum();
        for i in 0..ready {
            // Every gain in the mean has seen this sample coming, so the mean is low enough for it.
            let coming = wanted[i..=i + self.lookahead].iter().fold(1.0f32, |m, &g| m.min(g));
            self.gain = coming.min(self.gain + (1.0 - self.gain) * self.release);
            self.recent.push_back(self.gain);
            sum += self.gain;
            if self.recent.len() > self.lookahead {
                sum -= self.recent.pop_front().unwrap_or_default();
            }
            let gain = sum / self.recent.len() as f32;
            out.extend([self.pending[2 * i] * gain, self.pending[2 * i + 1] * gain]);
        }
        self.pending.drain(..ready * 2);
        out
    }
}

/// Integrated loudness after ITU-R BS.1770, as YouTube measures it.
pub struct Loudness {
    filters: [Biquad; 2],
    step: usize,
    sum: f64,
    count: usize,
    /// Energy of every 100 ms.
    parts: Vec<f64>,
}

impl Loudness {
    pub fn new(rate: u32) -> Self {
        let r = rate as f32;
        // The two filters of the standard, for any sample rate.
        let k = (PI * 1_681.974_5 / r).tan();
        let q = 0.707_175_25;
        let vh = 10f32.powf(3.999_843_8 / 20.0);
        let vb = vh.powf(0.499_666_78);
        let shelf = Biquad::new(
            [vh + vb * k / q + k * k, 2.0 * (k * k - vh), vh - vb * k / q + k * k],
            [1.0 + k / q + k * k, 2.0 * (k * k - 1.0), 1.0 - k / q + k * k],
        );
        let k = (PI * 38.135_47 / r).tan();
        let q = 0.500_327_05;
        let a0 = 1.0 + k / q + k * k;
        let mut highpass = Biquad::new([1.0, -2.0, 1.0], [a0, 2.0 * (k * k - 1.0), 1.0 - k / q + k * k]);
        highpass.b = [1.0, -2.0, 1.0];
        Self {
            filters: [shelf, highpass],
            step: rate as usize / 10,
            sum: 0.0,
            count: 0,
            parts: Vec::new(),
        }
    }

    pub fn add(&mut self, samples: &[f32]) {
        for frame in samples.as_chunks::<2>().0 {
            for (channel, &x) in frame.iter().enumerate() {
                let y = self.filters.iter_mut().fold(x, |x, f| f.run(x, channel));
                self.sum += (y as f64) * (y as f64);
            }
            self.count += 1;
            if self.count == self.step {
                self.parts.push(self.sum / self.step as f64);
                (self.sum, self.count) = (0.0, 0);
            }
        }
    }

    /// LUFS, or None for silence and for less than 400 ms.
    pub fn integrated(&self) -> Option<f32> {
        let lufs = |energy: f64| -0.691 + 10.0 * energy.log10();
        let blocks: Vec<f64> = self.parts.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).collect();
        let gated = |floor: f64| {
            let kept: Vec<f64> = blocks.iter().copied().filter(|&e| lufs(e) > floor).collect();
            (!kept.is_empty()).then(|| kept.iter().sum::<f64>() / kept.len() as f64)
        };
        let relative = lufs(gated(-70.0)?) - 10.0;
        Some(lufs(gated(relative.max(-70.0))?) as f32)
    }
}

#[cfg(test)]
#[path = "tests/dsp.rs"]
mod tests;
