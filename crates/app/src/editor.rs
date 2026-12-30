//! The open project, its undo history and where it is kept on disk.
use crate::network::Network;
use anyhow::Result;
use eframe::egui;
use one_core::{Clip, ClipEdits, Edge, History, Project, Time, load, save, write_whole};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How many projects the file menu remembers.
const RECENT: usize = 8;

struct Parent {
    project: Project,
    history: History,
    /// The sequence that was opened.
    media: u32,
}

/// `parent` with what was done inside its sequence, if anything was.
fn put_back(parent: &mut Project, media: u32, inner: Project) {
    parent.keep_ids(&inner);
    let Some(was) = parent.open_sequence(media).filter(|was| *was != inner) else {
        return;
    };
    let files = inner.media.iter().filter(|m| m.generated.is_none());
    let changed: Vec<_> = files.filter(|m| was.media(m.id) != Some(*m)).cloned().collect();
    parent.set_sequence(media, inner);
    for new in changed {
        let Some(old) = was.media(new.id) else {
            // Imported inside. A file the list already has is not listed twice.
            if parent.media.iter().all(|m| m.id != new.id && m.path != new.path) {
                parent.media.push(new);
            }
            continue;
        };
        if old.path != new.path {
            // Cannot be refused: `App::relink` checked the file against every clip of the project.
            let _ = parent.relink(
                new.id,
                new.path.clone(),
                new.duration,
                new.video.clone(),
                new.audio_streams,
            );
        }
        if let Some(m) = parent.media_mut(new.id) {
            if old.bin != new.bin {
                m.bin = new.bin;
            }
            if old.tags != new.tags {
                m.tags = new.tags;
            }
            if old.matte != new.matte {
                m.matte = new.matte;
            }
        }
    }
}

pub struct Editor {
    /// Private like the two after it: changed outside, it would miss the undo history and the autosave.
    project: Project,
    /// Shared with the playback threads, replaced after every change.
    snapshot: Arc<Project>,
    revision: u64,
    history: History,
    /// The projects around the sequence being edited, outermost first.
    parents: Vec<Parent>,
    /// The control that holds a drag that is still going on, and the state from before it.
    gesture: Option<(egui::Id, Project)>,
    pub path: PathBuf,
    /// When the project last changed, and when it first changed after the last save.
    dirty_since: Option<Instant>,
    dirty_first: Option<Instant>,
    /// The last save did not work: what is on disk is older than what is on the screen.
    save_failed: bool,
    /// A drag was given up with Escape and the button is still down: what it goes on saying is not taken.
    pub given_up: bool,
    /// The last change dropped keyframes that held the picture still, until the app has said so.
    pub steadied_away: bool,
}

/// How many clips hold their picture still. Those keyframes are dropped whole, and the user's own on the
/// same clip go with them, so a drop is worth telling about wherever it comes from.
fn steadied(p: &Project) -> usize {
    p.clips().filter(|c| c.stabilized).count()
}

/// Whether what is on the screen is in the project file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    /// Changed a moment ago; the autosave is about to write it.
    Pending,
    Failed,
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
            dirty_first: None,
            save_failed: false,
            given_up: false,
            steadied_away: false,
        }
    }

    /// A project that was read from `path`.
    pub fn opened(mut project: Project, path: PathBuf) -> Self {
        if let Some(dir) = path.parent() {
            one_core::beside(&mut project, dir);
        }
        Self::new(project, path)
    }

    /// Opens the project used last. A file that cannot be read is left untouched and a new one is used, with the
    /// reason. So is one that names servers not in `network`, and its path is returned: the user is asked first.
    pub fn restore(data: &Path, network: &Network) -> (Self, Option<String>, Option<PathBuf>) {
        let fallback = data.join("project.one.json");
        let fresh = || {
            let seconds = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
            data.join(format!("project-{seconds}.one.json"))
        };
        let last = match std::fs::read_to_string(data.join("last.txt")) {
            Ok(last) => PathBuf::from(last),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fallback.clone(),
            Err(e) => {
                let message = format!(
                    "마지막 프로젝트를 확인하지 못해 새 프로젝트를 만듭니다. 파일 > 최근 프로젝트에서 여세요: {e}"
                );
                return (Self::new(Project::default(), fresh()), Some(message), None);
            }
        };
        if !last.exists() && last == fallback {
            return (Self::new(Project::default(), last), None, None);
        }
        match load(&last) {
            Ok(p) if network.strange(&crate::network::paths(&p), &last).is_empty() => {
                (Self::opened(p, last), None, None)
            }
            // Missing as well as damaged: a drive that comes back must not find a new project over the old.
            read => {
                let message = read.err().map(|e| {
                    format!(
                        "{} 파일을 열지 못해 그대로 두고 새 프로젝트를 만듭니다: {e:#}",
                        last.display()
                    )
                });
                let held = message.is_none().then_some(last);
                (Self::new(Project::default(), fresh()), message, held)
            }
        }
    }

    /// To read. `edit` and the gestures change it.
    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn snapshot(&self) -> &Arc<Project> {
        &self.snapshot
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn nested(&self) -> bool {
        !self.parents.is_empty()
    }

    /// The sequences that are open around the one being edited, outermost first. A result worked out for
    /// one project does not belong in another, so a background job notes this and waits for it to come back.
    pub fn open_chain(&self) -> Vec<u32> {
        self.parents.iter().map(|p| p.media).collect()
    }

    /// Whether every sequence of `chain` is still there, so that it can be opened again. Background work
    /// that holds its result for a sequence that was deleted would wait for ever.
    pub fn has_chain(&self, chain: &[u32]) -> bool {
        let ids = self.media_ids();
        chain.iter().all(|id| ids.contains(id))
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

    /// Every media id of the whole project: in the sequence being edited, the ones around it and the sequences
    /// inside them. A sequence uses the ids of the project it came from, and one counter serves them all.
    pub fn media_ids(&self) -> std::collections::HashSet<u32> {
        fn add(p: &Project, ids: &mut std::collections::HashSet<u32>) {
            for m in &p.media {
                ids.insert(m.id);
                if let Some(one_core::Generated::Sequence(inner)) = &m.generated {
                    add(inner, ids);
                }
            }
        }
        let mut ids = std::collections::HashSet::new();
        for p in std::iter::once(&self.project).chain(self.parents.iter().map(|p| &p.project)) {
            add(p, &mut ids);
        }
        ids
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
        // Outside `edit`: ids used up inside are no change of their own, and no undo step.
        self.project.keep_ids(&inner);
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
        let now = Instant::now();
        self.dirty_since = Some(now);
        self.dirty_first.get_or_insert(now);
    }

    /// One undo step.
    pub fn edit(&mut self, change: impl FnOnce(&mut Project)) {
        self.finish_gesture();
        let before = self.project.clone();
        change(&mut self.project);
        if self.project != before {
            self.steadied_away |= steadied(&self.project) < steadied(&before);
            self.history.record(before);
            self.changed();
        }
    }

    /// `owner` took hold: the frames of its drag are all computed from the state now. What another control
    /// still had open is its own undo step, so the two do not share one starting point.
    pub fn start_gesture(&mut self, owner: egui::Id) {
        self.finish_gesture();
        self.given_up = false;
        self.gesture = Some((owner, self.project.clone()));
    }

    /// A drag in progress: `change` is applied to the state from before the drag, every frame.
    pub fn gesture(&mut self, owner: egui::Id, change: impl FnOnce(&mut Project)) {
        if self.given_up {
            return;
        }
        if self.gesture.as_ref().is_none_or(|(held, _)| *held != owner) {
            self.start_gesture(owner);
        }
        let Some((_, before)) = &self.gesture else { return };
        let mut next = before.clone();
        change(&mut next);
        if next != self.project {
            self.steadied_away |= steadied(&next) < steadied(&self.project);
            self.project = next;
            self.changed();
        }
    }

    /// Like `gesture` for a drag that changes single clips: `plan` reads the state from before the drag, and only
    /// what it returns is written, so a frame does not copy every clip of a track.
    ///
    /// Nothing happens without a gesture of `owner`'s: an edit in between (a background job that landed, a
    /// shortcut) ended it, and the drag measures from where it started, so a new starting point here would
    /// apply the whole distance a second time.
    pub fn drag_clips(&mut self, owner: egui::Id, plan: impl FnOnce(&Project) -> ClipEdits) {
        let Some((held, before)) = &self.gesture else { return };
        if *held != owner {
            return;
        }
        let edits = plan(before);
        let same = |(track, i, c): &(usize, usize, Clip)| self.project.tracks[*track].clips.get(*i) == Some(c);
        if edits.iter().all(same) {
            return;
        }
        // A slip drops the keys that held the picture still, so it is told about here too.
        self.steadied_away |= edits.iter().any(|(track, i, c)| {
            !c.stabilized
                && self.project.tracks[*track]
                    .clips
                    .get(*i)
                    .is_some_and(|old| old.id == c.id && old.stabilized)
        });
        // Release our snapshot's tracks before writing. Active readers still get copy-on-write.
        if let Some(snapshot) = Arc::get_mut(&mut self.snapshot) {
            snapshot.tracks.clear();
        }
        if self.project.place(edits) {
            self.changed();
        } else {
            self.snapshot = Arc::new(self.project.clone());
        }
    }

    pub fn drag_trim(&mut self, owner: egui::Id, clip: u32, edge: Edge, t: Time, near: Time, head: Time) {
        self.drag_clips(owner, |before| {
            let group: Vec<u32> = before.clip(clip).map(|c| c.group).into_iter().collect();
            before.trimmed(clip, edge, before.snap(t, near, &group, &[head]))
        });
    }

    pub fn dragging(&self) -> bool {
        self.gesture.is_some()
    }

    /// The drag ended: the whole of it is one undo step.
    pub fn finish_gesture(&mut self) {
        if let Some((_, before)) = self.gesture.take()
            && before != self.project
        {
            self.history.record(before);
        }
    }

    /// Escape: the drag is given up and nothing of it is kept.
    pub fn cancel_gesture(&mut self) {
        self.given_up = true;
        if let Some((_, before)) = self.gesture.take()
            && before != self.project
        {
            self.project = before;
            self.changed();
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
        write_whole(&data.join("last.txt"), self.path.to_string_lossy().as_bytes())?;
        let list: Vec<String> = Self::remember(Self::recent(data), &self.path)
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        write_whole(&data.join("recent.txt"), list.join("\n"))?;
        (self.dirty_since, self.dirty_first) = (None, None);
        self.save_failed = false;
        Ok(())
    }

    /// Saves a moment after the last change, so a crash loses at most that moment. Changes that keep coming
    /// never leave that moment, so ten seconds of them are written too.
    pub fn autosave(&mut self, data: &Path) -> Result<()> {
        let idle = self.dirty_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(1));
        let waited = self.dirty_first.is_some_and(|t| t.elapsed() >= Duration::from_secs(10));
        if idle || waited {
            let result = self.save_now(data);
            if result.is_err() {
                // Try again in a second, not on every frame.
                let now = Instant::now();
                (self.dirty_since, self.dirty_first) = (Some(now), Some(now));
                self.save_failed = true;
            }
            return result;
        }
        Ok(())
    }

    /// What is on the screen did not get to the disk: shown as failed, and tried again.
    pub fn unsaved(&mut self) {
        let now = Instant::now();
        (self.dirty_since, self.dirty_first) = (Some(now), Some(now));
        self.save_failed = true;
    }

    pub fn save_state(&self) -> SaveState {
        if self.save_failed {
            SaveState::Failed
        } else if self.dirty_since.is_some() {
            SaveState::Pending
        } else {
            SaveState::Saved
        }
    }

    pub fn pending_save(&self) -> bool {
        self.dirty_since.is_some()
    }

    /// Where the named versions of this project are kept: a folder beside the project file.
    fn versions_dir(&self) -> PathBuf {
        Self::versions_of(&self.path)
    }

    fn versions_of(project: &Path) -> PathBuf {
        let mut name = project.as_os_str().to_owned();
        name.push(".versions");
        name.into()
    }

    /// Gives this project the versions of the one it was saved from, which keeps them too.
    pub fn copy_versions(&self, from: &Path) -> std::io::Result<()> {
        let (from, to) = (Self::versions_of(from), self.versions_dir());
        if from == to || !from.is_dir() {
            return Ok(());
        }
        std::fs::create_dir_all(&to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if !target.exists() {
                std::fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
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
    pub fn restore_version(&mut self, mut version: Project) {
        // The versions have a folder of their own, and the media lie beside the project.
        if let Some(dir) = self.path.parent() {
            one_core::beside(&mut version, dir);
        }
        while self.close_sequence() {}
        version.keep_ids(&self.project);
        self.edit(|p| *p = version);
    }

    /// Keeps a time inside the timeline.
    pub fn clamp(&self, t: Time) -> Time {
        t.clamp(0, self.project.duration())
    }
}

#[cfg(test)]
#[path = "tests/editor.rs"]
mod tests;
