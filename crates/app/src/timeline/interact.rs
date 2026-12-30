//! The mouse on the timeline: what it is over, and what a press or a drag does.
use super::*;

/// Where `x` is on something drawn from `left` to `right`: not on it, on it, or on one of its edges, which
/// are `grab` wide.
fn edge_at(x: f32, left: f32, right: f32, grab: f32) -> Option<Option<Edge>> {
    let edge = if x < left + grab {
        Some(Edge::Start)
    } else if x > right - grab {
        Some(Edge::End)
    } else {
        None
    };
    (x >= left && x < right).then_some(edge)
}

/// One step of dragging a track's volume bar.
fn set_volume(editor: &mut Editor, held: egui::Id, track: usize, volume: f32) {
    editor.gesture(held, |project| {
        let mut mix = project.tracks[track].mix;
        mix.volume = volume;
        project.set_mix(track, mix);
    });
}

/// What this frame's pointer is read against: the same for every step of `interact`.
struct Pointed<'a> {
    ui: &'a egui::Ui,
    response: &'a egui::Response,
    area: Rect,
    rows: &'a [(usize, String)],
}

impl Timeline {
    /// Selects what is under the pointer, so that the menu acts on it, and notes what kind of thing it is.
    pub(super) fn right_click(
        &mut self,
        area: Rect,
        rows: &[(usize, String)],
        editor: &Editor,
        playhead: &mut Time,
        p: Pos2,
    ) {
        let row = self.row_at(area, p.y);
        self.clicked = -1;
        self.menu = if p.y < area.top() + RULER {
            if p.x >= area.left() + HEADER {
                let t = editor.project().snap(self.time(area, p.x), self.near(), &[], &[]);
                *playhead = editor.clamp(editor.project().rate.snap(t));
            }
            Menu::Ruler
        } else if p.x < area.left() + HEADER {
            rows.get(row).map_or(Menu::Empty, |r| Menu::Header(r.0))
        } else if let Some((clip, _)) = self.hit(area, rows, editor, p) {
            if !self.selected.contains(&clip) {
                self.selected = vec![clip];
            }
            self.cue = None;
            Menu::Clip
        } else if row == rows.len()
            && let Some((start, _)) = self.hit_cue(area, editor, p)
        {
            self.selected.clear();
            self.cue = Some(start);
            Menu::Cue
        } else {
            self.selected.clear();
            self.clicked = self.time(area, p.x);
            Menu::Empty
        };
    }

    /// Something dragged to a side of the tracks takes the view along, faster the further out it is.
    pub(super) fn scroll_at_side(&mut self, ui: &egui::Ui, response: &egui::Response, area: Rect, duration: Time) {
        let moves = match self.drag {
            Some(
                Drag::Scrub
                | Drag::Move { .. }
                | Drag::Trim { .. }
                | Drag::Roll { .. }
                | Drag::Slide { .. }
                | Drag::Cue { .. }
                | Drag::Marquee { .. },
            ) => response.dragged(),
            // A slip holds the clip where it is, and the others are not about a time.
            Some(
                Drag::Slip { .. } | Drag::Hand { .. } | Drag::Volume { .. } | Drag::Pan { .. } | Drag::Height { .. },
            )
            | None => false,
        };
        let (from, dt) = ui.input(|i| (i.pointer.press_origin(), i.stable_dt.min(0.1)));
        // Files from the media list come from outside: they were not taken hold of here.
        let (p, from) = if response.dnd_hover_payload::<Vec<u32>>().is_some() {
            // Not over the track names, which they may only be passing on their way down.
            let p = ui.input(|i| i.pointer.interact_pos());
            let p = p.filter(|p| p.x >= area.left() + HEADER);
            (p, p)
        } else {
            (response.interact_pointer_pos().filter(|_| moves), from)
        };
        let (Some(p), Some(from)) = (p, from) else {
            return;
        };
        // Taken hold of near a side, it only moves the view once it is pulled further out. Files have no such start.
        let held = response.dragged();
        let left = area.left() + HEADER + SIDE;
        let right = area.right() - SIDE;
        let (left, right) = if held {
            (left.min(from.x), right.max(from.x))
        } else {
            (left, right)
        };
        let out = (p.x - p.x.clamp(left, right)).clamp(-2.0 * SIDE, 2.0 * SIDE);
        if out == 0.0 {
            return;
        }
        let before = self.scroll;
        // What is moved may go past the end of the film; anything else only needs to reach it.
        let end = match self.drag {
            _ if !held => duration,
            Some(Drag::Move { .. }) => duration,
            _ => (duration - self.span(self.width)).max(before),
        };
        self.scroll = (before + self.span(out * SIDE_SPEED * dt)).min(end).max(0);
        // The box stays on the time where it began.
        let moved = to_seconds(self.scroll - before) as f32 * self.zoom;
        if let Some(Drag::Marquee { from }) = &mut self.drag {
            from.x -= moved;
        }
        ui.ctx().request_repaint();
    }

    /// Drags of the scroll bar; a press beside the thumb brings the view there first. True when it was for it.
    pub(super) fn interact_bar(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        bar: Option<Rect>,
        duration: Time,
    ) -> bool {
        let Some(bar) = bar else { return false };
        let pressed = ui.input(|i| i.pointer.press_origin());
        let Some(p) = response.interact_pointer_pos() else {
            return false;
        };
        let per_pixel = (duration + self.span(self.width)) as f64 / bar.width() as f64;
        if (response.drag_started_by(PointerButton::Primary) || response.clicked())
            && let Some(from) = pressed.or(Some(p))
            && bar.contains(from)
        {
            if !self.thumb(bar, duration).expand2(vec2(0.0, 2.0)).contains(from) {
                let middle = ((from.x - bar.left()) as f64 * per_pixel) as Time - self.span(self.width) / 2;
                self.scroll = middle.clamp(0, duration);
            }
            self.drag = Some(Drag::Pan {
                scroll: self.scroll,
                x: from.x,
            });
        }
        let Some(Drag::Pan { scroll, x }) = self.drag else {
            return pressed.is_some_and(|p| bar.contains(p));
        };
        self.scroll = (scroll + ((p.x - x) as f64 * per_pixel) as Time).clamp(0, duration);
        if response.drag_stopped() || response.clicked() {
            self.drag = None;
        }
        true
    }

    /// The clip under the pointer and the edge if the pointer is on one.
    pub(super) fn hit(
        &self,
        area: Rect,
        rows: &[(usize, String)],
        editor: &Editor,
        p: Pos2,
    ) -> Option<(u32, Option<Edge>)> {
        if p.x < area.left() + HEADER || p.y < area.top() + RULER {
            return None;
        }
        let (track, _) = rows.get(self.row_at(area, p.y))?;
        let track = &editor.project().tracks[*track];
        self.reaching(area, track, p.x, p.x).iter().find_map(|c| {
            let (left, right) = (self.x(area, c.start), self.x(area, c.end()));
            // On a narrow clip the middle must stay grabbable.
            // A locked clip has no edge to take hold of.
            let grab = if track.locked {
                0.0
            } else {
                GRAB.min((right - left) / 3.0)
            };
            edge_at(p.x, left, right, grab).map(|edge| (c.id, edge))
        })
    }

    /// The subtitle under the pointer and the edge if the pointer is on one.
    fn hit_cue(&self, area: Rect, editor: &Editor, p: Pos2) -> Option<(Time, Option<Edge>)> {
        self.cues_reaching(area, &editor.project().subtitles, p.x, p.x)
            .iter()
            .find_map(|c| {
                let (left, right) = (self.x(area, c.start), self.x(area, c.end()));
                let grab = GRAB.min((right - left) / 3.0);
                edge_at(p.x, left, right, grab).map(|edge| (c.start, edge))
            })
    }

    /// Presses and drags on the subtitle row. True when they were for it.
    pub(super) fn interact_cues(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        area: Rect,
        top: f32,
        editor: &mut Editor,
    ) -> bool {
        // A drag begun on the tracks is theirs to the end, wherever the button comes up.
        if self.drag.is_some_and(|d| !matches!(d, Drag::Cue { .. })) {
            return false;
        }
        let height = self.row;
        let on_row = |p: Pos2| p.y >= top && p.y < top + height && p.x >= area.left() + HEADER;
        // The hand and the zoom work on the subtitle row as on any other, and the razor moves nothing.
        if self.tool != Tool::Select {
            return false;
        }
        let pressed = ui.input(|i| i.pointer.press_origin());
        let pointer = response.interact_pointer_pos();
        if (response.drag_started_by(PointerButton::Primary) || response.clicked() || response.double_clicked())
            && let Some(p) = pressed.or(pointer)
        {
            if !on_row(p) {
                self.cue = None;
                return false;
            }
            editor.finish_gesture();
            self.selected.clear();
            let from = self.time(area, p.x);
            match self.hit_cue(area, editor, p) {
                Some((start, edge)) => {
                    self.cue = Some(start);
                    self.type_cue |= response.double_clicked();
                    self.drag = response.drag_started_by(PointerButton::Primary).then_some(Drag::Cue {
                        start,
                        edge,
                        offset: from - start,
                    });
                }
                None => {
                    self.cue = None;
                    self.drag = None;
                    if response.double_clicked() {
                        self.add_cue(editor, from);
                    }
                }
            }
        }
        let Some(Drag::Cue { start, edge, offset }) = self.drag else {
            return pressed.or(pointer).is_some_and(on_row);
        };
        if let Some(p) = pointer
            && (response.dragged() || response.drag_stopped())
        {
            let (t, near) = (self.time(area, p.x), self.near());
            let mut now = start;
            editor.gesture(response.id, |project| {
                let Some(i) = project.subtitles.iter().position(|c| c.start == start) else {
                    return;
                };
                let cue = project.subtitles[i].clone();
                match edge {
                    None => {
                        now = project
                            .move_cue(i, project.snap(t - offset, near, &[], &[]))
                            .unwrap_or(start);
                    }
                    Some(edge) => {
                        let to = project.snap(t, near, &[], &[]);
                        let (from, until) = match edge {
                            Edge::Start => (to, cue.end()),
                            Edge::End => (cue.start, to),
                        };
                        project.set_cue(i, from, until, &cue.text);
                        now = project.subtitles[i].start;
                    }
                }
            });
            self.cue = Some(now);
        }
        if response.drag_stopped() {
            self.drag = None;
            editor.finish_gesture();
        }
        true
    }

    /// The row whose lower line the pointer is on, in the headers.
    fn divider(&self, area: Rect, rows: usize, p: Pos2) -> Option<usize> {
        (p.x < area.left() + HEADER)
            .then(|| (0..rows).find(|&row| (p.y - self.row_top(area, row + 1)).abs() <= 3.0))
            .flatten()
    }

    /// Presses and drags on the tracks and their headers.
    pub(super) fn interact(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        area: Rect,
        rows: &[(usize, String)],
        editor: &mut Editor,
        playhead: &mut Time,
    ) {
        if let Some(p) = response.hover_pos()
            && self.tool == Tool::Select
            && (matches!(self.drag, Some(Drag::Trim { .. } | Drag::Roll { .. }))
                || (self.drag.is_none() && self.hit(area, rows, editor, p).is_some_and(|h| h.1.is_some())))
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        let on_button =
            |p: Pos2| (0..rows.len()).any(|row| self.switch(area, row).contains(p) || self.lock(area, row).contains(p));
        if response.hover_pos().is_some_and(on_button) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let at = Pointed {
            ui,
            response,
            area,
            rows,
        };
        if self.press_header(&at, editor) || self.drag_height(&at, editor) {
            return;
        }
        // A drag starts where the button went down, not where egui noticed the movement.
        let pressed = ui.input(|i| i.pointer.press_origin());
        let pointer = response.interact_pointer_pos();
        if response.drag_started_by(PointerButton::Primary) || response.clicked() {
            let Some(p) = pressed.or(pointer) else { return };
            if !self.begin_drag(&at, editor, p, *playhead) {
                return;
            }
            editor.start_gesture(response.id);
        }
        if let Some(p) = pointer {
            self.apply_drag(&at, editor, playhead, p);
        }
        if response.drag_stopped() || response.clicked() {
            self.drag = None;
            self.marquee = None;
            editor.finish_gesture();
        }
    }

    /// The buttons and the volume bar of the track headers. True when the press was for one of them.
    fn press_header(&mut self, at: &Pointed, editor: &mut Editor) -> bool {
        let Pointed {
            ui,
            response,
            area,
            rows,
        } = *at;
        let clicked = response.interact_pointer_pos().filter(|_| response.clicked());
        let on = |p: Pos2, rect: fn(&Self, Rect, usize) -> Rect| {
            (0..rows.len()).find(|&row| rect(self, area, row).contains(p))
        };
        let sound_row = |p: Pos2, rect: fn(&Self, Rect, usize) -> Rect, grow: f32| {
            (0..rows.len()).find(|&row| {
                editor.project().tracks[rows[row].0].kind == TrackKind::Audio
                    && rect(self, area, row).expand(grow).contains(p)
            })
        };
        if let Some(row) = clicked.and_then(|p| on(p, Self::lock)) {
            let track = rows[row].0;
            editor.edit(|project| project.tracks[track].locked ^= true);
            return true;
        }
        if let Some(row) = clicked.and_then(|p| sound_row(p, Self::solo, 0.0)) {
            let track = rows[row].0;
            editor.edit(|project| project.tracks[track].solo ^= true);
            return true;
        }
        // The volume bar: the press sets the level, a drag goes on from there.
        if (response.drag_started_by(PointerButton::Primary) || response.clicked())
            && let Some(p) = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos())
            && let Some(row) = sound_row(p, Self::volume_bar, 3.0)
        {
            let track = rows[row].0;
            editor.finish_gesture();
            let volume = Self::volume_at(self.volume_bar(area, row), p.x);
            set_volume(editor, response.id, track, volume);
            self.drag = Some(Drag::Volume { track });
            if response.clicked() {
                self.drag = None;
                editor.finish_gesture();
            }
            return true;
        }
        // The switch in a track header turns the track off and on.
        if let Some(row) = clicked.and_then(|p| on(p, Self::switch)) {
            let track = rows[row].0;
            editor.edit(|project| project.tracks[track].muted ^= true);
            return true;
        }
        false
    }

    /// The line under a header: drag it to make every track taller or shorter. True while it is dragged.
    fn drag_height(&mut self, at: &Pointed, editor: &mut Editor) -> bool {
        let Pointed {
            ui,
            response,
            area,
            rows,
        } = *at;
        let pressed_at = ui.input(|i| i.pointer.press_origin());
        if response.drag_started_by(PointerButton::Primary)
            && let Some(row) = pressed_at.and_then(|p| self.divider(area, rows.len(), p))
        {
            editor.finish_gesture();
            self.drag = Some(Drag::Height { row });
        }
        if let Some(Drag::Height { row }) = self.drag {
            if let Some(p) = response.interact_pointer_pos() {
                self.row = ((p.y - area.top() - RULER) / (row + 1) as f32).clamp(ROW, ROW_MAX);
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if response.drag_stopped() {
                self.drag = None;
            }
            return true;
        }
        if response
            .hover_pos()
            .is_some_and(|p| self.divider(area, rows.len(), p).is_some())
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        false
    }

    /// Selects what was pressed at `p` and takes hold of it. False when there is nothing more to do.
    fn begin_drag(&mut self, at: &Pointed, editor: &mut Editor, p: Pos2, playhead: Time) -> bool {
        let Pointed {
            ui,
            response,
            area,
            rows,
        } = *at;
        // Anything still open (a volume slider) is its own undo step.
        editor.finish_gesture();
        let hit = self.hit(area, rows, editor, p);
        let modifiers = ui.input(|i| i.modifiers);
        let in_header = p.x < area.left() + HEADER;
        // The other tools neither select nor move what they are pressed on.
        if !in_header && p.y >= area.top() + RULER {
            match self.tool {
                Tool::Select => {}
                Tool::Razor => {
                    let t = editor
                        .project()
                        .snap(self.time(area, p.x), self.near(), &[], &[playhead]);
                    if let Some(group) = hit.and_then(|h| editor.project().clip(h.0)).map(|c| c.group) {
                        editor.edit(|project| {
                            project.split(t, Some(group));
                        });
                    }
                    self.drag = None;
                    return false;
                }
                Tool::Zoom => {
                    let at = self.time(area, p.x);
                    self.zoom_by(if modifiers.alt { 0.5 } else { 2.0 });
                    self.scroll = at - self.span(p.x - area.left() - HEADER);
                    self.drag = None;
                    return false;
                }
                Tool::Hand => {
                    self.drag = response.drag_started_by(PointerButton::Primary).then_some(Drag::Hand {
                        scroll: self.scroll,
                        x: p.x,
                    });
                    return true;
                }
            }
        }
        match hit {
            // Shift adds a clip to the selection or takes it out.
            Some((clip, _)) if modifiers.shift => {
                if let Some(group) = editor.project().clip(clip).map(|c| c.group) {
                    let before = self.selected.len();
                    self.selected
                        .retain(|&id| editor.project().clip(id).is_some_and(|c| c.group != group));
                    if self.selected.len() == before {
                        self.selected.push(clip);
                    }
                    self.drag = None;
                }
                return false;
            }
            // One of several selected clips takes the others along when dragged. Clicked, it is selected alone.
            Some((clip, None))
                if !response.clicked()
                    && !modifiers.alt
                    && !modifiers.command
                    && editor
                        .project()
                        .clip(clip)
                        .is_some_and(|c| self.selected_groups(editor.project()).contains(&c.group)) => {}
            Some((clip, _)) => self.selected = vec![clip],
            None if p.y >= area.top() + RULER => self.selected.clear(),
            None => {}
        }
        let from = self.time(area, p.x);
        self.drag = match hit {
            _ if in_header => None,
            // Selected, but nothing to drag: not even what is linked to it.
            Some((clip, _)) if editor.project().locked(clip) => None,
            Some((clip, Some(edge))) if modifiers.command => Some(Drag::Roll { clip, edge }),
            Some((clip, Some(edge))) => Some(Drag::Trim { clip, edge, last: None }),
            Some((clip, None)) if modifiers.alt => Some(Drag::Slip { clip, from }),
            Some((clip, None)) if modifiers.command => Some(Drag::Slide { clip, from }),
            Some((clip, None)) => {
                self.carried = self.selected_groups(editor.project());
                let c = editor.project().clip(clip).unwrap();
                Some(Drag::Move {
                    start: c.start,
                    offset: from - c.start,
                })
            }
            None if response.drag_started_by(PointerButton::Primary) && p.y >= area.top() + RULER => {
                Some(Drag::Marquee { from: p })
            }
            None => Some(Drag::Scrub),
        };
        self.grabbed = self.drag.and_then(|drag| {
            let id = hit?.0;
            let c = editor.project().clip(id)?;
            let from = match drag {
                Drag::Trim { edge, .. } | Drag::Roll { edge, .. } if edge == Edge::End => c.end(),
                Drag::Slip { .. } => c.source_in,
                _ => c.start,
            };
            Some((id, from))
        });
        if response.clicked() && !matches!(self.drag, Some(Drag::Scrub)) {
            self.drag = None; // a click on a clip only selects it
            let nested = |id: u32| {
                let clip = editor.project().clip(id);
                clip.is_some_and(|c| editor.project().sequence(c.media).is_some())
            };
            if response.double_clicked() && hit.is_some_and(|h| nested(h.0)) {
                self.picked = Some(Pick::Do(Action::OpenSequence));
                ui.ctx().request_repaint();
            }
        }
        true
    }

    /// Moves what is held to where the pointer is.
    fn apply_drag(&mut self, at: &Pointed, editor: &mut Editor, playhead: &mut Time, p: Pos2) {
        let Pointed {
            response, area, rows, ..
        } = *at;
        let Some(drag) = self.drag else { return };
        let (t, near) = (self.time(area, p.x), self.near());
        match drag {
            Drag::Scrub => {
                *playhead = editor.clamp(editor.project().rate.snap(editor.project().snap(t, near, &[], &[])));
            }
            Drag::Move { start, offset } if response.dragged() || response.drag_stopped() => {
                let head = *playhead;
                // The clip that was taken hold of: what is linked to it may be shorter.
                let held = self.grabbed.map(|g| g.0);
                let row = self.row_at(area, p.y);
                editor.drag_clips(response.id, |project| {
                    let groups = &self.carried;
                    let held = held.and_then(|id| {
                        let on = |t: &one_core::Track| t.clip_at(start).filter(|c| c.id == id).map(|c| c.duration);
                        project.tracks.iter().find_map(|t| Some((id, t.kind, on(t)?)))
                    });
                    // Snap whichever edge of the grabbed clip is closer to something.
                    let length = held.map_or(0, |h| h.2);
                    let wanted = (t - offset).max(0);
                    let by_start = project.snap(wanted, near, groups, &[head]) - wanted;
                    // Dragged to the very start it stays there: the end must not pull it back off 0.
                    let by_end = match wanted {
                        0 => 0,
                        _ => project.snap(wanted + length, near, groups, &[head]) - wanted - length,
                    };
                    let nudge = if by_start != 0 && (by_end == 0 || by_start.abs() <= by_end.abs()) {
                        by_start
                    } else {
                        by_end
                    };
                    let to = project.rate.snap(wanted + nudge);
                    // The nearest track that can take it: sound does not go on a picture track.
                    let onto = held.and_then(|(id, kind, _)| {
                        let alike = rows
                            .iter()
                            .enumerate()
                            .filter(|(_, r)| project.tracks[r.0].kind == kind);
                        Some((id, alike.min_by_key(|(i, _)| i.abs_diff(row))?.1.0))
                    });
                    project.moved(groups, to - start, onto).1
                });
            }
            Drag::Marquee { from } => {
                let boxed = Rect::from_two_pos(from, p);
                self.marquee = Some(boxed);
                self.selected = self.clips_in(area, rows, editor, boxed);
            }
            Drag::Hand { scroll, x } => {
                self.scroll = (scroll - self.span(p.x - x)).clamp(0, editor.project().duration());
            }
            // A clip pressed and not moved yet; the others belong to `interact_cues`, `interact_bar` and `drag_height`.
            Drag::Move { .. } | Drag::Cue { .. } | Drag::Pan { .. } | Drag::Height { .. } => {}
            Drag::Volume { track } => {
                if let Some(row) = rows.iter().position(|r| r.0 == track) {
                    let volume = Self::volume_at(self.volume_bar(area, row), p.x);
                    set_volume(editor, response.id, track, volume);
                }
            }
            Drag::Roll { clip, edge } => editor.drag_clips(response.id, |project| project.rolled(clip, edge, t)),
            // The picture follows the pointer, so dragging left shows later material.
            Drag::Slip { clip, from } => editor.drag_clips(response.id, |project| {
                // The source moves by what the clip shows over that stretch, backwards on a reversed clip.
                let speed = project.clip(clip).map_or(one_core::NORMAL, |c| c.speed);
                project.slipped(clip, one_core::sped(from - t, speed))
            }),
            Drag::Slide { clip, from } => editor.drag_clips(response.id, |project| project.slid(clip, t - from)),
            Drag::Trim { clip, edge, last } => {
                let head = *playhead;
                if editor.dragging() && last == Some((t, near, head)) {
                    return;
                }
                editor.drag_trim(response.id, clip, edge, t, near, head);
                self.drag = Some(Drag::Trim {
                    clip,
                    edge,
                    last: Some((t, near, head)),
                });
            }
        }
    }

    /// Files dragged from the media list: where they would land while over the timeline, laid there one after another
    /// when let go. On an empty timeline they start the film; otherwise they go over it, like "위에 겹치기".
    pub(super) fn take_drop(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        area: Rect,
        editor: &mut Editor,
        head: Time,
    ) {
        let at = |s: &Self, editor: &Editor| {
            let x = ui
                .input(|i| i.pointer.interact_pos())
                .map_or(area.left() + HEADER, |p| p.x);
            editor.project().snap(s.time(area, x).max(0), s.near(), &[], &[head])
        };
        self.drop_at = response.dnd_hover_payload::<Vec<u32>>().map(|_| at(self, editor));
        if let Some(media) = response.dnd_release_payload::<Vec<u32>>() {
            let mut t = at(self, editor);
            editor.edit(|p| {
                let empty = p.duration() == 0;
                for &id in media.iter() {
                    if empty {
                        p.append(id);
                    } else if let Some(group) = p.overlay(id, t) {
                        t = p.group(group).map(|c| c.end()).max().unwrap_or(t);
                    }
                }
            });
        }
    }

    /// The groups of the selected clips, one for each clip.
    pub(crate) fn selected_groups(&self, project: &one_core::Project) -> Vec<u32> {
        let selected: HashSet<u32> = self.selected.iter().copied().collect();
        let clips = project.clips().filter(|c| selected.contains(&c.id));
        // No further than the last of them: a long film has many thousands of clips.
        clips.take(selected.len()).map(|c| c.group).collect()
    }

    /// The clips that the box touches.
    fn clips_in(&self, area: Rect, rows: &[(usize, String)], editor: &Editor, boxed: Rect) -> Vec<u32> {
        let mut found = Vec::new();
        // Bottom row first: the last one selected is what the panels show, and that is the top picture.
        for (row, &(track, _)) in rows.iter().enumerate().rev() {
            let top = self.row_top(area, row);
            if top > boxed.bottom() || top + self.row < boxed.top() {
                continue;
            }
            for c in self.reaching(area, &editor.project().tracks[track], boxed.left(), boxed.right()) {
                if self.x(area, c.start) <= boxed.right() && self.x(area, c.end()) >= boxed.left() {
                    found.push(c.id);
                }
            }
        }
        found
    }
}
