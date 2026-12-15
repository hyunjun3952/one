#![cfg_attr(all(windows, not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod angles;
mod bundle;
mod chrome;
mod editor;
mod export_panel;
mod gpu;
mod inspector;
mod job;
mod keys;
mod layout;
mod line;
mod matte;
mod media_panel;
mod motion;
mod palette;
mod playback;
mod presets;
mod quick;
mod record;
mod sound;
mod source;
mod studio;
mod subtitles;
mod thumb;
mod timeline;
mod versions;

use editor::Editor;
use eframe::egui::{self, Color32, vec2};
use export_panel::{Form, Queue, Running};
use keys::{Action, Keymap};
use layout::Kept as _;
use layout::Layout;
use media_panel::Job;
use one_core::{Copied, Edge, Project, Time, TrackKind, load};
use playback::{Errors, Player, Preview, Proxies, Quality};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use timeline::{Peaks, Timeline};

/// What an empty preview asks the user to do.
#[derive(Debug, PartialEq)]
enum NextStep {
    Import,
    /// Put this file on the empty timeline.
    Add(u32),
}

struct App {
    data: PathBuf,
    editor: Editor,
    timeline: Timeline,
    playhead: Time,
    /// The file of the media list shown in place of the timeline.
    source: Option<source::Source>,
    player: Option<Player>,
    /// Speed to go back to once a drag that stopped playback ends.
    resume: Option<i32>,
    preview: Preview,
    /// What the preview was last asked for.
    requested: Option<(u64, i64)>,
    keys: Keymap,
    /// The action waiting for its new shortcut.
    rebinding: Option<Action>,
    keys_window: bool,
    /// Whether there is a microphone, and when that was last asked.
    microphone: bool,
    microphone_asked: Option<std::time::Instant>,
    /// What the shortcut window is narrowed to.
    keys_search: String,
    /// Playing between the in and out points goes round.
    looping: bool,
    /// Thirds and a safe box over the preview.
    guides: bool,
    /// What is typed in the command palette; None when it is closed.
    palette: Option<String>,
    /// What the palette ran lately, latest first.
    palette_recent: Vec<Action>,
    proxies: Proxies,
    use_proxies: bool,
    /// Media whose proxy is being made.
    making: std::collections::HashSet<u32>,
    /// Threads that hold video decoders, waited for on exit.
    decoding: Vec<std::thread::JoinHandle<()>>,
    /// Thumbnails, waveforms and proxies, each made one file at a time.
    pictures: line::Line,
    waves: line::Line,
    proxying: line::Line,
    quitting: Arc<AtomicBool>,
    errors: Errors,
    /// For background threads to ask for a redraw.
    ctx: egui::Context,
    copied: Copied,
    language: String,
    /// Subtitles are on the timeline and something is about to replace them.
    ask_replace: Option<subtitles::Replace>,
    /// Playhead, selection and in and out marks to come back to, one for each sequence that was opened.
    returns: Vec<(Time, Vec<u32>, timeline::Marks)>,
    message: String,
    /// When the current message first showed in the status line.
    message_since: Option<std::time::Instant>,
    jobs: (Sender<Job>, Receiver<Job>),
    thumbnails: timeline::Thumbnails,
    peaks: Peaks,
    search: String,
    media_order: media_panel::Order,
    /// Media whose thumbnail and waveform were already asked for: the path, the analysis, and whether the
    /// file was missing then.
    analyzed: HashMap<u32, (PathBuf, u64, bool)>,
    /// Analyses started so far, to tell the results of an old one from a new one.
    analyses: u64,
    export_window: Option<Form>,
    /// Inspector sections that were folded away.
    closed: Vec<String>,
    export: Option<Running>,
    queue: Queue,
    overlay: subtitles::Overlay,
    listening: Option<subtitles::Listening>,
    fetching: Option<subtitles::Fetching>,
    /// The speech request that waits for the download to be agreed to.
    ask_fetch: Option<subtitles::Purpose>,
    script: Option<subtitles::Script>,
    mixer_window: bool,
    show_media: bool,
    bundling: Option<bundle::Bundling>,
    /// Stabilizing or tracking in the background.
    motion: Option<motion::Analysis>,
    /// Finding the person for background removal.
    matting: Option<matte::Removing>,
    presets: presets::Presets,
    /// What is typed in the name fields of the preset rows.
    preset_name: String,
    style_name: String,
    quality: Quality,
    /// The layout as last written to disk.
    saved_layout: Layout,
    /// The preferences as last written.
    saved_prefs: layout::Prefs,
    /// Size of the whole interface, in percent.
    zoom: u16,
    /// Panel sizes as last measured (timeline height, media width, properties width).
    sizes: [u16; 3],
    show_inspector: bool,
    /// A colour of the subtitles is being dragged in the picker.
    picking: bool,
    silence_window: Option<sound::Silence>,
    /// The text of the thumbnail window, while it is open.
    thumbnail_title: Option<String>,
    /// The name field of the versions window, while it is open.
    versions_name: Option<String>,
    recording: Option<record::Recording>,
    scopes: bool,
    /// The window of multicam angles, and its decoding thread while it is open.
    angles: bool,
    angle_grid: Option<angles::Grid>,
    /// The waveform and vectorscope textures.
    scope_images: Option<[egui::TextureHandle; 2]>,
    /// Which curve the inspector shows: all, red, green, blue.
    curve: usize,
    /// Only the picture and the transport, over the whole screen.
    fullscreen: bool,
    /// What the window was last told.
    fullscreen_sent: bool,
    /// Why closing the window was held back, while the question is on screen.
    quit_question: Option<String>,
    /// The user chose to close all the same.
    quit_confirmed: bool,
    /// The silences found last, with the revision and settings they are for.
    silences: Option<sound::Found>,
    /// The picture and canvas the scopes show.
    measured: Option<(playback::Layers, (u32, u32))>,
}

impl App {
    fn new(ctx: &egui::Context, data: PathBuf) -> Self {
        let (editor, error) = Editor::restore(&data);
        let errors: Errors = Arc::new(Mutex::new(error));
        let layout = Layout::load(&data);
        let mut app = Self {
            ctx: ctx.clone(),
            copied: Default::default(),
            language: "ko".to_owned(),
            ask_replace: None,
            returns: Vec::new(),
            bundling: None,
            motion: None,
            matting: None,
            presets: presets::Presets::load(&data),
            preset_name: String::new(),
            style_name: String::new(),
            quality: Quality::Auto,
            saved_layout: layout,
            sizes: layout.sizes,
            keys: Keymap::load(&data),
            rebinding: None,
            keys_window: false,
            microphone: true,
            microphone_asked: None,
            keys_search: String::new(),
            guides: false,
            looping: false,
            palette: None,
            palette_recent: Vec::new(),

            saved_prefs: Default::default(),
            zoom: 100,
            proxies: Default::default(),
            use_proxies: true,
            making: Default::default(),
            decoding: Vec::new(),
            pictures: Default::default(),
            waves: Default::default(),
            proxying: Default::default(),
            quitting: Default::default(),
            data,
            editor,
            timeline: Timeline::default(),
            playhead: 0,
            source: None,
            player: None,
            resume: None,
            preview: Preview::new(ctx.clone(), errors.clone()),
            requested: None,
            errors,
            message: String::new(),
            message_since: None,
            jobs: channel(),
            thumbnails: HashMap::new(),
            peaks: Peaks::new(),
            search: String::new(),
            media_order: Default::default(),
            analyzed: Default::default(),
            analyses: 0,
            export_window: None,
            closed: Vec::new(),
            export: None,
            queue: Default::default(),
            overlay: Default::default(),
            listening: None,
            fetching: None,
            ask_fetch: None,
            script: None,
            mixer_window: false,
            show_media: true,
            show_inspector: true,
            picking: false,
            silence_window: None,
            thumbnail_title: None,
            versions_name: None,
            recording: None,
            scopes: false,
            angles: false,
            angle_grid: None,
            scope_images: None,
            curve: 0,
            fullscreen: false,
            fullscreen_sent: false,
            quit_question: None,
            quit_confirmed: false,
            silences: None,
            measured: None,
        };
        app.apply_layout(layout);
        app.apply_prefs(layout::Prefs::load(&app.data));
        app
    }

    fn fail(&self, message: String) {
        *self.errors.lock().unwrap() = Some(message);
    }

    fn pause(&mut self) {
        // The clock stops between two frames: stay on the one on screen, where a cut or a mark lands.
        if self.player.take().is_some() {
            let rate = self.watched().rate;
            let at = rate.frame_time(rate.frame_at(self.head()));
            *self.head_mut() = at;
        }
        self.resume = None;
    }

    /// Playback holds a copy of the project: an edit made while playing restarts it.
    fn follow_edits(&mut self, seen: u64) {
        self.keep_source();
        if seen != self.editor.revision {
            self.playhead = self.editor.clamp(self.playhead);
            // A source plays a project of its own, which no edit changes.
            let speed = self.player.as_ref().map(|p| p.speed).or(self.resume);
            let speed = speed.filter(|_| self.source.is_none());
            // A take is lined up with the playback it started with: that plays on, as it was.
            if speed.is_some() && self.recording.is_none() {
                self.pause();
                self.resume = speed;
            }
        }
        // A drag changes the project on every frame: do not reopen the audio device each time.
        if !self.editor.dragging()
            && let Some(speed) = self.resume.take()
            && (speed < 0 || !self.at_end())
        {
            self.play(speed);
        }
    }

    /// Moves the playhead with playback. Returns whether it is still playing.
    fn follow_player(&mut self) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        let (t, speed, lost) = (player.now(), player.speed, player.device_lost());
        let duration = self.watched().duration();
        if lost {
            self.pause();
        } else if t >= duration || t <= 0 && speed < 0 {
            *self.head_mut() = t.clamp(0, duration);
            self.pause();
        } else {
            *self.head_mut() = t;
            return true;
        }
        false
    }

    fn play(&mut self, speed: i32) {
        if self.watched().duration() == 0 {
            return;
        }
        if speed > 0 && self.at_end() {
            *self.head_mut() = 0;
        }
        let cycle = self.cycle_for(self.head(), speed, self.recording.is_some());
        self.player = Some(Player::start(
            self.watched_snapshot(),
            self.head(),
            speed,
            cycle,
            self.errors.clone(),
        ));
    }

    /// A take is one straight clip, so the picture it is spoken over does not go round.
    fn cycle_for(&self, start: Time, speed: i32, recording: bool) -> Option<(Time, Time)> {
        let looping = self.looping && !recording;
        cycle(looping, self.marks(), self.watched().duration(), start, speed)
    }

    fn restart_loop(&mut self) {
        if self.looping {
            self.restart();
        }
    }

    /// Starts playing again from here, so that a changed loop or in and out point takes hold.
    fn restart(&mut self) {
        if self.player.is_some() {
            self.seek(self.head());
        }
    }

    fn speed(&self) -> i32 {
        self.player.as_ref().map_or(0, |p| p.speed)
    }

    fn toggle_play(&mut self) {
        if self.player.is_some() {
            self.pause()
        } else {
            self.play(1)
        }
    }

    /// On the last frame or past it: playing forwards from here would start over.
    fn at_end(&self) -> bool {
        self.head() >= self.watched().duration() - self.watched().rate.frame_time(1)
    }

    fn seek(&mut self, t: Time) {
        let speed = self.speed();
        self.pause();
        let p = self.watched();
        let at = p.rate.snap(t.max(0)).clamp(0, p.duration());
        *self.head_mut() = at;
        if speed < 0 || speed > 0 && !self.at_end() {
            self.play(speed);
        }
    }

    fn step(&mut self, frames: i64) {
        let rate = self.watched().rate;
        self.pause();
        let at = rate.frame_time(rate.frame_at(self.head()) + frames);
        *self.head_mut() = at.clamp(0, self.watched().duration());
    }

    fn copy(&mut self) {
        let copied = self.editor.project.copy_clips(&self.timeline.selected);
        if copied.is_empty() {
            return;
        }
        self.copied = copied;
        // Ctrl+V reaches the app only while the system clipboard holds some text.
        self.ctx.copy_text("one 클립".to_owned());
        self.message = "클립을 복사했습니다".to_owned();
    }

    fn paste_at(&mut self, at: Time) {
        let copied = self.copied.clone();
        self.pause();
        let mut new = Vec::new();
        self.editor.edit(|p| new = p.paste(&copied, at));
        self.timeline.cue = None;
        self.timeline.selected = new;
    }

    /// The selection again, right after it.
    fn duplicate(&mut self) {
        let p = &self.editor.project;
        let groups: Vec<u32> = self
            .timeline
            .selected
            .iter()
            .filter_map(|&id| Some(p.clip(id)?.group))
            .collect();
        let Some(end) = p.clips().filter(|c| groups.contains(&c.group)).map(|c| c.end()).max() else {
            return;
        };
        // Not through the clipboard: what was copied before stays.
        let copied = p.copy_clips(&self.timeline.selected);
        let kept = std::mem::replace(&mut self.copied, copied);
        self.paste_at(end);
        self.copied = kept;
    }

    /// The clip clicked or chosen last.
    fn selected_clip(&self) -> Option<u32> {
        let p = &self.editor.project;
        self.timeline
            .selected
            .iter()
            .rev()
            .copied()
            .find(|&id| p.clip(id).is_some())
    }

    fn selected_group(&self) -> Option<u32> {
        self.selected_clip()
            .and_then(|id| self.editor.project.clip(id))
            .map(|c| c.group)
    }

    /// What slip, slide and roll act on: the selection, else the picture under the playhead.
    fn target(&self) -> Option<u32> {
        self.selected_clip()
            .or_else(|| self.editor.project.visible(self.playhead).map(|c| c.id))
    }

    /// Selects the clips under the playhead one after another, top picture first.
    fn select_at_playhead(&mut self) {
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
    }

    /// Selects every clip that reaches past `t`, but those on locked tracks.
    fn select_from(&mut self, t: Time) {
        let open = self.editor.project.tracks.iter().filter(|x| !x.locked);
        let clips = open.flat_map(|x| &x.clips).filter(|c| c.end() > t);
        self.timeline.selected = clips.map(|c| c.id).collect();
        self.timeline.cue = None;
    }

    /// Takes the marked part out of the timeline and pulls the rest together.
    fn ripple_marks(&mut self) {
        if self.timeline.marks == (None, None) {
            return;
        }
        let (from, to) = export_panel::ranged(&self.editor.project, self.timeline.marks);
        if to > from {
            self.cut_ranges(&[(from, to)]);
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

    fn delete(&mut self, ripple: bool) {
        if self.timeline.cue.is_some() && self.timeline.selected.is_empty() {
            return self.delete_cue();
        }
        let p = &self.editor.project;
        let mut groups: Vec<u32> = self
            .timeline
            .selected
            .iter()
            .filter_map(|&id| Some(p.clip(id)?.group))
            .collect();
        groups.sort_unstable();
        groups.dedup();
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

    /// The nearest point before or after the playhead.
    fn jump(&mut self, points: impl Iterator<Item = Time>, forward: bool) {
        let here = self.head();
        let found = if forward {
            points.filter(|&t| t > here).min()
        } else {
            points.filter(|&t| t < here).max()
        };
        if let Some(t) = found {
            self.seek(t);
        }
    }

    /// Moves the cut of the target clip that is nearest to the playhead onto it.
    fn roll_here(&mut self) {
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

    /// Everything a shortcut or a button can do.
    fn run(&mut self, action: Action) {
        // The timeline is not what is on screen: nothing may edit it unseen.
        if self.source.is_some() && !chrome::in_source(action) {
            return;
        }
        let t = self.head();
        let rate = self.watched().rate;
        let frame = rate.frame_time(1);
        let second = ((rate.num + rate.den / 2) / rate.den) as i64;
        let (group, target) = (self.selected_group(), self.target());
        let cuts = || self.watched().clips().flat_map(|c| [c.start, c.end()]);
        match action {
            Action::PlayPause => self.toggle_play(),
            Action::Forward | Action::Backward => {
                let speed = faster(self.speed(), if action == Action::Forward { 1 } else { -1 });
                if self.player.is_some() {
                    self.pause();
                }
                self.play(speed);
            }
            Action::Stop => self.pause(),
            Action::StepBack => self.step(-1),
            Action::StepForward => self.step(1),
            Action::SecondBack => self.step(-second),
            Action::SecondForward => self.step(second),
            Action::PreviousCut | Action::NextCut => {
                let points: Vec<Time> = cuts().chain([0]).collect();
                self.jump(points.into_iter(), action == Action::NextCut);
            }
            Action::PreviousMarker | Action::NextMarker => {
                let points: Vec<Time> = self.watched().markers.iter().map(|m| m.at).collect();
                self.jump(points.into_iter(), action == Action::NextMarker);
            }
            Action::Home => self.seek(0),
            Action::End => self.seek(self.watched().duration()),
            Action::Split => self.editor.edit(|p| {
                p.split(t, None);
            }),
            Action::TrimStart | Action::TrimEnd => {
                let side = if action == Action::TrimStart {
                    Edge::Start
                } else {
                    Edge::End
                };
                let mut from = None;
                self.pause();
                self.editor.edit(|p| from = p.ripple_trim(t, side));
                if let Some(from) = from {
                    self.timeline.selected.clear();
                    self.seek(from);
                }
            }
            Action::SelectAtPlayhead => self.select_at_playhead(),
            Action::RippleDelete => self.delete(true),
            Action::Delete => self.delete(false),
            Action::RippleMarks => self.ripple_marks(),
            Action::CloseGap => self.close_gap(t),
            Action::SelectAll => self.select_from(0),
            Action::SelectAfter => self.select_from(t),
            Action::Copy => self.copy(),
            Action::Paste => self.paste_at(t),
            Action::Duplicate => self.duplicate(),
            Action::Roll => self.roll_here(),
            Action::SlipBack | Action::SlipForward => {
                let by = if action == Action::SlipBack { -frame } else { frame };
                if let Some(id) = target {
                    self.editor.edit(|p| {
                        p.slip(id, by);
                    });
                }
            }
            Action::SlideBack | Action::SlideForward => {
                let by = if action == Action::SlideBack { -frame } else { frame };
                if let Some(id) = target {
                    self.editor.edit(|p| {
                        p.slide(id, by);
                    });
                }
            }
            Action::LayerUp | Action::LayerDown => {
                let by = if action == Action::LayerUp { 1 } else { -1 };
                if let Some(group) = group {
                    self.editor.edit(|p| {
                        p.shift_track(group, by);
                    });
                }
            }
            Action::AddVideoTrack | Action::AddAudioTrack if self.can(action) => {
                let kind = if action == Action::AddVideoTrack {
                    TrackKind::Video
                } else {
                    TrackKind::Audio
                };
                self.editor.edit(|p| {
                    p.add_track(kind);
                });
            }
            Action::AddVideoTrack | Action::AddAudioTrack => self.message = "트랙은 종류마다 16개까지입니다.".into(),
            Action::RemoveEmptyTracks => {
                self.editor.edit(|p| {
                    p.remove_empty_tracks();
                });
            }
            Action::Link => {
                let clips = self.timeline.selected.clone();
                self.editor.edit(|p| {
                    p.link(&clips);
                });
            }
            Action::Unlink => {
                if let Some(group) = group {
                    self.editor.edit(|p| {
                        p.unlink(group);
                    });
                }
            }
            Action::Marker => self.editor.edit(|p| p.toggle_marker(t)),
            Action::ZoomIn => self.timeline.zoom_by(1.25),
            Action::ZoomOut => self.timeline.zoom_by(0.8),
            Action::UiLarger => self.zoom = (self.zoom + 10).min(*layout::UI_ZOOM.end()),
            Action::UiSmaller => self.zoom = (self.zoom - 10).max(*layout::UI_ZOOM.start()),
            Action::UiReset => self.zoom = 100,
            Action::Loop => {
                self.looping ^= true;
                self.restart();
                self.message = if self.looping {
                    "구간 반복 켬"
                } else {
                    "구간 반복 끔"
                }
                .into();
            }
            Action::Guides => self.guides ^= true,
            Action::Snap => {
                self.timeline.snapping ^= true;
                self.message = if self.timeline.snapping {
                    "자석 켬"
                } else {
                    "자석 끔"
                }
                .into();
            }
            Action::ZoomFit => self.timeline.fit(self.editor.project.duration()),
            Action::Undo => {
                self.pause();
                self.editor.undo();
            }
            Action::Redo => {
                self.pause();
                self.editor.redo();
            }
            Action::Save => self.save(),
            Action::SaveFrame => self.save_frame(),
            Action::AddSubtitle => self.timeline.add_cue(&mut self.editor, t),
            Action::MarkIn => {
                // The playhead lies between frames while playing.
                let t = rate.snap(t);
                let out = self.marks().1.filter(|&o| o > t);
                *self.marks_mut() = (Some(t), out);
                self.restart_loop();
            }
            Action::MarkOut => {
                let t = rate.snap(t);
                let start = self.marks().0.filter(|&i| i < t);
                *self.marks_mut() = (start, (t > 0).then_some(t));
                // Marked while playing: that was the end of the round, go to its start.
                if self.looping && self.speed() > 0 && t > 0 {
                    *self.head_mut() = start.unwrap_or(0);
                }
                self.restart_loop();
            }
            Action::ClearMarks => {
                *self.marks_mut() = (None, None);
                self.restart_loop();
            }
            Action::AddTitle => self.add_title(0),
            Action::AddAdjustment => self.add_adjustment(),
            Action::Nest => self.nest(),
            Action::Unnest => self.unnest(),
            Action::OpenSequence => self.open_sequence(),
            Action::CloseSequence => self.close_sequence(),
            Action::Record => self.toggle_recording(),
            Action::Fullscreen => self.fullscreen ^= true,
            Action::Shortcuts => self.keys_window ^= true,
            Action::Palette => self.palette = self.palette.is_none().then(String::new),
            Action::OpenSource => {
                if let Some(media) = target.and_then(|id| self.editor.project.clip(id)).map(|c| c.media) {
                    self.open_source(media);
                }
            }
            Action::InsertSource => self.take_source(true),
            Action::AppendSource => self.take_source(false),
            Action::CloseSource => self.close_source(),
            Action::MakeMulticam => self.make_multicam(),
            Action::Angle1
            | Action::Angle2
            | Action::Angle3
            | Action::Angle4
            | Action::Angle5
            | Action::Angle6
            | Action::Angle7
            | Action::Angle8
            | Action::Angle9
            | Action::WholeAngle1
            | Action::WholeAngle2
            | Action::WholeAngle3
            | Action::WholeAngle4
            | Action::WholeAngle5
            | Action::WholeAngle6
            | Action::WholeAngle7
            | Action::WholeAngle8
            | Action::WholeAngle9 => self.angle(action),
        }
    }

    fn save_frame(&mut self) {
        let duration = self.editor.project.duration();
        if duration == 0 {
            return;
        }
        self.pause();
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("frame.png")
            .save_file()
        else {
            return;
        };
        let t = self.playhead.min(duration - 1);
        self.save_picture(path, move |project, path| one_media::still(project, t, path));
    }

    /// Writes a picture of the timeline as it is now, off the UI thread: it opens the videos again.
    pub(crate) fn save_picture(
        &mut self,
        path: PathBuf,
        write: impl FnOnce(&Project, &Path) -> anyhow::Result<()> + Send + 'static,
    ) {
        self.message = "그림을 저장하는 중".to_owned();
        let (project, jobs, ctx) = (self.editor.snapshot.clone(), self.jobs.0.clone(), self.ctx.clone());
        // It holds video decoders, so it is waited for on exit.
        self.decoding.push(std::thread::spawn(move || {
            let result = write(&project, &path).map_err(|e| format!("{e:#}"));
            let _ = jobs.send(media_panel::Job::Saved(path, result));
            ctx.request_repaint();
        }));
    }

    fn replace(&mut self, editor: Editor) {
        // Its media ids mean nothing in another project.
        self.copied = Default::default();
        self.returns.clear();
        // The take belongs to the project being left.
        if self.recording.is_some() {
            self.toggle_recording();
        }
        self.close_source();
        self.pause();
        self.angle_grid = None;
        // The old project is saved before it is let go.
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            return self.fail(format!("저장하지 못해 프로젝트를 바꾸지 않았습니다: {e:#}"));
        }
        self.editor = editor;
        let (snapping, row) = (self.timeline.snapping, self.timeline.row);
        self.timeline = Timeline::default();
        (self.timeline.snapping, self.timeline.row) = (snapping, row);
        self.playhead = 0;
        self.requested = None;
        // Revisions start over with the new editor.
        self.silences = None;
        self.thumbnails.clear();
        self.peaks.clear();
        self.analyzed.clear();
        // Work still running for the old project answers to nobody: its media ids mean other files now.
        self.jobs = channel();
        self.proxies = Default::default();
        self.making.clear();
        // What still waits was for the last project.
        self.end_lines();
        self.listening = None;
        // Their results would be put on whatever has the same ids in the next project.
        self.motion = None;
        self.matting = None;
        self.script = None;
        self.ask_fetch = None;
        self.ask_replace = None;
        // The download goes on, but what it was for was in the old project.
        if let Some(job) = &mut self.fetching {
            job.then = None;
        }
    }

    fn project_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new().add_filter("one 프로젝트", &["json"])
    }

    fn new_project(&mut self) {
        if let Some(path) = self.project_dialog().set_file_name("새 프로젝트.one.json").save_file() {
            self.new_project_at(path);
        }
    }

    fn new_project_at(&mut self, path: PathBuf) {
        // Replace first: it saves the old project, and the new one must be written (and remembered) last.
        self.replace(Editor::new(Project::default(), path));
        self.save();
    }

    fn open_project(&mut self) {
        if let Some(path) = self.project_dialog().pick_file() {
            self.open_project_at(path);
        }
    }

    fn open_project_at(&mut self, path: PathBuf) {
        match load(&path) {
            Ok(p) => {
                self.replace(Editor::new(p, path));
                if let Err(e) = self.editor.save_now(&self.data) {
                    self.fail(format!("{e:#}"));
                }
            }
            Err(e) => self.fail(format!("열 수 없습니다: {e:#}")),
        }
    }

    fn save_as(&mut self) {
        if let Some(path) = self.project_dialog().set_file_name("project.one.json").save_file() {
            self.save_as_at(path);
        }
    }

    fn save_as_at(&mut self, path: PathBuf) {
        let old = std::mem::replace(&mut self.editor.path, path);
        if let Err(e) = self.editor.save_now(&self.data) {
            self.editor.path = old;
            self.fail(format!("저장하지 못했습니다: {e:#}"));
        } else {
            self.message = format!("저장했습니다: {}", self.editor.path.display());
        }
    }

    /// Ends an undo step whose control was let go without saying so, as a colour picker does.
    fn release_gesture(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            self.editor.finish_gesture();
        }
    }

    fn save(&mut self) {
        match self.editor.save_now(&self.data) {
            Ok(()) => self.message = format!("저장했습니다: {}", self.editor.path.display()),
            Err(e) => self.fail(format!("저장하지 못했습니다: {e:#}")),
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.rebinding {
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*modifiers, *key)),
                    _ => None,
                })
            });
            if let Some((modifiers, key)) = pressed {
                ctx.input_mut(|i| i.consume_key(modifiers, key));
                self.rebinding = None;
                if key != egui::Key::Escape {
                    self.keys.bind(action, (modifiers, key));
                    self.save_keys();
                }
            }
            return;
        }
        // Before anything that holds keys back: leaving full screen must always work.
        if self.fullscreen && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.fullscreen = false;
        }
        // Escape in a text field or an open list is theirs first.
        if !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && self.close_window(ctx)
        {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        // An edit in the middle of a drag would be applied twice by the drag.
        if ctx.egui_wants_keyboard_input() || ctx.input(|i| i.pointer.primary_down()) {
            return;
        }
        // The window system turns Ctrl+C, Ctrl+V, Ctrl+X and (on Windows) Shift+Delete into events of their
        // own: they are those keys again here, with whether the key was held with Shift rather than Ctrl.
        let clipboard = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Copy => Some((egui::Key::C, false)),
                egui::Event::Paste(_) => Some((egui::Key::V, false)),
                egui::Event::Cut if i.modifiers.shift => Some((egui::Key::Delete, true)),
                egui::Event::Cut => Some((egui::Key::X, false)),
                _ => None,
            })
        });
        for (action, (modifiers, key)) in self.keys.by_specificity() {
            // The timeline is out of sight in full screen: only watching keys work there.
            if self.fullscreen && !chrome::watches(action) {
                continue;
            }
            let held = |shift| {
                if shift {
                    modifiers.shift_only()
                } else {
                    modifiers.command_only()
                }
            };
            // Escape closes an open list before it leaves the source.
            if action == Action::CloseSource && (self.source.is_none() || egui::Popup::is_any_open(ctx)) {
                continue;
            }
            if ctx.input_mut(|i| i.consume_key(modifiers, key))
                || clipboard.is_some_and(|(k, shift)| k == key && held(shift))
            {
                self.run(action);
            }
        }
    }

    /// Holds the window open when closing it would lose an export or the last edits.
    fn ask_before_close(&mut self, ctx: &egui::Context) {
        if self.quit_confirmed || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        self.editor.finish_gesture();
        let mut why = Vec::new();
        if self.export.is_some() || !self.queue.is_empty() {
            why.push("내보내는 중입니다. 끝내면 내보내기가 취소됩니다.".to_owned());
        }
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            why.push(format!(
                "프로젝트를 저장하지 못했습니다. 끝내면 마지막 편집이 사라집니다: {e:#}"
            ));
        }
        if why.is_empty() {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        // Asked from the task bar, the window may be out of sight.
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.quit_question = Some(why.join("\n"));
    }

    fn quit_ui(&mut self, ctx: &egui::Context) {
        let Some(why) = self.quit_question.clone() else { return };
        let (mut quit, mut stay) = (false, false);
        chrome::dialog(ctx, "끝낼까요?").show(ctx, |ui| {
            ui.label(why);
            chrome::footer(ui, |ui| {
                stay = ui.add(chrome::primary("계속 작업")).clicked();
                quit = ui.button("그래도 끝내기").clicked();
            });
        });
        if quit {
            self.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if quit || stay {
            self.quit_question = None;
        }
    }

    /// Closes one dialog or tool window. False when none is open.
    /// Windows of running work are left out: a stray Escape must not cancel it.
    /// The one in front first.
    fn close_window(&mut self, ctx: &egui::Context) -> bool {
        // Back to front.
        let layers: Vec<egui::Id> = ctx.memory(|m| m.layer_ids().map(|l| l.id).collect());
        // Each window by its title, which is its id, and how to close it.
        type Close = fn(&mut App);
        let windows: [(&str, bool, Close); 12] = [
            ("끝낼까요?", self.quit_question.is_some(), |a| {
                a.quit_question = None
            }),
            ("내보내기", self.export_window.is_some(), |a| a.export_window = None),
            ("썸네일 만들기", self.thumbnail_title.is_some(), |a| {
                a.thumbnail_title = None
            }),
            ("무음 삭제", self.silence_window.is_some(), |a| {
                a.silence_window = None
            }),
            ("버전", self.versions_name.is_some(), |a| a.versions_name = None),
            ("음성 인식 구성 요소", self.ask_fetch.is_some(), |a| {
                a.ask_fetch = None
            }),
            ("자막 바꾸기", self.ask_replace.is_some(), |a| a.ask_replace = None),
            ("대본으로 편집", self.script.is_some(), |a| a.script = None),
            ("단축키", self.keys_window, |a| a.keys_window = false),
            ("믹서", self.mixer_window, |a| a.mixer_window = false),
            ("스코프", self.scopes, |a| a.scopes = false),
            ("멀티캠 각도", self.angles, |a| a.angles = false),
        ];
        // Reversed, so that of those not drawn yet the first in the list wins.
        let front = windows.iter().rev().filter(|w| w.1).max_by_key(|w| {
            layers
                .iter()
                .position(|&id| id == egui::Id::unique(Some(std::borrow::Cow::Borrowed(w.0))))
        });
        front.map(|w| w.2(self)).is_some()
    }

    fn save_keys(&mut self) {
        if let Err(e) = self.keys.save(&self.data) {
            self.fail(format!("단축키를 저장하지 못했습니다: {e}"));
        }
    }

    fn keys_ui(&mut self, ctx: &egui::Context) {
        if !self.keys_window {
            self.rebinding = None;
            return;
        }
        let mut open = true;
        crate::chrome::dialog(ctx, "단축키").open(&mut open).show(ctx, |ui| {
            ui.weak("버튼을 누른 뒤 새 키를 누르세요. Esc는 취소.");
            ui.add(egui::TextEdit::singleline(&mut self.keys_search).hint_text("기능 검색"));
            let wanted = self.keys_search.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                egui::Grid::new("keys").striped(true).show(ui, |ui| {
                    for &action in Action::ALL {
                        if !action.label().to_lowercase().contains(&wanted) {
                            continue;
                        }
                        ui.label(action.label());
                        let text = if self.rebinding == Some(action) {
                            "키를 누르세요".to_owned()
                        } else {
                            let names: Vec<String> = self.keys.of(action).into_iter().map(keys::shown).collect();
                            if names.is_empty() {
                                "없음".to_owned()
                            } else {
                                names.join(", ")
                            }
                        };
                        if ui.button(text).clicked() {
                            self.rebinding = Some(action);
                        }
                        ui.end_row();
                    }
                });
            });
            if crate::chrome::footer(ui, |ui| ui.button("처음 값으로").clicked()) {
                self.keys = Keymap::default();
                self.save_keys();
            }
        });
        self.keys_window = open;
    }

    fn next_step(&self) -> Option<NextStep> {
        let p = &self.editor.project;
        if p.duration() > 0 {
            return None;
        }
        let file = p.media.iter().find(|m| m.generated.is_none());
        Some(file.map_or(NextStep::Import, |m| NextStep::Add(m.id)))
    }

    /// The one thing to do next, in the middle of an empty preview.
    fn next_step_ui(&mut self, ui: &mut egui::Ui, canvas: egui::Rect) {
        let Some(step) = self.next_step() else { return };
        let (text, note) = match step {
            NextStep::Import => ("영상 가져오기", "또는 파일을 이 창에 끌어다 놓으세요"),
            NextStep::Add(_) => ("타임라인에 추가", "가져온 영상을 타임라인에 올리면 편집할 수 있습니다"),
        };
        let button = egui::Button::new(egui::RichText::new(text).size(15.0).color(Color32::from_gray(24)))
            .fill(Color32::from_gray(232));
        let at = egui::Rect::from_center_size(canvas.center(), vec2(200.0, 40.0));
        if ui.put(at, button).clicked() {
            match step {
                NextStep::Import => self.import_dialog(),
                NextStep::Add(id) => self.editor.edit(|p| {
                    p.append(id);
                }),
            }
        }
        ui.painter().text(
            at.center_bottom() + vec2(0.0, 12.0),
            egui::Align2::CENTER_TOP,
            note,
            egui::FontId::proportional(13.0),
            ui.visuals().weak_text_color(),
        );
    }

    /// Lines that help to place things in a picture: the thirds, and a box 5 % in from every side.
    fn guide_lines(canvas: egui::Rect) -> Vec<[egui::Pos2; 2]> {
        let (l, t, r, b) = (canvas.left(), canvas.top(), canvas.right(), canvas.bottom());
        let (w, h) = (canvas.width(), canvas.height());
        let mut lines = Vec::new();
        for i in 1..3 {
            let (x, y) = (l + w * i as f32 / 3.0, t + h * i as f32 / 3.0);
            lines.push([egui::pos2(x, t), egui::pos2(x, b)]);
            lines.push([egui::pos2(l, y), egui::pos2(r, y)]);
        }
        let safe = egui::Rect::from_min_max(
            egui::pos2(l + w * 0.05, t + h * 0.05),
            egui::pos2(r - w * 0.05, b - h * 0.05),
        );
        let c = [
            safe.left_top(),
            safe.right_top(),
            safe.right_bottom(),
            safe.left_bottom(),
        ];
        for i in 0..4 {
            lines.push([c[i], c[(i + 1) % 4]]);
        }
        lines
    }

    fn viewer(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let picture = ui.interact(area, ui.scope_id().with("viewer"), egui::Sense::click());
        let (w, h) = self.watched().size;
        let scale = (area.width() / w as f32).min(area.height() / h as f32);
        let canvas = egui::Rect::from_center_size(area.center(), vec2(w as f32, h as f32) * scale);
        ui.painter().rect_filled(canvas, 0.0, Color32::BLACK);
        let layers = self.preview.layers();
        if !layers.is_empty() {
            gpu::paint(ui.painter(), canvas, (w, h), layers);
        }
        let words = match self.source {
            None => self.paint_subtitle(ui, canvas),
            Some(_) => None,
        };
        if picture.double_clicked() {
            let on_words = picture
                .interact_pointer_pos()
                .zip(words)
                .is_some_and(|(at, r)| r.contains(at));
            // In full screen there is no box to type in.
            if on_words && !self.fullscreen {
                self.edit_cue_at_playhead(ui.ctx());
            } else {
                self.run(Action::Fullscreen);
            }
        }
        if self.guides {
            let stroke = egui::Stroke::new(1.0, Color32::from_white_alpha(110));
            for [a, b] in Self::guide_lines(canvas) {
                ui.painter().line_segment([a, b], stroke);
            }
        }
        if self.source.is_none() {
            self.next_step_ui(ui, canvas);
        }
    }

    /// The transport with the picture above it.
    fn stage(&mut self, ui: &mut egui::Ui) {
        // Black around the picture in full screen, like a player.
        let (behind, margin) = if self.fullscreen {
            (Color32::BLACK, 0)
        } else {
            (chrome::WELL, 12)
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(behind))
            .show(ui, |ui| {
                egui::Panel::bottom("transport")
                    .frame(chrome::bar(chrome::PANEL))
                    .show(ui, |ui| {
                        self.source_bar(ui);
                        self.transport(ui);
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(behind).inner_margin(margin))
                    .show(ui, |ui| self.viewer(ui));
            });
    }

    /// Menus, timeline and side panels.
    fn workspace(&mut self, ui: &mut egui::Ui) {
        // Less on the left: the first menu name sits 10 in from its button's edge.
        let margin = egui::Margin {
            left: 6,
            right: 16,
            top: 12,
            bottom: 12,
        };
        egui::Panel::top("menu")
            .frame(chrome::bar(chrome::PANEL).inner_margin(margin))
            .show(ui, |ui| self.menu_bar(ui));
        self.status_bar(ui);
        self.error_bar(ui);
        // Shorter in a short window, so that the picture keeps its room.
        let (width, height) = (ui.available_width(), ui.available_height());
        // Not in the first frames, when the window has not got its size yet.
        let settled = ui.ctx().cumulative_frame_nr() > 10;
        let (still, saved) = (settled && !ui.input(|i| i.pointer.any_down()), self.sizes);
        let size = |n: usize, fallback: f32| if saved[n] > 0 { saved[n] as f32 } else { fallback };
        let timeline = egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size(size(0, (height * 0.4).clamp(200.0, 300.0)))
            .show(ui, |ui| {
                self.tool_strip(ui);
                self.timeline.actions = self.menu_state();
                let before = self.playhead;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .scroll_source(egui::containers::scroll_area::ScrollSource::SCROLL_BAR)
                    .show(ui, |ui| {
                        self.timeline.show(
                            ui,
                            &mut self.editor,
                            (&self.thumbnails, &self.peaks),
                            &mut self.playhead,
                            self.player.is_some() && self.source.is_none(),
                        );
                    });
                // The user dragged the playhead.
                if self.playhead != before {
                    self.close_source();
                    self.pause();
                }
            });
        // Measured when no button is down, so that a drag does not write the file at every step.
        if still {
            self.sizes[0] = timeline.response.rect.height().round() as u16;
        }
        // A subtitle asked to be typed: the box for it is in the properties.
        self.show_inspector |= self.timeline.type_cue;
        // The panels may be hidden from the View menu, to give the picture the room, and give way in a narrow
        // window.
        let (media_width, inspector_width) = side_panels(
            width,
            (self.show_media, size(1, (width * 0.2).clamp(240.0, 260.0))),
            (self.show_inspector, size(2, (width * 0.22).clamp(240.0, 300.0))),
        );
        if let Some(shown) = media_width {
            // Dragging it wider stops before the middle gets too narrow.
            let beside = if inspector_width.is_some() { INSPECTOR_MIN } else { 0.0 };
            let media = egui::Panel::left("media")
                .default_size(shown)
                .size_range(MEDIA_MIN..=(width - CENTRE_MIN - beside).max(MEDIA_MIN))
                .frame(chrome::side())
                .show(ui, |ui| self.media_list(ui));
            if still {
                self.sizes[1] = media.response.rect.width().round() as u16;
            }
        }
        // Not hidden by a selection, so that the picture does not jump when something is selected.
        if let Some(shown) = inspector_width {
            // What the media list, already laid out, left over.
            let most = (ui.available_width() - CENTRE_MIN).max(INSPECTOR_MIN);
            let inspector = egui::Panel::right("inspector")
                .default_size(shown)
                .size_range(INSPECTOR_MIN..=most)
                .frame(chrome::side())
                .show(ui, |ui| self.inspector(ui));
            if still {
                self.sizes[2] = inspector.response.rect.width().round() as u16;
            }
        }
    }

    // Only errors take a row of their own; other notes sit in the menu bar.
    fn error_bar(&mut self, ui: &mut egui::Ui) {
        let error = self.errors.lock().unwrap().clone();
        if let Some(e) = error {
            egui::Panel::bottom("status").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("닫기").clicked() {
                        *self.errors.lock().unwrap() = None;
                    }
                    ui.colored_label(Color32::LIGHT_RED, e);
                });
            });
        }
    }
}

/// The least width the picture and its transport need between the side panels.
const CENTRE_MIN: f32 = 320.0;

const MEDIA_MIN: f32 = 160.0;
const INSPECTOR_MIN: f32 = 200.0;

/// The widths the side panels get in a window `width` wide, given whether each is on and the width asked
/// for, leaving the middle `CENTRE_MIN`. Too wide is narrowed; None when off or when not even the narrowest
/// fits. The media list goes first, but leaves room for a narrow properties panel.
fn side_panels(width: f32, media: (bool, f32), inspector: (bool, f32)) -> (Option<f32>, Option<f32>) {
    let room = width - CENTRE_MIN;
    let beside = if inspector.0 && room - INSPECTOR_MIN >= MEDIA_MIN {
        INSPECTOR_MIN
    } else {
        0.0
    };
    let media = (media.0 && room >= MEDIA_MIN).then(|| media.1.min(room - beside));
    let room = room - media.unwrap_or(0.0);
    let inspector = (inspector.0 && room >= INSPECTOR_MIN).then(|| inspector.1.min(room));
    (media, inspector)
}

/// The in and out point to go round while playing from `start`, when looping. No out point, an out point
/// before the in point, or nothing left between `start` and the end it is going towards: nothing to go round.
/// Only an out point: round from the start.
fn cycle(
    looping: bool,
    marks: (Option<Time>, Option<Time>),
    duration: Time,
    start: Time,
    speed: i32,
) -> Option<(Time, Time)> {
    let out = marks.1?.min(duration);
    let from = marks.0.unwrap_or(0);
    let ahead = if speed > 0 { start < out } else { start > from };
    (looping && from < out && ahead).then_some((from, out))
}

impl eframe::App for App {
    /// Also runs while the window is hidden, when nothing is drawn.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.export_tick(ctx);
        self.ask_before_close(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        if !dropped.is_empty() {
            self.import(dropped);
        }
        // Asked again now and then: one may be plugged in while the editor is open.
        if self.microphone_asked.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            (self.microphone, self.microphone_asked) = (record::microphone(), Some(std::time::Instant::now()));
        }
        self.keyboard(&ctx);
        self.run_picked();
        self.analyze(&ctx);

        let revision = self.editor.revision;
        // The meters belong to the timeline's tracks, not to a source's.
        let heard = self.player.as_ref().filter(|_| self.source.is_none());
        let peaks = heard.map(Player::peaks).unwrap_or_default();
        if self.timeline.hear(&peaks) {
            ctx.request_repaint();
        }
        if self.follow_player() {
            ctx.request_repaint();
        }

        if self.fullscreen {
            self.error_bar(ui);
        } else {
            self.workspace(ui);
        }
        self.stage(ui);
        if self.fullscreen != self.fullscreen_sent {
            self.fullscreen_sent = self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        self.keys_ui(&ctx);
        self.palette_ui(&ctx);
        self.export_ui(&ctx);
        self.mixer_ui(&ctx);
        self.silence_ui(&ctx);
        self.thumbnail_ui(&ctx);
        self.versions_ui(&ctx);
        self.listening_ui(&ctx);
        self.ask_fetch_ui(&ctx);
        self.ask_replace_ui(&ctx);
        self.fetching_ui(&ctx);
        self.script_ui(&ctx);
        self.bundle_ui(&ctx);
        self.motion_ui(&ctx);
        self.matting_ui(&ctx);
        self.quit_ui(&ctx);
        self.recording_tick(&ctx);
        self.scopes_ui(&ctx);
        self.angles_ui(&ctx);
        self.keep_layout();
        self.keep_prefs();
        self.apply_zoom(&ctx);

        self.release_gesture(&ctx);
        self.follow_edits(revision);
        // Ask for the picture one frame ahead while playing, it is on screen by then.
        let rate = self.watched().rate;
        let wanted = rate.frame_at(self.head()) + self.speed().signum() as i64;
        let wanted = wanted.clamp(0, rate.frame_at((self.watched().duration() - 1).max(0)));
        if self.requested != Some((self.editor.revision, wanted)) {
            self.requested = Some((self.editor.revision, wanted));
            self.preview.request(
                self.watched_snapshot(),
                self.proxies.clone(),
                rate.frame_time(wanted),
                self.speed() > 0,
            );
        }

        if let Err(e) = self.editor.autosave(&self.data) {
            self.fail(format!("자동 저장 실패: {e:#}"));
        }
        if self.editor.pending_save() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }

    fn on_exit(&mut self) {
        if self.recording.is_some() {
            self.toggle_recording();
        }
        self.quitting.store(true, Relaxed);
        self.end_lines();
        self.queue.clear();
        for thread in self.decoding.drain(..) {
            let _ = thread.join();
        }
        if let Some(mut running) = self.export.take() {
            // Let the export remove its partial file.
            running.cancel.store(true, Relaxed);
            if let Some(thread) = running.thread.take() {
                let _ = thread.join();
            }
        }
        self.editor.finish_gesture();
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            eprintln!("save: {e:#}");
        }
        media_panel::prune_proxies(&self.data);
    }
}

/// J and L: start at normal speed, then double up to four times. The other key turns around.
fn faster(speed: i32, direction: i32) -> i32 {
    if speed.signum() == direction {
        (speed * 2).clamp(-4, 4)
    } else {
        direction
    }
}

/// The path kept in the project for an imported file.
fn stored_path(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

fn data_dir() -> PathBuf {
    let var = |k| std::env::var_os(k).map(PathBuf::from);
    var("ONE_DATA_DIR")
        .or_else(|| var("APPDATA").map(|d| d.join("one")))
        .or_else(|| var("XDG_DATA_HOME").map(|d| d.join("one")))
        .or_else(|| var("HOME").map(|d| d.join(".local/share/one")))
        .unwrap_or_else(|| PathBuf::from("one-data"))
}

/// Keeps a second copy of the app off the same data: both would autosave one project. Err when another
/// has it. Where files cannot be locked the app runs without.
fn lock_data(data: &std::path::Path) -> Result<Option<std::fs::File>, ()> {
    let _ = std::fs::create_dir_all(data);
    let Ok(file) = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("lock"))
    else {
        return Ok(None);
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(()),
        Err(std::fs::TryLockError::Error(_)) => Ok(None),
    }
}

fn korean_font(ctx: &egui::Context) {
    let regular = one_media::font_file("Pretendard-Regular.otf")
        .and_then(|p| std::fs::read(p).ok())
        .ok_or(())
        .or_else(|()| std::fs::read("C:/Windows/Fonts/malgun.ttf"))
        .or_else(|_| std::fs::read("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"));
    let Some(bytes) = regular.ok().or_else(one_media::system_font) else {
        eprintln!("no Korean font found");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("ko".into(), egui::FontData::from_owned(bytes).into());
    // Ahead of the built-in face, so that Korean and Latin text share one baseline.
    for (family, faces) in &mut fonts.families {
        let at = if *family == egui::FontFamily::Proportional {
            0
        } else {
            faces.len()
        };
        faces.insert(at, "ko".into());
    }
    ctx.set_fonts(fonts);
}

fn main() -> anyhow::Result<()> {
    one_media::init()?;
    let mut files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // --shot FILE saves the window as a picture after a few seconds and quits (for checking the UI).
    // --open a,b after it first selects a clip or opens windows: see `App::open_for_shot`.
    let (mut shot, mut open) = (None, String::new());
    if let Some(i) = files.iter().position(|a| a == "--shot") {
        let mut rest = files.split_off(i);
        shot = (rest.len() > 1).then(|| rest.remove(1));
        if rest.get(1).is_some_and(|a| a.as_os_str() == "--open") {
            open = rest
                .get(2)
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        }
    }
    // Held until the app ends.
    let Ok(_lock) = lock_data(&data_dir()) else {
        eprintln!("one is already running");
        rfd::MessageDialog::new()
            .set_title("one")
            .set_description("one이 이미 실행 중입니다.")
            .show();
        return Ok(());
    };
    // Beside the program, in the data folder for the user's own, and in the source tree.
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join("fonts")));
    let source = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts"));
    one_media::set_font_dirs(exe.into_iter().chain([data_dir().join("fonts"), source]).collect());
    // Vulkan and DirectX only. The default also tries OpenGL, which on Linux loads Mesa and LLVM: 130 MB of RSS.
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    // Not Vulkan on Windows: NVIDIA's driver takes a window that fills the screen into exclusive full
    // screen, which blanks the display on the way in and out.
    let backends = if cfg!(windows) {
        eframe::wgpu::Backends::DX12
    } else {
        eframe::wgpu::Backends::PRIMARY
    };
    setup.instance_descriptor.backends = eframe::wgpu::Backends::from_env().unwrap_or(backends);
    // Textures as large as the GPU takes, up to 16384, so that a panorama keeps its pixels.
    let usual = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut wanted = usual(adapter);
        wanted.required_limits.max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d.min(16384);
        wanted
    });
    let options = eframe::NativeOptions {
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(setup),
            ..Default::default()
        },
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 600.0])
            .with_title(concat!("one ", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    };
    eframe::run_native(
        "one",
        options,
        Box::new(move |cc| {
            korean_font(&cc.egui_ctx);
            chrome::theme(&cc.egui_ctx);
            let rs = cc.wgpu_render_state.as_ref().ok_or("wgpu renderer required")?;
            one_media::set_picture_max(rs.device.limits().max_texture_dimension_2d);
            rs.renderer
                .write()
                .callback_resources
                .insert(gpu::Nv12::new(&rs.device, rs.target_format));
            let mut app = App::new(&cc.egui_ctx, data_dir());
            app.import(files);
            app.open_for_shot(&open);
            if let Some(file) = shot {
                let ctx = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    let inner = ctx.clone();
                    ctx.request_screenshot(move |image| {
                        let mut ppm = format!("P6 {} {} 255\n", image.width(), image.height()).into_bytes();
                        ppm.extend(image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]));
                        let _ = std::fs::write(&file, ppm);
                        inner.send_viewport_cmd(egui::ViewportCommand::Close);
                    });
                    // An idle window does not redraw, and the picture arrives only with a redraw.
                    loop {
                        ctx.request_repaint();
                        std::thread::sleep(Duration::from_millis(50));
                    }
                });
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod probe;
#[cfg(test)]
mod test_support;

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
