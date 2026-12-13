#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bundle;
mod chrome;
mod editor;
mod export_panel;
mod gpu;
mod inspector;
mod keys;
mod layout;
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
    ask_fetch: Option<(bool, bool)>,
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
        groups.sort_by_key(|&g| std::cmp::Reverse(p.open_group(g).map(|c| c.start).min()));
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
        self.listening = None;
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
        let windows: [(&str, bool, Close); 11] = [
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
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                egui::Grid::new("keys").striped(true).show(ui, |ui| {
                    for &action in Action::ALL {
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
        if picture.double_clicked() {
            self.run(Action::Fullscreen);
        }
        let (w, h) = self.watched().size;
        let scale = (area.width() / w as f32).min(area.height() / h as f32);
        let canvas = egui::Rect::from_center_size(area.center(), vec2(w as f32, h as f32) * scale);
        ui.painter().rect_filled(canvas, 0.0, Color32::BLACK);
        let layers = self.preview.layers();
        if !layers.is_empty() {
            gpu::paint(ui.painter(), canvas, (w, h), layers);
        }
        if self.source.is_none() {
            self.paint_subtitle(ui, canvas);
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
    setup.instance_descriptor.backends = eframe::wgpu::Backends::from_env().unwrap_or(eframe::wgpu::Backends::PRIMARY);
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
mod tests {
    use super::*;
    use one_core::SECOND;

    /// `canonicalize` rewrites the path (on Windows into a `\\\\?\\` form FFmpeg may refuse).
    #[cfg(unix)]
    #[test]
    fn an_import_keeps_the_path_the_user_picked() {
        let dir = std::env::temp_dir().join(format!("one-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("real.mp4"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("real.mp4"), dir.join("picked.mp4")).unwrap();
        assert_eq!(stored_path(dir.join("picked.mp4")), dir.join("picked.mp4"));
        assert!(stored_path("relative.mp4".into()).is_absolute());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_project_is_the_one_opened_next_time() {
        let data = std::env::temp_dir().join(format!("one-new-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data.clone());
        // An edit that autosave has not written yet.
        app.editor.edit(|p| {
            p.add_media("a.mp4".into(), SECOND, None, 1);
        });
        app.new_project_at(data.join("second.one.json"));
        let (next, _) = Editor::restore(&data);
        assert_eq!(next.path, data.join("second.one.json"));
        assert_eq!(
            load(&data.join("project.one.json")).unwrap().media.len(),
            1,
            "the old work is saved"
        );
        std::fs::remove_dir_all(data).unwrap();
    }

    /// WCAG 2 contrast between two colours.
    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let light = |c: egui::Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (hi, lo) = (light(a).max(light(b)), light(a).min(light(b)));
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn the_words_on_the_main_button_can_be_read() {
        let ratio = contrast(egui::Color32::WHITE, chrome::PRIMARY);
        assert!(ratio >= 4.5, "{ratio}");
    }

    #[test]
    fn the_size_of_the_interface_is_changed_by_actions_and_kept() {
        let ctx = egui::Context::default();
        chrome::theme(&ctx);
        let mut app = app("ui-size");
        app.run(Action::UiLarger);
        app.run(Action::UiLarger);
        app.apply_zoom(&ctx);
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        assert_eq!(ctx.zoom_factor(), 1.2);
        app.keep_prefs();
        assert_eq!(layout::Prefs::load(&app.data).zoom, 120);
        for _ in 0..30 {
            app.run(Action::UiSmaller);
        }
        assert_eq!(app.zoom, 80, "it stops before it is too small to read");
        app.run(Action::UiReset);
        assert_eq!(app.zoom, 100);
    }

    #[test]
    fn buttons_that_are_pictures_have_names() {
        let ctx = egui::Context::default();
        chrome::theme(&ctx);
        ctx.enable_accesskit();
        let mut app = app("names");
        let mut output = ctx.run_ui(Default::default(), |ui| {
            app.tool_strip(ui);
            app.transport(ui);
        });
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.unwrap();
        let names: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
        use Action::*;
        for action in [Undo, Redo, Split, PlayPause, Home, End, Fullscreen] {
            assert!(names.contains(&action.label()), "{action:?} in {names:?}");
        }
    }

    fn app(name: &str) -> App {
        let data = std::env::temp_dir().join(format!("one-{name}-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        app.editor.edit(|p| {
            let id = p.add_media("a.mp4".into(), 10 * SECOND, None, 1);
            p.append(id);
        });
        app
    }

    #[test]
    fn a_cut_edit_needs_only_the_keyboard() {
        let mut app = app("keys");
        app.playhead = 4 * SECOND;
        app.run(Action::Split);
        app.playhead = 7 * SECOND;
        app.run(Action::TrimStart);
        assert_eq!((app.playhead, app.editor.project.duration()), (4 * SECOND, 7 * SECOND));
        app.run(Action::PreviousCut);
        assert_eq!(app.playhead, 0);
        app.run(Action::SelectAtPlayhead);
        app.run(Action::RippleDelete);
        assert_eq!(app.editor.project.duration(), 3 * SECOND);
        app.run(Action::Marker);
        assert_eq!(app.editor.project.markers.len(), 1);
    }

    #[test]
    fn a_clip_is_copied_and_pasted_with_the_keys_the_window_turns_into_events() {
        let mut app = app("clipboard");
        app.run(Action::SelectAtPlayhead);
        let ctx = egui::Context::default();
        let press = |app: &mut App, event| {
            let input = egui::RawInput {
                events: vec![event],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
            output.textures_delta.clear();
        };
        press(&mut app, egui::Event::Copy);
        app.playhead = 10 * SECOND;
        // Copying nothing keeps what was copied.
        app.timeline.selected.clear();
        press(&mut app, egui::Event::Copy);
        press(&mut app, egui::Event::Paste("anything".into()));
        assert_eq!(app.editor.project.duration(), 20 * SECOND);
        assert_eq!(app.editor.project.tracks.len(), 2);
    }

    #[test]
    fn a_duplicate_follows_the_selection_and_is_selected() {
        let mut app = app("duplicate");
        app.run(Action::SelectAtPlayhead);
        app.run(Action::Duplicate);
        app.run(Action::Duplicate);
        assert_eq!(app.editor.project.duration(), 30 * SECOND);
        assert_eq!(app.editor.project.tracks.len(), 2);
        let selected = app.selected_clip().unwrap();
        assert_eq!(app.editor.project.clip(selected).unwrap().start, 20 * SECOND);
        app.run(Action::Undo);
        assert_eq!(app.editor.project.duration(), 20 * SECOND);
    }

    #[test]
    fn a_subtitle_is_added_and_deleted_from_the_keyboard() {
        let mut app = app("cue");
        app.playhead = SECOND;
        app.run(Action::AddSubtitle);
        assert_eq!(
            (app.editor.project.subtitles.len(), app.timeline.cue),
            (1, Some(SECOND))
        );
        app.run(Action::RippleDelete);
        assert!(app.editor.project.subtitles.is_empty());
        assert_eq!(app.editor.project.duration(), 10 * SECOND, "no clip was touched");
    }

    #[test]
    fn a_control_dragged_while_playing_does_not_stop_playback_for_good() {
        let mut app = app("adjust");
        app.play(1);
        let before = app.editor.revision;
        app.adjust(|p| p.set_mix(1, Default::default()));
        app.adjust(|p| p.toggle_marker(SECOND));
        app.follow_edits(before);
        app.editor.finish_gesture();
        app.follow_edits(app.editor.revision);
        assert_eq!(app.speed(), 1);
    }

    #[test]
    fn only_the_marked_stretch_is_exported() {
        let mut app = app("range");
        let marked = |app: &App| export_panel::ranged(&app.editor.project, app.timeline.marks);
        app.playhead = 2 * SECOND;
        app.run(Action::MarkIn);
        app.playhead = 5 * SECOND;
        app.run(Action::MarkOut);
        assert_eq!(marked(&app), (2 * SECOND, 5 * SECOND));
        app.run(Action::ClearMarks);
        assert_eq!(app.timeline.marks, (None, None));
        assert_eq!(marked(&app), (0, 10 * SECOND));
    }

    #[test]
    fn silent_stretches_are_cut_from_the_whole_timeline() {
        let mut app = app("silence");
        let mut wave = vec![200u8; 1000];
        wave[300..600].fill(0);
        app.peaks.insert((app.editor.project.media[0].id, 0), wave);
        let found = app.found_silences(&sound::Silence::default()).unwrap();
        assert_eq!(found.len(), 1);
        app.remove_silences(&found);
        assert!((app.editor.project.duration() - (7 * SECOND + 3 * SECOND / 10)).abs() <= SECOND / 30);
        app.editor.undo();
        assert_eq!(app.editor.project.duration(), 10 * SECOND);
    }

    #[test]
    fn a_dissolving_clip_is_selected_only_where_it_is() {
        let mut app = app("select");
        app.editor.edit(|p| {
            *p = Project::default();
            let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 0);
            p.append(id);
            p.split(4 * SECOND, None);
            let second = p.tracks[0].clips[1].id;
            p.set_transition(
                second,
                Some(one_core::Transition {
                    kind: one_core::TransitionKind::Dissolve,
                    duration: SECOND,
                }),
            );
        });
        app.playhead = 4 * SECOND + SECOND / 2;
        app.run(Action::SelectAtPlayhead);
        assert_eq!(app.selected_clip(), Some(app.editor.project.tracks[0].clips[1].id));
    }

    fn video() -> one_core::VideoInfo {
        one_core::VideoInfo {
            width: 1920,
            height: 1080,
            rate: one_core::Rate { num: 60, den: 1 },
        }
    }

    #[test]
    fn a_bad_lut_is_refused_and_the_clip_keeps_its_look() {
        let mut app = app("lut");
        let clip = app.editor.project.tracks[1].clips[0].id;
        let file = std::env::temp_dir().join(format!("one-bad-{}.cube", std::process::id()));
        std::fs::write(&file, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        app.set_lut(clip, file.clone());
        assert!(app.errors.lock().unwrap().is_some());
        assert_eq!(app.editor.project.clip(clip).unwrap().look.lut, None);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn actions_with_nothing_to_act_on_are_off() {
        let data = std::env::temp_dir().join(format!("one-off-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        for action in [Action::Undo, Action::Redo, Action::Split] {
            assert!(!app.can(action), "{action:?}");
        }
        app.editor.edit(|p| {
            let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
            p.append(id);
        });
        assert!(app.can(Action::Undo));
        assert!(!app.can(Action::Split), "the playhead is on the first cut");
        app.playhead = SECOND;
        assert!(app.can(Action::Split));
        app.editor.undo();
        assert!(app.can(Action::Redo));
    }

    /// The texts drawn in a few frames of `draw`, with where each starts.
    fn texts(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<(String, egui::Pos2)> {
        let mut found = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 3000.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, &mut draw);
            output.textures_delta.clear();
            found = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                    _ => None,
                })
                .collect();
        }
        found
    }

    #[test]
    fn menus_panels_and_the_status_line_start_on_one_edge() {
        let mut app = app("edge");
        let ctx = egui::Context::default();
        crate::chrome::theme(&ctx);
        let found = texts(&ctx, |ui| app.workspace(ui));
        let left = |name: &str| found.iter().find(|(t, _)| t == name).unwrap().1.x;
        // A menu name sits inside its button, so its hover fill reaches past the edge.
        assert_eq!((left("파일"), left("미디어"), left("준비됨")), (16.0, 16.0, 16.0));
    }

    fn with_a_clip(name: &str) -> App {
        let mut app = app(name);
        app.editor.edit(|p| {
            *p = Project::default();
            let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
            p.append(id);
        });
        app.timeline.selected = vec![app.editor.project.tracks[0].clips[0].id];
        app
    }

    #[test]
    fn every_inspector_section_offers_its_defaults() {
        let mut app = with_a_clip("defaults");
        let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
        let offered = drawn.iter().filter(|t| t.0 == "기본값으로").count();
        assert_eq!(offered, 5, "speed, picture, sound, transition, colour: {drawn:?}");
    }

    #[test]
    fn inspector_values_stand_in_one_column_after_their_names() {
        let mut app = with_a_clip("columns");
        let drawn = texts(&egui::Context::default(), |ui| app.inspector(ui));
        let left = |name: &str| drawn.iter().find(|t| t.0 == name).map(|t| t.1.x);
        for name in ["속도", "크기 %", "볼륨", "페이드 인", "페이드 아웃"] {
            assert!(left(name).is_some(), "no label {name:?} of its own: {drawn:?}");
        }
        assert_eq!(left("페이드 인"), left("크기 %"));
    }

    #[test]
    fn a_dialog_opens_in_the_middle_with_its_labels_in_front() {
        let mut app = with_a_clip("dialog");
        app.open_export();
        let ctx = egui::Context::default();
        let drawn = texts(&ctx, |ui| app.export_ui(ui.ctx()));
        // The title stands in the middle of its window.
        let title = drawn.iter().find(|t| t.0 == "내보내기").unwrap().1.x;
        assert!((440.0..500.0).contains(&title), "{title}");
        let at = |part: &str| drawn.iter().find(|t| t.0.contains(part)).unwrap().1.x;
        assert!(at("형식") < at("H.264"), "{drawn:?}");
    }

    #[test]
    fn the_add_buttons_say_that_they_add() {
        let mut app = with_a_clip("strip");
        let ctx = egui::Context::default();
        let drawn = texts(&ctx, |ui| app.tool_strip(ui));
        for name in ["제목 추가 ⏷", "자막 추가", "전체 보기"] {
            assert!(drawn.iter().any(|t| t.0 == name), "{name}: {drawn:?}");
        }
    }

    #[test]
    fn a_section_is_put_back_and_a_folded_one_stays_folded() {
        let mut app = with_a_clip("reset");
        let audio = app.editor.project.tracks[1].clips[0].id;
        app.editor.edit(|p| p.set_sound(audio, 0.5, SECOND, SECOND));
        app.reset(inspector::Section::Sound);
        let c = app.editor.project.clip(audio).unwrap();
        assert_eq!((c.volume, c.fade_in, c.fade_out), (1.0, 0, 0));
        app.editor.undo();
        assert_eq!(app.editor.project.clip(audio).unwrap().volume, 0.5);

        let ctx = egui::Context::default();
        let shown = |app: &mut App| texts(&ctx, |ui| app.inspector(ui)).iter().any(|t| t.0 == "볼륨");
        assert!(shown(&mut app));
        app.closed = vec!["소리".to_owned()];
        // A new window, so that the fold is not still on its way.
        let ctx = egui::Context::default();
        assert!(!texts(&ctx, |ui| app.inspector(ui)).iter().any(|t| t.0 == "볼륨"));
    }

    #[test]
    fn the_inspector_draws_every_section_without_changing_the_project() {
        let mut app = app("inspector");
        app.editor.edit(|p| {
            *p = Project::default();
            let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
            p.append(id);
        });
        app.timeline.selected = vec![app.editor.project.tracks[0].clips[0].id];
        let before = app.editor.project.clone();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| app.inspector(ui))
                .textures_delta
                .clear();
        }
        assert_eq!(app.editor.project, before);
    }

    #[test]
    fn the_marker_under_the_playhead_is_shown_in_the_inspector_and_left_alone() {
        let mut app = app("marker");
        app.editor.edit(|p| {
            p.toggle_marker(2 * SECOND);
            p.set_marker(2 * SECOND, one_core::MarkerColor::Blue, "소개");
        });
        app.playhead = 2 * SECOND;
        let before = app.editor.project.clone();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| app.inspector(ui))
                .textures_delta
                .clear();
        }
        assert_eq!(app.editor.project, before);
    }

    /// Recognised and imported times fall between frames.
    #[test]
    fn typing_in_a_subtitle_that_is_off_the_frame_grid_keeps_it_selected() {
        let mut app = app("typing");
        let start = SECOND + 1234;
        app.editor.edit(|p| {
            p.set_cues(vec![one_core::Cue {
                start,
                duration: SECOND,
                text: "a".into(),
                words: Vec::new(),
            }])
        });
        app.timeline.cue = Some(start);
        app.set_cue_text(start, "ab");
        let cue = &app.editor.project.subtitles[0];
        assert_eq!((cue.start, cue.text.as_str()), (start, "ab"));
    }

    #[test]
    fn a_colour_dragged_in_the_picker_is_one_undo_step() {
        let mut app = app("colour");
        for red in [10, 20, 30] {
            let style = one_core::SubtitleStyle {
                color: [red, 0, 0],
                ..Default::default()
            };
            app.pick(Some(style), true);
        }
        app.pick(None, false);
        assert!(!app.editor.dragging());
        app.editor.undo();
        assert_eq!(app.editor.project.style, Default::default());
    }

    #[test]
    fn recognised_speech_does_not_land_on_a_changed_timeline() {
        let mut app = app("stale");
        let heard = app.editor.snapshot.clone();
        let cues = vec![one_core::Cue {
            start: SECOND,
            duration: SECOND,
            text: "말".into(),
            words: Vec::new(),
        }];
        app.editor.edit(|p| p.style.size = 0.1);
        app.recognised(&heard, cues.clone());
        assert_eq!(app.editor.project.subtitles, cues, "the look is not timing");
        app.editor.edit(|p| {
            p.set_cues(Vec::new());
            p.remove_ranges(&[(0, SECOND)]);
        });
        app.recognised(&heard, cues.clone());
        assert!(app.editor.project.subtitles.is_empty());
        let saved = std::fs::read_to_string(app.data.join("speech.srt")).unwrap();
        assert_eq!(one_core::srt::parse(&saved).unwrap(), cues);
        std::fs::remove_dir_all(&app.data).unwrap();
    }

    #[test]
    fn jkl_changes_speed_in_steps() {
        assert_eq!(faster(0, 1), 1);
        assert_eq!(faster(1, 1), 2);
        assert_eq!(faster(4, 1), 4);
        assert_eq!(faster(4, -1), -1);
        assert_eq!(faster(-1, -1), -2);
    }

    #[test]
    fn the_guides_are_the_thirds_and_a_box_five_percent_in() {
        let canvas = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), vec2(300.0, 150.0));
        let lines = App::guide_lines(canvas);
        assert_eq!(lines.len(), 8);
        // The first vertical third.
        assert_eq!(lines[0], [egui::pos2(110.0, 20.0), egui::pos2(110.0, 170.0)]);
        // The box starts 15 px in from the left and 7.5 px from the top.
        assert!(lines.contains(&[egui::pos2(25.0, 27.5), egui::pos2(295.0, 27.5)]));
    }

    #[test]
    fn side_panels_give_way_when_the_middle_would_be_too_narrow() {
        let both = ((true, 236.0), (true, 307.0));
        assert_eq!(side_panels(1400.0, both.0, both.1), (Some(236.0), Some(307.0)));
        // 640 wide: the media list fits, not even a narrow properties panel does.
        assert_eq!(side_panels(640.0, both.0, both.1), (Some(236.0), None));
        assert_eq!(side_panels(470.0, both.0, both.1), (None, None));
        // A panel that is switched off takes no room.
        assert_eq!(side_panels(640.0, (false, 236.0), both.1), (None, Some(307.0)));
    }

    #[test]
    fn a_side_panel_saved_too_wide_is_narrowed_not_hidden() {
        assert_eq!(side_panels(900.0, (true, 600.0), (false, 0.0)).0, Some(580.0));
        assert_eq!(side_panels(900.0, (false, 0.0), (true, 800.0)).1, Some(580.0));
        // The media list leaves room for the narrowest properties panel.
        assert_eq!(
            side_panels(900.0, (true, 600.0), (true, 300.0)),
            (Some(380.0), Some(200.0))
        );
    }

    #[test]
    fn looping_goes_round_the_marks_only_when_on_and_playing_from_before_the_out_point() {
        let marks = (Some(2 * SECOND), Some(5 * SECOND));
        let d = 10 * SECOND;
        assert_eq!(cycle(true, marks, d, 0, 1), Some((2 * SECOND, 5 * SECOND)));
        assert_eq!(cycle(true, marks, d, 4 * SECOND, 1), Some((2 * SECOND, 5 * SECOND)));
        assert_eq!(cycle(false, marks, d, 0, 1), None);
        assert_eq!(cycle(true, marks, d, 5 * SECOND, 1), None, "already past it");
        assert_eq!(cycle(true, (Some(2 * SECOND), None), d, 0, 1), None);
        assert_eq!(cycle(true, (Some(7 * SECOND), Some(5 * SECOND)), d, 0, 1), None);
        assert_eq!(cycle(true, (None, Some(5 * SECOND)), d, 0, 1), Some((0, 5 * SECOND)));
        // An out point past the end is the end.
        assert_eq!(cycle(true, (None, Some(99 * SECOND)), d, 0, 1), Some((0, d)));
        // Backwards it goes round from anywhere after the in point, and not from at or before it.
        assert_eq!(cycle(true, marks, d, 5 * SECOND, -1), Some((2 * SECOND, 5 * SECOND)));
        assert_eq!(cycle(true, marks, d, 8 * SECOND, -2), Some((2 * SECOND, 5 * SECOND)));
        assert_eq!(cycle(true, marks, d, 2 * SECOND, -1), None);
    }

    #[test]
    fn shortcuts_wait_while_the_mouse_is_held() {
        let mut app = app("held");
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![
                egui::Event::PointerButton {
                    pos: egui::pos2(5.0, 5.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Key {
                    key: egui::Key::M,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
        output.textures_delta.clear();
        assert!(app.editor.project.markers.is_empty());
    }

    #[test]
    fn playback_resumes_after_a_drag() {
        let mut app = app("resume");
        app.play(1);
        let before = app.editor.revision;
        app.editor.gesture(|p| p.toggle_marker(SECOND));
        app.follow_edits(before);
        assert_eq!(app.speed(), 0, "no sound device churn during the drag");
        app.editor.finish_gesture();
        app.follow_edits(app.editor.revision);
        assert_eq!(app.speed(), 1);
    }

    #[test]
    fn a_nested_sequence_opens_from_the_keyboard_and_leaving_returns_to_where_you_were() {
        let mut app = app("open-nest");
        app.run(Action::AddTitle);
        app.run(Action::Nest);
        let nest = app.selected_clip().unwrap();
        app.playhead = SECOND;
        app.run(Action::OpenSequence);
        assert!(app.editor.nested() && app.selected_clip().is_none());
        assert_eq!(app.playhead, 0);
        assert!(!app.can(Action::AddSubtitle) && !app.can(Action::OpenSequence));
        app.run(Action::CloseSequence);
        assert!(!app.editor.nested());
        assert_eq!((app.playhead, app.selected_clip()), (SECOND, Some(nest)));

        // The export is of the whole project, so it leaves the sequence first.
        app.run(Action::OpenSequence);
        app.open_export();
        assert!(!app.editor.nested());
    }

    #[test]
    fn titles_and_nesting_work_from_the_keyboard() {
        let mut app = app("nesting");
        app.playhead = SECOND;
        app.run(Action::AddTitle);
        let title = app.selected_clip().unwrap();
        assert_eq!(app.editor.project.clip(title).unwrap().start, SECOND);
        app.run(Action::Nest);
        let nest = app.selected_clip().unwrap();
        let media = app.editor.project.clip(nest).unwrap().media;
        assert!(app.editor.project.sequence(media).is_some());
        app.run(Action::Unnest);
        assert!(app.editor.project.sequence(media).is_none());
        assert_eq!(app.editor.project.clips().count(), 2, "the title and the sound");
    }

    #[test]
    fn the_inspector_draws_titles_adjustments_and_ramps_without_changing_them() {
        let mut app = app("studio");
        app.editor.edit(|p| {
            *p = Project::default();
            let id = p.add_media("v.mp4".into(), 10 * SECOND, Some(video()), 1);
            let group = p.append(id).unwrap();
            p.set_ramp(group, 50, 200);
            p.add_title(0, SECOND, Default::default());
            p.add_adjustment(0, SECOND);
        });
        let clips: Vec<u32> = app.editor.project.clips().map(|c| c.id).collect();
        let before = app.editor.project.clone();
        let ctx = egui::Context::default();
        app.scopes = true;
        for id in clips {
            app.timeline.selected = vec![id];
            for _ in 0..2 {
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    app.inspector(ui);
                    app.scopes_ui(&ui.ctx().clone());
                });
                output.textures_delta.clear();
            }
        }
        assert_eq!(app.editor.project, before);
    }

    #[test]
    fn a_recording_lands_where_it_started() {
        let mut app = app("narration");
        let file = std::env::temp_dir().join(format!("one-take-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut wav = one_media::Wav::create(&file, 48_000, 1).unwrap();
        wav.push(&vec![0.1; 96_000]).unwrap();
        wav.finish().unwrap();
        app.place_recording(file.clone(), 3 * SECOND);
        let group = app.selected_group().unwrap();
        let clip = app.editor.project.group(group).next().unwrap();
        assert_eq!((clip.start, clip.duration), (3 * SECOND, 2 * SECOND));
        std::fs::remove_file(file).unwrap();
    }

    fn press(app: &mut App, ctx: &egui::Context, key: egui::Key) {
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
        output.textures_delta.clear();
    }

    #[test]
    fn escape_closes_one_window_at_a_time() {
        let mut app = with_a_clip("escape");
        let ctx = egui::Context::default();
        app.open_export();
        app.mixer_window = true;
        press(&mut app, &ctx, egui::Key::Escape);
        assert!(app.export_window.is_none() && app.mixer_window);
        press(&mut app, &ctx, egui::Key::Escape);
        assert!(!app.mixer_window);
    }

    #[test]
    fn escape_closes_the_window_in_front() {
        let mut app = with_a_clip("escape-front");
        let ctx = egui::Context::default();
        let frame = |app: &mut App| {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                app.versions_ui(ui.ctx());
                app.mixer_ui(ui.ctx());
            });
            output.textures_delta.clear();
        };
        app.versions_name = Some(String::new());
        frame(&mut app);
        app.mixer_window = true;
        frame(&mut app);
        press(&mut app, &ctx, egui::Key::Escape);
        assert!(!app.mixer_window && app.versions_name.is_some());
    }

    #[test]
    fn full_screen_is_for_watching_and_escape_leaves_it() {
        let mut app = app("fullscreen");
        let ctx = egui::Context::default();
        press(&mut app, &ctx, egui::Key::F);
        assert!(app.fullscreen);
        // The timeline is out of sight: nothing may change it.
        app.playhead = SECOND;
        press(&mut app, &ctx, egui::Key::S);
        assert_eq!(app.editor.project.clips().count(), 1);
        press(&mut app, &ctx, egui::Key::ArrowRight);
        assert!(app.playhead > SECOND, "playback keys still work");
        press(&mut app, &ctx, egui::Key::Escape);
        assert!(!app.fullscreen);
    }

    #[test]
    fn a_double_click_on_the_picture_fills_the_screen() {
        let mut app = app("double");
        let ctx = egui::Context::default();
        for (frame, pressed) in [None, Some(true), Some(false), Some(true), Some(false)]
            .into_iter()
            .enumerate()
        {
            let pos = egui::pos2(400.0, 300.0);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend(pressed.map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(frame as f64 * 0.05),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.viewer(ui));
            output.textures_delta.clear();
        }
        assert!(app.fullscreen);
    }

    #[test]
    fn an_empty_preview_names_the_next_step() {
        let mut app = app("next");
        assert_eq!(app.next_step(), None);
        app.editor.edit(|p| *p = Project::default());
        assert_eq!(app.next_step(), Some(NextStep::Import));
        app.editor.edit(|p| {
            p.add_media("a.mp4".into(), SECOND, None, 1);
        });
        assert_eq!(app.next_step(), Some(NextStep::Add(app.editor.project.media[0].id)));
    }

    #[test]
    fn what_was_asked_for_the_old_project_does_not_reach_the_new_one() {
        let mut app = app("jobs");
        let old = app.jobs.0.clone();
        app.replace(Editor::new(Project::default(), app.data.join("other.one.json")));
        let _ = old.send(Job::Peaks(1, 0, 0, vec![1]));
        app.analyze(&egui::Context::default());
        assert!(app.peaks.is_empty());
        std::fs::remove_dir_all(&app.data).unwrap();
    }

    #[test]
    fn a_file_that_changes_loses_its_old_pictures() {
        let mut app = app("stale-art");
        let ctx = egui::Context::default();
        app.analyze(&ctx);
        let id = app.editor.project.media[0].id;
        app.peaks.insert((id, 0), vec![9]);
        app.editor.edit(|p| p.media[0].path = "b.mp4".into());
        app.analyze(&ctx);
        assert!(app.peaks.is_empty());
    }

    #[test]
    fn a_late_result_of_an_old_analysis_is_dropped() {
        let mut app = app("late");
        let ctx = egui::Context::default();
        app.analyze(&ctx);
        let id = app.editor.project.media[0].id;
        let old = app.analyzed[&id].1;
        app.editor.edit(|p| p.media[0].path = "b.mp4".into());
        app.analyze(&ctx);
        let _ = app.jobs.0.send(Job::Peaks(id, old, 0, vec![1]));
        app.analyze(&ctx);
        assert!(app.peaks.is_empty());
        let _ = app.jobs.0.send(Job::Peaks(id, app.analyzed[&id].1, 0, vec![1]));
        app.analyze(&ctx);
        assert_eq!(app.peaks.len(), 1);
    }

    #[test]
    fn going_to_the_end_while_playing_stays_there() {
        let mut app = app("end");
        app.play(1);
        app.run(Action::End);
        assert_eq!((app.playhead, app.speed()), (10 * SECOND, 0));
        app.playhead = 5 * SECOND;
        app.play(1);
        let before = app.editor.revision;
        app.playhead = 10 * SECOND;
        app.editor
            .edit(|p| p.remove_ranges(&[(8 * SECOND, 10 * SECOND)]).then_some(()).unwrap());
        app.follow_edits(before);
        assert_eq!((app.playhead, app.speed()), (8 * SECOND, 0));
    }

    #[test]
    fn a_missing_last_project_is_not_silently_replaced() {
        let data = std::env::temp_dir().join(format!("one-gone-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let gone = data.join("elsewhere").join("film.one.json");
        std::fs::write(data.join("last.txt"), gone.to_string_lossy().as_bytes()).unwrap();
        let (editor, message) = Editor::restore(&data);
        assert_ne!(editor.path, gone);
        assert!(message.is_some());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_failed_save_as_keeps_the_old_file() {
        let mut app = app("save-as");
        std::fs::create_dir_all(&app.data).unwrap();
        std::fs::write(app.data.join("file"), b"").unwrap();
        let old = app.editor.path.clone();
        app.save_as_at(app.data.join("file").join("p.one.json"));
        assert_eq!(app.editor.path, old);
        std::fs::remove_dir_all(&app.data).unwrap();
    }

    #[test]
    fn a_control_let_go_ends_its_undo_step_and_not_before() {
        let mut app = app("release");
        let ctx = egui::Context::default();
        let held = egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(5.0, 5.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        app.adjust(|p| p.toggle_marker(SECOND));
        let mut output = ctx.run_ui(held, |ui| {
            app.release_gesture(ui.ctx());
            let mut changed = ui.button("x");
            changed.mark_changed();
            assert!(!inspector::finished(&changed), "a colour is still being dragged");
        });
        output.textures_delta.clear();
        assert!(app.editor.dragging());
        let let_go = egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(5.0, 5.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(let_go, |ui| app.release_gesture(ui.ctx()));
        output.textures_delta.clear();
        assert!(!app.editor.dragging());
    }

    #[test]
    fn escape_leaves_full_screen_during_an_export() {
        let mut app = app("export-esc");
        app.fullscreen = true;
        app.export = Some(Running {
            done: Default::default(),
            total: Default::default(),
            cancel: Default::default(),
            result: Default::default(),
            thread: None,
        });
        press(&mut app, &egui::Context::default(), egui::Key::Escape);
        assert!(!app.fullscreen);
    }

    fn running() -> Running {
        Running {
            done: Default::default(),
            total: Default::default(),
            cancel: Default::default(),
            result: Default::default(),
            thread: None,
        }
    }

    /// Whether the app refused to close when the window's close button was pressed.
    fn close_refused(app: &mut App, ctx: &egui::Context) -> bool {
        let mut input = egui::RawInput::default();
        let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        root.events.push(egui::ViewportEvent::Close);
        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_ui(input, |ui| eframe::App::logic(app, ui.ctx(), &mut frame));
        output.textures_delta.clear();
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        commands.contains(&egui::ViewportCommand::CancelClose)
    }

    #[test]
    fn only_one_copy_holds_the_data_folder() {
        let data = std::env::temp_dir().join(format!("one-lock-{}", std::process::id()));
        let first = lock_data(&data).unwrap();
        assert!(lock_data(&data).is_err());
        drop(first);
        assert!(lock_data(&data).is_ok());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn closing_during_an_export_asks_first() {
        let mut app = app("close-export");
        let ctx = egui::Context::default();
        app.editor.save_now(&app.data).unwrap();
        assert!(!close_refused(&mut app, &ctx), "nothing to lose");
        app.export = Some(running());
        assert!(close_refused(&mut app, &ctx));
    }

    #[test]
    fn closing_when_the_project_cannot_be_saved_asks_first() {
        let mut app = app("close-unsaved");
        std::fs::create_dir_all(&app.data).unwrap();
        // A folder where the file should go.
        app.editor.path = app.data.clone();
        assert!(close_refused(&mut app, &egui::Context::default()));
    }

    /// A hidden window draws nothing, so the next export must not wait for a drawing.
    #[test]
    fn the_next_export_starts_without_a_drawing() {
        let mut app = app("queue");
        app.open_export();
        app.queue_export(app.export_window.unwrap(), app.data.join("out.mp4"));
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        eframe::App::logic(&mut app, &ctx, &mut frame);
        assert!(app.export.is_some());
        app.export.take().and_then(|r| r.thread).unwrap().join().unwrap();
    }

    #[test]
    fn shortcuts_work_during_an_export() {
        let mut app = app("export-keys");
        app.export = Some(running());
        app.playhead = 4 * SECOND;
        press(&mut app, &egui::Context::default(), egui::Key::S);
        assert_eq!(app.editor.project.clips().count(), 2);
    }

    /// A file rendered again under the same name and imported again is read again.
    #[test]
    fn importing_a_changed_file_takes_its_new_length() {
        one_media::init().unwrap();
        let data = std::env::temp_dir().join(format!("one-reimport-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let file = data.join("intro.wav");
        let write = |seconds: usize| {
            let _ = std::fs::remove_file(&file);
            let mut wav = one_media::Wav::create(&file, 8000, 1).unwrap();
            wav.push(&vec![0.0; 8000 * seconds]).unwrap();
            wav.finish().unwrap();
        };
        let mut app = App::new(&egui::Context::default(), data.clone());
        write(2);
        app.import(vec![file.clone()]);
        write(3);
        app.import(vec![file.clone()]);
        assert_eq!(app.editor.project.media.len(), 1);
        assert_eq!(app.editor.project.media[0].duration, 3 * SECOND);
        // Shorter than the clip that uses it: refused and said so.
        write(1);
        app.import(vec![file.clone()]);
        assert_eq!(app.editor.project.media[0].duration, 3 * SECOND);
        assert!(app.errors.lock().unwrap().is_some());
        std::fs::remove_dir_all(data).unwrap();
    }

    /// Same length and streams, other sound: what was worked out from the old file goes.
    #[test]
    fn importing_a_file_again_drops_what_was_made_from_the_old_one() {
        one_media::init().unwrap();
        let data = std::env::temp_dir().join(format!("one-resound-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let file = data.join("intro.wav");
        let mut wav = one_media::Wav::create(&file, 8000, 1).unwrap();
        wav.push(&vec![0.0; 16000]).unwrap();
        wav.finish().unwrap();
        let mut app = App::new(&egui::Context::default(), data.clone());
        app.import(vec![file.clone()]);
        let id = app.editor.project.media[0].id;
        app.peaks.insert((id, 0), vec![0; 200]);
        let settings = sound::Silence::default();
        assert!(app.found_silences(&settings).is_some());
        app.import(vec![file.clone()]);
        assert!(app.peaks.is_empty());
        assert_eq!(app.found_silences(&settings), None, "waits for the new waveform");
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn closing_during_an_export_still_tells_of_a_project_that_cannot_be_saved() {
        let mut app = app("close-both");
        std::fs::create_dir_all(&app.data).unwrap();
        app.editor.path = app.data.clone();
        app.export = Some(running());
        assert!(close_refused(&mut app, &egui::Context::default()));
        let why = app.quit_question.unwrap();
        assert!(why.contains("내보내기") && why.contains("저장하지 못했습니다"), "{why}");
    }

    #[test]
    fn found_silences_are_kept_until_the_project_changes() {
        let mut app = app("silence-kept");
        let media = app.editor.project.media[0].id;
        app.peaks.insert((media, 0), vec![0; 1000]);
        let settings = sound::Silence::default();
        let found = app.found_silences(&settings).unwrap();
        assert!(!found.is_empty());
        app.peaks.insert((media, 0), vec![255; 1000]);
        assert_eq!(app.found_silences(&settings), Some(found), "not worked out again");
        app.editor.edit(|p| p.toggle_marker(SECOND));
        assert_eq!(app.found_silences(&settings), Some(Vec::new()));
    }

    #[test]
    fn silences_are_found_when_a_file_is_missing() {
        let mut app = app("gone-wave");
        assert_eq!(app.found_silences(&sound::Silence::default()), Some(Vec::new()));
        app.editor.edit(|p| p.media[0].path = env!("CARGO_MANIFEST_DIR").into());
        assert_eq!(
            app.found_silences(&sound::Silence::default()),
            None,
            "still being analysed"
        );
    }

    #[test]
    fn a_second_is_thirty_frames_at_ntsc_rate() {
        let mut app = app("ntsc");
        app.editor.edit(|p| p.rate = one_core::Rate { num: 30000, den: 1001 });
        app.run(Action::SecondForward);
        assert_eq!(app.editor.project.rate.frame_at(app.playhead), 30);
    }

    #[test]
    fn another_project_keeps_snapping_off_and_takes_no_pending_speech_request() {
        let mut app = app("switch");
        app.timeline.snapping = false;
        app.ask_fetch = Some((false, false));
        app.replace(Editor::new(Project::default(), app.data.join("b.one.json")));
        assert!(!app.timeline.snapping);
        assert_eq!(app.ask_fetch, None);
    }

    #[test]
    fn marking_the_out_point_while_looping_goes_back_to_the_in_point() {
        let mut app = app("mark-loop");
        let rate = app.editor.project.rate;
        app.looping = true;
        app.timeline.marks = (Some(SECOND), None);
        // Between two frames, nearer the later one, as the playhead is during playback.
        app.playhead = 3 * SECOND + rate.frame_time(1) * 6 / 10;
        let out = rate.snap(app.playhead);
        app.play(1);
        app.run(Action::MarkOut);
        assert_eq!(app.timeline.marks, (Some(SECOND), Some(out)));
        assert_eq!((app.speed(), app.playhead), (1, SECOND));
    }

    #[test]
    fn a_recording_does_not_loop() {
        let mut app = app("record-loop");
        app.looping = true;
        app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
        assert!(app.cycle_for(0, 1, false).is_some());
        assert_eq!(app.cycle_for(0, 1, true), None);
    }

    #[test]
    fn stopping_leaves_the_playhead_on_the_frame_on_screen() {
        let mut app = app("pause-frame");
        let rate = app.editor.project.rate;
        app.play(1);
        // Where the clock leaves the playhead between two frames.
        app.playhead = rate.frame_time(100) + rate.frame_time(1) * 6 / 10;
        app.run(Action::PlayPause);
        assert_eq!(app.playhead, rate.frame_time(100));
        app.run(Action::Split);
        assert!(app.editor.project.clips().any(|c| c.start == rate.frame_time(100)));
    }

    #[test]
    fn shift_delete_that_windows_turns_into_a_cut_still_deletes() {
        let ctx = egui::Context::default();
        let cut = |app: &mut App, modifiers| {
            let input = egui::RawInput {
                events: vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Cut],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
            output.textures_delta.clear();
        };
        let mut app = app("shift-delete");
        app.run(Action::SelectAtPlayhead);
        cut(&mut app, egui::Modifiers::COMMAND);
        assert_eq!(app.editor.project.clips().count(), 1, "Ctrl+X is not Shift+Delete");
        cut(&mut app, egui::Modifiers::SHIFT);
        assert_eq!(app.editor.project.clips().count(), 0);
    }

    fn inside_a_sequence(name: &str) -> App {
        let mut app = with_a_clip(name);
        app.run(Action::Nest);
        app.run(Action::OpenSequence);
        assert!(app.editor.nested());
        app
    }

    #[test]
    fn the_export_is_of_the_whole_project_after_entering_a_sequence() {
        let mut app = with_a_clip("export-nest");
        app.run(Action::Nest);
        app.timeline.marks = (Some(SECOND), Some(2 * SECOND));
        app.open_export();
        app.run(Action::OpenSequence);
        app.timeline.marks = (Some(3 * SECOND), None);
        let mut form = app.export_window.unwrap();
        form.marked_only = true;
        app.queue_export(form, "/nowhere/x.mp4".into());
        let queued = &app.queue[0];
        assert!(
            queued.project.media.iter().any(|m| m.generated.is_some()),
            "the sequence clip"
        );
        assert_eq!(queued.settings.range, Some((SECOND, 2 * SECOND)));
    }

    #[test]
    fn marks_set_inside_a_sequence_stay_there() {
        let mut app = with_a_clip("marks-nest");
        app.run(Action::Nest);
        app.timeline.marks = (Some(SECOND), None);
        app.run(Action::OpenSequence);
        assert_eq!(app.timeline.marks, (None, None));
        app.playhead = 2 * SECOND;
        app.run(Action::MarkOut);
        app.run(Action::CloseSequence);
        assert_eq!(app.timeline.marks, (Some(SECOND), None));
    }

    #[test]
    fn no_subtitle_is_made_inside_a_sequence() {
        let mut app = inside_a_sequence("cue-nest");
        app.playhead = SECOND;
        app.run(Action::AddSubtitle);
        assert!(app.editor.project.subtitles.is_empty());
        app.run(Action::CloseSequence);
        assert!(app.editor.project.subtitles.is_empty());
    }

    #[test]
    fn a_file_missing_at_the_start_is_analysed_when_it_comes_back() {
        one_media::init().unwrap();
        let data = std::env::temp_dir().join(format!("one-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let wav = data.join("voice.wav");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, data.clone());
        app.editor.edit(|p| {
            let id = p.add_media(wav.clone(), 2 * SECOND, None, 1);
            p.append(id);
        });
        app.analyze(&ctx);
        assert!(app.errors.lock().unwrap().take().is_some());
        app.analyze(&ctx);
        assert_eq!(*app.errors.lock().unwrap(), None, "said once");
        let mut w = one_media::Wav::create(&wav, 48_000, 1).unwrap();
        w.push(&vec![0.0; 96_000]).unwrap();
        w.finish().unwrap();
        for _ in 0..100 {
            app.analyze(&ctx);
            if !app.peaks.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(app.peaks.len(), 1);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_lost_sound_device_stops_playback_and_says_so() {
        let mut app = app("device-lost");
        app.play(1);
        *app.errors.lock().unwrap() = None;
        app.player
            .as_ref()
            .unwrap()
            .lose_device(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        app.follow_player();
        assert_eq!(app.speed(), 0);
        assert!(app.errors.lock().unwrap().is_some());
    }
}
