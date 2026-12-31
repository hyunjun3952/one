//! Several cameras filming one moment: lined up by sound once, then cut between with number keys.
//! The timeline holds ordinary clips of the files, so preview and export treat a multicam like any cut.
use crate::sync::offset;
use crate::{Clip, Look, Media, Project, Shared, Time, TrackKind, Transform};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One camera of a multicam: the file, and its source time at the moment all the angles share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Angle {
    pub media: u32,
    pub lead: Time,
    /// How this camera looked when a part last left it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Box<Style>>,
}

/// What belongs to a camera and not to a moment: colour, effects and framing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub look: Shared<Look>,
    pub transform: Transform,
}

/// One camera at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleView {
    pub media: u32,
    /// The time in its file, None when it was not filming then.
    pub source: Option<Time>,
    /// The timeline shows this one.
    pub shown: bool,
}

pub(crate) const WAVEFORM: &str = "파형 분석 중입니다";

/// One recording picked for a multicam: its group, and the picture and sound clips of it.
struct Recording {
    group: u32,
    picture: Option<Clip>,
    sound: Clip,
}

/// Lines the recordings up by sound with the first: an angle for each camera, and the first picture with
/// how far it has to move.
fn line_up<'a>(
    recordings: &[Recording],
    peaks: &impl Fn(u32, u32) -> Option<&'a [u8]>,
) -> Result<(Vec<Angle>, Clip, Time), &'static str> {
    let reference = &recordings[0];
    let (mut angles, mut program) = (Vec::<Angle>::new(), None);
    for r in recordings {
        let moved = if r.group == reference.group {
            0
        } else {
            offset(&reference.sound, &r.sound, peaks)
                .ok_or("소리가 닮지 않은 녹화가 있으니 같은 장면을 녹음했는지 확인하세요")?
        };
        let Some(picture) = &r.picture else { continue };
        if !angles.iter().any(|a| a.media == picture.media) {
            let lead = picture.source_in - picture.start - moved;
            angles.push(Angle {
                media: picture.media,
                lead,
                style: None,
            });
            program.get_or_insert((picture.clone(), moved));
        }
    }
    let (picture, moved) = program.expect("two cameras were found");
    Ok((angles, picture, moved))
}

impl Project {
    /// Makes the recordings of the picked clips one multicam, lined up by the sound of the first, which is
    /// the sound kept. The first recording with a picture stays as the picture, linked to that sound; the
    /// other recordings leave the timeline. Returns the picture's clip, or why it cannot be made.
    pub fn make_multicam<'a>(
        &mut self,
        picked: &[u32],
        peaks: impl Fn(u32, u32) -> Option<&'a [u8]>,
    ) -> Result<u32, &'static str> {
        let mut groups = Vec::new();
        for group in picked.iter().filter_map(|&id| Some(self.clip(id)?.group)) {
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        let recordings = groups
            .iter()
            .map(|&group| self.recording(group))
            .collect::<Result<Vec<_>, _>>()?;
        let mut cameras: Vec<u32> = recordings
            .iter()
            .filter_map(|r| Some(r.picture.as_ref()?.media))
            .collect();
        cameras.dedup();
        if cameras.len() < 2 {
            return Err("영상이 있는 녹화를 둘 이상 선택하세요");
        }
        // Only one piece of each would be used, and the others deleted.
        let mut seen = HashSet::new();
        for track in &self.tracks {
            let picture = track.kind == TrackKind::Video;
            for c in track.clips.iter().filter(|c| groups.contains(&c.group)) {
                let filmed = self.media(c.media).is_some_and(Media::is_footage);
                if filmed && !seen.insert((picture, c.media, c.stream)) {
                    return Err("녹화가 여러 조각으로 잘려 있으니 녹화마다 조각을 하나만 선택하세요");
                }
            }
        }
        if recordings
            .iter()
            .any(|r| peaks(r.sound.media, r.sound.stream).is_none())
        {
            return Err(WAVEFORM);
        }
        let kept = recordings[0].group;
        let (angles, mut picture, moved) = line_up(&recordings, &peaks)?;
        let home = self
            .tracks
            .iter()
            .position(|t| t.clips.iter().any(|c| c.id == picture.id));
        picture.start += moved;
        if picture.start < 0 {
            picture.cut_start(-picture.start);
        }
        if picture.duration <= 0 {
            return Err("맞춘 영상이 타임라인 처음보다 앞에서 끝납니다");
        }
        picture.group = kept;
        self.remove_open(|c| c.id == picture.id || c.group != kept && groups.contains(&c.group));
        let (from, to) = (picture.start, picture.end());
        let track = home
            .into_iter()
            .chain(self.tracks_of(TrackKind::Video))
            .find(|&i| !self.tracks[i].locked && self.free(i, from, to, 0))
            .unwrap_or_else(|| self.add_track(TrackKind::Video));
        let id = picture.id;
        self.insert(track, picture);
        self.drop_unused();
        self.add_multicam(angles);
        Ok(id)
    }

    /// Its cameras leave the multicams they were in: a file is an angle of one at most.
    fn add_multicam(&mut self, angles: Vec<Angle>) {
        for set in &mut self.multicams {
            set.retain(|a| angles.iter().all(|new| new.media != a.media));
        }
        self.multicams.push(angles);
        self.multicams.retain(|set| set.len() > 1);
    }

    /// Takes over a multicam from inside a sequence, unless one here has all its cameras already.
    pub(crate) fn bring_multicam(&mut self, angles: Vec<Angle>) {
        let has_all = |set: &Vec<Angle>| angles.iter().all(|new| set.iter().any(|a| a.media == new.media));
        if !self.multicams.iter().any(has_all) {
            self.add_multicam(angles);
        }
    }

    /// The picture and sound of the recording `group`, if it can be part of a multicam.
    fn recording(&self, group: u32) -> Result<Recording, &'static str> {
        if self.group(group).count() != self.open_group(group).count() {
            return Err("잠긴 트랙에 있는 녹화는 쓸 수 없습니다");
        }
        let filmed = |c: &&Clip| self.media(c.media).is_some_and(|m| m.is_footage() && m.video.is_some());
        let of = |kind| {
            let tracks = self.tracks.iter().filter(move |t| t.kind == kind);
            tracks.flat_map(|t| &t.clips).filter(move |c| c.group == group)
        };
        let picture = of(TrackKind::Video).find(filmed).cloned();
        let sound = of(TrackKind::Audio)
            .next()
            .cloned()
            .ok_or("소리가 없는 녹화는 맞출 수 없습니다")?;
        if [Some(&sound), picture.as_ref()]
            .into_iter()
            .flatten()
            .any(|c| c.speed != crate::NORMAL || c.ramp.is_some())
        {
            return Err("속도가 100%인 녹화만 쓸 수 있습니다");
        }
        Ok(Recording { group, picture, sound })
    }

    pub(crate) fn angles(&self, media: u32) -> Option<&[Angle]> {
        let set = self.multicams.iter().find(|set| set.iter().any(|a| a.media == media));
        set.map(Vec::as_slice)
    }

    /// Whether the file is a camera of a multicam.
    pub fn is_multicam(&self, media: u32) -> bool {
        self.angles(media).is_some()
    }

    /// The multicam picture at `t`: the one on the highest shown video track.
    pub fn multicam_at(&self, t: Time) -> Option<&Clip> {
        (self.shown_tracks().rev())
            .filter_map(|tr| tr.clip_at(t))
            .find(|c| self.is_multicam(c.media))
    }

    /// Cuts the multicam picture at `t` and shows angle `angle` (0 is the first) from there to the end of
    /// that part. Its sound is cut with it and plays on unchanged. Whether anything changed.
    pub fn switch_angle(&mut self, t: Time, angle: usize) -> bool {
        let t = self.rate.snap(t);
        let Some(group) = self.multicam_at(t).map(|c| c.group) else {
            return false;
        };
        let mut cut = self.clone();
        cut.split_at(t, Some(group));
        let Some(right) = cut.multicam_at(t).map(|c| c.id) else {
            return false;
        };
        if !cut.set_angle(right, angle) {
            return false;
        }
        *self = cut;
        true
    }

    /// Shows angle `angle` over the whole of a multicam clip. Not when that camera missed any of it.
    /// The clip takes the look and framing that camera has elsewhere, if it has any yet.
    pub fn set_angle(&mut self, clip: u32, angle: usize) -> bool {
        let Some(c) = self.clip(clip) else { return false };
        let Some(angles) = self.angles(c.media) else {
            return false;
        };
        let (Some(from), Some(to)) = (angles.iter().find(|a| a.media == c.media), angles.get(angle)) else {
            return false;
        };
        let source_in = c.source_in - from.lead + to.lead;
        let filmed = source_in >= 0
            && self
                .media(to.media)
                .is_some_and(|m| source_in + c.source_len() <= m.duration);
        if to.media == c.media || !filmed {
            return false;
        }
        let (old, new, start) = (c.media, to.media, c.start);
        let leaving = Style {
            look: c.look.clone(),
            transform: c.transform,
        };
        // The nearest part showing the camera has its latest grade.
        let taken = self
            .pictures()
            .filter(|other| other.media == new && other.id != clip)
            .min_by_key(|other| (other.start - start).abs())
            .map(|other| Style {
                look: other.look.clone(),
                transform: other.transform,
            })
            .or_else(|| to.style.as_deref().cloned());
        let Some(c) = self.clip_mut(clip) else { return false };
        (c.media, c.source_in) = (new, source_in);
        c.unsteady();
        if let Some(style) = taken {
            (c.look, c.transform) = (style.look, style.transform);
            // The colour of the camera left.
            c.look_keys.clear();
        }
        let angles = self.multicams.iter_mut().flatten();
        for a in angles.filter(|a| a.media == old) {
            a.style = Some(Box::new(leaving.clone()));
        }
        true
    }

    /// Gives the look and framing of a multicam clip to every other part showing the same camera, except
    /// those on locked tracks. Returns how many changed.
    pub fn grade_camera(&mut self, clip: u32) -> usize {
        let Some(c) = self.clip(clip).filter(|c| self.is_multicam(c.media)) else {
            return 0;
        };
        let (media, look, transform) = (c.media, c.look.clone(), c.transform);
        let differs = |o: &Clip| {
            let same = (&o.look, o.transform) == (&look, transform) && o.look_keys.is_empty();
            o.id != clip && o.media == media && !same
        };
        let mut changed = 0;
        for track in &mut self.tracks {
            if track.kind != TrackKind::Video || track.locked || !track.clips.iter().any(differs) {
                continue;
            }
            for other in track.clips.iter_mut().filter(|o| differs(o)) {
                (other.look, other.transform) = (look.clone(), transform);
                other.look_keys.clear();
                changed += 1;
            }
        }
        changed
    }

    /// Every camera of the multicam at `t`, in the order of the number keys. Empty without one.
    pub fn angle_views(&self, t: Time) -> Vec<AngleView> {
        let Some(c) = self.multicam_at(t) else {
            return Vec::new();
        };
        let angles = self.angles(c.media).unwrap_or_default();
        let Some(from) = angles.iter().find(|a| a.media == c.media) else {
            return Vec::new();
        };
        let at = c.source_at(t - c.start) - from.lead;
        angles
            .iter()
            .map(|a| {
                let source = at + a.lead;
                AngleView {
                    media: a.media,
                    source: self
                        .media(a.media)
                        .and_then(|m| (0..m.duration).contains(&source).then_some(source)),
                    shown: a.media == c.media,
                }
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "tests/multicam.rs"]
mod tests;
