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
/// whole one (`scripts/make-icon.ps1` makes it).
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
