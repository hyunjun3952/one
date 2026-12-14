use crate::effects::clamp_speed;
use crate::subtitle::CUE_LIMIT;
use crate::{Generated, Project};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

/// 2 added transforms, markers and folders, 3 subtitles and track settings, 4 speed, transitions, keyframes
/// and looks, 5 ramps, entrances, blend modes, keying, masks, wheels, curves, titles, adjustment layers and nested
/// sequences, 7 track locks, heard word times and multicam angles, 8 the look of each multicam camera. Older files open unchanged; an older build refuses a newer file instead of dropping what it does not know.
const VERSION: u32 = 8;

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
        (1..=VERSION).contains(&file.version),
        "project version {} is not supported",
        file.version
    );
    let mut p: Project = serde_json::from_value(file.project).context("damaged project file")?;
    if file.version == 1 {
        repair_overlaps(&mut p);
    }
    check(&p)?;
    Ok(p)
}

/// 0.1.0 could append a clip a fraction of a frame early. Ends the clip before it there.
fn repair_overlaps(p: &mut Project) {
    if p.rate.num == 0 || p.rate.den == 0 {
        return;
    }
    let frame = p.rate.frame_time(1);
    for track in &mut p.tracks {
        for i in 1..track.clips.len() {
            let next = track.clips[i].start;
            let c = &mut track.clips[i - 1];
            let over = c.start.saturating_add(c.duration).saturating_sub(next);
            if over > 0 && over < frame && over < c.duration {
                c.duration -= over;
                c.fade_in = c.fade_in.min(c.duration);
                c.fade_out = c.fade_out.min(c.duration);
            }
        }
    }
}

/// The file is outside input: reject anything that breaks what the edits rely on.
fn check(p: &Project) -> Result<()> {
    const LIMIT: i64 = i64::MAX / 8;
    // 1 to 1000 fps, both parts small enough for FFmpeg's i32 fractions.
    let (num, den) = (p.rate.num, p.rate.den);
    ensure!(
        den > 0 && num >= den && num / den <= 1000 && num <= i32::MAX as u32,
        "bad frame rate"
    );
    ensure!(p.next_id < u32::MAX / 2, "bad id counter");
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
        ensure!(
            m.video
                .as_ref()
                .is_none_or(|v| v.rate.den > 0 && v.rate.num >= v.rate.den && v.width > 0 && v.height > 0),
            "bad video"
        );
        match &m.generated {
            Some(Generated::Sequence(inner)) => check(inner)?,
            Some(Generated::Title(t)) => ensure!(t.text.len() <= 10_000 && t.style == t.style.clamped(), "bad title"),
            Some(Generated::Adjustment) | None => {}
        }
    }
    let leads = p.multicams.iter().flatten().map(|a| a.lead);
    ensure!(leads.into_iter().all(|l| (-LIMIT..LIMIT).contains(&l)), "bad multicam");
    let mut styles = p.multicams.iter().flatten().filter_map(|a| a.style.as_deref());
    ensure!(
        styles.all(|s| s.look == s.look.clone().clamped() && s.transform == s.transform.clamped()),
        "bad multicam"
    );
    let mut end = 0;
    for c in &p.subtitles {
        ensure!(
            c.start >= end && (1..CUE_LIMIT).contains(&c.duration) && c.start < CUE_LIMIT,
            "bad subtitles"
        );
        end = c.end();
    }
    ensure!(p.style == p.style.clamped(), "bad subtitle style");
    for track in &p.tracks {
        ensure!(track.mix == track.mix.clamped(), "bad track settings");
        let mut end = 0;
        for c in &track.clips {
            ensure!(ids.insert(c.id) && c.id < p.next_id, "duplicate clip id");
            ensure!(p.media(c.media).is_some(), "clip without media");
            ensure!(c.group < p.next_id, "bad clip group");
            ensure!(
                c.start >= end && (1..LIMIT).contains(&c.duration) && c.start < LIMIT,
                "overlapping clips"
            );
            ensure!(
                (0..LIMIT).contains(&c.source_in) && c.source_in.saturating_add(c.source_len()) < LIMIT,
                "bad clip"
            );
            ensure!(c.volume.is_finite(), "bad clip");
            ensure!(
                (0..LIMIT).contains(&c.fade_in) && (0..LIMIT).contains(&c.fade_out),
                "bad fade"
            );
            ensure!(c.transform == c.transform.clamped(), "bad clip transform");
            ensure!(c.speed == clamp_speed(c.speed), "bad clip speed");
            ensure!(
                c.ramp.is_none_or(|end| c.speed > 0 && (10..=800).contains(&end)),
                "bad speed ramp"
            );
            ensure!(
                c.transition.is_none_or(|t| (1..LIMIT).contains(&t.duration)),
                "bad transition"
            );
            ensure!(
                c.keys
                    .iter()
                    .all(|k| (-LIMIT..LIMIT).contains(&k.at) && k.transform == k.transform.clamped())
                    && c.keys.is_sorted_by(|a, b| a.at < b.at),
                "bad keyframes"
            );
            ensure!(c.look == c.look.clone().clamped(), "bad clip look");
            end = c.end();
        }
    }
    ensure!(
        p.markers.is_sorted_by_key(|m| m.at) && p.markers.iter().all(|m| (0..LIMIT).contains(&m.at)),
        "bad markers"
    );
    Ok(())
}

const UNDO_STEPS: usize = 500;
/// What is kept over all steps, counted in units of a clip, about 100 MB: a long video is some thousands of
/// them a copy.
const UNDO_ITEMS: usize = 200_000;

fn items(p: &Project) -> usize {
    let clips: usize = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| 1 + c.keys.len() / 8)
        .sum();
    let media: usize = p
        .media
        .iter()
        .map(|m| {
            1 + match &m.generated {
                Some(Generated::Sequence(inner)) => items(inner),
                Some(Generated::Title(t)) => t.text.len() / 500,
                Some(Generated::Adjustment) | None => 0,
            }
        })
        .sum();
    1 + clips + media + p.subtitles.len() + p.markers.len()
}

/// Undo by snapshot, the oldest forgotten when the copies get too many or too large.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

impl History {
    /// Call with the state before a change.
    pub fn record(&mut self, before: Project) {
        self.undo.push(before);
        let mut kept: usize = self.undo.iter().map(items).sum();
        // The last step stays, however large.
        while self.undo.len() > 1 && (self.undo.len() > UNDO_STEPS || kept > UNDO_ITEMS) {
            kept -= items(&self.undo.remove(0));
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(history: &mut History, p: &mut Project) -> usize {
        std::iter::from_fn(|| history.undo(p).then_some(())).count()
    }

    #[test]
    fn a_long_video_keeps_fewer_undo_steps_and_a_short_one_keeps_them_all() {
        let mut small = Project::default();
        let id = small.add_media("a".into(), crate::SECOND, None, 1);
        small.append(id);
        let mut large = small.clone();
        large.subtitles = vec![
            crate::Cue {
                start: 0,
                duration: 1,
                text: String::new(),
                words: Vec::new(),
            };
            2000
        ];
        // Media, keyframes and title words take memory too.
        let mut heavy = small.clone();
        heavy.media = vec![heavy.media[0].clone(); 2000];
        let mut keyed = small.clone();
        let key = crate::Keyframe {
            at: 0,
            transform: Default::default(),
            ease: Default::default(),
        };
        keyed
            .tracks
            .iter_mut()
            .flat_map(|t| &mut t.clips)
            .for_each(|c| c.keys = vec![key; 16_000]);
        let mut wordy = small.clone();
        let text = "a".repeat(500 * 2000);
        wordy.add_title(
            crate::SECOND,
            crate::SECOND,
            crate::Title {
                text,
                ..Default::default()
            },
        );
        for (mut p, want) in [(small, 500), (large, 99), (heavy, 99), (keyed, 99), (wordy, 99)] {
            let mut history = History::default();
            for _ in 0..600 {
                history.record(p.clone());
            }
            assert_eq!(steps(&mut history, &mut p), want);
        }
    }
}

#[cfg(test)]
mod check_tests {
    use super::*;
    use crate::{SECOND, Time, VideoInfo};

    #[test]
    fn a_file_with_impossible_video_or_fades_is_refused() {
        let mut p = Project::default();
        let rate = crate::Rate { num: 30, den: 1 };
        let video = Some(VideoInfo {
            width: 64,
            height: 48,
            rate,
        });
        let id = p.add_media("a.mp4".into(), SECOND, video, 0);
        p.append(id);
        assert!(check(&p).is_ok());
        let broken: [fn(&mut Project); 3] = [
            |p| p.media[0].video.as_mut().unwrap().rate.den = 0,
            |p| p.tracks[0].clips[0].fade_in = Time::MIN,
            |p| p.tracks[0].clips[0].fade_out = Time::MAX,
        ];
        for (i, broken) in broken.into_iter().enumerate() {
            let mut bad = p.clone();
            broken(&mut bad);
            assert!(check(&bad).is_err(), "{i}");
        }
    }
}
