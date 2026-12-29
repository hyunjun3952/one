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
        compress: 1.0,
        ..Default::default()
    };
    let loud = peak(&through(mix, sine(440.0, 1.0, 1.0)));
    let quiet = peak(&through(mix, sine(440.0, 0.05, 1.0)));
    assert!((0.2..0.5).contains(&loud), "{loud}");
    assert!((quiet - 0.05 * amplitude(4.0)).abs() < 0.005, "{quiet}");
    let range = |compress| {
        let mix = TrackMix {
            compress,
            ..Default::default()
        };
        peak(&through(mix, sine(440.0, 1.0, 1.0))) / peak(&through(mix, sine(440.0, 0.05, 1.0)))
    };
    assert!(range(0.5) > range(1.0) && range(1.0) > range(2.0) && range(2.0) > 1.0);
}

#[test]
fn the_background_ducks_only_while_the_voice_is_heard() {
    let part = |music: &[f32], strength| music.iter().map(|s| s * ducked(strength)).collect::<Vec<f32>>();
    for (strength, db) in [(0.5, -6.0), (1.0, -12.0), (2.0, -24.0)] {
        let mut duck = Ducker::new(RATE);
        let mut music = sine(200.0, 0.5, 1.0);
        let cut = part(&music, strength);
        duck.run(&sine(440.0, 0.3, 1.0), &mut music, &cut);
        assert!((peak(&music) - 0.5 * amplitude(db)).abs() < 0.01, "{}", peak(&music));
        let silence = vec![0.0; RATE as usize * 8];
        let mut music = sine(200.0, 0.5, 4.0);
        let cut = part(&music, strength);
        duck.run(&silence, &mut music, &cut);
        assert!(peak(&music) > 0.49);
    }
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
