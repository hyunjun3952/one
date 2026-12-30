//! Every camera of the multicam at the playhead side by side, to pick one by looking. A thread with a
//! decoder per camera draws small pictures, and catches up with playback as fast as it can.
use crate::App;
use crate::chrome::{ACCENT, Themed};
use crate::job::caught;
use crate::sync::Locked;
use eframe::egui::{self, Color32, vec2};
use one_core::{AngleView, Time};
use one_media::{Cursor, Server, shrunk};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The box a picture is fitted into, in points and pixels.
const CELL: (u32, u32) = (192, 108);
/// Between two rounds: the preview needs the video decoder too.
const ROUND: Duration = Duration::from_millis(60);

/// The border of the camera on screen. A dark one is lost on a dark picture, a white one on the light panel.
const SHOWN: Themed = Themed {
    dark: Color32::WHITE,
    light: ACCENT.light,
};

/// One camera to draw.
#[derive(Clone, Debug, PartialEq)]
struct Want {
    path: PathBuf,
    proxy: bool,
    /// The time in the file, None when the camera was not filming.
    source: Option<Time>,
}

/// The picture of each camera of a request, None where there is none.
type Pictures = Vec<Option<egui::ColorImage>>;

/// The last pictures drawn, with the request they are for.
type Drawn = Arc<Mutex<Option<(Vec<Want>, Pictures)>>>;

/// Whether two requests are for the same cameras in the same cells, whatever the time.
fn same_cameras(a: &[Want], b: &[Want]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.path == b.path && a.proxy == b.proxy)
}

pub struct Grid {
    decoder: Server<Vec<Want>>,
    /// Tells the thread to stop at the next camera: the window is closed.
    quit: Arc<AtomicBool>,
    drawn: Drawn,
    asked: Vec<Want>,
    textures: Vec<Option<egui::TextureHandle>>,
}

impl Grid {
    fn new(ctx: egui::Context) -> Self {
        let mut cursors = HashMap::new();
        Self::drawing(ctx, move |wanted: &[Want], quit: &AtomicBool| {
            cursors.retain(|path: &PathBuf, _| wanted.iter().any(|w| w.path == *path));
            let mut pictures = Vec::new();
            for want in wanted {
                if quit.load(Relaxed) {
                    return None;
                }
                pictures.push(picture(&mut cursors, want));
            }
            Some(pictures)
        })
    }

    /// A grid whose pictures `draw` makes on a thread of its own, None when told to quit.
    fn drawing(
        ctx: egui::Context,
        mut draw: impl FnMut(&[Want], &AtomicBool) -> Option<Pictures> + Send + 'static,
    ) -> Self {
        let drawn = Arc::new(Mutex::new(None));
        let quit = Arc::new(AtomicBool::new(false));
        let (out, stop) = (drawn.clone(), quit.clone());
        let decoder = Server::new(move |inbox: Receiver<Vec<Want>>| {
            while let Ok(mut wanted) = inbox.recv() {
                while let Ok(newer) = inbox.try_recv() {
                    wanted = newer;
                }
                // A panic is a round without pictures: the thread goes on with the next one.
                let drawn = caught(|| draw(&wanted, &stop)).unwrap_or_else(|_| Some(vec![None; wanted.len()]));
                let Some(pictures) = drawn else { break };
                *out.locked() = Some((wanted, pictures));
                ctx.request_repaint();
                std::thread::sleep(ROUND);
            }
        });
        Self {
            decoder,
            quit,
            drawn,
            asked: Vec::new(),
            textures: Vec::new(),
        }
    }

    fn request(&mut self, wanted: Vec<Want>) {
        if wanted == self.asked {
            return;
        }
        // Other cameras: what the cells showed is of another clip.
        if !same_cameras(&wanted, &self.asked) {
            self.textures.clear();
        }
        self.decoder.send(wanted.clone());
        self.asked = wanted;
    }

    /// Puts the last pictures drawn in their cells, unless they are for other cameras than those asked last.
    fn upload(&mut self, ctx: &egui::Context) {
        let Some((wanted, pictures)) = self.drawn.locked().take() else {
            return;
        };
        if !same_cameras(&wanted, &self.asked) {
            return;
        }
        self.textures.resize(pictures.len(), None);
        for (i, (texture, image)) in self.textures.iter_mut().zip(pictures).enumerate() {
            match (texture.as_mut(), image) {
                (Some(t), Some(image)) => t.set(image, Default::default()),
                (None, Some(image)) => {
                    *texture = Some(ctx.load_texture(format!("angle{i}"), image, Default::default()));
                }
                (_, None) => *texture = None,
            }
        }
    }

    /// Stops the thread at the next camera and gives it to be waited for, without waiting now: a camera being
    /// read may take a while.
    fn retire(self) -> std::thread::JoinHandle<()> {
        self.quit.store(true, Relaxed);
        let decoder = self.decoder;
        std::thread::spawn(move || drop(decoder))
    }
}

/// A camera that cannot be read stays empty: the preview reports the file when its turn comes.
fn picture(cursors: &mut HashMap<PathBuf, Cursor>, want: &Want) -> Option<egui::ColorImage> {
    let source = want.source?;
    if !cursors.contains_key(&want.path) {
        cursors.insert(want.path.clone(), crate::playback::open(&want.path, want.proxy).ok()?);
    }
    let Ok(frame) = cursors.get_mut(&want.path)?.frame_at(source) else {
        // It would fail for good, also once the drive is back.
        cursors.remove(&want.path);
        return None;
    };
    let (width, height, pixels) = shrunk(&frame, CELL, true).ok()?;
    Some(egui::ColorImage::from_rgb([width as usize, height as usize], &pixels))
}

impl App {
    /// Closes the angle grid; its thread is waited for on exit.
    pub(crate) fn close_angles(&mut self) {
        if let Some(grid) = self.angle_grid.take() {
            let thread = grid.retire();
            self.workers.keep(thread);
        }
    }

    fn wanted(&self, views: &[AngleView]) -> Vec<Want> {
        let half = self.editor.project().rate.frame_time(1) / 2;
        views
            .iter()
            .map(|view| {
                let proxy = self.proxy.ready.get(&view.media);
                let path = proxy
                    .cloned()
                    .or_else(|| Some(self.editor.project().media(view.media)?.path.clone()));
                Want {
                    path: path.unwrap_or_default(),
                    proxy: proxy.is_some(),
                    source: view.source.map(|s| s + half),
                }
            })
            .collect()
    }

    /// The window of camera angles. Clicking one is its number key; with Ctrl, the whole part.
    pub fn angles_ui(&mut self, ctx: &egui::Context) {
        if !self.angles {
            return self.close_angles();
        }
        let views = self.editor.project().angle_views(self.playhead);
        let wanted = self.wanted(&views);
        let grid = self.angle_grid.get_or_insert_with(|| Grid::new(ctx.clone()));
        grid.request(wanted);
        grid.upload(ctx);
        let textures = grid.textures.clone();
        let (mut open, mut picked) = (true, None);
        egui::Window::new("멀티캠 각도")
            .open(&mut open)
            .default_pos([200.0, 110.0])
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                if views.is_empty() {
                    ui.weak("재생 위치에 멀티캠 클립이 없습니다");
                    return;
                }
                let columns = (views.len() as f32).sqrt().ceil() as usize;
                egui::Grid::new("angles").spacing([8.0, 8.0]).show(ui, |ui| {
                    for (i, view) in views.iter().enumerate() {
                        let size = vec2(CELL.0 as f32, CELL.1 as f32);
                        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                        let painter = ui.painter();
                        painter.rect_filled(rect, 4.0, crate::chrome::WELL.dark);
                        let texture = textures.get(i).and_then(Option::as_ref);
                        if let Some(texture) = texture.filter(|_| view.source.is_some()) {
                            let shown = egui::Rect::from_center_size(rect.center(), texture.resolution_vec2());
                            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                            painter.image(texture.id(), shown, uv, Color32::WHITE);
                        } else if view.source.is_none() {
                            let font = egui::FontId::proportional(12.0);
                            let centre = egui::Align2::CENTER_CENTER;
                            painter.text(rect.center(), centre, "촬영 없음", font, crate::chrome::MEMO.dark);
                        }
                        let number = rect.min + vec2(6.0, 4.0);
                        let font = egui::FontId::proportional(12.0);
                        painter.text(number, egui::Align2::LEFT_TOP, i + 1, font, Color32::WHITE);
                        let stroke = if view.shown {
                            egui::Stroke::new(2.0, SHOWN.of(ctx))
                        } else if response.hovered() {
                            egui::Stroke::new(1.0, crate::timeline::HOVER.of(ctx))
                        } else {
                            egui::Stroke::NONE
                        };
                        painter.rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
                        if response.clicked() {
                            picked = Some((i, ui.input(|input| input.modifiers.command)));
                        }
                        if (i + 1) % columns == 0 {
                            ui.end_row();
                        }
                    }
                });
                ui.weak("클릭: 재생 위치부터 · Ctrl+클릭: 구간 전체");
            });
        if let Some((angle, whole)) = picked {
            self.show_angle(angle, whole);
        }
        self.angles = open;
    }

    /// Properties of a multicam clip: handing its look to the other parts of its camera.
    pub(crate) fn camera_controls(&mut self, ui: &mut egui::Ui) {
        let Some((id, _)) = self.linked(one_core::TrackKind::Video) else {
            return;
        };
        let p = self.editor.project();
        let multicam = p.clip(id).is_some_and(|c| p.is_multicam(c.media));
        if !multicam {
            return;
        }
        self.section(ui, "멀티캠", "멀티캠", |app, ui| {
            ui.weak("색·효과·배치는 카메라별로 저장됩니다");
            if ui.button("같은 카메라의 모든 구간에 적용").clicked() {
                app.grade_camera(id);
            }
            if ui.button("각도 보기").clicked() {
                app.angles = true;
            }
        });
    }

    fn grade_camera(&mut self, clip: u32) {
        let mut changed = 0;
        self.editor.edit(|p| changed = p.grade_camera(clip));
        self.message = match changed {
            0 => "바꿀 다른 구간이 없습니다".to_owned(),
            n => format!("구간 {n}곳에 적용"),
        };
    }
}

#[cfg(test)]
#[path = "tests/angles.rs"]
mod tests;
