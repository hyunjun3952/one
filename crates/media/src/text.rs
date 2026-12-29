//! Subtitles as pictures. The export and the preview draw the same bitmap.
use crate::fontinfo::drawn_by_file;
use crate::pool::leave_some;
use ab_glyph_rasterizer::{Point, Rasterizer, point};
use anyhow::Result;
use one_core::SubtitleStyle;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlineGlyphCollection, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The fonts inside the program, so that it has Korean letters on any PC and no download is needed:
/// Pretendard, under the SIL Open Font License (`LICENSE` in the repository and `LICENSE.txt` in the package).
pub(crate) const BUNDLED: [(&str, &[u8]); 4] = [
    (
        "Pretendard-Regular.otf",
        include_bytes!("../../../assets/fonts/Pretendard-Regular.otf"),
    ),
    (
        "Pretendard-SemiBold.otf",
        include_bytes!("../../../assets/fonts/Pretendard-SemiBold.otf"),
    ),
    (
        "Pretendard-Bold.otf",
        include_bytes!("../../../assets/fonts/Pretendard-Bold.otf"),
    ),
    (
        "Pretendard-ExtraBold.otf",
        include_bytes!("../../../assets/fonts/Pretendard-ExtraBold.otf"),
    ),
];

/// The font of the interface.
pub fn ui_font() -> &'static [u8] {
    BUNDLED[0].1
}

/// The font for subtitles without a chosen one, and the fallback for the letters a chosen one lacks.
pub fn default_font() -> &'static [u8] {
    BUNDLED[2].1
}

static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
type Index = Mutex<Option<(Instant, Arc<Vec<PathBuf>>)>>;
static FILES: Index = Mutex::new(None);

/// How long a reading of the folders is used before they are read again.
const FRESH: Duration = Duration::from_secs(3);

/// Where fonts are besides the program's own: the user's folder and the system's. Only the first call counts.
pub fn set_font_dirs(dirs: Vec<PathBuf>) {
    let _ = DIRS.set(dirs);
}

/// The font files in those folders, read again when the last reading is older than `FRESH`: a font
/// installed while the program runs shows up within seconds, and the folders are not walked on every frame.
pub(crate) fn files() -> Arc<Vec<PathBuf>> {
    indexed(&FILES, Instant::now(), DIRS.get().map_or(&[], Vec::as_slice))
}

fn indexed(cache: &Index, now: Instant, dirs: &[PathBuf]) -> Arc<Vec<PathBuf>> {
    let mut slot = cache.lock().unwrap_or_else(PoisonError::into_inner);
    match &*slot {
        Some((at, files)) if now.saturating_duration_since(*at) < FRESH => files.clone(),
        _ => {
            let files = Arc::new(font_files(dirs));
            *slot = Some((now, files.clone()));
            files
        }
    }
}

/// Whether a project's font can be used here: one of the program's, or a file the folders have.
pub fn font_available(font: &str) -> bool {
    bundled(font).is_some() || resolve(&files(), font).is_some()
}

fn is_font(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    ["ttf", "otf", "ttc"].iter().any(|f| ext.eq_ignore_ascii_case(f))
}

/// The font files in the folders and the ones below them (the system's are in folders by family).
fn font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for path in entries.flatten().map(|e| e.path()) {
            if path.is_dir() {
                if depth > 0 {
                    walk(&path, depth - 1, found);
                }
            } else if is_font(&path) {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    for dir in dirs {
        walk(dir, 4, &mut found);
    }
    found
}

/// The last part of a path a project names, whichever PC it was made on.
fn file_name(font: &str) -> Option<&str> {
    font.rsplit(['/', '\\']).next().filter(|n| !n.is_empty())
}

fn bundled(font: &str) -> Option<&'static [u8]> {
    let name = file_name(font)?;
    BUNDLED.iter().find(|b| b.0.eq_ignore_ascii_case(name)).map(|b| b.1)
}

/// A project made on another PC names paths that are not here: the file name still finds our fonts.
fn resolve(files: &[PathBuf], font: &str) -> Option<PathBuf> {
    let name = file_name(font)?;
    if name != font && Path::new(font).is_file() {
        return Some(font.into());
    }
    files
        .iter()
        .find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .cloned()
}

/// The bytes of a project's font ("" for the default one), only when they parse as a font.
pub fn font_bytes(font: &str) -> Option<Vec<u8>> {
    let bytes = match font {
        "" => default_font().to_vec(),
        _ => match bundled(font) {
            Some(bytes) => bytes.to_vec(),
            None => read_font(&resolve(&files(), font)?)?,
        },
    };
    Face::new(&bytes, 1.0).is_some().then_some(bytes)
}

/// The path comes from the project file: only a file of a sensible size is read.
fn read_font(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() < 64 << 20)
        .then(|| std::fs::read(path).ok())
        .flatten()
}

/// The installed fonts asked first for a letter the program's do not have: Korean ones with Chinese characters, then
/// the symbols and emoji.
const PREFERRED: [&str; 6] = [
    "malgunbd.ttf",
    "malgun.ttf",
    "NotoSansCJK-Bold.ttc",
    "NotoSansCJK-Regular.ttc",
    "seguiemj.ttf",
    "seguisym.ttf",
];

/// Which installed font draws a letter, if any does, and the bytes of those in use.
/// shortcut: a letter no font had stays missing until a restart, look again when `files` changes if it matters.
#[derive(Default)]
struct Others {
    chosen: HashMap<char, Option<PathBuf>>,
    read: HashMap<PathBuf, Arc<[u8]>>,
}

/// The installed fonts for these letters. The first font of the order that has a letter draws it, whatever was asked
/// for before, so that the preview and the export agree.
fn others(letters: impl Iterator<Item = char>) -> Vec<Arc<[u8]>> {
    static OTHERS: LazyLock<Mutex<Others>> = LazyLock::new(Mutex::default);
    let rank = |path: &PathBuf| {
        let known = |name: &&str| path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name));
        (
            PREFERRED.iter().position(known).unwrap_or(PREFERRED.len()),
            path.clone(),
        )
    };
    let mut others = OTHERS.lock().unwrap_or_else(PoisonError::into_inner);
    let Others { chosen, read } = &mut *others;
    let letters: Vec<char> = letters.collect();
    let mut missing: Vec<char> = letters.iter().copied().filter(|c| !chosen.contains_key(c)).collect();
    missing.sort_unstable();
    missing.dedup();
    if !missing.is_empty() {
        let mut files = files().to_vec();
        files.sort_by_cached_key(rank);
        // Each font is opened once for all of them: once for each letter, a subtitle of a thousand took 14 s.
        for path in files {
            if missing.is_empty() {
                break;
            }
            let mut said = drawn_by_file(&path, &missing);
            if said.is_empty() {
                continue;
            }
            let Some(bytes) = read.get(&path).cloned().or_else(|| read_font(&path).map(Arc::from)) else {
                continue;
            };
            // A font of coloured pictures has the letter and no outline to draw.
            let Some(face) = Face::new(&bytes, 1.0) else { continue };
            said.retain(|&c| face.outlines.get(face.glyph(c)).is_some());
            if said.is_empty() {
                continue;
            }
            missing.retain(|c| said.binary_search(c).is_err());
            chosen.extend(said.into_iter().map(|c| (c, Some(path.clone()))));
            read.insert(path, bytes);
        }
        chosen.extend(missing.into_iter().map(|c| (c, None)));
    }
    let mut used: Vec<PathBuf> = letters.iter().filter_map(|c| chosen.get(c)?.clone()).collect();
    used.sort_by_cached_key(rank);
    used.dedup();
    used.iter().filter_map(|path| read.get(path).cloned()).collect()
}

/// Straight-alpha RGBA, to be put at (`x`, `y`) of the canvas.
pub struct Bitmap {
    pub x: i32,
    pub y: i32,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The most a letter takes either way, in heights of a line: what is more belongs to a damaged font.
const LETTER: f32 = 16.0;

/// A font at one size: the height from its ascent to its descent.
struct Face<'a> {
    font: FontRef<'a>,
    outlines: OutlineGlyphCollection<'a>,
    /// Pixels per font unit.
    scale: f32,
    /// The most pixels a letter takes either way.
    widest: f32,
    ascent: f32,
    line_height: f32,
}

impl<'a> Face<'a> {
    /// The first font of the bytes, when it has what drawing needs.
    fn new(bytes: &'a [u8], size: f32) -> Option<Self> {
        let font = FontRef::from_index(bytes, 0).ok()?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let height = metrics.ascent - metrics.descent;
        // Letters are drawn as large as makes this height the size asked for: next to nothing, and one would take
        // gigabytes.
        if metrics.glyph_count == 0 || height * 8.0 < f32::from(metrics.units_per_em) {
            return None;
        }
        let scale = size / height;
        Some(Self {
            outlines: font.outline_glyphs(),
            scale,
            widest: LETTER * size,
            ascent: metrics.ascent * scale,
            line_height: size + metrics.leading.clamp(0.0, height) * scale,
            font,
        })
    }

    /// Glyph 0 stands for a letter the font does not have.
    fn glyph(&self, c: char) -> GlyphId {
        self.font.charmap().map(c).unwrap_or_default()
    }

    fn advance(&self, glyph: GlyphId) -> f32 {
        let metrics = self.font.glyph_metrics(Size::unscaled(), LocationRef::default());
        (metrics.advance_width(glyph).unwrap_or(0.0) * self.scale).min(self.widest)
    }

    /// Calls `draw` with the coverage of every pixel around the glyph whose origin is at `at`.
    fn draw(&self, glyph: GlyphId, at: Point, draw: impl FnMut(isize, isize, f32)) {
        let Some(outline) = self.outlines.get(glyph) else {
            return;
        };
        let mut path = Path2d::default();
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        if outline.draw(settings, &mut path).is_err() {
            return;
        }
        path.rasterize(self.scale, self.widest, at, draw);
    }
}

/// An outline in font units, y upwards.
#[derive(Default)]
struct Path2d(Vec<Segment>);

enum Segment {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Curve(Point, Point, Point),
    Close,
}

impl OutlinePen for Path2d {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(Segment::Move(point(x, y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(Segment::Line(point(x, y)));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.push(Segment::Quad(point(cx, cy), point(x, y)));
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.push(Segment::Curve(point(ax, ay), point(bx, by), point(x, y)));
    }
    fn close(&mut self) {
        self.0.push(Segment::Close);
    }
}

impl Path2d {
    fn rasterize(&self, scale: f32, widest: f32, at: Point, mut draw: impl FnMut(isize, isize, f32)) {
        let place = |p: Point| point(at.x + p.x * scale, at.y - p.y * scale);
        let (mut min, mut max) = (point(f32::MAX, f32::MAX), point(f32::MIN, f32::MIN));
        for segment in &self.0 {
            let points = match *segment {
                Segment::Move(a) | Segment::Line(a) => [Some(a), None, None],
                Segment::Quad(a, b) => [Some(a), Some(b), None],
                Segment::Curve(a, b, c) => [Some(a), Some(b), Some(c)],
                Segment::Close => [None; 3],
            };
            for p in points.into_iter().flatten().map(place) {
                (min.x, min.y) = (min.x.min(p.x), min.y.min(p.y));
                (max.x, max.y) = (max.x.max(p.x), max.y.max(p.y));
            }
        }
        if min.x >= max.x || min.y >= max.y {
            return;
        }
        let (left, top) = (min.x.floor(), min.y.floor());
        let (width, height) = ((max.x.ceil() - left) as usize, (max.y.ceil() - top) as usize);
        if width.max(height) as f32 > widest || width.saturating_mul(height) > 1 << 24 {
            return;
        }
        let within = |p: Point| {
            let p = place(p);
            point(p.x - left, p.y - top)
        };
        let mut raster = Rasterizer::new(width, height);
        let (mut start, mut last) = (point(0.0, 0.0), point(0.0, 0.0));
        for segment in &self.0 {
            match *segment {
                Segment::Move(a) => (start, last) = (within(a), within(a)),
                Segment::Line(a) => {
                    raster.draw_line(last, within(a));
                    last = within(a);
                }
                Segment::Quad(a, b) => {
                    raster.draw_quad(last, within(a), within(b));
                    last = within(b);
                }
                Segment::Curve(a, b, c) => {
                    raster.draw_cubic(last, within(a), within(b), within(c));
                    last = within(c);
                }
                Segment::Close => {
                    raster.draw_line(last, start);
                    last = start;
                }
            }
        }
        raster.for_each_pixel_2d(|x, y, coverage| {
            draw(left as isize + x as isize, top as isize + y as isize, coverage);
        });
    }
}

/// Splits into lines no wider than `width`, between words where possible.
fn wrap(advance_of: &impl Fn(char) -> f32, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for source in text.lines() {
        let (mut line, mut used) = (String::new(), 0.0);
        for c in source.chars() {
            let advance = advance_of(c);
            if used + advance > width && !line.is_empty() {
                let rest = match line.rfind(' ') {
                    Some(space) if c != ' ' => line.split_off(space + 1),
                    _ => String::new(),
                };
                lines.push(line.trim_end().to_owned());
                used = rest.chars().map(advance_of).sum();
                line = rest;
                // The space that did not fit is the break itself.
                if c == ' ' && line.is_empty() {
                    continue;
                }
            }
            line.push(c);
            used += advance;
        }
        lines.push(line);
    }
    lines
}

/// The outline: the letters grown by a disk. Glyphs may reach the border of the bitmap.
fn grow(fill: &[f32], width: usize, radius: isize) -> Vec<f32> {
    let mut edge = fill.to_vec();
    if radius <= 0 {
        return edge;
    }
    // How far the disk reaches sideways, by the distance up or down.
    let reach: Vec<isize> = (0..=radius)
        .map(|dy| ((radius * radius + radius - dy * dy) as f64).sqrt() as isize)
        .collect();
    let height = (fill.len() / width) as isize;
    let mut widest = vec![0.0f32; width];
    for (y, row) in fill.chunks(width).enumerate() {
        if row.iter().all(|&c| c == 0.0) {
            continue;
        }
        // The row's maximum over a window that widens a step at a time, laid on every row it reaches.
        widest.copy_from_slice(row);
        let mut half = 0;
        for dy in (0..=radius).rev() {
            while half < reach[dy as usize] {
                half += 1;
                let k = (half as usize).min(width);
                for (m, &c) in widest[k..].iter_mut().zip(row) {
                    *m = m.max(c);
                }
                for (m, &c) in widest.iter_mut().zip(&row[k..]) {
                    *m = m.max(c);
                }
            }
            for at in [y as isize - dy, y as isize + dy] {
                if (0..height).contains(&at) {
                    for (e, &m) in edge[at as usize * width..][..width].iter_mut().zip(&widest) {
                        *e = e.max(m);
                    }
                }
            }
        }
    }
    edge
}

/// The face that draws `c`: the first that has the letter, else the box of the program's font for a missing one.
fn face<'f, 'a>(fonts: &'f [Face<'a>], c: char) -> (&'f Face<'a>, GlyphId) {
    let mut glyphs = fonts.iter().map(|f| (f, f.glyph(c)));
    glyphs
        .find(|(_, glyph)| *glyph != GlyphId::NOTDEF)
        .unwrap_or((&fonts[1], GlyphId::NOTDEF))
}

/// Letters that only say how others are drawn: joiners, variation selectors, skin tones, controls.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// Where the letters of a cue go in its bitmap.
struct Layout {
    widest: f32,
    line_height: f32,
    pad: isize,
    width: usize,
    height: usize,
}

/// How much of each pixel the letters cover: all of them, and those of the word being said.
fn cover(
    fonts: &[Face],
    lines: &[(&str, f32)],
    at: &Layout,
    word: Option<usize>,
    numbers: &[usize],
) -> (Vec<f32>, Vec<f32>) {
    let (width, height) = (at.width, at.height);
    let mut fill = vec![0.0f32; width * height];
    // The letters of the word being said, drawn again in the highlight colour.
    let mut lit = vec![0.0f32; if word.is_some() { width * height } else { 0 }];
    let mut numbers = numbers.iter();
    for (i, &(line, w)) in lines.iter().enumerate() {
        let mut x = at.pad as f32 + (at.widest - w) / 2.0;
        let baseline = at.pad as f32 + i as f32 * at.line_height + fonts[0].ascent;
        for c in line.chars() {
            let number = if c.is_whitespace() { None } else { numbers.next() };
            let spoken = word.is_some() && number.copied() == word;
            let (face, glyph) = face(fonts, c);
            face.draw(glyph, point(x, baseline), |px, py, coverage| {
                if (0..width as isize).contains(&px) && (0..height as isize).contains(&py) {
                    let i = py as usize * width + px as usize;
                    fill[i] = fill[i].max(coverage);
                    if spoken {
                        lit[i] = lit[i].max(coverage);
                    }
                }
            });
            x += face.advance(glyph);
        }
    }
    (fill, lit)
}

/// The pixels: the box, the shadow, the outline and the letters, one over the other. `reach` is how far the
/// outline and the shadow go.
fn paint(
    style: &SubtitleStyle,
    width: usize,
    height: usize,
    fill: &[f32],
    lit: &[f32],
    edge: &[f32],
    (outline, shadow): (isize, isize),
) -> Vec<u8> {
    let colour = |c: [u8; 3]| c.map(|v| v as f32);
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let (mut c, mut a) = ([0.0f32; 3], style.background);
            // Source over what is already there.
            let mut over = |top: [f32; 3], alpha: f32| {
                let out = alpha + a * (1.0 - alpha);
                if out > 0.0 {
                    for k in 0..3 {
                        c[k] = (top[k] * alpha + c[k] * a * (1.0 - alpha)) / out;
                    }
                }
                a = out;
            };
            if shadow > 0 && x as isize >= shadow && y as isize >= shadow {
                over([0.0; 3], 0.6 * edge[i - shadow as usize * width - shadow as usize]);
            }
            if outline > 0 {
                over(colour(style.outline_color), edge[i]);
            }
            over(colour(style.color), fill[i]);
            if let (Some(colour_of), Some(&coverage)) = (style.highlight, lit.get(i)) {
                over(colour(colour_of), coverage);
            }
            rgba[i * 4..i * 4 + 4].copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, (a * 255.0 + 0.5) as u8]);
        }
    }
    rgba
}

/// `fonts`: the chosen one, and the one for the letters it does not have (Korean in a Latin font). What neither has
/// (Chinese characters, emoji) comes from an installed one.
fn draw(
    fonts: [&[u8]; 2],
    text: &str,
    style: &SubtitleStyle,
    canvas: (u32, u32),
    word: Option<usize>,
) -> Result<Option<Bitmap>> {
    let size = style.size * canvas.1 as f32;
    let seen = text.chars().map(|c| if c == '\t' { ' ' } else { c });
    let text = &seen.filter(|&c| c == '\n' || !unseen(c)).collect::<String>();
    let [Some(first), Some(second)] = fonts.map(|bytes| Face::new(bytes, size)) else {
        return Ok(None);
    };
    let own = [first, second];
    let lacking = |c: &char| !c.is_whitespace() && own.iter().all(|f| f.glyph(*c) == GlyphId::NOTDEF);
    let others = others(text.chars().filter(lacking));
    let others = others.iter().filter_map(|bytes| Face::new(bytes, size));
    let fonts: Vec<Face> = own.into_iter().chain(others).collect();
    let advance = |c: char| {
        let (face, glyph) = face(&fonts, c);
        face.advance(glyph)
    };
    let lines = wrap(&advance, text.trim(), canvas.0 as f32 * 0.92);
    // The block sits on `bottom` and grows upward, so a cue or title longer than the screen runs off the top.
    // Those lines are dropped: drawing them would make a bitmap of gigabytes that nobody would ever see.
    let line_height = fonts[0].line_height.max(1.0);
    let fits = (style.bottom * canvas.1 as f32 / line_height).ceil() as usize + 1;
    let dropped = lines.len().saturating_sub(fits);
    // The word each letter belongs to: a word too long for a line is cut in two and still one word.
    let numbers: Vec<usize> = text
        .split_whitespace()
        .enumerate()
        .flat_map(|(n, w)| std::iter::repeat_n(n, w.chars().count()))
        .collect();
    let letters = |l: &String| l.chars().filter(|c| !c.is_whitespace()).count();
    let skipped: usize = lines[..dropped].iter().map(letters).sum();
    let lines = &lines[dropped..];
    let widths: Vec<f32> = lines.iter().map(|l| l.chars().map(&advance).sum()).collect();
    let widest = widths.iter().fold(0.0f32, |m, &w| m.max(w));
    if widest <= 0.0 {
        return Ok(None);
    }
    let outline = (style.outline * size).round() as isize;
    let shadow = (style.shadow * size).round() as isize;
    let pad = outline + shadow + (size * 0.25) as isize;
    let width = widest.ceil() as usize + 2 * pad as usize;
    let height = (line_height * lines.len() as f32).ceil() as usize + 2 * pad as usize;

    // Three times a number for every pixel, and its colour.
    leave_some(width * height * 16)?;
    let lines: Vec<(&str, f32)> = lines.iter().map(String::as_str).zip(widths).collect();
    let at = Layout {
        widest,
        line_height,
        pad,
        width,
        height,
    };
    let (fill, lit) = cover(&fonts, &lines, &at, word, &numbers[skipped.min(numbers.len())..]);
    let edge = grow(&fill, width, outline);
    let rgba = paint(style, width, height, &fill, &lit, &edge, (outline, shadow));
    Ok(Some(Bitmap {
        x: (canvas.0 as i32 - width as i32) / 2,
        y: (style.bottom * canvas.1 as f32) as i32 - height as i32 + pad as i32,
        width,
        height,
        rgba,
    }))
}

type Key = (String, SubtitleStyle, (u32, u32), Option<usize>);

/// Draws cues, keeping the last one: a cue stays on screen for many frames.
#[derive(Default)]
pub struct Subtitles {
    font: Option<(String, Arc<[u8]>)>,
    last: Option<(Key, Option<Arc<Bitmap>>)>,
}

impl Subtitles {
    /// The chosen font, or the program's when that cannot be used (a project moved to another PC).
    fn font(&mut self, path: &str) -> Arc<[u8]> {
        if self.font.as_ref().is_none_or(|(p, _)| p != path) {
            let font = font_bytes(path).map_or_else(|| default_font().into(), Arc::from);
            self.font = Some((path.to_owned(), font));
        }
        self.font.as_ref().unwrap().1.clone()
    }

    /// None when there is nothing to see.
    pub fn bitmap(&mut self, text: &str, style: &SubtitleStyle, canvas: (u32, u32)) -> Result<Option<Arc<Bitmap>>> {
        self.bitmap_at(text, style, canvas, None)
    }

    /// Like `bitmap`, with word number `word` (from 0) in the highlight colour of the style, if it has one.
    pub fn bitmap_at(
        &mut self,
        text: &str,
        style: &SubtitleStyle,
        canvas: (u32, u32),
        word: Option<usize>,
    ) -> Result<Option<Arc<Bitmap>>> {
        let word = word.filter(|_| style.highlight.is_some());
        let key = (text.to_owned(), style.clone(), canvas, word);
        if self.last.as_ref().is_none_or(|l| l.0 != key) {
            let font = self.font(&style.font);
            let bitmap = draw([&font, default_font()], text, style, canvas, word)?.map(Arc::new);
            self.last = Some((key, bitmap));
        }
        Ok(self.last.as_ref().unwrap().1.clone())
    }
}

#[cfg(test)]
#[path = "tests/text.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/font.rs"]
mod font_tests;
