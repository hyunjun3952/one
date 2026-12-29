//! For tests: draws one piece of the interface without a screen, reads its words and clicks on them.
use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, vec2};

/// The failure that waits to be shown, if any.
pub fn failure(app: &crate::App) -> String {
    app.errors.lock().unwrap().take().unwrap_or_default()
}

#[derive(Default)]
pub struct Probe {
    ctx: egui::Context,
    time: f64,
    tall: bool,
}

impl Probe {
    /// A probe whose screen is tall enough for the longest menu.
    pub fn tall() -> Self {
        Self {
            tall: true,
            ..Default::default()
        }
    }

    fn frame(
        &mut self,
        modifiers: Modifiers,
        event: Option<Event>,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) -> Vec<(String, Pos2)> {
        // Long enough apart that two clicks are not taken for a double click.
        self.time += 0.5;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                vec2(1000.0, if self.tall { 1600.0 } else { 700.0 }),
            )),
            time: Some(self.time),
            events: std::iter::once(Event::ModifiersChanged(modifiers))
                .chain(event)
                .collect(),
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, draw);
        output.textures_delta.clear();
        let mut found = Vec::new();
        for s in &output.shapes {
            words(&s.shape, &mut found);
        }
        found
    }

    /// The words on screen once the layout has settled.
    pub fn words(&mut self, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<(String, Pos2)> {
        for _ in 0..3 {
            self.frame(Modifiers::NONE, None, &mut draw);
        }
        self.frame(Modifiers::NONE, None, &mut draw)
    }

    pub fn shows(&mut self, text: &str, draw: impl FnMut(&mut egui::Ui)) -> bool {
        self.words(draw).iter().any(|w| w.0.contains(text))
    }

    /// Clicks on the words that are exactly `text`, with `modifiers` held.
    pub fn click_with(&mut self, modifiers: Modifiers, text: &str, mut draw: impl FnMut(&mut egui::Ui)) {
        let found = self.words(&mut draw);
        let at = found.iter().find(|w| w.0 == text);
        let at = at.unwrap_or_else(|| panic!("no {text:?} in {found:?}")).1;
        self.click_at(modifiers, at, draw);
    }

    /// Clicks on the last of the words that are exactly `text`: a field below a label that says the same.
    pub fn click_last(&mut self, text: &str, mut draw: impl FnMut(&mut egui::Ui)) {
        let found = self.words(&mut draw);
        let at = found.iter().rfind(|w| w.0 == text);
        let at = at.unwrap_or_else(|| panic!("no {text:?} in {found:?}")).1;
        self.click_at(Modifiers::NONE, at, draw);
    }

    fn click_at(&mut self, modifiers: Modifiers, at: Pos2, mut draw: impl FnMut(&mut egui::Ui)) {
        self.frame(modifiers, Some(Event::PointerMoved(at)), &mut draw);
        for pressed in [true, false] {
            let button = crate::tests::support::pointer(at, PointerButton::Primary, pressed, modifiers);
            self.frame(modifiers, Some(button), &mut draw);
        }
    }

    /// Presses the control that is `off` from the middle of the words that are exactly `text`, and moves on a little.
    pub fn drag(&mut self, text: &str, off: egui::Vec2, mut draw: impl FnMut(&mut egui::Ui)) {
        let found = self.words(&mut draw);
        let at = found.iter().find(|w| w.0 == text);
        let at = at.unwrap_or_else(|| panic!("no {text:?} in {found:?}")).1 + off;
        let to = at + vec2(10.0, 0.0);
        let button = |at, pressed| crate::tests::support::pointer(at, PointerButton::Primary, pressed, Modifiers::NONE);
        for event in [
            Event::PointerMoved(at),
            button(at, true),
            Event::PointerMoved(to),
            button(to, false),
        ] {
            self.frame(Modifiers::NONE, Some(event), &mut draw);
        }
        self.frame(Modifiers::NONE, None, &mut draw);
    }

    /// The words on screen after the pointer rested on the words that are exactly `text`.
    pub fn hover(&mut self, text: &str, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<(String, Pos2)> {
        let found = self.words(&mut draw);
        let at = found.iter().rfind(|w| w.0 == text);
        let at = at.unwrap_or_else(|| panic!("no {text:?} in {found:?}")).1;
        self.frame(Modifiers::NONE, Some(Event::PointerMoved(at)), &mut draw);
        for _ in 0..4 {
            self.frame(Modifiers::NONE, None, &mut draw);
        }
        self.frame(Modifiers::NONE, None, &mut draw)
    }

    pub fn click(&mut self, text: &str, draw: impl FnMut(&mut egui::Ui)) {
        self.click_with(Modifiers::NONE, text, draw);
    }

    /// Types into the field that has the focus.
    pub fn type_text(&mut self, text: &str, mut draw: impl FnMut(&mut egui::Ui)) {
        self.frame(Modifiers::NONE, Some(Event::Text(text.to_owned())), &mut draw);
    }

    pub fn double_click(&mut self, text: &str, mut draw: impl FnMut(&mut egui::Ui)) {
        let at = self.words(&mut draw).into_iter().find(|w| w.0 == text).unwrap().1;
        self.frame(Modifiers::NONE, Some(Event::PointerMoved(at)), &mut draw);
        for pressed in [true, false, true, false] {
            self.time -= 0.45;
            let button = crate::tests::support::pointer(at, PointerButton::Primary, pressed, Modifiers::NONE);
            self.frame(Modifiers::NONE, Some(button), &mut draw);
        }
    }
}

fn words(shape: &egui::Shape, found: &mut Vec<(String, Pos2)>) {
    match shape {
        // The middle of what is drawn: in a wrapped row a label's own position is the start of the row.
        egui::Shape::Text(t) => found.push((t.galley.text().to_owned(), shape.visual_bounding_rect().center())),
        egui::Shape::Vec(all) => all.iter().for_each(|s| words(s, found)),
        _ => {}
    }
}
