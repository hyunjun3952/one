//! Subtitles as pictures. The export and the preview draw the same bitmap.
use ab_glyph::{Font, FontArc, FontVec, PxScale, PxScaleFont, ScaleFont, point};
use anyhow::{Context as _, Result};
use one_core::SubtitleStyle;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();

/// Where the fonts that come with the editor are. Only the first call counts.
pub fn set_font_dirs(dirs: Vec<PathBuf>) {
    let _ = DIRS.set(dirs);
}

fn dirs() -> &'static [PathBuf] {
    DIRS.get().map_or(&[], Vec::as_slice)
}

/// The file names of the fonts that can be chosen by name.
pub fn fonts() -> Vec<String> {
    names(dirs())
}

/// The file a project's font stands for: a path picked by hand, or the name of a font in the folders.
pub fn font_file(font: &str) -> Option<PathBuf> {
    resolve(dirs(), font)
}

fn names(dirs: &[PathBuf]) -> Vec<String> {
    let mut names: Vec<String> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            let ext = Path::new(n).extension().and_then(|e| e.to_str()).unwrap_or_default();
            ["ttf", "otf", "ttc"].iter().any(|f| ext.eq_ignore_ascii_case(f))
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// A project made on another PC names paths that are not here: the file name still finds our fonts.
fn resolve(dirs: &[PathBuf], font: &str) -> Option<PathBuf> {
    let name = font.rsplit(['/', '\\']).next().filter(|n| !n.is_empty())?;
    if name != font && Path::new(font).is_file() {
        return Some(font.into());
    }
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The font for subtitles without a chosen one, and the fallback of the UI: Pretendard when it was
/// downloaded, else a system font with Korean letters.
pub fn system_font() -> Option<Vec<u8>> {
    if let Some(bytes) = font_file("Pretendard-Bold.otf").and_then(|p| read_font(&p)) {
        return Some(bytes);
    }
    [
        "C:/Windows/Fonts/malgunbd.ttf",
        "C:/Windows/Fonts/malgun.ttf",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok())
}

/// The bytes of a project's font ("" for the default one), only when they parse as a font.
pub fn font_bytes(font: &str) -> Option<Vec<u8>> {
    let bytes = match font {
        "" => system_font()?,
        _ => read_font(&font_file(font)?)?,
    };
    FontVec::try_from_vec_and_index(bytes.clone(), 0).ok().map(|_| bytes)
}

/// The path comes from the project file: only a file of a sensible size is read.
fn read_font(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() < 64 << 20)
        .then(|| std::fs::read(path).ok())
        .flatten()
}

/// Straight-alpha RGBA, to be put at (`x`, `y`) of the canvas.
pub struct Bitmap {
    pub x: i32,
    pub y: i32,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

fn parse(bytes: Vec<u8>) -> Option<FontVec> {
    FontVec::try_from_vec_and_index(bytes, 0).ok()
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

/// The face that draws `c`: the chosen font, or the other one for a letter it does not have.
fn face(fonts: [&FontArc; 2], size: f32, c: char) -> PxScaleFont<&FontArc> {
    fonts[(fonts[0].glyph_id(c).0 == 0) as usize].as_scaled(PxScale::from(size))
}

/// Where the letters of a cue go in its bitmap.
struct Layout {
    size: f32,
    widest: f32,
    line_height: f32,
    pad: isize,
    width: usize,
    height: usize,
}

/// How much of each pixel the letters cover: all of them, and those of the word being said.
fn cover(fonts: [&FontArc; 2], lines: &[(&str, f32)], at: &Layout, word: Option<usize>) -> (Vec<f32>, Vec<f32>) {
    let (width, height) = (at.width, at.height);
    let scaled = fonts[0].as_scaled(PxScale::from(at.size));
    let mut fill = vec![0.0f32; width * height];
    // The letters of the word being said, drawn again in the highlight colour.
    let mut lit = vec![0.0f32; if word.is_some() { width * height } else { 0 }];
    // Words are counted as the cue's own words are, though a word too long for a line is cut in two.
    let mut counted = 0;
    for (i, &(line, w)) in lines.iter().enumerate() {
        let mut x = at.pad as f32 + (at.widest - w) / 2.0;
        let baseline = at.pad as f32 + i as f32 * at.line_height + scaled.ascent();
        let mut inside = false;
        for c in line.chars() {
            if c.is_whitespace() {
                inside = false;
            } else if !inside {
                (inside, counted) = (true, counted + 1);
            }
            let spoken = word.is_some_and(|w| w + 1 == counted) && !c.is_whitespace();
            let face = face(fonts, at.size, c);
            let mut glyph = face.scaled_glyph(c);
            glyph.position = point(x, baseline);
            x += face.h_advance(glyph.id);
            if let Some(g) = face.font.outline_glyph(glyph) {
                let bounds = g.px_bounds();
                g.draw(|gx, gy, coverage| {
                    let (px, py) = (bounds.min.x as isize + gx as isize, bounds.min.y as isize + gy as isize);
                    if (0..width as isize).contains(&px) && (0..height as isize).contains(&py) {
                        let i = py as usize * width + px as usize;
                        fill[i] = fill[i].max(coverage);
                        if spoken {
                            lit[i] = lit[i].max(coverage);
                        }
                    }
                });
            }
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
/// `fonts`: the chosen one, and the one for the letters it does not have (Korean in a Latin font).
fn draw(
    fonts: [&FontArc; 2],
    text: &str,
    style: &SubtitleStyle,
    canvas: (u32, u32),
    word: Option<usize>,
) -> Option<Bitmap> {
    let size = style.size * canvas.1 as f32;
    // PxScale is the height from ascent to descent.
    let scaled = fonts[0].as_scaled(PxScale::from(size));
    let advance = |c: char| face(fonts, size, c).h_advance(face(fonts, size, c).glyph_id(c));
    let lines = wrap(&advance, text.trim(), canvas.0 as f32 * 0.92);
    let widths: Vec<f32> = lines.iter().map(|l| l.chars().map(&advance).sum()).collect();
    let widest = widths.iter().fold(0.0f32, |m, &w| m.max(w));
    if widest <= 0.0 {
        return None;
    }
    let line_height = scaled.height() + scaled.line_gap();
    let outline = (style.outline * size).round() as isize;
    let shadow = (style.shadow * size).round() as isize;
    let pad = outline + shadow + (size * 0.25) as isize;
    let width = widest.ceil() as usize + 2 * pad as usize;
    let height = (line_height * lines.len() as f32).ceil() as usize + 2 * pad as usize;

    let lines: Vec<(&str, f32)> = lines.iter().map(String::as_str).zip(widths).collect();
    let at = Layout {
        size,
        widest,
        line_height,
        pad,
        width,
        height,
    };
    let (fill, lit) = cover(fonts, &lines, &at, word);
    let edge = grow(&fill, width, outline);
    let rgba = paint(style, width, height, &fill, &lit, &edge, (outline, shadow));
    Some(Bitmap {
        x: (canvas.0 as i32 - width as i32) / 2,
        y: (style.bottom * canvas.1 as f32) as i32 - height as i32 + pad as i32,
        width,
        height,
        rgba,
    })
}

type Key = (String, SubtitleStyle, (u32, u32), Option<usize>);

/// Draws cues, keeping the last one: a cue stays on screen for many frames.
#[derive(Default)]
pub struct Subtitles {
    font: Option<(String, FontArc)>,
    system: Option<FontArc>,
    last: Option<(Key, Option<Arc<Bitmap>>)>,
}

impl Subtitles {
    fn system(&mut self) -> Result<FontArc> {
        if self.system.is_none() {
            let bytes = system_font().context("no Korean font found")?;
            self.system = Some(parse(bytes).context("unusable system font")?.into());
        }
        Ok(self.system.clone().unwrap())
    }

    /// The chosen font, or the system's when that cannot be used (a project moved to another PC).
    fn font(&mut self, path: &str) -> Result<FontArc> {
        if self.font.as_ref().is_none_or(|(p, _)| p != path) {
            let font = match font_file(path).and_then(|p| read_font(&p)).and_then(parse) {
                Some(font) => font.into(),
                None => self.system()?,
            };
            self.font = Some((path.to_owned(), font));
        }
        Ok(self.font.as_ref().unwrap().1.clone())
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
            let font = self.font(&style.font)?;
            let system = self.system()?;
            let bitmap = draw([&font, &system], text, style, canvas, word).map(Arc::new);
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

#[cfg(test)]
mod downloaded_fonts {
    use super::*;

    /// Only checks something after `scripts/fetch-fonts.sh` has run.
    #[test]
    fn every_downloaded_font_draws_korean() {
        let dirs = [Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fonts")];
        for name in names(&dirs) {
            let bytes = read_font(&resolve(&dirs, &name).unwrap()).unwrap();
            let font = FontVec::try_from_vec_and_index(bytes, 0).unwrap_or_else(|_| panic!("{name}"));
            for c in "Ab1".chars() {
                assert!(font.outline(font.glyph_id(c)).is_some(), "{name} {c}");
            }
            // Two different syllables look different: neither is the box of a missing letter,
            // whether the font has Korean or not.
            let style = SubtitleStyle {
                font: dirs[0].join(&name).to_string_lossy().into_owned(),
                ..SubtitleStyle::default()
            };
            let draw = |text| Subtitles::default().bitmap(text, &style, (640, 360)).unwrap().unwrap();
            assert!(draw("글").rgba != draw("뷁").rgba, "{name}");
        }
    }
}
