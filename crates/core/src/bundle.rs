//! Gathering every file a project reads into one folder, to move the project to another computer.
use crate::{Generated, Project};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

impl Project {
    /// Every file the project reads: footage, LUTs and picked fonts, nested sequences included.
    pub fn files_read(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        self.clone().map_files(&mut |p| {
            files.push(p.to_owned());
            p.to_owned()
        });
        files
    }

    /// Calls `change` for the path of every file of [`Self::files_read`] and puts what it returns in its place.
    pub(crate) fn map_files(&mut self, change: &mut impl FnMut(&Path) -> PathBuf) {
        for m in &mut self.media {
            match &mut m.generated {
                None => {
                    m.path = change(&m.path);
                    if let Some(matte) = &mut m.matte {
                        matte.path = change(&matte.path);
                    }
                }
                Some(Generated::Sequence(inner)) => inner.map_files(change),
                Some(Generated::Title(title)) => map_font(&mut title.style.font, change),
                Some(Generated::Adjustment) => {}
            }
        }
        for clip in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            if let Some(lut) = &mut clip.look.lut {
                *lut = change(lut);
            }
        }
        // What a multicam camera looked like comes back when it is switched to again.
        for angle in self.multicams.iter_mut().flatten() {
            if let Some(lut) = angle.style.as_mut().and_then(|s| s.look.lut.as_mut()) {
                *lut = change(lut);
            }
        }
        map_font(&mut self.style.font, change);
    }

    /// The project as it would be with its files in `dir`, and which file goes where. A file name that two files
    /// share gets a number, and a file used twice is listed once.
    pub fn bundle(&self, dir: &Path) -> (Project, Vec<(PathBuf, PathBuf)>) {
        let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut placed: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut moved = self.clone();
        moved.map_files(&mut |from| {
            if let Some(to) = placed.get(from) {
                return to.clone();
            }
            let name = from.file_name().map_or_else(|| "file".into(), |n| n.to_owned());
            let (stem, extension) = (
                Path::new(&name)
                    .file_stem()
                    .unwrap_or(&name)
                    .to_string_lossy()
                    .into_owned(),
                Path::new(&name).extension().map(|e| e.to_string_lossy().into_owned()),
            );
            // Ignoring case, as Windows does.
            let lower = |p: &Path| p.to_string_lossy().to_lowercase();
            let taken = |p: &PathBuf| copies.iter().any(|c| lower(&c.1) == lower(p));
            let mut to = dir.join(&name);
            for n in 2.. {
                if !taken(&to) {
                    break;
                }
                to = dir.join(match &extension {
                    Some(e) => format!("{stem}-{n}.{e}"),
                    None => format!("{stem}-{n}"),
                });
            }
            copies.push((from.to_owned(), to.clone()));
            placed.insert(from.to_owned(), to.clone());
            to
        });
        (moved, copies)
    }
}

/// A font picked as a file is a path. One from the list is a bare name, found wherever the app is.
fn map_font(font: &mut String, change: &mut impl FnMut(&Path) -> PathBuf) {
    if Path::new(font.as_str())
        .parent()
        .is_some_and(|p| !p.as_os_str().is_empty())
    {
        *font = change(Path::new(font.as_str())).to_string_lossy().into_owned();
    }
}

#[cfg(test)]
#[path = "tests/bundle.rs"]
mod tests;
