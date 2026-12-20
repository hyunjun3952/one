mod common;

use common::{dir, ffmpeg};
use one_core::{Project, Rate, SECOND, VideoInfo};
use one_media::{Codec, Export, export};
use std::{path::Path, process::Command};

const SIZE: usize = 256;

fn ppm(path: &Path, pixels: &[u8]) {
    let mut bytes = format!("P6\n{SIZE} {SIZE}\n255\n").into_bytes();
    bytes.extend_from_slice(pixels);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn exports_match_reference_frames_on_both_sides_of_a_cut() {
    one_media::init().unwrap();
    let d = dir("render-reference");
    let mut p = Project::default();
    p.size = (SIZE as u32, SIZE as u32);
    p.rate = Rate { num: 30, den: 1 };
    for (name, color) in [("dark", "0x404040"), ("light", "0xc0c0c0")] {
        let source = d.join(format!("{name}.mkv"));
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color={color}:s={SIZE}x{SIZE}:r=30:d=1"),
            "-c:v",
            "ffv1",
            source.to_str().unwrap(),
        ]);
        let media = p.add_media(
            source,
            SECOND,
            Some(VideoInfo {
                width: p.size.0,
                height: p.size.1,
                rate: p.rate,
            }),
            0,
        );
        p.append(media).unwrap();
    }
    let mut codecs = vec![(Codec::H264, 5), (Codec::Vp9, 4), (Codec::ProRes, 5)];
    if cfg!(feature = "gpu-tests") {
        codecs.push((Codec::Hevc, 5));
    }
    let mut failures = Vec::new();
    for (codec, tolerance) in codecs {
        let path = d.join(format!("render.{}", codec.extensions()[0]));
        let mut settings = Export::youtube(&p, path.clone());
        settings.codec = codec;
        println!("{codec:?} encoder probe: {:?}", one_media::encoder_for(codec));
        export(&p, &settings, |_, _| true).unwrap();
        for (frame, level) in [(0, 64_u8), (29, 64), (30, 192), (59, 192)] {
            let got = Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&path)
                .args([
                    "-vf",
                    &format!("select=eq(n\\,{frame})"),
                    "-frames:v",
                    "1",
                    "-pix_fmt",
                    "rgb24",
                    "-f",
                    "rawvideo",
                    "-",
                ])
                .output()
                .unwrap();
            assert!(got.status.success(), "{}", String::from_utf8_lossy(&got.stderr));
            assert_eq!(got.stdout.len(), SIZE * SIZE * 3, "{codec:?} frame {frame}");
            let error: Vec<_> = got.stdout.iter().map(|&pixel| pixel.abs_diff(level)).collect();
            let max = error.iter().copied().max().unwrap();
            println!("{codec:?} frame {frame}, max RGB error {max}");
            if max > tolerance {
                let artifacts = std::env::var_os("ONE_TEST_ARTIFACTS").map_or_else(|| d.clone(), Into::into);
                std::fs::create_dir_all(&artifacts).unwrap();
                let stem = format!("{codec:?}-{frame}");
                ppm(
                    &artifacts.join(format!("{stem}-expected.ppm")),
                    &vec![level; got.stdout.len()],
                );
                ppm(&artifacts.join(format!("{stem}-actual.ppm")), &got.stdout);
                let amplified: Vec<_> = error.into_iter().map(|e| e.saturating_mul(8)).collect();
                ppm(&artifacts.join(format!("{stem}-diff.ppm")), &amplified);
                failures.push(format!(
                    "{stem}: RGB error {max} > {tolerance}, artifacts in {}",
                    artifacts.display()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    std::fs::remove_dir_all(d).unwrap();
}
