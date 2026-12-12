//! Gathering every file a project reads into one folder, to move the project to another computer.
use crate::{Generated, Project};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

impl Project {
    /// Calls `change` for the path of every file the project reads (footage and LUTs, nested sequences included)
    /// and puts what it returns in its place.
    fn map_files(&mut self, change: &mut impl FnMut(&Path) -> PathBuf) {
        for m in &mut self.media {
            match &mut m.generated {
                None => m.path = change(&m.path),
                Some(Generated::Sequence(inner)) => inner.map_files(change),
                Some(_) => {}
            }
        }
        for clip in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            if let Some(lut) = &mut clip.look.lut {
                *lut = change(lut);
            }
        }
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
