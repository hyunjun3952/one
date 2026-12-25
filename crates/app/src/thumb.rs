//! The thumbnail window: the frame at the playhead with a title over it, saved as a PNG.
use crate::App;
use crate::job::Job;
use eframe::egui;
use one_core::SubtitleStyle;

#[derive(Default)]
pub(crate) struct Thumbnail {
    title: String,
    preview: Option<Preview>,
    /// Alive while a thread makes one, also one that is no longer wanted.
    making: std::sync::Weak<()>,
}

struct Preview {
    revision: u64,
    at: one_core::Time,
    job: Job<Result<egui::ColorImage, String>>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
}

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
        let Some(mut thumbnail) = self.thumbnail.take() else {
            return;
        };
        let duration = self.editor.project.duration();
        let at = self.playhead.min(duration.saturating_sub(1));
        let revision = self.editor.revision;
        if thumbnail
            .preview
            .as_ref()
            .is_some_and(|p| p.revision != revision || p.at != at)
        {
            thumbnail.preview = None;
        }
        let (mut open, mut save, mut preview) = (true, false, false);
        crate::chrome::dialog(ctx, "썸네일 만들기")
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("현재 장면 + 제목, PNG 저장");
                if ui
                    .add(
                        egui::TextEdit::multiline(&mut thumbnail.title)
                            .desired_rows(2)
                            .hint_text("제목"),
                    )
                    .changed()
                {
                    thumbnail.preview = None;
                }
                if let Some(current) = &mut thumbnail.preview {
                    if let Some(result) = current.job.take() {
                        match result {
                            Ok(image) => {
                                current.texture =
                                    Some(ctx.load_texture("thumbnail-preview", image, Default::default()));
                            }
                            Err(error) => current.error = Some(error),
                        }
                    }
                    if let Some(texture) = &current.texture {
                        ui.add(egui::Image::new(texture).max_size(egui::vec2(360.0, 220.0)));
                    } else if let Some(error) = &current.error {
                        ui.label(format!("미리보기 실패: {error}"));
                    } else {
                        ui.spinner();
                    }
                }
                crate::chrome::footer(ui, |ui| {
                    // One at a time: each holds decoders of its own until it is done.
                    let making = thumbnail.making.strong_count() > 0;
                    save = ui
                        .add_enabled(duration > 0, crate::chrome::primary("저장"))
                        .on_disabled_hover_text("타임라인에 클립을 추가하세요")
                        .clicked();
                    preview = ui
                        .add_enabled(duration > 0 && !making, egui::Button::new("미리보기"))
                        .on_disabled_hover_text(if making {
                            "미리보기를 만드는 중입니다"
                        } else {
                            "타임라인에 클립을 추가하세요"
                        })
                        .clicked();
                });
            });
        if save {
            self.pause();
            self.save_thumbnail(thumbnail.title.clone(), at);
            // Open until a file is chosen.
            self.thumbnail = Some(thumbnail);
        } else if open {
            if preview {
                self.pause();
                let job: Job<Result<egui::ColorImage, String>> = Job::default();
                let worker = job.worker();
                let alive = std::sync::Arc::new(());
                thumbnail.making = std::sync::Arc::downgrade(&alive);
                let (project, ctx, title) = (self.editor.snapshot.clone(), ctx.clone(), thumbnail.title.clone());
                self.workers.keep(std::thread::spawn(move || {
                    worker.run(|| {
                        let pixels = one_media::thumbnail_rgb(&project, at, &title, &style())
                            .map_err(|error| format!("{error:#}"))?;
                        let (w, h) = (project.size.0 as usize, project.size.1 as usize);
                        let step = w.div_ceil(480).max(h.div_ceil(300)).max(1);
                        let size = [w.div_ceil(step), h.div_ceil(step)];
                        let mut pixels_small = Vec::with_capacity(size[0] * size[1] * 3);
                        for row in pixels.chunks_exact(w * 3).step_by(step) {
                            for rgb in row.as_chunks::<3>().0.iter().step_by(step) {
                                pixels_small.extend_from_slice(rgb);
                            }
                        }
                        Ok(egui::ColorImage::from_rgb(size, &pixels_small))
                    });
                    drop(alive);
                    ctx.request_repaint();
                }));
                thumbnail.preview = Some(Preview {
                    revision,
                    at,
                    job,
                    texture: None,
                    error: None,
                });
            }
            self.thumbnail = Some(thumbnail);
        }
    }

    fn save_thumbnail(&mut self, title: String, at: one_core::Time) {
        self.ask_file(
            |dialog| {
                dialog
                    .add_filter("PNG", &["png"])
                    .set_file_name("thumbnail.png")
                    .save_file()
            },
            move |app, path| {
                app.thumbnail = None;
                app.save_picture(path, move |project, path| {
                    one_media::thumbnail(project, at, path, &title, &style())
                });
            },
        );
    }
}

#[cfg(test)]
#[path = "tests/thumb.rs"]
mod tests;
