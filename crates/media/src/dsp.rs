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
        // 3:1 above -18 dB, with 4 dB of make-up.
        let threshold = amplitude(-18.0);
        let makeup = amplitude(4.0);
        let sides = [(1.0 - mix.pan).min(1.0), (1.0 + mix.pan).min(1.0)].map(|g| g * mix.volume);
        for frame in samples.as_chunks_mut::<2>().0 {
            for (channel, x) in frame.iter_mut().enumerate() {
                for filter in &mut self.eq {
                    *x = filter.run(*x, channel);
                }
            }
            let mut gain = 1.0;
            if mix.compress {
                let level = self.level.follow(frame[0].abs().max(frame[1].abs()));
                if level > threshold {
                    gain = (level / threshold).powf(1.0 / 3.0 - 1.0);
                }
                gain *= makeup;
            }
            frame[0] *= gain * sides[0];
            frame[1] *= gain * sides[1];
        }
    }
}

/// Turns the background down by 12 dB while the voice is above -35 dB.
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

    pub fn run(&mut self, voice: &[f32], background: &mut [f32]) {
        for (v, b) in voice.as_chunks::<2>().0.iter().zip(background.as_chunks_mut::<2>().0) {
            let talking = self.voice.follow(v[0].abs().max(v[1].abs())) > amplitude(-35.0);
            let cut = self.gain.follow(if talking { 1.0 - amplitude(-12.0) } else { 0.0 });
            b[0] *= 1.0 - cut;
            b[1] *= 1.0 - cut;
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
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(hz: f32, level: f32, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .flat_map(|i| [level * (2.0 * PI * hz * i as f32 / RATE as f32).sin(); 2])
            .collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples[samples.len() / 2..].iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    fn through(mix: TrackMix, mut samples: Vec<f32>) -> Vec<f32> {
        Strip::new(RATE, mix).run(&mut samples);
        samples
    }

    #[test]
    fn volume_and_pan_set_the_two_sides() {
        let mix = TrackMix {
            volume: 0.5,
            pan: 1.0,
            ..Default::default()
        };
        assert_eq!(through(mix, vec![1.0, 1.0]), [0.0, 0.5]);
    }

    #[test]
    fn each_equalizer_band_changes_its_own_pitches() {
        let level = |mix: TrackMix, hz| peak(&through(mix, sine(hz, 0.1, 0.5))) / 0.1;
        for (mix, boosted, untouched) in [
            (
                TrackMix {
                    low: 12.0,
                    ..Default::default()
                },
                40.0,
                7001.0,
            ),
            (
                TrackMix {
                    mid: 12.0,
                    ..Default::default()
                },
                1500.0,
                40.0,
            ),
            (
                TrackMix {
                    high: 12.0,
                    ..Default::default()
                },
                14000.0,
                100.0,
            ),
        ] {
            assert!(
                (level(mix, boosted) - 4.0).abs() < 0.3,
                "{boosted} Hz: {}",
                level(mix, boosted)
            );
            assert!(
                (level(mix, untouched) - 1.0).abs() < 0.1,
                "{untouched} Hz: {}",
                level(mix, untouched)
            );
        }
    }

    #[test]
    fn the_compressor_narrows_the_range_between_loud_and_quiet() {
        let mix = TrackMix {
            compress: true,
            ..Default::default()
        };
        let loud = peak(&through(mix, sine(440.0, 1.0, 1.0)));
        let quiet = peak(&through(mix, sine(440.0, 0.05, 1.0)));
        assert!((0.2..0.5).contains(&loud), "{loud}");
        assert!((quiet - 0.05 * amplitude(4.0)).abs() < 0.005, "{quiet}");
    }

    #[test]
    fn the_background_ducks_only_while_the_voice_is_heard() {
        let mut duck = Ducker::new(RATE);
        let mut music = sine(200.0, 0.5, 1.0);
        duck.run(&sine(440.0, 0.3, 1.0), &mut music);
        assert!((peak(&music) - 0.5 * amplitude(-12.0)).abs() < 0.01, "{}", peak(&music));
        let silence = vec![0.0; RATE as usize * 8];
        let mut music = sine(200.0, 0.5, 4.0);
        duck.run(&silence, &mut music);
        assert!(peak(&music) > 0.49);
    }

    #[test]
    fn the_limiter_keeps_peaks_under_the_ceiling() {
        let samples = Limiter::new(RATE, 0.9).run(&sine(440.0, 3.0, 0.5));
        assert!(samples.iter().all(|s| s.abs() <= 0.9001));
        assert!(peak(&samples) > 0.8);
    }

    /// A gain that drops all at once shapes a sharp peak like clipping: it comes down beforehand.
    #[test]
    fn the_limiter_turns_down_before_a_peak_arrives() {
        let mut samples = vec![0.5f32; 2 * 4800];
        samples[2 * 2400..][..2].fill(2.0);
        let mut limiter = Limiter::new(RATE, 0.9);
        let out = limiter.run(&samples);
        assert_eq!(out.len(), samples.len() - 2 * limiter.lookahead());
        let gain: Vec<f32> = out.iter().zip(&samples).map(|(o, s)| o / s).collect();
        let steepest = gain
            .chunks(2)
            .zip(gain.chunks(2).skip(1))
            .take(2400)
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0, f32::max);
        assert!(steepest < 0.01, "{steepest}");
        assert!(out[2 * 2400] <= 0.9001);
        assert!(gain[0] > 0.999);
    }

    #[test]
    fn loudness_matches_the_reference_tone() {
        let measure = |level| {
            let mut l = Loudness::new(RATE);
            l.add(&sine(997.0, level, 3.0));
            l.integrated()
        };
        // A stereo sine at -23 dBFS reads -23 LUFS.
        let read = measure(amplitude(-23.0)).unwrap();
        assert!((read + 23.0).abs() < 0.1, "{read}");
        assert_eq!(measure(0.0), None);
    }
}
