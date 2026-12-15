#![cfg_attr(all(windows, not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod actions;
mod angles;
mod bundle;
mod chrome;
mod editor;
mod edits;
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
mod project;
mod quick;
mod record;
mod sound;
mod source;
mod startup;
mod studio;
mod subtitles;
mod thumb;
mod timeline;
mod transport;
mod versions;
mod view;

use editor::Editor;
use eframe::egui::{self, Color32, vec2};
use export_panel::{Form, Queue, Running};
use keys::{Action, Keymap};
use layout::Layout;
use layout::SettingsFile as _;
use media_panel::Finished;
use one_core::{Copied, Edge, Project, Time, TrackKind, load};
use playback::{Errors, Player, Preview, Proxies, Quality};
use startup::{arguments, data_dir, korean_font, lock_data, save_window_and_close, use_font_folders, window_options};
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
    jobs: (Sender<Finished>, Receiver<Finished>),
    thumbnails: timeline::Thumbnails,
    peaks: Peaks,
    search: String,
    media_order: media_panel::Order,
    /// Media whose thumbnail and waveform were already asked for.
    analyzed: HashMap<u32, media_panel::Analyzed>,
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

/// The path kept in the project for an imported file.
fn stored_path(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

fn main() -> anyhow::Result<()> {
    one_media::init()?;
    let (files, shot, open) = arguments(std::env::args_os().skip(1).map(PathBuf::from).collect());
    // Held until the app ends.
    let Ok(_lock) = lock_data(&data_dir()) else {
        eprintln!("one is already running");
        rfd::MessageDialog::new()
            .set_title("one")
            .set_description("one이 이미 실행 중입니다.")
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
            app.import(files);
            app.open_for_shot(&open);
            if let Some(file) = shot {
                save_window_and_close(cc.egui_ctx.clone(), file);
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
