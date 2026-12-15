//! What the tests of the app share: a folder of their own and made-up input.
use crate::App;
use eframe::egui;
use std::path::PathBuf;

/// A data folder for one test, empty: a process id comes round again, with what that run left.
pub(crate) fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("one-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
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

/// One frame in which the app sees `key` pressed.
pub(crate) fn press(app: &mut App, ctx: &egui::Context, key: egui::Key) {
    let input = egui::RawInput {
        events: vec![key_event(key, true)],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.keyboard(&ui.ctx().clone()));
    output.textures_delta.clear();
}
