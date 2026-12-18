//! What the fonts in the folders are called, and whether they draw letters. Only the `name` and `cmap` tables
//! of a file are read, a few kilobytes of it, so that listing hundreds of system fonts is quick.
use crate::text::{BUNDLED, files};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;
use ttf_parser::PlatformId;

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

fn facts(read: Reader) -> Option<Facts> {
    let (name, cmap) = tables(read)?;
    let names = ttf_parser::name::Table::parse(&name)?.names;
    // The name in the first of the languages that has one, else any that decodes.
    let pick = |id: u16, languages: [u16; 2]| {
        names
            .into_iter()
            .filter(|n| n.name_id == id)
            .filter_map(|n| {
                let rank = match n.platform_id == PlatformId::Windows {
                    true => languages.iter().position(|l| *l == n.language_id).unwrap_or(2),
                    false => 3,
                };
                Some((rank, n.to_string().filter(|s| !s.trim().is_empty())?))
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
    let table = ttf_parser::cmap::Table::parse(&cmap)?;
    let letters = table
        .subtables
        .into_iter()
        .any(|s| s.is_unicode() && ['A', '가'].iter().any(|c| s.glyph_index(*c as u32).is_some()));
    Some(Facts { label, letters })
}

fn facts_of_bytes(data: &[u8]) -> Option<Facts> {
    facts(&mut |at, len| {
        let at = usize::try_from(at).ok()?;
        data.get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
    })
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
    let found = File::open(path).ok().and_then(|mut file| {
        facts(&mut |at, len| {
            file.seek(SeekFrom::Start(at)).ok()?;
            let mut bytes = vec![0; len];
            file.read_exact(&mut bytes).ok()?;
            Some(bytes)
        })
    });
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
