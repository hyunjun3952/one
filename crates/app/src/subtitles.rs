//! Subtitles: the text and look of the selected cue, files, speech recognition, and the preview.
mod files;
mod fonts;
mod speech;

use crate::App;
use crate::inspector::finished;
use crate::job::Job;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, vec2};
pub(crate) use files::Replace;
pub(crate) use fonts::font_picker;
use one_core::{Cue, CueStyle, Project, SubtitleFormat, SubtitleStyle, Time, srt};
use one_media::{Bitmap, Whisper};
pub(crate) use speech::{Fetching, Listening, Purpose, Script};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// What a recognition result depends on: where every clip sits and what part of its file it plays.
fn same_timing(before: &Project, now: &Project) -> bool {
    let timing = |c: &one_core::Clip| (c.media, c.stream, c.start, c.source_in, c.duration, c.speed, c.ramp);
    before.rate == now.rate
        && before.clips().map(timing).eq(now.clips().map(timing))
        && before.clips().all(|clip| {
            before
                .media(clip.media)
                .zip(now.media(clip.media))
                .is_some_and(|(a, b)| a.path == b.path && a.generated == b.generated)
        })
}

/// The preview's copy of the subtitle bitmap on the GPU.
#[derive(Default)]
pub struct Overlay {
    renderer: one_media::Subtitles,
    /// Says where the text of the selected title lies, see `area.rs`.
    pub(crate) titles: one_media::Subtitles,
    texture: Option<(Arc<Bitmap>, egui::TextureHandle)>,
}

/// What `chrome::footer` with one button takes under the content.
fn footer_height(ui: &egui::Ui) -> f32 {
    4.0 + 6.0 + ui.spacing().interact_size.y + 3.0 * ui.spacing().item_spacing.y
}

impl App {
    pub fn subtitle_controls(&mut self, ui: &mut egui::Ui) {
        let Some(start) = self.timeline.cue else { return };
        let Some(cue) = self.editor.project().subtitles.iter().find(|c| c.start == start) else {
            return;
        };
        let (text, own) = (cue.text.clone(), cue.style);
        let looks = cue.styled(&self.editor.project().style);
        // Folded away, there would be no box to type in.
        if self.timeline.type_cue {
            self.view.closed.retain(|c| c != "자막");
        }
        self.section(ui, "자막", "자막", |app, ui| {
            let mut text = text;
            let mut edit = egui::TextEdit::multiline(&mut text)
                .id_salt(("cue", start))
                .desired_rows(3)
                .show(ui);
            let field = edit.response.response;
            // Asked for after the field is drawn: the key that added the cue is not typed into it.
            if std::mem::take(&mut app.timeline.type_cue) {
                field.request_focus();
                let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
                edit.state.cursor.set_char_range(Some(all));
                edit.state.store(ui.ctx(), field.id);
            }
            if field.changed() {
                app.set_cue_text(start, &text);
            }
            if field.lost_focus() {
                app.editor.finish_gesture();
            }
            if ui.button("자막 삭제").clicked() {
                app.delete_cue();
            }
        });
        self.section(ui, "이 자막 모양", "이 자막 모양", |app, ui| {
            app.cue_style_controls(ui, start, own, looks);
        });
        self.section(ui, "자막 모양", "모든 자막 모양", |app, ui| {
            app.style_presets(ui);
            let mut style = app.editor.project().style.clone();
            ui.horizontal_wrapped(|ui| {
                for (name, preset) in SubtitleStyle::presets() {
                    if ui.button(name).clicked() {
                        let font = std::mem::take(&mut style.font);
                        app.editor.edit(|p| p.style = SubtitleStyle { font, ..preset });
                        style = app.editor.project().style.clone();
                    }
                }
            });
            font_picker(app, ui, "subtitle font", &style.font, |app, font| {
                app.editor.edit(|p| p.style.font = font);
            });
            style = app.editor.project().style.clone();
            let mut responses = Vec::new();
            for (value, range, name) in [
                (&mut style.size, 0.03..=0.15, "크기 %"),
                (&mut style.bottom, 0.1..=1.0, "높이 %"),
                (&mut style.outline, 0.0..=0.15, "외곽선 %"),
                (&mut style.shadow, 0.0..=0.15, "그림자 %"),
                (&mut style.background, 0.0..=1.0, "배경 %"),
            ] {
                crate::inspector::slider(ui, &mut responses, value, range, name, 100.0);
            }
            let mut coloured = false;
            for (value, name) in [(&mut style.color, "글자색"), (&mut style.outline_color, "외곽선색")] {
                ui.horizontal(|ui| {
                    coloured |= ui.color_edit_button_srgb(value).changed();
                    ui.label(name);
                });
            }
            ui.horizontal(|ui| {
                let mut on = style.highlight.is_some();
                let toggled = ui
                    .checkbox(&mut on, "말하는 단어 강조")
                    .on_hover_text("단어별 시간은 글자 수로 추정")
                    .changed();
                if toggled {
                    let highlight = on.then_some([255, 225, 60]);
                    app.editor.edit(|p| p.style.highlight = highlight);
                    style.highlight = highlight;
                }
                if let Some(colour) = &mut style.highlight {
                    coloured |= ui.color_edit_button_srgb(colour).changed();
                }
            });
            let held = ui.input(|i| i.pointer.any_down());
            let picked = style.clone();
            app.pick(coloured, held, |p| p.style = picked);
            if responses.iter().any(|r| r.changed()) {
                let style = style.clamped();
                app.adjust(egui::Id::unique("subtitle-style"), |p| p.style = style);
            }
            if responses.iter().any(finished) {
                app.editor.finish_gesture();
            }
        });
        // Under the look: a long list would push it down.
        if self.selected_group().is_none() {
            self.subtitle_list(ui);
        }
    }

    /// What the cue at `start` has different from all others: `own`, with which it `looks` so. Only what is changed
    /// here stops following the style of all subtitles.
    fn cue_style_controls(&mut self, ui: &mut egui::Ui, start: Time, mut own: CueStyle, mut looks: SubtitleStyle) {
        let put = move |style: CueStyle| {
            move |p: &mut Project| {
                if let Some(c) = p.subtitles.iter_mut().find(|c| c.start == start) {
                    c.style = style;
                }
            }
        };
        let mut responses = Vec::new();
        for (value, own, range, name) in [
            (&mut looks.size, &mut own.size, 0.03..=0.15, "크기 %"),
            (&mut looks.bottom, &mut own.bottom, 0.1..=1.0, "높이 %"),
        ] {
            crate::inspector::slider(ui, &mut responses, value, range, name, 100.0);
            if responses.last().is_some_and(|r| r.changed()) {
                *own = Some(*value);
            }
        }
        if responses.iter().any(|r| r.changed()) {
            self.adjust(egui::Id::unique(("cue-style", start)), put(own));
        }
        self.settle(&responses);
        let coloured = ui.horizontal(|ui| {
            let changed = ui.color_edit_button_srgb(&mut looks.color).changed();
            ui.label("글자색");
            changed
        });
        if coloured.inner {
            own.color = Some(looks.color);
        }
        let held = ui.input(|i| i.pointer.any_down());
        self.pick(coloured.inner, held, put(own));
        let reset = ui.add_enabled(own != CueStyle::default(), egui::Button::new("기본값으로"));
        if reset.on_disabled_hover_text("모든 자막 모양과 같습니다").clicked() {
            self.editor.edit(put(CueStyle::default()));
        }
    }

    /// Every cue as a row of time and words, found by what is typed above them. A click goes to the cue
    /// and gives its text box (in the inspector) the keyboard. Not there without subtitles: the subtitle
    /// menu says how to make them.
    pub(crate) fn subtitle_list(&mut self, ui: &mut egui::Ui) {
        let count = self.editor.project().subtitles.len();
        if count == 0 {
            return;
        }
        self.section(ui, "자막 목록", &format!("자막 목록 · {count}"), |app, ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.view.cue_find)
                    .hint_text("찾기")
                    .desired_width(f32::INFINITY),
            );
            let find = app.view.cue_find.to_lowercase();
            let cues = &app.editor.project().subtitles;
            let shown: Vec<usize> = (0..count)
                .filter(|&i| find.is_empty() || cues[i].text.to_lowercase().contains(&find))
                .collect();
            if shown.is_empty() {
                ui.weak("검색 결과 없음");
                return;
            }
            if !find.is_empty() {
                let with = &mut app.view.cue_replace;
                let replace = ui.horizontal(|ui| {
                    // The button first, from the right: the field takes the rest of a narrow panel.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let clicked = ui.button("모두 바꾸기").clicked();
                        let field = egui::TextEdit::singleline(with).hint_text("바꿀 내용");
                        ui.add(field.desired_width(f32::INFINITY));
                        clicked
                    })
                    .inner
                });
                if replace.inner {
                    let (mut changed, with) = (0, with.clone());
                    app.editor.edit(|p| changed = p.replace_in_cues(&find, &with));
                    app.message = format!("자막 {changed}개 수정");
                    return;
                }
            }
            let height = ui.spacing().interact_size.y;
            let mut go = None;
            egui::ScrollArea::vertical()
                .id_salt("cue list")
                .max_height(240.0)
                .auto_shrink([false, true])
                .show_rows(ui, height, shown.len(), |ui, rows| {
                    for &i in &shown[rows] {
                        let cue = &app.editor.project().subtitles[i];
                        let here = (cue.start..cue.end()).contains(&app.playhead);
                        let line = cue.text.replace(['\n', '\r'], " ");
                        let text = format!("{}  {line}", crate::chrome::min_sec(cue.start / one_core::SECOND));
                        let width = ui.available_width();
                        let row = egui::Button::selectable(here, text)
                            .truncate()
                            .min_size(vec2(width, height));
                        if ui.add(row).clicked() {
                            go = Some(cue.start);
                        }
                    }
                });
            if let Some(start) = go {
                app.close_source();
                app.seek(start);
                app.timeline.cue = Some(start);
                app.timeline.type_cue = true;
            }
        });
    }

    /// Only the text: times from files and speech fall between frames and must not move.
    pub(crate) fn set_cue_text(&mut self, start: Time, text: &str) {
        self.adjust(egui::Id::unique(("cue-text", start)), |p| {
            if let Some(c) = p.subtitles.iter_mut().find(|c| c.start == start && c.text != text) {
                // The heard word times were of the old words.
                (c.text, c.words) = (text.to_owned(), Vec::new());
            }
        });
    }

    /// The colour picker reports changes but no end of a drag: the step ends when the button is up.
    pub(crate) fn pick(&mut self, picked: bool, held: bool, change: impl FnOnce(&mut Project)) {
        if picked {
            self.view.picking = true;
            self.adjust(egui::Id::unique("subtitle-picker"), change);
        }
        if self.view.picking && !held {
            self.view.picking = false;
            self.editor.finish_gesture();
        }
    }

    pub fn delete_cue(&mut self) {
        let Some(start) = self.timeline.cue.take() else { return };
        self.editor.edit(|p| {
            if let Some(i) = p.subtitles.iter().position(|c| c.start == start) {
                p.remove_cue(i);
            }
        });
    }

    /// The selected cue, or else the one at the playhead, when another follows it.
    pub(crate) fn cue_to_merge(&self) -> Option<usize> {
        let p = self.editor.project();
        let here = || p.subtitle_at(self.playhead).map(|c| c.start);
        let start = self.timeline.cue.or_else(here)?;
        let last = p.subtitles.len().checked_sub(1)?;
        p.subtitles[..last].iter().position(|c| c.start == start)
    }

    /// Draws the cue at the playhead over the preview, from the same bitmap as the export.
    pub fn paint_subtitle(&mut self, ui: &egui::Ui, canvas: egui::Rect) -> Option<egui::Rect> {
        let p = self.editor.project();
        let size = p.size;
        let cue = p.subtitle_at(self.playhead)?;
        let word = Some(cue.word_at(self.playhead - cue.start));
        let bitmap = match self
            .overlay
            .renderer
            .bitmap_at(&cue.text, &cue.styled(&p.style), size, word)
        {
            Ok(Some(b)) => b,
            Ok(None) => return None,
            Err(e) => {
                self.fail(format!("자막 표시 실패: {e:#}"));
                return None;
            }
        };
        if self
            .overlay
            .texture
            .as_ref()
            .is_none_or(|t| !Arc::ptr_eq(&t.0, &bitmap))
        {
            let image = egui::ColorImage::from_rgba_unmultiplied([bitmap.width, bitmap.height], &bitmap.rgba);
            let texture = ui.ctx().load_texture("subtitle", image, Default::default());
            self.overlay.texture = Some((bitmap.clone(), texture));
        }
        let scale = canvas.width() / size.0 as f32;
        let at = canvas.min + vec2(bitmap.x as f32, bitmap.y as f32) * scale;
        let rect = egui::Rect::from_min_size(at, vec2(bitmap.width as f32, bitmap.height as f32) * scale);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let texture = self.overlay.texture.as_ref().unwrap().1.id();
        ui.painter()
            .with_clip_rect(canvas)
            .image(texture, rect, uv, Color32::WHITE);
        Some(rect)
    }

    /// Selects the cue that is on screen and puts the keyboard in its text.
    pub(crate) fn edit_cue_at_playhead(&mut self, ctx: &egui::Context) {
        let Some(start) = self.editor.project().subtitle_at(self.playhead).map(|c| c.start) else {
            return;
        };
        self.pause();
        (self.timeline.cue, self.timeline.type_cue) = (Some(start), true);
        self.timeline.selected.clear();
        ctx.request_repaint();
    }
}

#[cfg(test)]
#[path = "tests/subtitles.rs"]
mod tests;
