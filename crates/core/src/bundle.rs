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
    fn map_files(&mut self, change: &mut impl FnMut(&Path) -> PathBuf) {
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
mod tests {
    use super::*;
    use crate::{Look, SECOND};

    /// Windows would write both to one file.
    #[test]
    fn names_that_differ_only_in_case_do_not_collide() {
        let mut p = Project::default();
        p.add_media("/x/Clip.mp4".into(), SECOND, None, 1);
        p.add_media("/y/clip.MP4".into(), SECOND, None, 1);
        let (_, copies) = p.bundle(Path::new("/out"));
        assert_eq!(copies[1].1, Path::new("/out/clip-2.MP4"));
    }

    #[test]
    fn font_files_that_were_picked_go_too() {
        let mut p = Project::default();
        p.style.font = "/fonts/a.ttf".into();
        let mut title = crate::Title::templates()[0].1.clone();
        title.style.font = "/fonts/b.otf".into();
        p.add_title(0, SECOND, title.clone());
        // A font named from the list is found by that name anywhere.
        title.style.font = "Pretendard.ttf".into();
        p.add_title(2 * SECOND, SECOND, title);
        let (moved, copies) = p.bundle(Path::new("/out"));
        let from: Vec<&Path> = copies.iter().map(|c| c.0.as_path()).collect();
        assert_eq!(from, ["/fonts/b.otf", "/fonts/a.ttf"].map(Path::new));
        // As paths: Windows joins with its own separator.
        assert_eq!(Path::new(&moved.style.font), Path::new("/out/a.ttf"));
    }

    #[test]
    fn every_file_goes_to_the_folder_and_equal_names_do_not_collide() {
        let mut p = Project::default();
        let a = p.add_media("/x/clip.mp4".into(), 5 * SECOND, None, 1);
        let b = p.add_media("/y/clip.mp4".into(), 5 * SECOND, None, 1);
        for m in [a, b] {
            p.append(m);
        }
        let id = p.tracks[1].clips[0].id;
        p.set_look(
            id,
            Look {
                lut: Some("/luts/warm.cube".into()),
                ..Look::default()
            },
        );
        let (moved, copies) = p.bundle(Path::new("/out"));
        assert_eq!(
            copies,
            [
                ("/x/clip.mp4", "/out/clip.mp4"),
                ("/y/clip.mp4", "/out/clip-2.mp4"),
                ("/luts/warm.cube", "/out/warm.cube"),
            ]
            .map(|(a, b): (&str, &str)| (PathBuf::from(a), PathBuf::from(b)))
        );
        let paths: Vec<&Path> = moved.media.iter().map(|m| m.path.as_path()).collect();
        assert_eq!(paths, ["/out/clip.mp4", "/out/clip-2.mp4"].map(Path::new));
        assert_eq!(
            moved.tracks[1].clips[0].look.lut.as_deref(),
            Some(Path::new("/out/warm.cube"))
        );
        // The project itself is untouched.
        assert_eq!(p.media[1].path, Path::new("/y/clip.mp4"));
    }
}
