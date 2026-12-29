//! What the fonts in the folders are called, and whether they draw letters. Only the `name` and `cmap` tables
//! of a file are read, a few kilobytes of it, so that listing hundreds of system fonts is quick.
use crate::text::{BUNDLED, files};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

/// A font the subtitles can use.
#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    /// The file name, which is what a project stores.
    pub file: String,
    /// The family and the style as the font itself names them: the family in Korean when it has a Korean name.
    pub label: String,
    /// The size of the file in bytes.
    pub size: u64,
}

#[derive(Clone)]
struct Facts {
    label: String,
    /// Whether it draws Latin or Korean letters: a symbol font does not.
    letters: bool,
}

/// Gives the bytes `len` long at `at`.
type Reader<'a> = &'a mut dyn FnMut(u64, usize) -> Option<Vec<u8>>;

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// The `name` and `cmap` tables of a font, or of the first font of a collection.
fn tables(read: Reader) -> Option<(Vec<u8>, Vec<u8>)> {
    let head = read(0, 16)?;
    let first = if head.starts_with(b"ttcf") {
        u64::from(be32(&head[12..]))
    } else {
        0
    };
    let directory = read(first, 12)?;
    let count = usize::from(u16::from_be_bytes([directory[4], directory[5]])).min(512);
    let records = read(first + 12, 16 * count)?;
    let find = |tag: &[u8; 4]| {
        records
            .as_chunks::<16>()
            .0
            .iter()
            .find(|r| r.starts_with(tag))
            .map(|r| (u64::from(be32(&r[8..])), be32(&r[12..]) as usize))
    };
    let ((name_at, name_len), (cmap_at, cmap_len)) = (find(b"name")?, find(b"cmap")?);
    // Sizes no real font has belong to a damaged file.
    if name_len > 1 << 20 || cmap_len > 8 << 20 {
        return None;
    }
    Some((read(name_at, name_len)?, read(cmap_at, cmap_len)?))
}

/// The big-endian number at `at`, or `None` past the end.
fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

const UNICODE: u16 = 0;
const MACINTOSH: u16 = 1;
const WINDOWS: u16 = 3;

/// One record of a `name` table.
struct Name {
    platform: u16,
    language: u16,
    id: u16,
    text: Option<String>,
}

/// The records of a `name` table, each with its text when the encoding is one this reads: UTF-16 for
/// Unicode and Windows, and the ASCII part of Mac Roman.
fn names(table: &[u8]) -> Option<Vec<Name>> {
    let count = usize::from(u16_at(table, 2)?);
    let storage = usize::from(u16_at(table, 4)?);
    // A table that claims more records than it holds is damaged.
    table.get(6..6 + 12 * count)?;
    let names = (0..count).filter_map(|i| {
        let r = 6 + 12 * i;
        let [platform, encoding, language, id, len, offset] = [0, 2, 4, 6, 8, 10].map(|f| u16_at(table, r + f));
        let (platform, encoding, language, id) = (platform?, encoding?, language?, id?);
        let start = storage + usize::from(offset?);
        let bytes = table.get(start..start + usize::from(len?));
        let text = bytes.and_then(|bytes| match (platform, encoding) {
            (UNICODE, _) | (WINDOWS, 0 | 1 | 10) => {
                let units = bytes.as_chunks::<2>().0.iter().map(|u| u16::from_be_bytes(*u));
                char::decode_utf16(units).collect::<Result<String, _>>().ok()
            }
            (MACINTOSH, 0) if bytes.is_ascii() => Some(bytes.iter().map(|b| char::from(*b)).collect()),
            _ => None,
        });
        Some(Name {
            platform,
            language,
            id,
            text,
        })
    });
    Some(names.collect())
}

/// Whether a `cmap` table maps a Unicode character to a glyph other than the missing-glyph box.
fn draws(table: &[u8], c: char) -> bool {
    let count = u16_at(table, 2).unwrap_or(0);
    (0..usize::from(count)).any(|i| {
        let r = 4 + 8 * i;
        let unicode = match (u16_at(table, r), u16_at(table, r + 2)) {
            (Some(UNICODE), Some(_)) => true,
            (Some(WINDOWS), Some(encoding)) => matches!(encoding, 1 | 10),
            _ => false,
        };
        unicode
            && u32_at(table, r + 4)
                .and_then(|at| table.get(usize::try_from(at).ok()?..))
                .and_then(|sub| glyph(sub, u32::from(c)))
                .is_some_and(|g| g != 0)
    })
}

/// The glyph of a character in one `cmap` subtable of the formats that map characters one by one.
fn glyph(sub: &[u8], c: u32) -> Option<u32> {
    match u16_at(sub, 0)? {
        0 => sub
            .get(6 + usize::try_from(c).ok()?)
            .filter(|_| c < 256)
            .map(|g| u32::from(*g)),
        4 => {
            let c = u16::try_from(c).ok()?;
            let segments = usize::from(u16_at(sub, 6)? / 2);
            let ends = 14;
            let starts = ends + 2 * segments + 2;
            let deltas = starts + 2 * segments;
            let ranges = deltas + 2 * segments;
            let i = (0..segments).find(|i| u16_at(sub, ends + 2 * i).is_some_and(|end| end >= c))?;
            let start = u16_at(sub, starts + 2 * i)?;
            if start > c {
                return None;
            }
            let delta = u16_at(sub, deltas + 2 * i)?;
            let range = u16_at(sub, ranges + 2 * i)?;
            if range == 0 {
                return Some(u32::from(c.wrapping_add(delta)));
            }
            let at = ranges + 2 * i + usize::from(range) + 2 * usize::from(c - start);
            let g = u16_at(sub, at)?;
            Some(if g == 0 { 0 } else { u32::from(g.wrapping_add(delta)) })
        }
        6 => {
            let first = u32::from(u16_at(sub, 6)?);
            let count = u32::from(u16_at(sub, 8)?);
            let i = c.checked_sub(first).filter(|i| *i < count)?;
            u16_at(sub, 10 + 2 * usize::try_from(i).ok()?).map(u32::from)
        }
        format @ (12 | 13) => {
            // The count is the file's word: no more groups than the table has room for, or a made-up one
            // sends the search over billions of reads that all fall outside it.
            let groups = usize::try_from(u32_at(sub, 12)?)
                .ok()?
                .min(sub.len().saturating_sub(16) / 12);
            (0..groups).find_map(|i| {
                let g = 16 + 12 * i;
                let (start, end, first) = (u32_at(sub, g)?, u32_at(sub, g + 4)?, u32_at(sub, g + 8)?);
                (start..=end).contains(&c).then(|| {
                    if format == 12 {
                        first.wrapping_add(c - start)
                    } else {
                        first
                    }
                })
            })
        }
        _ => None,
    }
}

fn facts(read: Reader) -> Option<Facts> {
    let (name, cmap) = tables(read)?;
    let names = names(&name)?;
    // The name in the first of the languages that has one, else any that decodes.
    let pick = |id: u16, languages: [u16; 2]| {
        names
            .iter()
            .filter(|n| n.id == id)
            .filter_map(|n| {
                let rank = match n.platform == WINDOWS {
                    true => languages.iter().position(|l| *l == n.language).unwrap_or(2),
                    false => 3,
                };
                Some((rank, n.text.clone().filter(|s| !s.trim().is_empty())?))
            })
            .min_by_key(|r| r.0)
            .map(|r| r.1)
    };
    const KOREAN: u16 = 0x0412;
    const ENGLISH: u16 = 0x0409;
    let family = pick(16, [KOREAN, ENGLISH]).or_else(|| pick(1, [KOREAN, ENGLISH]))?;
    // The style in English: "Bold", whatever the family is written in.
    let style = pick(17, [ENGLISH, KOREAN]).or_else(|| pick(2, [ENGLISH, KOREAN]));
    let label = match style {
        Some(style) if !style.eq_ignore_ascii_case("regular") => format!("{family} {style}"),
        _ => family,
    };
    let letters = ['A', '가'].iter().any(|c| draws(&cmap, *c));
    Some(Facts { label, letters })
}

fn facts_of_bytes(data: &[u8]) -> Option<Facts> {
    facts(&mut |at, len| {
        let at = usize::try_from(at).ok()?;
        data.get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
    })
}

/// What `ask` makes of the tables of a font file.
fn of_file<T>(path: &Path, ask: impl FnOnce(Reader) -> Option<T>) -> Option<T> {
    let mut file = File::open(path).ok()?;
    ask(&mut |at, len| {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut bytes = vec![0; len];
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    })
}

/// Those of `letters` that a font file says it has.
pub(crate) fn drawn_by_file(path: &Path, letters: &[char]) -> Vec<char> {
    let cmap = of_file(path, tables).map_or_default(|(_, cmap)| cmap);
    letters.iter().copied().filter(|&c| draws(&cmap, c)).collect()
}

type Key = (PathBuf, u64, Option<SystemTime>);

/// A file is read once for as long as its size and time stay the same.
fn facts_of_file(path: &Path, size: u64, modified: Option<SystemTime>) -> Option<Facts> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Option<Facts>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (path.to_owned(), size, modified);
    if let Some(known) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return known.clone();
    }
    let found = of_file(path, facts);
    cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, found.clone());
    found
}

/// The fonts of the program, then the files that are fonts with letters, by name. A file name that
/// two folders have is listed once, as the first of them.
fn list(files: &[PathBuf]) -> Vec<FontInfo> {
    static OWN: OnceLock<Vec<FontInfo>> = OnceLock::new();
    let own = OWN.get_or_init(|| {
        BUNDLED
            .iter()
            .map(|(file, bytes)| FontInfo {
                file: (*file).to_owned(),
                label: facts_of_bytes(bytes).map_or_else(|| (*file).to_owned(), |f| f.label),
                size: bytes.len() as u64,
            })
            .collect()
    });
    let mut seen: HashSet<String> = BUNDLED.iter().map(|b| b.0.to_lowercase()).collect();
    let mut others = Vec::new();
    for path in files {
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !seen.insert(file.to_lowercase()) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(path) else { continue };
        let Some(facts) = facts_of_file(path, meta.len(), meta.modified().ok()).filter(|f| f.letters) else {
            continue;
        };
        others.push(FontInfo {
            file: file.to_owned(),
            label: facts.label,
            size: meta.len(),
        });
    }
    others.sort_by_cached_key(|f| (f.label.to_lowercase(), f.file.to_lowercase()));
    own.iter().cloned().chain(others).collect()
}

type Listed = Mutex<Option<(Arc<Vec<PathBuf>>, Arc<Vec<FontInfo>>)>>;

/// The list for one reading of the folders, made once: it is asked for on every frame the font picker shows.
fn listed(cache: &Listed, files: &Arc<Vec<PathBuf>>) -> Arc<Vec<FontInfo>> {
    let mut slot = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((from, list)) = &*slot
        && Arc::ptr_eq(from, files)
    {
        return list.clone();
    }
    let made = Arc::new(list(files));
    *slot = Some((files.clone(), made.clone()));
    made
}

/// The fonts that can be chosen for subtitles. The program's own come first. The folders are read
/// again every few seconds, so a newly installed font shows up without a restart.
pub fn font_list() -> Arc<Vec<FontInfo>> {
    static LISTED: Listed = Mutex::new(None);
    listed(&LISTED, &files())
}

#[cfg(test)]
#[path = "tests/fontinfo.rs"]
mod tests;
