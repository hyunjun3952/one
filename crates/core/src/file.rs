use crate::compound::{FILE_CLIPS, FILE_DEPTH, TITLE_LENGTH};
use crate::effects::{FINE, PERCENT};
use crate::keyframe::sound;
use crate::subtitle::CUE_LIMIT;
use crate::{Cue, Generated, Look, MAX_CLIP_VOLUME, Project, Shared, TrackKind};
use anyhow::{Context, Result, ensure};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::{fs, io::BufReader, path::Path};

/// 2 added transforms, markers and folders, 3 subtitles and track settings, 4 speed, transitions, keyframes
/// and looks, 5 ramps, entrances, blend modes, keying, masks, wheels, curves, titles, adjustment layers and nested
/// sequences, 7 track locks, heard word times and multicam angles, 8 the look of each multicam camera, 9 media tags,
/// 10 transitions of sounds and kept pitch, 11 speeds finer than whole percents, 12 directions of wipes, more
/// transitions, strengths of the sound effects and styles of single subtitles, 13 opacity and keyframes of volume,
/// opacity and colour.
/// Older files still open; an older build refuses a newer file instead of dropping what it does not know.
const VERSION: u32 = 13;

/// The sides a canvas may have.
pub(crate) const SIDES: std::ops::RangeInclusive<u32> = 2..=16384;

#[derive(Serialize, Deserialize)]
struct File<P> {
    version: u32,
    project: P,
}

/// Whether the clips in all its sequences are few enough to work with.
fn unfolds(p: &Project) -> bool {
    [TrackKind::Video, TrackKind::Audio]
        .iter()
        .all(|&kind| p.unfolded(kind) <= FILE_CLIPS)
}

/// Writes a temporary file first, so a crash leaves either the old project or the new one.
pub fn save(project: &Project, path: &Path) -> Result<()> {
    ensure!(
        project.depth() <= FILE_DEPTH,
        "중첩이 너무 깊어 저장할 수 없으니 중첩을 풀고 다시 시도하세요"
    );
    ensure!(
        unfolds(project),
        "중첩 안의 클립이 너무 많아 저장할 수 없으니 중첩을 풀고 다시 시도하세요"
    );
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec_pretty(&File {
        version: VERSION,
        project,
    })?;
    crate::write_whole(path, bytes).with_context(|| path.display().to_string())
}

/// Asks the disk about no file that the project names: see [`beside`].
pub fn load(path: &Path) -> Result<Project> {
    let bytes = fs::read(path).with_context(|| path.display().to_string())?;
    // The version alone first: only an older file is worth reading into a tree to change it.
    let file: File<IgnoredAny> = serde_json::from_slice(&bytes).context("one 프로젝트 파일이 아닙니다")?;
    ensure!(
        (1..=VERSION).contains(&file.version),
        "버전 {} 프로젝트를 열려면 앱을 업데이트하세요",
        file.version
    );
    let read = if file.version < 12 {
        serde_json::from_slice::<File<Value>>(&bytes).and_then(|mut old| {
            if file.version < 11 {
                refine_speeds(&mut old.project);
            }
            give_strengths(&mut old.project);
            serde_json::from_value(old.project)
        })
    } else {
        serde_json::from_slice::<File<Project>>(&bytes).map(|f| f.project)
    };
    let mut p = read.context("손상된 프로젝트 파일")?;
    if file.version == 1 {
        repair_overlaps(&mut p);
    }
    check(&p).context("손상된 프로젝트 파일")?;
    ensure!(unfolds(&p), "중첩 안의 클립이 너무 많은 프로젝트입니다");
    tidy(&mut p);
    Ok(p)
}

/// Whether `path` holds a project file, whether or not [`load`] would take it: a newer version and a damaged
/// one are projects too, and writing anything else over one would lose it.
pub fn is_project(path: &Path) -> bool {
    #[derive(Deserialize)]
    struct Shape {
        #[serde(rename = "version")]
        _version: IgnoredAny,
        #[serde(rename = "project")]
        _project: IgnoredAny,
    }
    // Not read whole: the file asked about may be a film.
    fs::File::open(path).is_ok_and(|file| serde_json::from_reader::<_, Shape>(BufReader::new(file)).is_ok())
}

/// A file the project reads that is gone, but whose name sits beside the project file, is that one: a bundle
/// holds the paths of the folder it was made in, and the folder is often copied somewhere else.
pub fn beside(p: &mut Project, dir: &Path) {
    p.map_files(&mut |from| {
        let moved = crate::plain_name(from).map(|name| dir.join(name));
        match moved {
            Some(moved) if !from.is_file() && moved.is_file() => moved,
            _ => from.to_owned(),
        }
    });
}

fn list<'a>(v: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    v.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten()
}

/// Before version 12 the sound effects were on or off, and a wipe only went to the right.
fn give_strengths(project: &mut Value) {
    for track in list(project, "tracks") {
        for key in ["compress", "denoise", "duck"] {
            if let Some(effect) = track.get_mut("mix").and_then(|mix| mix.get_mut(key))
                && let Some(on) = effect.as_bool()
            {
                *effect = f32::from(on).into();
            }
        }
        for clip in list(track, "clips") {
            if let Some(kind) = clip.pointer_mut("/transition/kind")
                && kind == "Wipe"
            {
                *kind = serde_json::json!({ "Wipe": "Right" });
            }
        }
    }
    for media in list(project, "media") {
        if let Some(inner) = media.pointer_mut("/generated/Sequence") {
            give_strengths(inner);
        }
    }
}

/// Before version 11 speeds were whole percents.
fn refine_speeds(project: &mut Value) {
    for track in list(project, "tracks") {
        for clip in list(track, "clips") {
            for key in ["speed", "ramp"] {
                if let Some(speed) = clip.get_mut(key)
                    && let Some(percent) = speed.as_i64()
                {
                    *speed = percent.saturating_mul(PERCENT.into()).into();
                }
            }
        }
    }
    for media in list(project, "media") {
        if let Some(inner) = media.pointer_mut("/generated/Sequence") {
            refine_speeds(inner);
        }
    }
}

/// Older builds kept titles and sequences whose clips were deleted.
fn tidy(p: &mut Project) {
    p.drop_unused();
    for m in &mut p.media {
        if let Some(Generated::Sequence(inner)) = &mut m.generated {
            tidy(inner);
        }
    }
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
    const LIMIT: i64 = crate::TIMELINE_LIMIT;
    // 1 to 1000 fps, both parts small enough for FFmpeg's i32 fractions.
    let rate = |r: crate::Rate| r.den > 0 && r.num >= r.den && r.num / r.den <= 1000 && r.num <= i32::MAX as u32;
    ensure!(rate(p.rate), "잘못된 프레임 속도");
    ensure!(p.next_id < u32::MAX / 2, "잘못된 번호");
    ensure!(
        SIDES.contains(&p.size.0) && SIDES.contains(&p.size.1),
        "잘못된 화면 크기"
    );
    let mut ids = std::collections::HashSet::new();
    for m in &p.media {
        ensure!(
            ids.insert(m.id)
                && m.id < p.next_id
                && (0..LIMIT).contains(&m.duration)
                // FFmpeg finds no more in a file.
                && m.audio_streams <= 1000,
            "잘못된 미디어"
        );
        ensure!(
            m.video
                .as_ref()
                // The first film gives the project its rate.
                .is_none_or(|v| rate(v.rate) && v.width > 0 && v.height > 0),
            "잘못된 영상 정보"
        );
        match &m.generated {
            Some(Generated::Sequence(inner)) => check(inner)?,
            Some(Generated::Title(t)) => ensure!(
                t.text.len() <= TITLE_LENGTH && t.style == t.style.clamped(),
                "잘못된 제목"
            ),
            Some(Generated::Adjustment) | None => {}
        }
    }
    let leads = p.multicams.iter().flatten().map(|a| a.lead);
    ensure!(leads.into_iter().all(|l| (-LIMIT..LIMIT).contains(&l)), "잘못된 멀티캠");
    let mut styles = p.multicams.iter().flatten().filter_map(|a| a.style.as_deref());
    ensure!(
        styles.all(|s| *s.look == Look::clone(&s.look).clamped() && s.transform == s.transform.clamped()),
        "잘못된 멀티캠"
    );
    let mut end = 0;
    for c in &p.subtitles {
        ensure!(
            c.start >= end
                && (1..CUE_LIMIT).contains(&c.duration)
                && c.start < CUE_LIMIT
                && c.words.iter().all(|w| (-CUE_LIMIT..CUE_LIMIT).contains(w)),
            "잘못된 자막"
        );
        ensure!(
            crate::usual(&c.style) || c.styled(&p.style) == c.styled(&p.style).clamped(),
            "잘못된 자막 모양"
        );
        end = c.end();
    }
    ensure!(p.style == p.style.clamped(), "잘못된 자막 모양");
    for track in &p.tracks {
        ensure!(track.mix == track.mix.clamped(), "잘못된 트랙 설정");
        let mut end = 0;
        for c in &track.clips {
            ensure!(ids.insert(c.id) && c.id < p.next_id, "중복된 클립 번호");
            ensure!(p.media(c.media).is_some(), "미디어가 없는 클립");
            ensure!(c.group < p.next_id, "잘못된 클립 묶음");
            ensure!(
                c.start >= end && (1..LIMIT).contains(&c.duration) && c.start < LIMIT,
                "겹치거나 범위를 벗어난 클립"
            );
            // Before the source length, which is worked out from them.
            ensure!(
                c.speed == 0 || FINE.contains(&c.speed.saturating_abs()),
                "잘못된 클립 속도"
            );
            ensure!(
                c.ramp.is_none_or(|end| c.speed > 0 && FINE.contains(&end)),
                "잘못된 속도 변화"
            );
            ensure!(
                (0..LIMIT).contains(&c.source_in) && c.source_in.saturating_add(c.source_len()) < LIMIT,
                "잘못된 클립"
            );
            ensure!((0.0..=MAX_CLIP_VOLUME).contains(&c.volume), "잘못된 클립 볼륨");
            ensure!((0.0..=1.0).contains(&c.opacity), "잘못된 불투명도");
            ensure!(
                (0..LIMIT).contains(&c.fade_in) && (0..LIMIT).contains(&c.fade_out),
                "잘못된 페이드"
            );
            ensure!(c.transform == c.transform.clamped(), "잘못된 클립 배치");
            ensure!(
                c.transition.is_none_or(|t| (1..LIMIT).contains(&t.duration)),
                "잘못된 전환 효과"
            );
            ensure!(
                sound(&c.keys, |v| *v == v.clamped())
                    && sound(&c.opacity_keys, |v| (0.0..=1.0).contains(v))
                    && sound(&c.look_keys, |v| **v == v.colour().clamped())
                    && sound(&c.volume_keys, |v| (0.0..=MAX_CLIP_VOLUME).contains(v)),
                "잘못된 키프레임"
            );
            ensure!(*c.look == Look::clone(&c.look).clamped(), "잘못된 클립 효과");
            end = c.end();
        }
    }
    ensure!(
        p.markers.is_sorted_by_key(|m| m.at) && p.markers.iter().all(|m| (0..LIMIT).contains(&m.at)),
        "잘못된 마커"
    );
    Ok(())
}

const UNDO_STEPS: usize = 500;
/// What is kept over all steps, counted in units of a clip, about 200 bytes, so 100 MB: a long video is some
/// thousands of them a copy.
const UNDO_ITEMS: usize = 500_000;

fn items(p: &Project) -> usize {
    fresh(p, None)
}

/// What `p` keeps that `by` does not hold too: the parts the two copies share (`Shared`) count once.
fn fresh(p: &Project, by: Option<&Project>) -> usize {
    let clips: usize = p
        .tracks
        .iter()
        .filter(|t| !by.is_some_and(|b| b.tracks.iter().any(|o| Shared::same(&o.clips, &t.clips))))
        .flat_map(|t| &t.clips)
        // Four keyframes of a transform are one item.
        .map(|c| 1 + c.keys_size() / 192)
        .sum();
    let media: usize = if by.is_some_and(|b| Shared::same(&b.media, &p.media)) {
        0
    } else {
        p.media
            .iter()
            .map(|m| {
                1 + match &m.generated {
                    Some(Generated::Sequence(inner)) => items(inner),
                    Some(Generated::Title(t)) => t.text.len() / 200,
                    Some(Generated::Adjustment) | None => 0,
                }
            })
            .sum()
    };
    let subtitles = if by.is_some_and(|b| Shared::same(&b.subtitles, &p.subtitles)) {
        0
    } else {
        let words = |c: &Cue| c.text.len() + size_of_val(c.words.as_slice());
        p.subtitles.iter().map(|c| 1 + words(c) / 200).sum()
    };
    let markers = if by.is_some_and(|b| Shared::same(&b.markers, &p.markers)) {
        0
    } else {
        p.markers.iter().map(|m| 1 + m.note.len() / 200).sum()
    };
    1 + clips + media + subtitles + markers
}

/// Undo by snapshot, the oldest forgotten when the copies get too many or too large. Snapshots share what one
/// step did not change, so each counts only what the next newer one does not hold: what forgetting it frees.
/// The newest, whose newer state is still being edited, counts what the one before it does not hold, about
/// what the edit after it changes. Each keeps its cost, so that recording one does not count the others again.
#[derive(Default)]
pub struct History {
    /// Oldest first, with what each counts against `UNDO_ITEMS`.
    undo: VecDeque<(Project, usize)>,
    /// What the steps in `undo` count together.
    kept: usize,
    redo: Vec<Project>,
}

impl History {
    /// Call with the state before a change.
    pub fn record(&mut self, before: Project) {
        self.push(before);
        // The last step stays, however large.
        let mut forgotten = Vec::new();
        while self.undo.len() > 1 && (self.undo.len() > UNDO_STEPS || self.kept > UNDO_ITEMS) {
            let (project, cost) = self.undo.pop_front().expect("more than one");
            self.kept -= cost;
            forgotten.push(project);
        }
        // Taking apart the clips of a long film takes a good part of a frame, and nobody waits for it.
        if !forgotten.is_empty() {
            // With no thread to be had it happens here.
            _ = std::thread::Builder::new().spawn(move || drop(forgotten));
        }
        self.redo.clear();
    }

    fn push(&mut self, project: Project) {
        let cost = fresh(&project, self.undo.back().map(|(p, _)| p));
        // The one before now has a newer one to share with.
        if let Some((previous, was)) = self.undo.back_mut() {
            let now = fresh(previous, Some(&project));
            self.kept = self.kept - *was + now;
            *was = now;
        }
        self.kept += cost;
        self.undo.push_back((project, cost));
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self, current: &mut Project) -> bool {
        let Some((mut previous, cost)) = self.undo.pop_back() else {
            return false;
        };
        self.kept -= cost;
        previous.keep_ids(current);
        self.redo.push(std::mem::replace(current, previous));
        true
    }

    pub fn redo(&mut self, current: &mut Project) -> bool {
        let Some(mut next) = self.redo.pop() else { return false };
        next.keep_ids(current);
        let now = std::mem::replace(current, next);
        self.push(now);
        true
    }
}

#[cfg(test)]
#[path = "tests/file.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/check.rs"]
mod check_tests;
