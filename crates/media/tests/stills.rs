//! Picture files as clips. Needs the ffmpeg command and an NVIDIA GPU.
mod common;

use common::{dir, exported, ffmpeg};
use one_core::{Project, SECOND};
use one_media::{Canvas, Colour, Cursor, Frame, probe, rgb, still};
use std::path::{Path, PathBuf};

/// One picture of `filter`, in the format its name asks for.
const COLOUR: Colour = Colour {
    bt709: true,
    full_range: false,
};

fn picture(dir: &Path, name: &str, filter: &str) -> PathBuf {
    let out = dir.join(name);
    ffmpeg(&["-f", "lavfi", "-i", filter, "-frames:v", "1", out.to_str().unwrap()]);
    out
}

/// Red, opaque on the left half and clear on the right.
const HALF: &str = "color=red:s=64x48,format=rgba,geq=r=255:g=0:b=0:a='255*lt(X,32)'";

#[test]
fn thumbnail_preview_pixels_match_the_saved_png_with_multiline_korean() {
    let d = dir("thumbnail-preview");
    let source = picture(&d, "source.png", "color=blue:s=320x180");
    let info = probe(&source).unwrap();
    let mut project = Project::default();
    project.size = (320, 180);
    let media = project.add_media(source, info.duration, info.video, 0);
    project.append(media).unwrap();
    let title = "길게 입력한 한글 제목입니다\n두 번째 줄도 같은 위치에 놓입니다";
    let style = one_core::SubtitleStyle {
        color: [255, 225, 60],
        size: 0.16,
        ..Default::default()
    };
    let preview = one_media::thumbnail_rgb(&project, 0, title, &style).unwrap();
    assert!(preview.as_chunks::<3>().0.contains(&[255, 225, 60]));
    let png = d.join("thumbnail.png");
    one_media::thumbnail(&project, 0, &png, title, &style).unwrap();
    let decoded = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(png)
        .args(["-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert!(decoded.stdout == preview);
    std::fs::remove_dir_all(d).unwrap();
}

/// The colour at a point of the frame drawn alone on black.
fn drawn(f: &Frame, x: usize, y: usize) -> [u8; 3] {
    let size = (f.nv12.width() & !1, f.nv12.height() & !1);
    let mut canvas = Canvas::new(size, COLOUR);
    let out = canvas.compose(&[(f, Default::default(), 1.0)]).unwrap();
    let pixels = rgb(&out, COLOUR);
    pixels[(y * size.0 as usize + x) * 3..][..3].try_into().unwrap()
}

fn near(got: [u8; 3], want: [u8; 3]) -> bool {
    got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 6)
}

#[test]
fn a_picture_file_is_media_without_a_length() {
    let d = dir("probe");
    for name in ["a.png", "a.jpg", "a.bmp", "a.webp"] {
        let info = probe(&picture(&d, name, "color=red:s=64x48")).unwrap();
        let v = info.video.expect(name);
        assert_eq!(
            (v.width, v.height, info.duration, info.audio_streams),
            (64, 48, 0, 0),
            "{name}"
        );
    }
}

#[test]
fn a_picture_is_read_at_any_time_in_its_colours() {
    let d = dir("read");
    for name in ["a.png", "a.jpg"] {
        // Tall enough to be taken for BT.709 by a video that does not say.
        let path = picture(&d, name, "color=red:s=128x720");
        let mut cursor = Cursor::open(&path).unwrap();
        for t in [0, 3 * SECOND, 60 * SECOND, SECOND] {
            let f = cursor.frame_at(t).unwrap();
            assert!(f.alpha.is_none(), "{name}: opaque pictures stay on the fast path");
            assert!(
                near(drawn(&f, 10, 10), [254, 0, 0]),
                "{name} {t}: {:?}",
                drawn(&f, 10, 10)
            );
        }
    }
}

#[test]
fn a_clear_part_of_a_picture_stays_clear() {
    let d = dir("alpha");
    let f = Cursor::open(&picture(&d, "half.png", HALF))
        .unwrap()
        .frame_at(0)
        .unwrap();
    assert!(near(drawn(&f, 8, 8), [255, 0, 0]), "{:?}", drawn(&f, 8, 8));
    assert!(near(drawn(&f, 56, 8), [0, 0, 0]), "{:?}", drawn(&f, 56, 8));
}

#[test]
fn a_picture_of_odd_size_can_be_read() {
    let d = dir("odd");
    let f = Cursor::open(&picture(&d, "a.png", "color=red:s=65x49"))
        .unwrap()
        .frame_at(0)
        .unwrap();
    assert!(near(drawn(&f, 30, 20), [255, 0, 0]));
}

#[test]
fn a_picture_on_the_timeline_is_exported() {
    let d = dir("export");
    let path = picture(&d, "a.png", "color=red:s=64x48");
    let info = probe(&path).unwrap();
    let mut p = Project::default();
    p.size = (320, 180);
    let id = p.add_media(path, info.duration, info.video, info.audio_streams);
    p.append(id).unwrap();

    let out = exported(&p, &d);
    let made = probe(&out).unwrap();
    assert_eq!(made.duration / (SECOND / 10), 50);
    let middle = Cursor::open(&out).unwrap().frame_at(2 * SECOND).unwrap();
    assert!(
        near(drawn(&middle, 160, 90), [255, 0, 0]),
        "{:?}",
        drawn(&middle, 160, 90)
    );

    still(&p, SECOND, &d.join("frame.png")).unwrap();
}

/// A 4K timeline zoomed in on a camera photo shows more of its pixels than 4096 across; past what the GPU
/// takes as a texture (8192 unless the app finds it takes more) it is made smaller.
#[test]
fn a_large_photo_keeps_the_pixels_a_zoom_shows() {
    one_media::init().unwrap();
    let d = dir("large");
    let read = |width: u32| {
        let path = picture(&d, &format!("{width}.png"), &format!("color=gray:s={width}x200"));
        Cursor::open(&path).unwrap().frame_at(0).unwrap().nv12.width()
    };
    assert_eq!((read(6000), read(10_000)), (6000, 8192));
    one_media::set_picture_max(16384);
    assert_eq!(read(10_000), 10_000);
}
