//! The thumbnail window: the frame at the playhead with a title over it, saved as a PNG.
use crate::App;
use eframe::egui;
use one_core::SubtitleStyle;

/// Big yellow letters with a thick outline, in the middle of the lower half, as thumbnails usually have.
fn style() -> SubtitleStyle {
    SubtitleStyle {
        size: 0.16,
        color: [255, 225, 60],
        outline: 0.12,
        bottom: 0.85,
        ..SubtitleStyle::default()
    }
}

impl App {
    pub fn thumbnail_ui(&mut self, ctx: &egui::Context) {
        let Some(mut title) = self.thumbnail_title.take() else {
            return;
        };
        let (mut open, mut save) = (true, false);
        crate::chrome::dialog(ctx, "썸네일 만들기")
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("재생 위치의 장면 위에 제목을 얹어 PNG로 저장합니다.");
                ui.add(
                    egui::TextEdit::multiline(&mut title)
                        .desired_rows(2)
                        .hint_text("제목 (줄바꿈 가능)"),
                );
                save = crate::chrome::footer(ui, |ui| ui.add(crate::chrome::primary("저장")).clicked());
            });
        if save {
            self.save_thumbnail(&title);
        } else if open {
            self.thumbnail_title = Some(title);
        }
    }

    fn save_thumbnail(&mut self, title: &str) {
        let duration = self.editor.project.duration();
        if duration == 0 {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("thumbnail.png")
            .save_file()
        else {
            // Keep the window and the text: the name of the file was the only thing missing.
            self.thumbnail_title = Some(title.to_owned());
            return;
        };
        let t = self.playhead.min(duration - 1);
        let title = title.to_owned();
        self.save_picture(path, move |project, path| {
            one_media::thumbnail(project, t, path, &title, &style())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_written_off_the_ui_thread_and_reported() {
        let data = std::env::temp_dir().join(format!("one-picture-{}", std::process::id()));
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, data.clone());
        let ui = std::thread::current().id();
        app.save_picture(data.join("frame.png"), move |_, _| {
            assert_ne!(std::thread::current().id(), ui);
            Ok(())
        });
        for thread in app.decoding.drain(..) {
            thread.join().unwrap();
        }
        app.analyze(&ctx);
        assert!(app.message.starts_with("저장했습니다"), "{}", app.message);
    }
}
