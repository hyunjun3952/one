//! What the actions do to the selection and to the cuts.
use super::*;
use std::collections::HashSet;

impl App {
    pub(crate) fn copy(&mut self) {
        let copied = self.editor.project.copy_clips(&self.timeline.selected);
        if copied.is_empty() {
            return;
        }
        self.copied = copied;
        // Ctrl+V reaches the app only while the system clipboard holds some text.
        self.ctx.copy_text("one 클립".to_owned());
        self.message = "클립 복사됨".to_owned();
    }

    pub(crate) fn paste_at(&mut self, at: Time) {
        let copied = self.copied.clone();
        self.pause();
        let mut new = Vec::new();
        self.editor.edit(|p| new = p.paste(&copied, at));
        self.timeline.cue = None;
        self.timeline.selected = new;
    }

    /// The groups of the selected clips that have a picture to move to another track, the lowest first.
    pub(crate) fn picture_groups(&self) -> Vec<u32> {
        let p = &self.editor.project;
        let mut left: HashSet<u32> = self.timeline.selected_groups(p).into_iter().collect();
        let video = p.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.locked);
        let clips = video.flat_map(|t| &t.clips);
        clips.map(|c| c.group).filter(|g| left.remove(g)).collect()
    }

    /// The selection again, right after it.
    pub(crate) fn duplicate(&mut self) {
        let p = &self.editor.project;
        let groups = self.timeline.selected_groups(p);
        let Some(end) = p.clips().filter(|c| groups.contains(&c.group)).map(|c| c.end()).max() else {
            return;
        };
        // Not through the clipboard: what was copied before stays.
        let copied = p.copy_clips(&self.timeline.selected);
        let kept = std::mem::replace(&mut self.copied, copied);
        // Not on the nearest frame, which may still be under the clip: the copy would go to another track.
        self.paste_at(self.editor.project.rate.ceil(end));
        self.copied = kept;
    }

    /// The clip clicked or chosen last.
    pub(crate) fn selected_clip(&self) -> Option<u32> {
        let p = &self.editor.project;
        self.timeline
            .selected
            .iter()
            .rev()
            .copied()
            .find(|&id| p.clip(id).is_some())
    }

    pub(crate) fn selected_group(&self) -> Option<u32> {
        self.selected_clip()
            .and_then(|id| self.editor.project.clip(id))
            .map(|c| c.group)
    }

    /// What slip, slide and roll act on: the selection, else the picture under the playhead.
    pub(crate) fn target(&self) -> Option<u32> {
        self.selected_clip()
            .or_else(|| self.editor.project.visible(self.playhead).map(|c| c.id))
    }

    /// Selects the clips under the playhead one after another, top picture first.
    pub(crate) fn select_at_playhead(&mut self) {
        let p = &self.editor.project;
        // A transition also shows the clip before the cut, which is not under the playhead.
        let video = p
            .layers(self.playhead)
            .into_iter()
            .rev()
            .map(|l| l.clip)
            .filter(|c| c.contains(self.playhead));
        let audio = p
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .filter_map(|t| t.clip_at(self.playhead));
        let mut groups = Vec::new();
        let under: Vec<(u32, u32)> = video
            .chain(audio)
            .filter(|c| {
                let new = !groups.contains(&c.group);
                groups.push(c.group);
                new
            })
            .map(|c| (c.id, c.group))
            .collect();
        let next = under
            .iter()
            .position(|c| Some(c.1) == self.selected_group())
            .map_or(0, |i| i + 1);
        self.timeline.selected = under.get(next % under.len().max(1)).map(|c| c.0).into_iter().collect();
        self.timeline.cue = None;
    }

    /// Selects every clip that reaches past `t`, but those on locked tracks.
    pub(crate) fn select_from(&mut self, t: Time) {
        let open = self.editor.project.tracks.iter().filter(|x| !x.locked);
        let clips = open.flat_map(|x| &x.clips).filter(|c| c.end() > t);
        self.timeline.selected = clips.map(|c| c.id).collect();
        self.timeline.cue = None;
    }

    /// Takes the marked part out of the timeline and pulls the rest together.
    pub(crate) fn ripple_marks(&mut self) {
        if self.timeline.marks == (None, None) {
            return;
        }
        let (from, to) = export_panel::ranged(&self.editor.project, self.timeline.marks);
        if to > from {
            self.cut_ranges(&[(from, to)], |_| true);
            self.seek(from);
        }
    }

    pub(crate) fn close_gap(&mut self, t: Time) {
        if let Some(gap) = self.editor.project.gap_at(t) {
            self.editor.edit(|p| {
                p.remove_ranges(&[gap]);
            });
            self.timeline.selected.clear();
            self.timeline.cue = None;
            self.seek(gap.0);
        }
    }

    pub(crate) fn delete(&mut self, ripple: bool) {
        if self.timeline.cue.is_some() && self.timeline.selected.is_empty() {
            return self.delete_cue();
        }
        let p = &self.editor.project;
        let mut groups = self.timeline.selected_groups(p);
        groups.sort_unstable();
        groups.dedup();
        // A group wholly on locked tracks is not deleted, and does not keep the others from being.
        groups.retain(|&g| p.open_group(g).next().is_some());
        // Latest first, so that closing one gap does not move the ones still to go.
        groups.sort_by_cached_key(|&g| std::cmp::Reverse(p.open_group(g).map(|c| c.start).min()));
        let Some(start) = groups.last().and_then(|&g| p.open_group(g).map(|c| c.start).min()) else {
            return;
        };
        self.editor.edit(|p| {
            for group in groups {
                p.delete(group, ripple);
            }
        });
        self.timeline.selected.clear();
        if ripple {
            self.seek(start);
        }
    }

    /// Moves the cut of the target clip that is nearest to the playhead onto it.
    pub(crate) fn roll_here(&mut self) {
        let t = self.playhead;
        let Some(clip) = self.target().and_then(|id| self.editor.project.clip(id)) else {
            return;
        };
        let (id, start, end) = (clip.id, clip.start, clip.end());
        let edge = if (t - start).abs() <= (t - end).abs() {
            Edge::Start
        } else {
            Edge::End
        };
        self.editor.edit(|p| {
            p.roll(id, edge, t);
        });
    }
}
