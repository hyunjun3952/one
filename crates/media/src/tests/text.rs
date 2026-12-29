use super::*;

fn pixels(b: &Bitmap, rgb: [u8; 3]) -> usize {
    b.rgba.chunks(4).filter(|p| p[..3] == rgb && p[3] == 255).count()
}

#[test]
fn the_word_being_said_is_drawn_in_the_highlight_colour() {
    let red = [255, 0, 0];
    let style = SubtitleStyle {
        highlight: Some(red),
        outline: 0.0,
        ..SubtitleStyle::default()
    };
    let mut s = Subtitles::default();
    let first = s.bitmap_at("가가 나나", &style, (640, 360), Some(0)).unwrap().unwrap();
    let second = s.bitmap_at("가가 나나", &style, (640, 360), Some(1)).unwrap().unwrap();
    let (a, b) = (pixels(&first, red), pixels(&second, red));
    assert!(a > 20 && b > 20, "{a} {b}");
    // Each word has its own place: the red moves from the left half to the right.
    let left = |bm: &Bitmap| {
        bm.rgba
            .chunks(4)
            .enumerate()
            .filter(|(i, p)| p[..3] == red && p[3] == 255 && i % bm.width < bm.width / 2)
            .count()
    };
    assert!(left(&first) > 20 && left(&second) == 0);
    // Without a highlight colour the word number changes nothing.
    let plain = SubtitleStyle::default();
    let one = s.bitmap_at("가가 나나", &plain, (640, 360), Some(1)).unwrap().unwrap();
    assert_eq!(pixels(&one, red), 0);
}

#[test]
fn korean_text_sits_centred_above_the_bottom_line_with_its_outline() {
    let mut s = Subtitles::default();
    let style = SubtitleStyle::default();
    let b = s.bitmap("안녕하세요", &style, (1280, 720)).unwrap().unwrap();
    assert!(pixels(&b, [255, 255, 255]) > 500, "letters");
    assert!(pixels(&b, [0, 0, 0]) > 200, "outline");
    assert_eq!(b.rgba[3], 0, "no box by default");
    assert!((b.x * 2 + b.width as i32 - 1280).abs() <= 1);
    let text_bottom = (style.bottom * 720.0) as i32;
    assert!(b.y < text_bottom && (b.y + b.height as i32) < 720 + 40);
    assert!(s.bitmap("  ", &style, (1280, 720)).unwrap().is_none());
}

/// Every pixel is the strongest coverage within the disk around it.
#[test]
fn an_outline_is_the_letters_grown_by_a_disk() {
    let (width, height) = (23usize, 17usize);
    let fill: Vec<f32> = (0..width * height)
        .map(|i| ((i * 37 % 101) as f32 - 90.0).max(0.0) / 10.0)
        .collect();
    for radius in [1isize, 4, 30] {
        let edge = grow(&fill, width, radius);
        for (i, &got) in edge.iter().enumerate() {
            let (x, y) = ((i % width) as isize, (i / width) as isize);
            let want = fill
                .iter()
                .enumerate()
                .filter(|(j, _)| {
                    let (dx, dy) = ((j % width) as isize - x, (j / width) as isize - y);
                    dx * dx + dy * dy <= radius * radius + radius
                })
                .fold(0.0f32, |m, (_, &c)| m.max(c));
            assert_eq!(got, want, "radius {radius} at {x},{y}");
        }
    }
}

/// Some glyphs reach past the padding, up to the edge of the bitmap.
#[test]
fn an_outline_at_the_edge_of_the_bitmap_stays_inside_it() {
    let mut fill = vec![0.0; 12];
    fill[0] = 1.0;
    fill[11] = 1.0;
    let edge = grow(&fill, 4, 1);
    assert_eq!((edge[1], edge[4], edge[10], edge[7]), (1.0, 1.0, 1.0, 1.0));
}

#[test]
fn a_font_that_cannot_be_used_gives_way_to_the_system_one() {
    let mut s = Subtitles::default();
    for font in ["/no/such/font.ttf", "/dev/zero", "/etc/hostname"] {
        let style = SubtitleStyle {
            font: font.into(),
            ..Default::default()
        };
        assert!(s.bitmap("글", &style, (640, 360)).unwrap().is_some(), "{font}");
    }
}

#[test]
fn a_long_line_is_wrapped_inside_the_picture() {
    let mut s = Subtitles::default();
    let style = SubtitleStyle {
        background: 0.5,
        ..Default::default()
    };
    let one = s.bitmap("짧게", &style, (640, 360)).unwrap().unwrap();
    let long = s
        .bitmap(&"아주 긴 자막 ".repeat(12), &style, (640, 360))
        .unwrap()
        .unwrap();
    assert!(
        long.width <= 640 && long.height >= one.height + 20,
        "{}x{}",
        long.width,
        long.height
    );
    assert_eq!(one.rgba[3], 128, "the box fills the corner");
}

/// The block sits on `bottom` and grows upward, so a cue with no end runs off the top of the screen. Its
/// bitmap must not grow with it: at 4K an unbounded one is gigabytes and the process is killed.
#[test]
fn a_cue_longer_than_the_screen_is_cut_to_what_fits() {
    let canvas = (3840, 2160);
    let style = SubtitleStyle {
        size: 0.02,
        ..SubtitleStyle::default()
    };
    let mut s = Subtitles::default();
    let short = s.bitmap("가나다라", &style, canvas).unwrap().unwrap();
    let long = s
        .bitmap(&"가나다라마바사 ".repeat(4000), &style, canvas)
        .unwrap()
        .unwrap();
    assert!(long.height > short.height, "it wraps onto more lines than one");
    assert!(
        long.height <= canvas.1 as usize,
        "{} pixels tall on a {} pixel screen",
        long.height,
        canvas.1
    );
    // The end of the text is what is on the screen: the start is what ran off the top.
    assert!(long.y >= -(long.height as i32));
}

#[test]
fn a_space_where_the_line_is_full_does_not_start_the_next() {
    assert_eq!(wrap(&|_| 1.0, "ab cd", 2.0), ["ab", "cd"]);
}

#[test]
fn a_word_cut_in_two_is_still_one_word() {
    let red = [255, 0, 0];
    let style = SubtitleStyle {
        highlight: Some(red),
        outline: 0.0,
        ..SubtitleStyle::default()
    };
    let mut s = Subtitles::default();
    // One word far wider than the screen, then another: the second word is the last letter alone.
    let text = format!("{} 나", "가".repeat(40));
    let mut lit = |word| {
        pixels(
            &s.bitmap_at(&text, &style, (640, 360), Some(word)).unwrap().unwrap(),
            red,
        )
    };
    let (long, last) = (lit(0), lit(1));
    assert!(last > 0 && long > last * 20, "{long} {last}");
}

/// Letters are scaled by the height of a line that the font names: of almost none, one took 700 GB and ended the program.
#[test]
fn a_font_with_impossible_measures_draws_nothing_larger_than_the_picture() {
    let make = |[ascent, descent, gap]: [i16; 3], advance: Option<u16>| {
        let mut font = default_font().to_vec();
        let table = |font: &[u8], tag: &[u8]| {
            let entry = font[12..].chunks(16).find(|r| r.starts_with(tag)).unwrap();
            let word = |at: usize| u32::from_be_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
            word(8)..word(8) + word(12)
        };
        let measures = [ascent, descent, gap].map(i16::to_be_bytes).concat();
        for (tag, at) in [(b"hhea", 4), (b"OS/2", 68)] {
            let start = table(&font, tag).start + at;
            font[start..start + 6].copy_from_slice(&measures);
        }
        let widths = table(&font, b"hmtx");
        if let Some(advance) = advance {
            for width in font[widths].chunks_mut(4) {
                width[..2].copy_from_slice(&advance.to_be_bytes());
            }
        }
        font
    };
    let style = SubtitleStyle::default();
    for font in [
        make([1, 0, 0], None),
        make([1, 0, i16::MAX], None),
        make([1900, -500, i16::MAX], None),
        make([1900, -500, i16::MIN], None),
        make([1900, -500, 0], Some(u16::MAX)),
        make([1, 0, i16::MAX], Some(u16::MAX)),
    ] {
        let fallback = default_font();
        if Face::new(&font, 1.0).is_none() {
            continue; // `font_bytes` gives the program's own instead.
        }
        if let Some(b) = draw([&font, fallback], "가나 ab\n다", &style, (640, 360), None).unwrap() {
            assert!(b.width <= 1280 && b.height <= 720, "{} x {}", b.width, b.height);
        }
    }
    assert!(Face::new(&make([1, 0, i16::MAX], None), 1.0).is_none());
}
