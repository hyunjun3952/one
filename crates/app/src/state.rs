//! The parts of the app's state that belong together.
use super::*;

/// The keyboard shortcuts and the window that changes them.
pub(crate) struct Shortcuts {
    pub map: Keymap,
    /// The action waiting for its new shortcut.
    pub rebinding: Option<Action>,
    pub window: bool,
    /// What the window is narrowed to.
    pub search: String,
    /// Putting every key back waits for a yes.
    pub resetting: bool,
}

impl Shortcuts {
    pub fn new(map: Keymap) -> Self {
        Self {
            map,
            rebinding: None,
            window: false,
            search: String::new(),
            resetting: false,
        }
    }
}

/// The media list and what has been made of its files.
#[derive(Default)]
pub(crate) struct Library {
    pub search: String,
    pub order: media_panel::Order,
    pub tag_filter: String,
    /// Files picked in the list, to add or take off together.
    pub selected: std::collections::BTreeSet<u32>,
    /// Folders and tags being typed. The entries are drawn from a shared borrow.
    pub typed: std::cell::RefCell<Vec<media_panel::Typed>>,
    pub open_bins: std::collections::BTreeSet<String>,
    /// Media whose thumbnail and waveform were already asked for.
    pub analyzed: HashMap<u32, media_panel::Analyzed>,
    pub gone: media_panel::Gone,
    /// Analyses started so far, to tell the results of an old one from a new one.
    pub analyses: u64,
    pub thumbnails: timeline::Thumbnails,
    pub peaks: Peaks,
}

/// The threads working behind the window.
#[derive(Default)]
pub(crate) struct Workers {
    /// Threads that hold video decoders, waited for on exit.
    pub decoding: Vec<std::thread::JoinHandle<()>>,
    /// Thumbnails, waveforms and proxies, each made one file at a time.
    pub pictures: line::Line,
    pub waves: line::Line,
    pub proxying: line::Line,
}

impl Workers {
    /// Keeps `thread` to wait for on exit, and lets go of those that have ended. A panic in one was recorded by the
    /// panic hook when it happened, so their outcome is not looked at.
    pub fn keep(&mut self, thread: std::thread::JoinHandle<()>) {
        let (ended, running) = std::mem::take(&mut self.decoding)
            .into_iter()
            .partition::<Vec<_>, _>(|t| t.is_finished());
        for thread in ended {
            let _ = thread.join();
        }
        self.decoding = running;
        self.decoding.push(thread);
    }
}

/// The proxies and whether they are played.
pub(crate) struct ProxyUse {
    pub ready: Proxies,
    pub on: bool,
    /// Media whose proxy is being made.
    pub making: std::collections::HashSet<(u32, std::path::PathBuf)>,
}

impl Default for ProxyUse {
    fn default() -> Self {
        Self {
            ready: Default::default(),
            on: true,
            making: Default::default(),
        }
    }
}

/// The export window, the export running and the ones waiting.
#[derive(Default)]
pub(crate) struct Exporting {
    pub window: Option<Form>,
    /// What the window held when the last export was put in the queue from it.
    pub queued: Option<Form>,
    /// The file of the export that ended last.
    pub finished: Option<std::path::PathBuf>,
    /// The format of the last export, and its Mbps where it was not what the size of the picture asks for.
    pub codec: one_media::Codec,
    pub mbps: Option<f32>,
    pub running: Option<Running>,
    pub queue: Queue,
}

/// Speech recognition and what is made of the words.
pub(crate) struct Speech {
    pub language: String,
    pub listening: Option<subtitles::Listening>,
    pub fetching: Option<subtitles::Fetching>,
    /// The request that waits for the download to be agreed to.
    pub ask_fetch: Option<subtitles::Purpose>,
    /// Subtitles are on the timeline and something is about to replace them.
    pub ask_replace: Option<subtitles::Replace>,
    pub script: Option<subtitles::Script>,
}

impl Default for Speech {
    fn default() -> Self {
        Self {
            language: "ko".to_owned(),
            listening: None,
            fetching: None,
            ask_fetch: None,
            ask_replace: None,
            script: None,
        }
    }
}

/// How the window looks: which panels and tools are on, and their sizes.
pub(crate) struct View {
    pub media: bool,
    pub inspector: bool,
    pub mixer: bool,
    /// Size of the whole interface, in percent.
    pub zoom: u16,
    /// The theme of the system when the title bar was last told its own.
    pub system_theme: Option<egui::Theme>,
    /// Panel sizes as last measured (timeline height, media width, properties width).
    pub sizes: [u16; 3],
    /// Only the picture and the transport, over the whole screen.
    pub fullscreen: bool,
    /// What the window was last told.
    pub fullscreen_sent: bool,
    /// Thirds and a safe box over the preview.
    pub guides: bool,
    pub scopes: bool,
    /// A menu of the bar shown open, for a picture of it (`--open menu-clip`).
    pub open_menu: Option<&'static str>,
    /// The waveform and vectorscope textures.
    pub scope_images: Option<[egui::TextureHandle; 2]>,
    /// The picture and canvas the scopes show.
    pub measured: Option<(playback::Layers, (u32, u32))>,
    /// Inspector sections that were folded away.
    pub closed: Vec<String>,
    /// Which curve the inspector shows: all, red, green, blue.
    pub curve: usize,
    /// A colour of the subtitles is being dragged in the picker.
    pub picking: bool,
    /// What the subtitle list is searched for.
    pub cue_find: String,
    /// What takes the place of the words found.
    pub cue_replace: String,
    /// The layout and the preferences as last written to disk.
    pub saved_layout: Layout,
    pub saved_prefs: layout::Prefs,
    /// There is a file of them that could not be read: it is not written over.
    pub unread_layout: bool,
    pub unread_prefs: bool,
}

impl View {
    pub fn new(layout: Layout) -> Self {
        Self {
            media: true,
            inspector: true,
            mixer: false,
            zoom: 100,
            system_theme: None,
            sizes: layout.sizes,
            fullscreen: false,
            fullscreen_sent: false,
            guides: false,
            scopes: false,
            open_menu: None,
            scope_images: None,
            measured: None,
            closed: Vec::new(),
            curve: 0,
            picking: false,
            cue_find: String::new(),
            cue_replace: String::new(),
            saved_layout: layout,
            saved_prefs: Default::default(),
            unread_layout: false,
            unread_prefs: false,
        }
    }
}
