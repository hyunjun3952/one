//! Picture files as clips. Needs the ffmpeg command and an NVIDIA GPU.
#![allow(clippy::disallowed_methods, reason = "files in a scratch folder")]
mod common;

use common::{dir, exported, ffmpeg};
use one_core::{Project, SECOND};
use one_media::{Canvas, Codec, Colour, Cursor, Export, Frame, export, probe, rgb, still};
use std::path::{Path, PathBuf};

const COLOUR: Colour = Colour {
    bt709: true,
    full_range: false,
};

/// One picture of `filter`, in the format its name asks for.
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

/// Pretendard has neither Chinese characters nor emoji: an installed font draws them.
#[test]
fn a_letter_the_programs_fonts_lack_comes_from_an_installed_one() {
    use skrifa::MetadataProvider;
    let d = dir("fallback");
    // Pretendard with a table that maps one Chinese character to the glyph of a Korean letter, and nothing else.
    let mut bytes = one_media::default_font().to_vec();
    let glyph = skrifa::FontRef::new(&bytes)
        .unwrap()
        .charmap()
        .map('가')
        .unwrap()
        .to_u32();
    let table = bytes[12..].chunks(16).find(|r| r.starts_with(b"cmap")).unwrap();
    let at = u32::from_be_bytes(table[8..12].try_into().unwrap()) as usize;
    let han = u32::from('漢');
    let header = [0u16, 1, 3, 10, 0, 12, 12, 0].map(u16::to_be_bytes).concat();
    let group = [28, 0, 1, han, han, glyph].map(u32::to_be_bytes).concat();
    bytes[at..at + 40].copy_from_slice(&[header, group].concat());
    std::fs::write(d.join("installed.otf"), &bytes).unwrap();
    for i in 0..40 {
        std::fs::write(d.join(format!("later-{i}.otf")), &bytes).unwrap();
    }
    one_media::set_font_dirs(vec![d.clone()]);

    let style = one_core::SubtitleStyle::default();
    let draw = |text| {
        let bitmap = one_media::Subtitles::default().bitmap(text, &style, (640, 360));
        bitmap.unwrap().unwrap().rgba.clone()
    };
    assert!(draw("漢") == draw("가"), "drawn by the installed font");
    assert!(draw("韓") != draw("가"), "no font has it: a box");
    // What only says how the letter before it looks is not a letter, and a tab is a space.
    // Every font was once read again for each letter: minutes for the subtitles of one hostile file.
    let private: String = ('\u{f0000}'..'\u{f4000}').collect();
    let began = std::time::Instant::now();
    draw(&private);
    assert!(
        began.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert!(draw("가\u{fe0f}\u{1f3fb}\t나") == draw("가 나"));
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
    std::fs::remove_dir_all(d).unwrap();
}

/// A phone's photo format, which FFmpeg reads as a video.
#[test]
fn a_photo_in_a_video_container_is_a_picture_and_one_in_tiles_is_refused() {
    one_media::init().unwrap();
    let d = dir("heif");
    let whole = d.join("whole.avif");
    let encode = ["-frames:v", "1", "-c:v", "libaom-av1", "-still-picture", "1"];
    let input = ["-f", "lavfi", "-i", "color=red:s=128x128"];
    ffmpeg(&[&input[..], &encode, &[whole.to_str().unwrap()]].concat());
    let info = probe(&whole).unwrap();
    let v = info.video.unwrap();
    assert_eq!((v.width, v.height, info.duration, info.audio_streams), (128, 128, 0, 0));
    let mut cursor = Cursor::open(&whole).unwrap();
    for t in [0, 60 * SECOND, SECOND] {
        let shown = drawn(&cursor.frame_at(t).unwrap(), 60, 60);
        assert!(near(shown, [254, 0, 0]), "{t}: {shown:?}");
    }
    drop(cursor);

    // The same picture twice, side by side.
    let bytes = std::fs::read(&whole).unwrap();
    let tiled = d.join("tiled.heic");
    std::fs::write(&tiled, two_tiles(&bytes)).unwrap();
    let error = probe(&tiled).err().expect("one tile is not the picture").to_string();
    assert!(error.contains("JPEG"), "{error}");
    std::fs::remove_dir_all(d).unwrap();
}

/// A HEIF file whose picture is that of the 128 x 128 AVIF file `whole` twice, as the two tiles of a grid.
fn two_tiles(whole: &[u8]) -> Vec<u8> {
    fn part(name: &[u8; 4], inside: &[&[u8]]) -> Vec<u8> {
        let inside = inside.concat();
        [&(inside.len() as u32 + 8).to_be_bytes(), &name[..], &inside].concat()
    }
    let at = |name: &[u8; 4]| whole.windows(4).position(|w| w == name).unwrap() + 4;
    let words = |v: &[u16]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    let (config, picture) = (&whole[at(b"av1C")..][..4], &whole[at(b"mdat")..]);
    let brand = part(b"ftyp", &[b"heic\0\0\0\0mif1heic"]);
    // One row of two, 256 x 128.
    let grid = [0, 0, 0, 1, 1, 0, 0, 128];
    let data = part(b"mdat", &[picture, &grid]);
    let from = brand.len() as u32 + 8;
    let long = picture.len() as u32;
    let place = |item: u16, at: u32, len: u32| {
        [words(&[item, 0, 1]), at.to_be_bytes().into(), len.to_be_bytes().into()].concat()
    };
    let item = |id: u16, kind: &[u8; 4]| part(b"infe", &[&[2, 0, 0, 0], &words(&[id, 0]), kind, b"\0"]);
    let size = |w: u16| part(b"ispe", &[&words(&[0, 0, 0, w, 0, 128])]);
    let meta = part(
        b"meta",
        &[
            &[0; 4],
            &part(b"hdlr", &[&[0; 8], b"pict", &[0; 13]]),
            &part(b"pitm", &[&words(&[0, 0, 3])]),
            &part(
                b"iloc",
                &[
                    &[0, 0, 0, 0, 0x44, 0, 0, 3],
                    &place(1, from, long),
                    &place(2, from, long),
                    &place(3, from + long, 8),
                ],
            ),
            &part(
                b"iinf",
                &[
                    &words(&[0, 0, 3]),
                    &item(1, b"av01"),
                    &item(2, b"av01"),
                    &item(3, b"grid"),
                ],
            ),
            &part(b"iref", &[&[0; 4], &part(b"dimg", &[&words(&[3, 2, 1, 2])])]),
            &part(
                b"iprp",
                &[
                    &part(b"ipco", &[&size(128), &part(b"av1C", &[config]), &size(256)]),
                    &part(
                        b"ipma",
                        &[
                            &[0, 0, 0, 0, 0, 0, 0, 3],
                            &[0, 1, 2, 1, 2],
                            &[0, 2, 2, 1, 2],
                            &[0, 3, 1, 3],
                        ],
                    ),
                ],
            ),
        ],
    );
    [brand, data, meta].concat()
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
    std::fs::remove_dir_all(d).unwrap();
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
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_picture_of_odd_size_can_be_read() {
    let d = dir("odd");
    let f = Cursor::open(&picture(&d, "a.png", "color=red:s=65x49"))
        .unwrap()
        .frame_at(0)
        .unwrap();
    assert!(near(drawn(&f, 30, 20), [255, 0, 0]));
    std::fs::remove_dir_all(d).unwrap();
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
    std::fs::remove_dir_all(d).unwrap();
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
    std::fs::remove_dir_all(d).unwrap();
}

/// Video stored as RGB, grey or full range Y'CbCr is converted for showing: what it is then marked as must be what
/// the conversion made.
#[test]
fn video_in_an_unusual_pixel_format_keeps_its_colours() {
    let d = dir("pixel-formats");
    for (name, filter, format, range, want) in [
        ("rgb.mkv", "color=red:s=1280x720", "bgr0", "pc", [254, 0, 0]),
        ("rgb-small.mkv", "color=red:s=64x48", "bgr0", "pc", [254, 0, 0]),
        ("j440.mkv", "color=white:s=64x48", "yuv440p", "pc", [255; 3]),
        ("j444.mkv", "color=white:s=64x48", "yuv444p", "pc", [255; 3]),
        ("j411.mkv", "color=black:s=64x48", "yuv411p", "pc", [0; 3]),
        ("grey.mkv", "color=white:s=64x48", "gray", "pc", [255; 3]),
        ("grey-black.mkv", "color=black:s=64x48", "gray", "pc", [0; 3]),
    ] {
        let out = d.join(name);
        // MJPEG in Matroska is what gives the J formats; it takes neither RGB nor grey.
        let codec = if format.starts_with("yuv4") { "mjpeg" } else { "ffv1" };
        let filter = format!("{filter}:r=30:d=0.2,scale=out_range={range},format={format}");
        let encode = ["-c:v", codec, "-color_range", range, "-strict", "-1", "-q:v", "1"];
        ffmpeg(&[&["-f", "lavfi", "-i", &filter][..], &encode, &[out.to_str().unwrap()]].concat());
        let frame = Cursor::open(&out).unwrap().frame_at(0).unwrap();
        let got = drawn(&frame, 20, 20);
        assert!(near(got, want), "{name}: {got:?}, not {want:?}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// An overlay from another editor (ProRes 4444) and an animated GIF show the clips under them where they are clear.
#[test]
fn a_clear_part_of_a_film_shows_the_track_below() {
    one_media::init().unwrap();
    let d = dir("clear-film");
    let below = picture(&d, "blue.png", "color=blue:s=64x48");
    let palette = "split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse";
    let mov = ["-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le"];
    for (name, codec) in [("half.gif", &["-vf", palette][..]), ("half.mov", &mov)] {
        let above = d.join(name);
        let film = HALF.replace("s=64x48", "s=64x48:r=10:d=1");
        ffmpeg(&[&["-f", "lavfi", "-i", &film][..], codec, &[above.to_str().unwrap()]].concat());
        let (mut p, _) = common::project_of(&below);
        p.size = (64, 48);
        let info = probe(&above).unwrap();
        let media = p.add_media(above.clone(), info.duration, info.video, 0);
        p.overlay(media, 0).unwrap();
        let shown = Cursor::open(&exported(&p, &d)).unwrap().frame_at(SECOND / 2).unwrap();
        let (left, right) = (drawn(&shown, 8, 8), drawn(&shown, 56, 8));
        assert!(left[0] > 200 && left[2] < 60, "{name}: {left:?}");
        assert!(right[2] > 200 && right[0] < 60, "{name}: {right:?}");
        // A proxy would be opaque.
        let proxy = d.join("proxy.mp4");
        one_media::make_proxy(&above, &proxy, |_| true).unwrap();
        assert!(!proxy.exists(), "{name}");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// Red on the left half and nothing on the right but a subtitle across both: another editor can lay it over a film.
#[test]
fn a_transparent_export_is_clear_where_nothing_is() {
    one_media::init().unwrap();
    let dir = dir("transparent");
    let half = dir.join("half.png");
    let red = "color=red:s=320x180,format=rgba,geq=r=255:g=0:b=0:a='255*lt(X,160)'";
    ffmpeg(&["-f", "lavfi", "-i", red, "-frames:v", "1", half.to_str().unwrap()]);
    let mut p = common::project_of(&half).0;
    p.size = (320, 180);
    p.add_cue(0, SECOND, "자막 자막 자막 자막").unwrap();
    for (codec, name) in [(Codec::ProRes, "out.mov"), (Codec::Gif, "out.gif")] {
        let mut settings = Export::youtube(&p, dir.join(name));
        settings.codec = codec;
        settings.range = Some((0, 2 * SECOND));
        for transparent in [true, false] {
            settings.transparent = transparent;
            export(&p, &settings, |_, _| true).unwrap();
            let mut cursor = Cursor::open(&settings.path).unwrap();
            for t in [SECOND / 2, 3 * SECOND / 2] {
                let frame = cursor.frame_at(t).unwrap();
                let Some(alpha) = &frame.alpha else {
                    assert!(!transparent, "{name}");
                    continue;
                };
                assert!(transparent, "{name}");
                let at = |x: usize, y: usize| alpha[y * 320 + x];
                assert_eq!((at(40, 20), at(280, 20)), (255, 0), "{name} {t}");
                let red = rgb(&frame.nv12, frame.colour)[(20 * 320 + 40) * 3..][..3].to_vec();
                assert!(red[0] > 230 && red[1] < 30 && red[2] < 30, "{name} {t}: {red:?}");
                let written = (90..180).any(|y| (170..320).any(|x| at(x, y) == 255));
                assert_eq!(written, t < SECOND, "{name} {t}");
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
