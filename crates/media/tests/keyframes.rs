//! Needs the ffmpeg command. Opacity, colour and volume that change over a clip: the preview and the exported file.
mod common;

use common::{dir, exported, grey_clip, project_of};
use one_core::{Keyed, Look, Project, SECOND, Time};
use one_media::{Canvas, Colour, Cursor, Export, Mixer, Renderer, export};
use std::path::Path;
use std::sync::Arc;

/// The recording with its opacity, exposure and volume moving over its first and second half.
fn animated(source: &Path) -> Project {
    let (mut p, _) = project_of(source);
    let (picture, sound) = (p.tracks[0].clips[0].id, p.tracks[1].clips[0].id);
    for (t, opacity, exposure, volume) in [
        (0, 1.0, 0.0, 0.0),
        (SECOND, 0.25, 0.0, 1.0),
        (2 * SECOND, 1.0, -2.0, 0.25),
    ] {
        p.add_key(picture, t, Keyed::Opacity);
        p.set_opacity(picture, t, opacity);
        p.add_key(picture, t, Keyed::Colour);
        let look = Look {
            exposure,
            ..Look::default()
        };
        p.set_look_at(picture, t, look);
        p.add_key(sound, t, Keyed::Volume);
        p.set_volume(sound, t, volume);
    }
    p
}

/// The luma in the middle of what the preview composes at `t`.
fn previewed(p: &Project, cursor: &mut Cursor, t: Time) -> i64 {
    let mut renderer = Renderer::default();
    let items = renderer
        .items(p, t, &mut |_, _, source| {
            Ok(Some(Arc::clone(&cursor.frame_at(source)?)))
        })
        .unwrap();
    let mut canvas = Canvas::new(
        p.size,
        Colour {
            bt709: false,
            full_range: false,
        },
    );
    let picture = renderer.compose(&mut canvas, &items).unwrap();
    middle(&picture)
}

fn middle(picture: &ffmpeg_next::frame::Video) -> i64 {
    picture.data(0)[180 * picture.stride(0) + 320] as i64
}

fn loudness(mix: &[f32]) -> f32 {
    (mix.iter().map(|s| s * s).sum::<f32>() / mix.len() as f32).sqrt()
}

#[test]
fn a_moving_opacity_and_colour_are_exported_as_they_are_previewed() {
    one_media::init().unwrap();
    let dir = dir("picture");
    let source = grey_clip(&dir, &["-g", "20"]);
    let p = animated(&source);
    let out = exported(&p, &dir);
    let (mut read, mut written) = (Cursor::open(&source).unwrap(), Cursor::open(&out).unwrap());
    let mut plain = p.clone();
    let id = p.tracks[0].clips[0].id;
    for of in [Keyed::Opacity, Keyed::Colour] {
        plain.clear_keys(id, of);
    }
    plain.set_look(id, Look::default());
    for n in [1, 15, 29, 30, 45, 58] {
        let t = p.rate.frame_time(n);
        let shown = previewed(&p, &mut read, t);
        let file = written.frame_at(t + p.rate.frame_time(1) / 2).unwrap();
        let got = middle(&file.nv12);
        assert!((got - shown).abs() <= 4, "frame {n}: {shown} previewed, {got} exported");
        if n == 30 {
            // A quarter of the picture over black.
            let whole = previewed(&plain, &mut read, t);
            assert!((shown - (16 + (whole - 16) / 4)).abs() <= 2, "{shown} of {whole}");
        }
    }
    drop((read, written));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_moving_volume_is_exported_as_it_is_previewed() {
    one_media::init().unwrap();
    let dir = dir("sound");
    let source = grey_clip(&dir, &[]);
    let p = animated(&source);
    let mut still = p.clone();
    let id = p.tracks[1].clips[0].id;
    still.clear_keys(id, Keyed::Volume);
    still.set_sound(id, 1.0, 0, 0);
    let mut settings = Export::youtube(&p, dir.join("out.wav"));
    settings.codec = one_media::Codec::Wav;
    settings.loudness = None;
    export(&p, &settings, |_, _| true).unwrap();
    let (written, _) = project_of(&settings.path);
    let part = |p: &Project, tenth: i64| {
        let mix = Mixer::new(48_000).mix(p, tenth * 4800 - 240, 480).unwrap();
        loudness(&mix)
    };
    for (tenth, volume) in [(5, 0.5), (10, 1.0), (15, 0.625)] {
        let (heard, file, full) = (part(&p, tenth), part(&written, tenth), part(&still, tenth));
        assert!((heard / full - volume).abs() < 0.03, "{tenth}: {heard} of {full}");
        assert!(
            (heard - file).abs() < 0.01,
            "{tenth}: {heard} previewed, {file} exported"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Playback mixes in small blocks, also at another speed and backwards.
#[test]
fn a_moving_volume_has_no_steps_between_blocks() {
    one_media::init().unwrap();
    let dir = dir("blocks");
    let mut p = animated(&grey_clip(&dir, &[]));
    let group = p.tracks[1].clips[0].group;
    for speed in [100, 50, -100] {
        p.set_speed(group, speed);
        let whole = Mixer::new(48_000).mix(&p, 4800, 9600).unwrap();
        let mut mixer = Mixer::new(48_000);
        let pieces = (0..10).flat_map(|i| mixer.mix(&p, 4800 + i * 960, 960).unwrap());
        let apart = whole.iter().zip(pieces).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(apart < 0.02, "{speed}: {apart}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
