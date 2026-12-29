#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "files in a scratch folder"))]
#![cfg_attr(all(windows, not(debug_assertions), not(test)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod actions;
mod angles;
mod area;
mod bundle;
mod chrome;
mod crash;
mod editor;
mod edits;
mod export_panel;
mod file_dialog;
mod gpu;
mod inspector;
mod job;
mod keys;
mod layout;
mod line;
mod matte;
mod media_panel;
mod motion;
mod network;
mod palette;
mod playback;
mod presets;
mod project;
mod quick;
mod record;
mod sound;
mod source;
mod startup;
mod state;
mod studio;
mod subtitles;
mod sync;
mod thumb;
mod timeline;
mod transport;
mod update;
mod versions;
mod view;

use crate::sync::Locked;
use editor::Editor;
use eframe::egui::{self, Color32, vec2};
use export_panel::{Form, Queue, Running};
use keys::{Action, Keymap};
use layout::{Layout, SettingsFile as _};
use media_panel::Finished;
use one_core::{Copied, Edge, Project, Time, TrackKind, load};
use playback::{Errors, Player, Preview, Proxies, Quality};
use startup::{
    arguments, data_dir, korean_font, lock_data, save_window_and_close, shot_window_size, use_font_folders,
    window_options,
};
use state::{Exporting, Library, ProxyUse, Shortcuts, Speech, View, Workers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use timeline::{Peaks, Timeline};
#[cfg(test)]
use transport::cycle;
use transport::faster;
#[cfg(test)]
use view::{NextStep, side_panels};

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
    /// What the preview was last asked for: revision, frame, playing, scrubbing.
    requested: Option<(u64, i64, bool, bool)>,
    /// Playing between the in and out points goes round.
    looping: bool,
    quality: Quality,
    proxy: ProxyUse,
    errors: Errors,
    /// What every file dialog starts from: it knows the window it belongs to, which waits behind it.
    file_dialog: rfd::FileDialog,
    asking: Option<file_dialog::Asking>,
    update: update::Update,
    /// For background threads to ask for a redraw.
    ctx: egui::Context,
    message: String,
    /// The revision of the project that playback last followed.
    followed: u64,
    /// When the current message first showed in the status line.
    message_since: Option<(String, std::time::Instant)>,
    jobs: (Sender<Finished>, Receiver<Finished>),
    workers: Workers,
    library: Library,
    exporting: Exporting,
    speech: Speech,
    shortcuts: Shortcuts,
    view: View,
    copied: Copied,
    /// Playhead, selection and in and out marks to come back to, one for each sequence that was opened.
    returns: Vec<(Time, Vec<u32>, timeline::Marks)>,
    /// What is typed in the command palette; None when it is closed.
    palette: Option<String>,
    /// What the palette ran lately, latest first.
    palette_recent: Vec<Action>,
    /// Whether there is a microphone, and when that was last asked.
    microphone: bool,
    recording_input: Option<cpal::DeviceId>,
    microphone_asked: Option<std::time::Instant>,
    recording: Option<record::Recording>,
    overlay: subtitles::Overlay,
    presets: presets::Presets,
    /// What is typed in the name fields of the preset rows.
    preset_name: String,
    style_name: String,
    bundling: Option<bundle::Bundling>,
    /// Stabilizing or tracking in the background.
    motion: Option<motion::Analysis>,
    /// Finding the person for background removal.
    matting: Option<matte::Removing>,
    silence_window: Option<sound::Silence>,
    /// The silences found last.
    silences: Option<sound::Found>,
    /// The text of the thumbnail window, while it is open.
    thumbnail: Option<thumb::Thumbnail>,
    /// The name field of the versions window, while it is open.
    versions_name: Option<String>,
    /// The window of multicam angles, and its decoding thread while it is open.
    angles: bool,
    angle_grid: Option<angles::Grid>,
    /// Why closing the window was held back, while the question is on screen.
    quit_question: Option<String>,
    /// The user chose to close all the same.
    quit_confirmed: bool,
    /// Why leaving this project was held back, and what to do once it is agreed to.
    leave_question: Option<(String, file_dialog::Then)>,
    /// The user chose to leave it all the same.
    leave_confirmed: bool,
    network: network::Network,
}

impl App {
    fn new(ctx: &egui::Context, data: PathBuf) -> Self {
        let network = network::Network::load(&data);
        let (editor, error, held) = Editor::restore(&data, &network);
        let errors: Errors = Arc::new(Mutex::new(error));
        let layout = Layout::load(&data);
        let mut app = Self {
            ctx: ctx.clone(),
            preview: Preview::new(ctx.clone(), errors.clone()),
            shortcuts: Shortcuts::new(Keymap::load(&data)),
            presets: presets::Presets::load(&data),
            view: View::new(layout),
            data,
            editor,
            errors,
            timeline: Timeline::default(),
            playhead: 0,
            source: None,
            player: None,
            resume: None,
            requested: None,
            looping: false,
            quality: Quality::Auto,
            proxy: Default::default(),
            file_dialog: Default::default(),
            asking: None,
            update: Default::default(),
            message: String::new(),
            followed: 0,
            message_since: None,
            jobs: channel(),
            workers: Default::default(),
            library: Default::default(),
            exporting: Default::default(),
            speech: Default::default(),
            copied: Default::default(),
            returns: Vec::new(),
            palette: None,
            palette_recent: Vec::new(),
            microphone: true,
            recording_input: None,
            microphone_asked: None,
            recording: None,
            overlay: Default::default(),
            preset_name: String::new(),
            style_name: String::new(),
            bundling: None,
            motion: None,
            matting: None,
            silence_window: None,
            silences: None,
            thumbnail: None,
            versions_name: None,
            angles: false,
            angle_grid: None,
            quit_question: None,
            leave_question: None,
            leave_confirmed: false,
            network,
            quit_confirmed: false,
        };
        app.apply_layout(layout);
        app.apply_prefs(layout::Prefs::load(&app.data));
        if let Some(held) = held {
            app.open_project_at(held);
        }
        app
    }

    /// Asks the preview for the picture at the playhead, unless that is what was asked for last.
    fn request_preview(&mut self) {
        // Ask for the picture one frame ahead while playing, it is on screen by then.
        let rate = self.watched().rate;
        let wanted = rate.frame_at(self.head()) + self.speed().signum() as i64;
        let wanted = wanted.clamp(0, rate.frame_at((self.watched().duration() - 1).max(0)));
        // Playing forwards it is a small draft, so stopping on the same frame asks again.
        let playing = self.speed() > 0;
        // The exact picture follows a scrub on its own; asking for it when the drag ends only makes sure.
        let scrubbing = self.scrubbing() && !playing;
        if self.requested != Some((self.editor.revision(), wanted, playing, scrubbing)) {
            self.requested = Some((self.editor.revision(), wanted, playing, scrubbing));
            let (project, proxies, t) = (
                self.watched_snapshot(),
                self.proxy.ready.clone(),
                rate.frame_time(wanted),
            );
            if scrubbing {
                self.preview.scrub(project, proxies, t);
            } else {
                self.preview.request(project, proxies, t, playing);
            }
        }
    }

    fn fail(&self, message: String) {
        *self.errors.locked() = Some(message);
    }

    /// Takes in what the background jobs came to. Their windows only show how far they are.
    fn take_results(&mut self, ctx: &egui::Context) {
        self.listening_done();
        self.fetching_done(ctx);
        self.bundle_done();
        self.motion_done();
        self.matting_done();
    }

    /// Asks for the next frame while there is something to look after. A hidden window runs only when asked, about ten
    /// times a second at most.
    fn stay_awake(&self, ctx: &egui::Context) {
        if self.player.is_some() {
            ctx.request_repaint();
        }
        // The microphone keeps going when playback has stopped.
        if self.recording() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.editor.pending_save() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }
}

impl eframe::App for App {
    /// Also runs while the window is hidden, when nothing is drawn: what must not wait for a drawing belongs here.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.file_chosen();
        self.update_found();
        self.export_tick(ctx);
        self.recording_tick();
        self.follow_player();
        self.take_results(ctx);
        if let Err(e) = self.editor.autosave(&self.data) {
            self.fail(format!("자동 저장 실패: {e:#}"));
        }
        self.stay_awake(ctx);
        self.ask_before_close(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        if !dropped.is_empty() {
            self.open_files(dropped);
        }
        // Asked again now and then: one may be plugged in while the editor is open.
        if self.microphone_asked.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            (self.microphone, self.microphone_asked) = (record::microphone(), Some(std::time::Instant::now()));
        }
        self.keyboard(&ctx);
        self.run_picked();
        self.analyze(&ctx);

        // The meters belong to the timeline's tracks, not to a source's.
        let heard = self.player.as_ref().filter(|_| self.source.is_none());
        let peaks = heard.map_or_default(Player::peaks);
        if self.timeline.hear(&peaks) {
            ctx.request_repaint();
        }

        if self.view.fullscreen {
            self.error_bar(ui);
        } else {
            self.workspace(ui);
        }
        self.stage(ui);
        if self.view.fullscreen != self.view.fullscreen_sent {
            self.view.fullscreen_sent = self.view.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.view.fullscreen));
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
        self.leave_ui(&ctx);
        self.network_ui(&ctx);
        self.scopes_ui(&ctx);
        self.angles_ui(&ctx);
        self.keep_layout();
        self.keep_prefs();
        self.apply_zoom(&ctx);
        self.keep_title_bar(&ctx);

        self.release_gesture(&ctx);
        self.follow_edits();
        self.request_preview();
        // For what began in this frame.
        self.stay_awake(&ctx);
    }

    fn on_exit(&mut self) {
        if self.recording() {
            self.toggle_recording();
        }
        self.pause();
        // Before anything is waited for: a window that looks frozen may be killed.
        self.editor.finish_gesture();
        if self.editor.pending_save()
            && let Err(e) = self.editor.save_now(&self.data)
        {
            one_media::note(format_args!("save: {e:#}"));
        }
        self.remember_servers();
        // Everything is told to stop before anything is waited for.
        self.workers.quitting.store(true, Relaxed);
        self.preview.quit();
        self.close_angles();
        self.exporting.queue.clear();
        let export = self.exporting.running.take().and_then(|mut running| {
            // Let the export remove its partial file.
            running.cancel.store(true, Relaxed);
            running.thread.take()
        });
        self.end_lines();
        for thread in self.workers.decoding.drain(..) {
            let _ = thread.join();
        }
        if let Some(thread) = export {
            let _ = thread.join();
        }
        media_panel::prune_proxies(&self.data);
        self.install_update();
    }
}

/// The path kept in the project for an imported file.
fn stored_path(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

fn main() -> anyhow::Result<()> {
    // First, since it says where every library after it may come from.
    let ready = one_media::init();
    if std::env::args_os().len() == 2
        && std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-test"))
    {
        return ready;
    }
    let data = data_dir();
    crash::record_panics(&data);
    if update::reopens_later(&data) {
        return Ok(());
    }
    crash::shown(data, || ready.and_then(|()| run()))
}

fn run() -> anyhow::Result<()> {
    // A release build has no console: what the encoders and the update said is only readable afterwards.
    one_media::log_to(Some(data_dir().join("encoders.log")));
    let (files, shot, open) = arguments(std::env::args_os().skip(1).map(PathBuf::from).collect());
    // Held until the app ends.
    let Ok(_lock) = lock_data(&data_dir()) else {
        one_media::note(format_args!("one is already running"));
        rfd::MessageDialog::new()
            .set_title("one")
            .set_description("one이 이미 실행 중입니다")
            .show();
        return Ok(());
    };
    use_font_folders();
    eframe::run_native(
        "one",
        window_options(),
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
            app.file_dialog = app.file_dialog.set_parent(cc);
            app.find_encoders();
            app.check_update();
            let shot_with_media = shot.is_some() && !files.is_empty();
            app.open_files(files);
            // Screenshot presets such as select and export need a clip to work with.
            if shot_with_media && let Some(view::NextStep::Add(id)) = app.next_step() {
                app.editor.edit(|p| {
                    p.append(id);
                });
            }
            app.open_for_shot(&open);
            if let Some([w, h]) = shot_window_size(&open) {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            }
            if let Some(file) = shot {
                save_window_and_close(cc.egui_ctx.clone(), file);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests;
