//! What the tests of the app share: a folder of their own and made-up input.
use crate::App;
use eframe::egui;
use std::path::PathBuf;

/// The folders of the test on this thread, removed when it ends.
struct Folders(Vec<PathBuf>);

impl Drop for Folders {
    fn drop(&mut self) {
        for dir in &self.0 {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// A data folder for one test, empty: a process id comes round again, with what that run left.
pub(crate) fn data_dir(name: &str) -> PathBuf {
    thread_local!(static FOLDERS: std::cell::RefCell<Folders> = const { std::cell::RefCell::new(Folders(Vec::new())) });
    let dir = std::env::temp_dir().join(format!("one-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    FOLDERS.with_borrow_mut(|folders| folders.0.push(dir.clone()));
    dir
}

/// Makes a write over `file` fail, or lets it work again. The file is written first if it is not there. Windows
/// does not move a file onto a read-only one. Elsewhere it is the folder that has to be read-only, which stops
/// the other writes in it too. Either also stops the test folder from being removed.
pub(crate) fn refuse_writes(file: &std::path::Path, refuse: bool) {
    if !file.exists() {
        std::fs::write(file, b"").unwrap();
    }
    let target = if cfg!(windows) { file } else { file.parent().unwrap() };
    let mut permissions = std::fs::metadata(target).unwrap().permissions();
    permissions.set_readonly(refuse);
    std::fs::set_permissions(target, permissions).unwrap();
}

pub(crate) fn pointer(
    pos: egui::Pos2,
    button: egui::PointerButton,
    pressed: bool,
    modifiers: egui::Modifiers,
) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers,
    }
}

/// A key without modifiers going down or up.
pub(crate) fn key_event(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// One frame of `draw` given `input`, without a renderer to take the textures.
pub(crate) fn frame(ctx: &egui::Context, input: egui::RawInput, draw: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, draw);
    output.textures_delta.clear();
    output
}

/// One frame in which the app's keyboard handling sees `events`.
pub(crate) fn send(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    frame(ctx, input, |ui| app.keyboard(&ui.ctx().clone()));
}

/// One frame in which the app sees `key` pressed.
pub(crate) fn press(app: &mut App, ctx: &egui::Context, key: egui::Key) {
    send(app, ctx, vec![key_event(key, true)]);
}

/// An app whose timeline holds four seconds of a sound file, and the file's media id.
pub(crate) fn app_with_a_file(data: std::path::PathBuf) -> (App, u32) {
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        let m = p.add_media("a.mp4".into(), 4 * one_core::SECOND, None, 1);
        p.append(m);
    });
    let media = app.editor.project().media[0].id;
    (app, media)
}
