//! Several cameras filming one moment: lined up by sound once, then cut between with number keys.
//! The timeline holds ordinary clips of the files, so preview and export treat a multicam like any cut.
use crate::sync::offset;
use crate::{Clip, Look, Project, Time, TrackKind, Transform};
use serde::{Deserialize, Serialize};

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
    pub look: Look,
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

pub const WAVEFORM: &str = "파형을 분석하는 중입니다. 잠시 뒤에 다시 해 보세요";

/// One recording picked for a multicam: its group, and the picture and sound clips of it.
struct Recording {
    group: u32,
    picture: Option<Clip>,
    sound: Clip,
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
        let filmed = |c: &&Clip| {
            self.media(c.media)
                .is_some_and(|m| m.generated.is_none() && !m.is_still() && m.video.is_some())
        };
        let mut recordings = Vec::new();
        for &group in &groups {
            if self.group(group).count() != self.open_group(group).count() {
                return Err("잠긴 트랙에 있는 녹화는 쓸 수 없습니다");
            }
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
                .any(|c| c.speed != 100 || c.ramp.is_some())
            {
                return Err("속도가 100%인 녹화만 쓸 수 있습니다");
            }
            recordings.push(Recording { group, picture, sound });
        }
        let mut cameras: Vec<u32> = recordings
            .iter()
            .filter_map(|r| Some(r.picture.as_ref()?.media))
            .collect();
        cameras.dedup();
        if cameras.len() < 2 {
            return Err("영상이 있는 녹화를 둘 이상 고르세요");
        }
        if recordings
            .iter()
            .any(|r| peaks(r.sound.media, r.sound.stream).is_none())
        {
            return Err(WAVEFORM);
        }
        let reference = &recordings[0];
        let (mut angles, mut program) = (Vec::<Angle>::new(), None);
        for r in &recordings {
            let moved = if r.group == reference.group {
                0
            } else {
                offset(&reference.sound, &r.sound, &peaks)
                    .ok_or("소리가 닮지 않은 녹화가 있습니다. 같은 장면을 녹음했는지 확인하세요")?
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
        let (mut picture, moved) = program.expect("two cameras were found");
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
        picture.group = reference.group;
        let kept = reference.group;
        for track in &mut self.tracks {
            track
                .clips
                .retain(|c| c.id != picture.id && (c.group == kept || !groups.contains(&c.group)));
        }
        let (from, to) = (picture.start, picture.end());
        let track = home
            .into_iter()
            .chain(self.tracks_of(TrackKind::Video))
            .find(|&i| !self.tracks[i].locked && self.free(i, from, to, 0))
            .unwrap_or_else(|| self.add_track(TrackKind::Video));
        let id = picture.id;
        self.insert(track, picture);
        for set in &mut self.multicams {
            set.retain(|a| !cameras.contains(&a.media));
        }
        self.multicams.retain(|set| set.len() > 1);
        self.multicams.push(angles);
        Ok(id)
    }

    fn angles(&self, media: u32) -> Option<&[Angle]> {
        let set = self.multicams.iter().find(|set| set.iter().any(|a| a.media == media));
        set.map(Vec::as_slice)
    }

    /// The multicam picture at `t`: the one on the highest shown video track.
    pub fn multicam_at(&self, t: Time) -> Option<&Clip> {
        let shown = self
            .tracks
            .iter()
            .rev()
            .filter(|tr| tr.kind == TrackKind::Video && !tr.muted);
        shown
            .filter_map(|tr| tr.clip_at(t))
            .find(|c| self.angles(c.media).is_some())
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
        let filmed = source_in >= 0 && source_in + c.source_len() <= self.source_length(to.media);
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
        if std::mem::take(&mut c.stabilized) {
            c.keys.clear();
        }
        if let Some(style) = taken {
            (c.look, c.transform) = (style.look, style.transform);
        }
        let angles = self.multicams.iter_mut().flatten();
        for a in angles.filter(|a| a.media == old) {
            a.style = Some(Box::new(leaving.clone()));
        }
        true
    }

    fn pictures(&self) -> impl Iterator<Item = &Clip> {
        let video = self.tracks.iter().filter(|t| t.kind == TrackKind::Video);
        video.flat_map(|t| &t.clips)
    }

    /// Gives the look and framing of a multicam clip to every other part showing the same camera, except
    /// those on locked tracks. Returns how many changed.
    pub fn grade_camera(&mut self, clip: u32) -> usize {
        let Some(c) = self.clip(clip).filter(|c| self.angles(c.media).is_some()) else {
            return 0;
        };
        let (media, look, transform) = (c.media, c.look.clone(), c.transform);
        let mut changed = 0;
        for track in self
            .tracks
            .iter_mut()
            .filter(|t| t.kind == TrackKind::Video && !t.locked)
        {
            for other in track.clips.iter_mut().filter(|o| o.media == media) {
                if (&other.look, other.transform) != (&look, transform) {
                    (other.look, other.transform) = (look.clone(), transform);
                    changed += 1;
                }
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
                    source: (0..self.source_length(a.media)).contains(&source).then_some(source),
                    shown: a.media == c.media,
                }
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use crate::{Clip, Look, Project, Rate, SECOND, Time, TrackKind, Transform, VideoInfo};

    fn info() -> Option<VideoInfo> {
        Some(VideoInfo {
            width: 640,
            height: 360,
            rate: Rate { num: 60, den: 1 },
        })
    }

    /// Loudness with no rhythm to it, one value per 10 ms, so that only one shift fits.
    fn noise(mut x: u32, length: usize) -> Vec<u8> {
        (0..length)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect()
    }

    /// Camera `a` from 0 s and camera `b` laid at 5 s, whose first sound is 0.7 s into `a`'s.
    fn two_cameras() -> (Project, [u32; 2], Vec<u8>) {
        let mut p = Project::default();
        let a = p.add_media("a.mkv".into(), 40 * SECOND, info(), 1);
        let b = p.add_media("b.mkv".into(), 40 * SECOND, info(), 1);
        p.append(a);
        p.overlay(b, 5 * SECOND);
        let picked = [p.tracks[0].clips[0].id, p.tracks[2].clips[0].id];
        (p, picked, noise(12345, 4000))
    }

    fn pictures(p: &Project) -> Vec<&Clip> {
        let video = p.tracks.iter().filter(|t| t.kind == TrackKind::Video);
        video.flat_map(|t| &t.clips).collect()
    }

    fn sounds(p: &Project) -> Vec<&Clip> {
        let audio = p.tracks.iter().filter(|t| t.kind == TrackKind::Audio);
        audio.flat_map(|t| &t.clips).collect()
    }

    /// Media and source time of the picture at `t`.
    fn shown(p: &Project, t: Time) -> (u32, Time) {
        let c = p.multicam_at(t).unwrap();
        (c.media, c.source_at(t - c.start))
    }

    fn made() -> Project {
        let (mut p, picked, heard) = two_cameras();
        let peaks = |media, _| Some(if media == 1 { &heard[..] } else { &heard[70..] });
        p.make_multicam(&picked, peaks).unwrap();
        p
    }

    #[test]
    fn recordings_lined_up_by_sound_become_one_picture_and_the_first_ones_sound() {
        let (mut p, picked, heard) = two_cameras();
        let peaks = |media, _| Some(if media == 1 { &heard[..] } else { &heard[70..] });
        let program = p.make_multicam(&picked, peaks).unwrap();
        let (pictures, sounds) = (pictures(&p), sounds(&p));
        assert_eq!(pictures.len(), 1);
        assert_eq!((pictures[0].id, pictures[0].media), (program, 1));
        assert_eq!(sounds.len(), 1);
        assert_eq!((sounds[0].media, sounds[0].group), (1, pictures[0].group));
        assert_eq!(p.multicams.len(), 1);
    }

    #[test]
    fn a_number_cuts_at_the_playhead_and_shows_that_camera_from_there() {
        let mut p = made();
        let sound = sounds(&p)[0].clone();
        assert!(p.switch_angle(3 * SECOND, 1));
        // `b` hears everything 0.7 s after it started, so 3 s in it is 2.3 s into its file.
        assert_eq!(shown(&p, 3 * SECOND), (2, 23 * SECOND / 10));
        assert_eq!(shown(&p, 2 * SECOND), (1, 2 * SECOND));
        // The kept sound is still `a`'s, cut where the picture was and playing straight on.
        let after: Vec<(u32, Time, Time)> = sounds(&p).iter().map(|c| (c.media, c.start, c.source_in)).collect();
        assert_eq!(after, [(1, 0, 0), (1, 3 * SECOND, 3 * SECOND)]);
        assert_eq!(sounds(&p)[1].end(), sound.end());
        // The same camera again changes nothing.
        let before = p.clone();
        assert!(!p.switch_angle(4 * SECOND, 1));
        assert_eq!(p, before);
    }

    #[test]
    fn a_camera_that_was_not_filming_yet_is_not_switched_to() {
        let mut p = made();
        let before = p.clone();
        assert!(!p.switch_angle(SECOND / 2, 1));
        assert_eq!(p, before);
    }

    #[test]
    fn a_cut_part_changes_camera_as_a_whole_later() {
        let mut p = made();
        p.switch_angle(3 * SECOND, 1);
        let first = p.multicam_at(0).unwrap().id;
        // The first 3 s were filmed by `b` only from 0.7 s on.
        assert!(!p.set_angle(first, 1));
        let second = p.multicam_at(3 * SECOND).unwrap().id;
        assert!(p.set_angle(second, 0));
        assert_eq!(shown(&p, 3 * SECOND), (1, 3 * SECOND));
    }

    #[test]
    fn a_sound_only_recording_picked_first_is_the_sound_kept() {
        let (mut p, cameras, heard) = two_cameras();
        let mic = p.add_media("mic.wav".into(), 40 * SECOND, None, 1);
        p.overlay(mic, 10 * SECOND);
        let wav = p.clips().find(|c| c.media == mic).unwrap().id;
        // The microphone started 0.2 s before `a`.
        let peaks = |media, _| Some(&heard[if media == mic { 0 } else { [20, 90][media as usize - 1] }..]);
        let program = p.make_multicam(&[wav, cameras[0], cameras[1]], peaks).unwrap();
        let sounds = sounds(&p);
        assert_eq!(sounds.len(), 1);
        assert_eq!((sounds[0].media, sounds[0].start), (mic, 10 * SECOND));
        let picture = p.clip(program).unwrap();
        assert_eq!(
            (picture.media, picture.start, picture.group),
            (1, 10 * SECOND + SECOND / 5, sounds[0].group)
        );
    }

    #[test]
    fn recordings_that_cannot_be_a_multicam_are_refused_unchanged() {
        let (p, picked, heard) = two_cameras();
        let tries: [(&str, Vec<u32>, bool); 3] = [
            ("one camera", vec![picked[0]], true),
            ("unlike sound", picked.to_vec(), false),
            ("locked", picked.to_vec(), true),
        ];
        let unlike = noise(987_654_321, 4000);
        for (name, clips, alike) in tries {
            let mut p = p.clone();
            if name == "locked" {
                p.tracks[3].locked = true;
            }
            let before = p.clone();
            let other = if alike { &heard[70..] } else { &unlike[..] };
            let peaks = |media, _| Some(if media == 1 { &heard[..] } else { other });
            assert!(p.make_multicam(&clips, peaks).is_err(), "{name}");
            assert_eq!(p, before, "{name}");
        }
        let mut p = p;
        assert_eq!(p.make_multicam(&picked, |_, _| None), Err(super::WAVEFORM));
    }

    #[test]
    fn a_locked_picture_does_not_change_camera() {
        let mut p = made();
        p.tracks[0].locked = true;
        let before = p.clone();
        let id = p.multicam_at(0).unwrap().id;
        assert!(!p.switch_angle(3 * SECOND, 1));
        assert!(!p.set_angle(id, 1));
        assert_eq!(p, before);
    }

    #[test]
    fn the_angles_are_kept_in_the_file_and_a_wild_one_is_refused() {
        let p = made();
        let path = std::env::temp_dir().join(format!("one-multicam-{}.json", std::process::id()));
        crate::save(&p, &path).unwrap();
        assert_eq!(crate::load(&path).unwrap().multicams, p.multicams);
        let mut wild = p;
        wild.multicams[0][1].lead = Time::MAX;
        crate::save(&wild, &path).unwrap();
        assert!(crate::load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    fn graded(p: &mut Project, t: Time, exposure: f32, scale: f32) {
        let id = p.multicam_at(t).unwrap().id;
        p.set_look(
            id,
            Look {
                exposure,
                ..Look::default()
            },
        );
        p.set_transform(
            id,
            Transform {
                scale,
                ..Transform::default()
            },
        );
    }

    /// Exposure and scale of the multicam picture at `t`.
    fn grade(p: &Project, t: Time) -> (f32, f32) {
        let c = p.multicam_at(t).unwrap();
        (c.look.exposure, c.transform.scale)
    }

    #[test]
    fn each_camera_keeps_its_own_look_and_framing() {
        let mut p = made();
        graded(&mut p, 0, 0.5, 1.5);
        // A camera that was never graded takes over what is there.
        assert!(p.switch_angle(3 * SECOND, 1));
        assert_eq!(grade(&p, 3 * SECOND), (0.5, 1.5));
        graded(&mut p, 3 * SECOND, -1.0, 2.0);
        // Back to the first camera: its own again, from the part that still shows it.
        assert!(p.switch_angle(6 * SECOND, 0));
        assert_eq!(grade(&p, 6 * SECOND), (0.5, 1.5));
        assert!(p.switch_angle(9 * SECOND, 1));
        assert_eq!(grade(&p, 9 * SECOND), (-1.0, 2.0));
    }

    #[test]
    fn a_cameras_look_is_remembered_when_no_part_shows_it_any_more() {
        let mut p = made();
        p.switch_angle(3 * SECOND, 1);
        graded(&mut p, 3 * SECOND, -1.0, 2.0);
        let part = p.multicam_at(3 * SECOND).unwrap().id;
        assert!(p.set_angle(part, 0));
        assert_eq!(grade(&p, 3 * SECOND), (0.0, 1.0));
        assert!(p.set_angle(part, 1));
        assert_eq!(grade(&p, 3 * SECOND), (-1.0, 2.0));
        let path = std::env::temp_dir().join(format!("one-style-{}.json", std::process::id()));
        crate::save(&p, &path).unwrap();
        assert_eq!(crate::load(&path).unwrap().multicams, p.multicams);
        let mut wild = p;
        wild.multicams[0][0].style.as_mut().unwrap().look.exposure = 1000.0;
        crate::save(&wild, &path).unwrap();
        assert!(crate::load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_look_is_given_to_every_part_of_the_same_camera() {
        let mut p = made();
        p.switch_angle(3 * SECOND, 1);
        p.switch_angle(6 * SECOND, 0);
        p.switch_angle(9 * SECOND, 1);
        graded(&mut p, 3 * SECOND, -1.0, 2.0);
        let part = p.multicam_at(3 * SECOND).unwrap().id;
        assert_eq!(p.grade_camera(part), 1);
        assert_eq!(grade(&p, 9 * SECOND), (-1.0, 2.0));
        assert_eq!(grade(&p, 0), (0.0, 1.0));
        assert_eq!(grade(&p, 6 * SECOND), (0.0, 1.0));
        // Nothing left to change.
        assert_eq!(p.grade_camera(part), 0);
    }

    #[test]
    fn stabilization_stays_with_the_footage_it_was_worked_out_for() {
        use crate::{Ease, Keyframe};
        let key = Keyframe {
            at: 0,
            transform: Transform {
                x: 0.02,
                scale: 1.1,
                ..Transform::default()
            },
            ease: Ease::Linear,
        };
        let mut p = made();
        let part = p.multicam_at(SECOND).unwrap().id;
        p.set_stabilized(part, vec![key]);
        // Cut at 3 s: the part before keeps them, the other camera after it has none.
        assert!(p.switch_angle(3 * SECOND, 1));
        assert_eq!(p.multicam_at(SECOND).unwrap().keys.len(), 1);
        assert!(p.multicam_at(4 * SECOND).unwrap().keys.is_empty());
        // Keyframes set by hand are the framing, and stay.
        let part = p.multicam_at(4 * SECOND).unwrap().id;
        p.set_keys(part, vec![key]);
        assert!(p.set_angle(part, 0));
        assert_eq!(p.clip(part).unwrap().keys.len(), 1);
    }

    #[test]
    fn every_angle_of_a_moment_is_listed_with_the_time_in_its_file() {
        let mut p = made();
        let at = |p: &Project, t| {
            p.angle_views(t)
                .iter()
                .map(|v| (v.media, v.source, v.shown))
                .collect::<Vec<_>>()
        };
        // `b` started 0.7 s after `a`.
        assert_eq!(at(&p, SECOND / 2), [(1, Some(SECOND / 2), true), (2, None, false)]);
        p.switch_angle(3 * SECOND, 1);
        assert_eq!(
            at(&p, 4 * SECOND),
            [(1, Some(4 * SECOND), false), (2, Some(33 * SECOND / 10), true)]
        );
        assert!(at(&p, 100 * SECOND).is_empty());
    }
}
