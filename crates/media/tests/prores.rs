//! ProRes export: which encoder it uses, and that what it writes is the footage. Needs the ffmpeg commands and an
//! NVIDIA GPU with Vulkan.
mod common;

use common::{dir, grey_clip, project_of};
use one_media::{Codec, Export, ProresProfile, export};
use std::process::Command;

/// The GPU makes the file several times as fast as the processor does, which has the decoder and the picture
/// composing to share its cores with.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn prores_is_made_on_the_gpu_when_there_is_one() {
    one_media::init().unwrap();
    assert_eq!(one_media::prores_encoder(), "prores_ks_vulkan");
}

/// The lighter profiles are there for a machine that has to encode on the processor: the file says which it is.
#[test]
fn a_lighter_profile_is_written_as_asked() {
    one_media::init().unwrap();
    let dir = dir("prores-profile");
    let source = grey_clip(&dir, &[]);
    let p = project_of(&source).0;
    for (profile, name) in [(ProresProfile::Lt, "LT"), (ProresProfile::Proxy, "Proxy")] {
        let out = dir.join(format!("{name}.mov"));
        let mut settings = Export::youtube(&p, out.clone());
        settings.codec = Codec::ProRes;
        settings.prores = profile;
        export(&p, &settings, |_, _| true).unwrap();
        let info = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=profile", "-of", "default=nw=1"])
            .arg(&out)
            .output()
            .unwrap();
        let info = String::from_utf8(info.stdout).unwrap();
        assert!(info.contains(&format!("profile={name}")), "{name} in {info}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Frame n of the source has luma 28 + 3n: each frame of the file must still be the one it should be, in the
/// colours it was.
#[test]
fn a_prores_file_holds_the_frames_of_the_footage_in_order() {
    one_media::init().unwrap();
    let dir = dir("prores");
    let source = grey_clip(&dir, &[]);
    let p = project_of(&source).0;
    let out = dir.join("out.mov");
    let mut settings = Export::youtube(&p, out.clone());
    settings.codec = Codec::ProRes;
    export(&p, &settings, |_, _| true).unwrap();

    let info = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,profile,pix_fmt,nb_frames",
        ])
        .args(["-of", "default=nw=1"])
        .arg(&out)
        .output()
        .unwrap();
    let info = String::from_utf8(info.stdout).unwrap();
    for wanted in ["codec_name=prores", "profile=HQ", "pix_fmt=yuv422p10le", "nb_frames=60"] {
        assert!(info.contains(wanted), "{wanted} in {info}");
    }

    // 10 bit samples, two bytes each: the luma plane of each frame comes first.
    let decoded = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args(["-an", "-pix_fmt", "yuv422p10le", "-f", "rawvideo", "-"])
        .output()
        .unwrap()
        .stdout;
    let (w, h) = (640usize, 360usize);
    let frame_bytes = w * h * 2 * 2;
    assert_eq!(decoded.len(), frame_bytes * 60);
    for n in 0..60 {
        let luma = &decoded[n * frame_bytes..n * frame_bytes + w * h * 2];
        let sum: u64 = luma
            .as_chunks::<2>()
            .0
            .iter()
            .map(|s| u64::from(u16::from_le_bytes(*s)))
            .sum();
        let mean = sum as f64 / (w * h) as f64 / 4.0;
        let wanted = (28 + 3 * n) as f64;
        assert!((mean - wanted).abs() < 4.0, "frame {n}: luma {mean}, not {wanted}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
