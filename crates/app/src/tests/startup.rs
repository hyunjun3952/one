use super::*;

/// The window's picture is the big one of the icon: a rounded tile, so its corners show what is behind it.
#[test]
fn the_window_icon_is_the_256_picture_with_clear_corners() {
    let icon = window_icon();
    assert_eq!((icon.width, icon.height), (256, 256));
    let alpha = |x: usize, y: usize| icon.rgba[(y * 256 + x) * 4 + 3];
    assert_eq!(alpha(0, 0), 0);
    assert_eq!(alpha(255, 255), 0);
    assert_eq!(alpha(128, 128), 255);
}

/// The picture is the one `DESIGN.md` describes: the first clip starts at the cyan end of the clip gradient,
/// and the playhead is the editor's `PLAYHEAD` grey. (The first clip's body is below its darker title strip.)
#[test]
fn the_window_icon_has_a_cyan_clip_and_a_playhead_grey_line() {
    let icon = window_icon();
    let px = |x: usize, y: usize| &icon.rgba[(y * 256 + x) * 4..(y * 256 + x) * 4 + 3];
    let clip = px(45, 105);
    assert!(
        clip[1] > 190 && clip[2] > 240,
        "clip is cyan-blue, not the old flat blue: {clip:?}"
    );
    assert_eq!(px(128, 150), [226, 228, 232], "the playhead");
}

/// What the taskbar and the file manager show comes from the .ico: every size is there, and the file is a
/// whole one.
#[test]
fn the_exe_icon_has_every_size() {
    let ico = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icon/one.ico")).unwrap();
    assert_eq!(&ico[..4], [0, 0, 1, 0]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut sizes: Vec<u32> = (0..count)
        .map(|i| match ico[6 + 16 * i] {
            0 => 256,
            w => u32::from(w),
        })
        .collect();
    sizes.sort();
    assert_eq!(sizes, [16, 24, 32, 48, 64, 256]);
    for i in 0..count {
        let entry = &ico[6 + 16 * i..22 + 16 * i];
        let (len, at) = (
            u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize,
            u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize,
        );
        assert!(ico[at..at + len].starts_with(b"\x89PNG"), "entry {i} is a PNG");
    }
}

/// The user's own folder comes first, then the system's; the program's own fonts need no folder, and the
/// source tree's `fonts/` (which no longer exists) is not looked in.
#[test]
fn fonts_are_looked_for_in_the_users_folder_and_then_the_systems() {
    let data = std::path::Path::new("data");
    let dirs = font_folders(data);
    assert_eq!(dirs[0], data.join("fonts"));
    assert!(dirs.len() > 1, "the system's folders: {dirs:?}");
    assert!(!dirs.iter().any(|d| d.ends_with("../../fonts")), "{dirs:?}");
    if cfg!(windows) {
        assert!(dirs.iter().any(|d| d.ends_with("Fonts")), "{dirs:?}");
    }
}

/// `small` in `--open` takes the picture at the smallest window the app allows, 960 x 600.
#[test]
fn a_small_scene_takes_the_picture_at_the_smallest_window() {
    assert_eq!(shot_window_size("select,small"), Some([960.0, 600.0]));
    assert_eq!(shot_window_size("select"), None);
    assert_eq!(shot_window_size(""), None);
}

#[test]
fn half_files_of_a_killed_run_are_cleared_and_whole_ones_stay() {
    let data = crate::tests::support::data_dir("half");
    let gone = [
        "project.one.json.12-0.part",
        "speech/speech-12-0.wav",
        "speech/speech-12-0.log",
        "mattes/a-1.zip.part",
        "proxies/b.mp4.12-0.part",
    ];
    let kept = [
        "mattes/a-1.zip",
        "proxies/b.mp4",
        "project.one.json",
        "matting/modnet.onnx.part",
        "speech.srt",
    ];
    for file in gone.iter().chain(&kept) {
        let path = data.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }
    clear_half_files(&data);
    assert!(!gone.iter().any(|file| data.join(file).exists()));
    assert!(kept.iter().all(|file| data.join(file).exists()));
    std::fs::remove_dir_all(data).unwrap();
}
