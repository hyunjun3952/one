//! Every camera of the multicam at the playhead side by side, to pick one by looking. A thread with a
//! decoder per camera draws small pictures, and catches up with playback as fast as it can.
use crate::App;
use eframe::egui::{self, Color32, vec2};
use one_core::{AngleView, Time};
use one_media::{Canvas, Cursor, fit, rgb};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// The box a picture is fitted into, in points and pixels.
const CELL: (u32, u32) = (192, 108);
/// Between two rounds: the preview needs the video decoder too.
const ROUND: Duration = Duration::from_millis(60);

/// One camera to draw.
#[derive(Clone, Debug, PartialEq)]
struct Want {
    path: PathBuf,
    proxy: bool,
    /// The time in the file, None when the camera was not filming.
    source: Option<Time>,
}

/// The picture of each camera of the last request drawn, None where there is none.
type Pictures = Vec<Option<egui::ColorImage>>;

pub struct Grid {
    /// None once the thread was told to end.
    requests: Option<Sender<Vec<Want>>>,
    thread: Option<JoinHandle<()>>,
    drawn: Arc<Mutex<Option<Pictures>>>,
    asked: Vec<Want>,
    textures: Vec<Option<egui::TextureHandle>>,
}

/// A decoder still being torn down when the process exits crashes it, so wait for the thread.
impl Drop for Grid {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Grid {
    fn new(ctx: egui::Context) -> Self {
        let (requests, inbox) = channel::<Vec<Want>>();
        let drawn = Arc::new(Mutex::new(None));
        let out = drawn.clone();
        let thread = std::thread::spawn(move || {
            let mut cursors = HashMap::new();
            while let Ok(mut wanted) = inbox.recv() {
                while let Ok(newer) = inbox.try_recv() {
                    wanted = newer;
                }
                cursors.retain(|path: &PathBuf, _| wanted.iter().any(|w| w.path == *path));
                let pictures = wanted.iter().map(|w| picture(&mut cursors, w)).collect();
                *out.lock().unwrap() = Some(pictures);
                ctx.request_repaint();
                std::thread::sleep(ROUND);
            }
        });
        Self {
            requests: Some(requests),
            thread: Some(thread),
            drawn,
            asked: Vec::new(),
            textures: Vec::new(),
        }
    }

    fn request(&mut self, wanted: Vec<Want>) {
        if wanted == self.asked {
            return;
        }
        if let Some(requests) = &self.requests {
            let _ = requests.send(wanted.clone());
        }
        self.asked = wanted;
    }

    fn upload(&mut self, ctx: &egui::Context) {
        let Some(pictures) = self.drawn.lock().unwrap().take() else {
            return;
        };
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
}

/// A camera that cannot be read stays empty: the preview reports the file when its turn comes.
fn picture(cursors: &mut HashMap<PathBuf, Cursor>, want: &Want) -> Option<egui::ColorImage> {
    let source = want.source?;
    if !cursors.contains_key(&want.path) {
        cursors.insert(want.path.clone(), open(&want.path, want.proxy)?);
    }
    let frame = cursors.get_mut(&want.path)?.frame_at(source).ok()?;
    let (mut w, mut h) = (frame.nv12.width(), frame.nv12.height());
    if frame.turn % 2 == 1 {
        (w, h) = (h, w);
    }
    let (_, _, width, height) = fit((w, h), CELL);
    let mut canvas = Canvas::new((width, height), frame.bt709, frame.full_range);
    canvas.draft = true;
    let small = canvas.compose(&[(&frame, Default::default(), 1.0)]).ok()?;
    let pixels = rgb(&small, frame.bt709, frame.full_range);
    Some(egui::ColorImage::from_rgb([width as usize, height as usize], &pixels))
}

fn open(path: &Path, proxy: bool) -> Option<Cursor> {
    if proxy {
        Cursor::open_proxy(path).ok()
    } else {
        Cursor::open(path).ok()
    }
}

impl App {
    fn wanted(&self, views: &[AngleView]) -> Vec<Want> {
        let half = self.editor.project.rate.frame_time(1) / 2;
        views
            .iter()
            .map(|view| {
                let proxy = self.proxies.get(&view.media);
                let path = proxy
                    .cloned()
                    .or_else(|| Some(self.editor.project.media(view.media)?.path.clone()));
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
            self.angle_grid = None;
            return;
        }
        let views = self.editor.project.angle_views(self.playhead);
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
                        painter.rect_filled(rect, 4.0, crate::chrome::WELL);
                        let texture = textures.get(i).and_then(Option::as_ref);
                        if let Some(texture) = texture.filter(|_| view.source.is_some()) {
                            let shown = egui::Rect::from_center_size(rect.center(), texture.resolution_vec2());
                            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                            painter.image(texture.id(), shown, uv, Color32::WHITE);
                        } else if view.source.is_none() {
                            let font = egui::FontId::proportional(12.0);
                            let centre = egui::Align2::CENTER_CENTER;
                            painter.text(rect.center(), centre, "촬영 없음", font, ui.visuals().weak_text_color());
                        }
                        let number = rect.min + vec2(6.0, 4.0);
                        let font = egui::FontId::proportional(12.0);
                        painter.text(number, egui::Align2::LEFT_TOP, i + 1, font, Color32::WHITE);
                        let stroke = if view.shown {
                            egui::Stroke::new(2.0, Color32::WHITE)
                        } else if response.hovered() {
                            egui::Stroke::new(1.0, Color32::from_rgb(170, 172, 178))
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
                ui.weak("누르면 재생 위치부터, Ctrl+누르면 이 구간 전체를 바꿉니다");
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
        let p = &self.editor.project;
        let multicam = p
            .clip(id)
            .is_some_and(|c| p.multicams.iter().flatten().any(|a| a.media == c.media));
        if !multicam {
            return;
        }
        self.section(ui, "멀티캠", "멀티캠", |app, ui| {
            ui.weak("색·효과·화면 배치는 카메라마다 따로 기억합니다.");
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
            n => format!("같은 카메라의 구간 {n}곳에 적용했습니다"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Action;
    use one_core::{Look, SECOND, VideoInfo};
    use std::time::Instant;

    /// Two one colour cameras of 4 s, made one multicam.
    fn two_cameras(name: &str) -> (App, PathBuf) {
        one_media::init().unwrap();
        let dir = std::env::temp_dir().join(format!("one-angles-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(&egui::Context::default(), dir.join("data"));
        let files = ["red", "blue"].map(|colour| {
            let file = dir.join(format!("{colour}.mp4"));
            let status = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c={colour}:s=640x360:r=30:d=4"))
                .args(["-c:v", "h264_nvenc", "-pix_fmt", "yuv420p"])
                .arg(&file)
                .status()
                .expect("ffmpeg command");
            assert!(status.success());
            file
        });
        app.editor.edit(|p| {
            let video = Some(VideoInfo {
                width: 640,
                height: 360,
                rate: p.rate,
            });
            let a = p.add_media(files[0].clone(), 4 * SECOND, video.clone(), 1);
            let b = p.add_media(files[1].clone(), 4 * SECOND, video, 1);
            p.append(a);
            p.overlay(b, 0);
        });
        let noise: Vec<u8> = (0..400u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let p = &app.editor.project;
        let media = [p.media[0].id, p.media[1].id];
        for m in media {
            app.peaks.insert((m, 0), noise.clone());
        }
        let p = &app.editor.project;
        app.timeline.selected = media.map(|m| p.clips().find(|c| c.media == m).unwrap().id).to_vec();
        app.run(Action::MakeMulticam);
        (app, dir)
    }

    #[test]
    fn every_camera_is_drawn_beside_the_others() {
        let (mut app, dir) = two_cameras("drawn");
        app.playhead = SECOND;
        let views = app.editor.project.angle_views(app.playhead);
        let mut grid = Grid::new(egui::Context::default());
        grid.request(app.wanted(&views));
        let end = Instant::now() + Duration::from_secs(20);
        let pictures = loop {
            if let Some(pictures) = grid.drawn.lock().unwrap().take() {
                break pictures;
            }
            assert!(Instant::now() < end, "the pictures did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        };
        let colour = |i: usize| pictures[i].as_ref().unwrap()[(96, 54)];
        assert!(colour(0).r() > 200 && colour(0).b() < 60, "{:?}", colour(0));
        assert!(colour(1).b() > 200 && colour(1).r() < 60, "{:?}", colour(1));
        drop(grid);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_window_shows_a_multicam_and_closing_it_ends_its_thread() {
        let (mut app, dir) = two_cameras("window");
        let ctx = egui::Context::default();
        app.angles = true;
        for playhead in [SECOND, 100 * SECOND] {
            app.playhead = playhead;
            let mut output = ctx.run_ui(Default::default(), |ui| app.angles_ui(&ui.ctx().clone()));
            output.textures_delta.clear();
            assert!(app.angle_grid.is_some() && app.angles);
        }
        app.angles = false;
        let mut output = ctx.run_ui(Default::default(), |ui| app.angles_ui(&ui.ctx().clone()));
        output.textures_delta.clear();
        assert!(app.angle_grid.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_look_of_a_camera_goes_to_its_other_parts_in_one_undo_step() {
        let (mut app, dir) = two_cameras("grade");
        for (t, angle) in [(SECOND, 1), (2 * SECOND, 0), (3 * SECOND, 1)] {
            app.playhead = t;
            app.show_angle(angle, false);
        }
        let exposure = |app: &App, t| app.editor.project.multicam_at(t).unwrap().look.exposure;
        let part = app.editor.project.multicam_at(SECOND).unwrap().id;
        app.editor.edit(|p| {
            p.set_look(
                part,
                Look {
                    exposure: 1.0,
                    ..Look::default()
                },
            )
        });
        app.grade_camera(part);
        assert_eq!((exposure(&app, 3 * SECOND), exposure(&app, 0)), (1.0, 0.0));
        app.editor.undo();
        assert_eq!(exposure(&app, 3 * SECOND), 0.0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
