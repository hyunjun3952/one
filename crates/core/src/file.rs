use crate::Project;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct File<P> {
    version: u32,
    project: P,
}

/// Writes a temporary file first, so a crash leaves either the old project or the new one.
pub fn save(project: &Project, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = fs::File::create(&tmp).with_context(|| format!("create {tmp:?}"))?;
    f.write_all(&serde_json::to_vec_pretty(&File {
        version: VERSION,
        project,
    })?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Project> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let file: File<serde_json::Value> = serde_json::from_slice(&bytes).context("not a one project file")?;
    ensure!(
        file.version == VERSION,
        "project version {} is not supported",
        file.version
    );
    let p: Project = serde_json::from_value(file.project).context("damaged project file")?;
    check(&p)?;
    Ok(p)
}

/// The file is outside input: reject anything that breaks what the edits rely on.
fn check(p: &Project) -> Result<()> {
    const LIMIT: i64 = i64::MAX / 8;
    ensure!(p.rate.num > 0 && p.rate.den > 0, "bad frame rate");
    ensure!(p.rate.num / p.rate.den.max(1) <= 1000, "bad frame rate");
    ensure!(
        (2..=16384).contains(&p.size.0) && (2..=16384).contains(&p.size.1),
        "bad frame size"
    );
    let mut ids = std::collections::HashSet::new();
    for m in &p.media {
        ensure!(
            ids.insert(m.id) && m.id < p.next_id && (0..LIMIT).contains(&m.duration),
            "bad media entry"
        );
    }
    for track in &p.tracks {
        let mut end = 0;
        for c in &track.clips {
            ensure!(ids.insert(c.id) && c.id < p.next_id, "duplicate clip id");
            ensure!(p.media(c.media).is_some(), "clip without media");
            ensure!(
                c.start >= end && (1..LIMIT).contains(&c.duration) && c.start < LIMIT,
                "overlapping clips"
            );
            ensure!((0..LIMIT).contains(&c.source_in) && c.volume.is_finite(), "bad clip");
            end = c.end();
        }
    }
    Ok(())
}

/// Undo by snapshot: a project is a few kilobytes of clips, so copies are cheap.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

impl History {
    /// Call with the state before a change.
    pub fn record(&mut self, before: Project) {
        self.undo.push(before);
        if self.undo.len() > 500 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self, current: &mut Project) -> bool {
        let Some(previous) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(current, previous));
        true
    }

    pub fn redo(&mut self, current: &mut Project) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(current, next));
        true
    }
}
