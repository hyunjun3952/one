//! The open project, its undo history and where it is kept on disk.
use anyhow::Result;
use one_core::{History, Project, Time, load, save};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How many projects the file menu remembers.
const RECENT: usize = 8;

/// Writes a temporary file first, so a crash leaves either the old file or the new one.
pub fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let mut file = std::fs::File::create(&part)?;
    file.write_all(bytes)?;
    // On disk before it takes the old file's place, or a power cut could leave it empty.
    file.sync_all()?;
    drop(file);
    std::fs::rename(part, path)
}

struct Parent {
    project: Project,
    history: History,
    /// The sequence that was opened.
    media: u32,
}

/// `parent` with what was done inside its sequence, if anything was.
fn put_back(parent: &mut Project, media: u32, inner: Project) {
    if parent.open_sequence(media).is_some_and(|was| was != inner) {
        parent.set_sequence(media, inner);
    }
}

pub struct Editor {
    pub project: Project,
    /// Shared with the playback threads, replaced after every change.
    pub snapshot: Arc<Project>,
    pub revision: u64,
    history: History,
    /// The projects around the sequence being edited, outermost first.
    parents: Vec<Parent>,
    /// State before a drag that is still going on.
    gesture: Option<Project>,
    pub path: PathBuf,
    dirty_since: Option<Instant>,
}

impl Editor {
    pub fn new(project: Project, path: PathBuf) -> Self {
        Self {
            snapshot: Arc::new(project.clone()),
            project,
            revision: 0,
            history: History::default(),
            parents: Vec::new(),
            gesture: None,
            path,
            dirty_since: None,
        }
    }

    /// Opens the project used last. A file that cannot be read is left untouched and a new one is used.
    pub fn restore(data: &Path) -> (Self, Option<String>) {
        let fallback = data.join("project.one.json");
        let last = std::fs::read_to_string(data.join("last.txt"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| fallback.clone());
        if !last.exists() && last == fallback {
            return (Self::new(Project::default(), last), None);
        }
        match load(&last) {
            Ok(p) => (Self::new(p, last), None),
            // Missing as well as damaged: a drive that comes back must not find a new project over the old.
            Err(e) => {
                let seconds = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
                let fresh = data.join(format!("project-{seconds}.one.json"));
                let message = format!(
                    "{} 파일을 열지 못해 그대로 두고 새 프로젝트를 만듭니다: {e:#}",
                    last.display()
                );
                (Self::new(Project::default(), fresh), Some(message))
            }
        }
    }

    pub fn nested(&self) -> bool {
        !self.parents.is_empty()
    }

    /// The whole project, whichever sequence in it is being edited.
    pub fn root(&self) -> Project {
        let mut root = self.project.clone();
        for parent in self.parents.iter().rev() {
            let mut outer = parent.project.clone();
            put_back(&mut outer, parent.media, root);
            root = outer;
        }
        root
    }

    /// Edits a nested sequence by itself, with its own undo history, until `close_sequence`.
    pub fn open_sequence(&mut self, media: u32) -> bool {
        self.finish_gesture();
        let Some(inner) = self.project.open_sequence(media) else {
            return false;
        };
        let parent = Parent {
            project: std::mem::replace(&mut self.project, inner),
            history: std::mem::take(&mut self.history),
            media,
        };
        self.parents.push(parent);
        self.show();
        true
    }

    /// Back out of the sequence. All that was done in it is one undo step here.
    pub fn close_sequence(&mut self) -> bool {
        self.finish_gesture();
        let Some(parent) = self.parents.pop() else {
            return false;
        };
        let inner = std::mem::replace(&mut self.project, parent.project);
        self.history = parent.history;
        self.show();
        self.edit(|p| put_back(p, parent.media, inner));
        true
    }

    /// Another project is on the screen.
    fn show(&mut self) {
        self.snapshot = Arc::new(self.project.clone());
        self.revision += 1;
    }

    fn changed(&mut self) {
        self.show();
        self.dirty_since = Some(Instant::now());
    }

    /// One undo step.
    pub fn edit(&mut self, change: impl FnOnce(&mut Project)) {
        self.finish_gesture();
        let before = self.project.clone();
        change(&mut self.project);
        if self.project != before {
            self.history.record(before);
            self.changed();
        }
    }

    /// A drag in progress: `change` is applied to the state from before the drag, every frame.
    pub fn gesture(&mut self, change: impl FnOnce(&mut Project)) {
        let before = self.gesture.get_or_insert_with(|| self.project.clone());
        let mut next = before.clone();
        change(&mut next);
        if next != self.project {
            self.project = next;
            self.changed();
        }
    }

    pub fn dragging(&self) -> bool {
        self.gesture.is_some()
    }

    /// The drag ended: the whole of it is one undo step.
    pub fn finish_gesture(&mut self) {
        if let Some(before) = self.gesture.take()
            && before != self.project
        {
            self.history.record(before);
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self) {
        self.finish_gesture();
        if self.history.undo(&mut self.project) {
            self.changed();
        }
    }

    pub fn redo(&mut self) {
        self.finish_gesture();
        if self.history.redo(&mut self.project) {
            self.changed();
        }
    }

    /// The projects saved lately, newest first, as listed in `recent.txt`.
    pub fn recent(data: &Path) -> Vec<PathBuf> {
        std::fs::read_to_string(data.join("recent.txt"))
            .unwrap_or_default()
            .lines()
            .map(PathBuf::from)
            .collect()
    }

    /// `path` at the head of `list`, once, with at most `RECENT` entries.
    fn remember(mut list: Vec<PathBuf>, path: &Path) -> Vec<PathBuf> {
        list.retain(|p| p != path);
        list.insert(0, path.to_owned());
        list.truncate(RECENT);
        list
    }

    pub fn save_now(&mut self, data: &Path) -> Result<()> {
        save(&self.root(), &self.path)?;
        std::fs::create_dir_all(data)?;
        replace_file(&data.join("last.txt"), self.path.to_string_lossy().as_bytes())?;
        let list: Vec<String> = Self::remember(Self::recent(data), &self.path)
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        replace_file(&data.join("recent.txt"), list.join("\n").as_bytes())?;
        self.dirty_since = None;
        Ok(())
    }

    /// Saves a moment after the last change, so a crash loses at most that moment.
    pub fn autosave(&mut self, data: &Path) -> Result<()> {
        if self.dirty_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(1)) {
            let result = self.save_now(data);
            if result.is_err() {
                self.dirty_since = Some(Instant::now()); // try again, not on every frame
            }
            return result;
        }
        Ok(())
    }

    pub fn pending_save(&self) -> bool {
        self.dirty_since.is_some()
    }

    /// Where the named versions of this project are kept: a folder beside the project file.
    fn versions_dir(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".versions");
        name.into()
    }

    /// Writes the project as it is now under `name`, apart from the project file and from the undo history.
    pub fn save_version(&self, name: &str) -> Result<PathBuf> {
        let dir = self.versions_dir();
        std::fs::create_dir_all(&dir)?;
        // Seconds first, so the names sort by time; a counter keeps two saves in one second apart.
        let seconds = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
        let clean: String = name
            .chars()
            .filter(|c| !r#"/\:*?"<>|"#.contains(*c) && !c.is_control())
            .collect();
        let clean = clean.trim();
        let stem = if clean.is_empty() {
            seconds.to_string()
        } else {
            format!("{seconds}-{clean}")
        };
        let mut path = dir.join(format!("{stem}.json"));
        for n in 2.. {
            if !path.exists() {
                break;
            }
            path = dir.join(format!("{stem}-{n}.json"));
        }
        save(&self.root(), &path)?;
        Ok(path)
    }

    /// The saved versions, newest first.
    pub fn versions(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(self.versions_dir())
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        found.sort();
        found.reverse();
        found
    }

    /// Makes a saved version the project. It is one undo step, so the work before it is not lost.
    pub fn restore_version(&mut self, path: &Path) -> Result<()> {
        let version = load(path)?;
        while self.close_sequence() {}
        self.edit(|p| *p = version);
        Ok(())
    }

    /// Keeps a time inside the timeline.
    pub fn clamp(&self, t: Time) -> Time {
        t.clamp(0, self.project.duration())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("one-editor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn saved_projects_are_listed_newest_first_once_each_and_only_so_many() {
        let dir = data("recent");
        assert!(Editor::recent(&dir).is_empty());
        let mut e = Editor::new(Project::default(), dir.join("a.one.json"));
        e.save_now(&dir).unwrap();
        e.path = dir.join("b.one.json");
        e.save_now(&dir).unwrap();
        e.path = dir.join("a.one.json");
        e.save_now(&dir).unwrap();
        assert_eq!(Editor::recent(&dir), [dir.join("a.one.json"), dir.join("b.one.json")]);
        let many: Vec<PathBuf> = (0..20).map(|i| PathBuf::from(format!("{i}.json"))).collect();
        assert_eq!(Editor::remember(many, Path::new("x.json")).len(), RECENT);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_write_that_fails_leaves_the_list_of_projects_as_it_was() {
        let dir = data("atomic");
        let mut e = Editor::new(Project::default(), dir.join("a.one.json"));
        e.save_now(&dir).unwrap();
        // A folder in the way of the temporary file makes the write fail.
        std::fs::create_dir(dir.join("last.txt.part")).unwrap();
        e.path = dir.join("b.one.json");
        assert!(e.save_now(&dir).is_err());
        let last = std::fs::read_to_string(dir.join("last.txt")).unwrap();
        assert_eq!(PathBuf::from(last), dir.join("a.one.json"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn work_survives_a_restart() {
        let dir = data("restart");
        let (mut e, error) = Editor::restore(&dir);
        assert!(error.is_none());
        e.edit(|p| {
            let id = p.add_media("a.mp4".into(), one_core::SECOND, None, 1);
            p.append(id);
        });
        e.save_now(&dir).unwrap();
        let (again, _) = Editor::restore(&dir);
        assert_eq!(again.project, e.project);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_project_is_never_overwritten() {
        let dir = data("damaged");
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("project.one.json");
        std::fs::write(&old, "half a fi").unwrap();
        let (mut e, error) = Editor::restore(&dir);
        assert!(error.is_some());
        assert_ne!(e.path, old);
        e.save_now(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "half a fi");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_version_comes_back_and_the_return_can_be_undone() {
        let dir = data("versions");
        let mut e = Editor::new(Project::default(), dir.join("p.one.json"));
        assert!(e.versions().is_empty());
        let id = e.project.add_media("a.mp4".into(), one_core::SECOND, None, 1);
        e.edit(|p| {
            let _ = p.append(id);
        });
        let first = e.save_version("첫/판?").unwrap();
        assert!(first.file_name().unwrap().to_string_lossy().ends_with("-첫판.json"));
        let second = e.save_version("").unwrap();
        let third = e.save_version("").unwrap();
        assert_ne!(second, third, "two saves in one second");
        e.edit(|p| p.markers.push(one_core::Marker::new(0)));
        e.restore_version(&first).unwrap();
        assert!(e.project.markers.is_empty());
        e.undo();
        assert_eq!(e.project.markers.len(), 1);
        assert_eq!(e.versions().len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sequence_is_edited_by_itself_saved_whole_and_returns_as_one_step() {
        let dir = data("sequence");
        let mut e = Editor::new(Project::default(), dir.join("p.one.json"));
        e.edit(|p| {
            let id = p.add_media("a.mp4".into(), 4 * one_core::SECOND, None, 1);
            p.append(id);
            let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
            p.nest(&clips);
        });
        let media = e.project.clips().next().unwrap().media;
        let before = e.project.clone();
        // Looking inside and leaving changes nothing.
        assert!(e.open_sequence(media) && e.nested() && !e.can_undo());
        assert!(e.close_sequence() && !e.nested());
        assert_eq!(e.project, before);
        e.undo();
        assert_eq!(e.project.clips().count(), 0, "the step before is the nesting");
        e.redo();

        e.open_sequence(media);
        e.edit(|p| p.markers.push(one_core::Marker::new(0)));
        e.save_now(&dir).unwrap();
        let saved = one_core::load(&e.path).unwrap();
        assert_eq!(saved.sequence(media).unwrap().markers.len(), 1);
        assert!(saved.markers.is_empty());
        e.close_sequence();
        assert_eq!(e.project, saved);
        e.undo();
        assert!(e.project.sequence(media).unwrap().markers.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut e = Editor::new(Project::default(), "unused".into());
        e.edit(|p| {
            let id = p.add_media("a.mp4".into(), one_core::SECOND, None, 1);
            p.append(id);
        });
        let group = e.project.clips().next().unwrap().group;
        for d in 1..=5 {
            e.gesture(|p| {
                p.move_group(group, d * one_core::SECOND);
            });
        }
        e.finish_gesture();
        assert_eq!(e.project.clips().next().unwrap().start, 5 * one_core::SECOND);
        e.undo();
        assert_eq!(e.project.clips().next().unwrap().start, 0);
    }
}
