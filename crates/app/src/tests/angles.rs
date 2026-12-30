use super::*;
use crate::keys::Action;
use one_core::{Look, SECOND, VideoInfo};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::channel;
use std::time::Instant;

/// Two one colour cameras of 4 s, made one multicam.
fn two_cameras(name: &str) -> (App, PathBuf) {
    one_media::init().unwrap();
    let dir = crate::tests::support::data_dir(&format!("angles-{name}"));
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
    let p = app.editor.project();
    let media = [p.media[0].id, p.media[1].id];
    for m in media {
        app.library.peaks.insert((m, 0), noise.clone());
    }
    let p = app.editor.project();
    app.timeline.selected = media.map(|m| p.clips().find(|c| c.media == m).unwrap().id).to_vec();
    app.run(Action::MakeMulticam);
    (app, dir)
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn every_camera_is_drawn_beside_the_others() {
    let (mut app, dir) = two_cameras("drawn");
    app.playhead = SECOND;
    let views = app.editor.project().angle_views(app.playhead);
    let mut grid = Grid::new(egui::Context::default());
    grid.request(app.wanted(&views));
    let end = Instant::now() + Duration::from_secs(20);
    let pictures = loop {
        if let Some((_, pictures)) = grid.drawn.lock().unwrap().take() {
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
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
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
    // Not waited for on closing: on exit.
    eframe::App::on_exit(&mut app);
    std::fs::remove_dir_all(dir).unwrap();
}

fn want(path: &str) -> Want {
    Want {
        path: path.into(),
        proxy: false,
        source: Some(0),
    }
}

/// Waits until the drawing thread has a result.
fn drawn(grid: &Grid) {
    let end = Instant::now() + Duration::from_secs(5);
    while grid.drawn.lock().unwrap().is_none() {
        assert!(Instant::now() < end, "nothing was drawn");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Pictures drawn for the cameras of a clip left meanwhile, in another order, are not put in the new clip's cells.
#[test]
fn a_picture_drawn_for_other_cameras_is_not_shown() {
    let ctx = egui::Context::default();
    let (started, began) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let draw = move |wanted: &[Want], _: &AtomicBool| {
        let _ = started.send(());
        // Not for ever: a failing test drops the grid, which waits for this.
        let _ = wait.recv_timeout(Duration::from_secs(5));
        let colour = |w: &Want| {
            if w.path == std::path::Path::new("a") {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            }
        };
        Some(
            wanted
                .iter()
                .map(|w| Some(egui::ColorImage::from_rgb([1, 1], &colour(w))))
                .collect(),
        )
    };
    let mut grid = Grid::drawing(ctx.clone(), draw);
    grid.request(vec![want("a"), want("b")]);
    began.recv().unwrap();
    grid.request(vec![want("b"), want("a")]);
    go.send(()).unwrap();
    drawn(&grid);
    grid.upload(&ctx);
    assert!(grid.textures.iter().all(Option::is_none), "a and b drawn for b and a");
    began.recv().unwrap();
    go.send(()).unwrap();
    drawn(&grid);
    grid.upload(&ctx);
    assert_eq!(grid.textures.iter().flatten().count(), 2);
    // Other cameras: the cells of the last ones go at once.
    grid.request(vec![want("a")]);
    assert!(grid.textures.iter().all(Option::is_none));
    drop(go);
}

/// Closing the window, or opening another project, does not wait for a camera being read: the thread is waited
/// for on exit, and stops at the next camera.
#[test]
fn closing_the_window_does_not_wait_for_a_slow_camera() {
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, crate::tests::support::data_dir("angles-close"));
    let (go, wait) = channel::<()>();
    let read = Arc::new(AtomicUsize::new(0));
    let count = read.clone();
    let draw = move |wanted: &[Want], quit: &AtomicBool| {
        let mut pictures = Vec::new();
        for _ in wanted {
            if quit.load(Relaxed) {
                return None;
            }
            count.fetch_add(1, Relaxed);
            let _ = wait.recv_timeout(Duration::from_secs(10));
            pictures.push(None);
        }
        Some(pictures)
    };
    let mut grid = Grid::drawing(ctx, draw);
    grid.request((0..5).map(|i| want(&i.to_string())).collect());
    while read.load(Relaxed) == 0 {
        std::thread::yield_now();
    }
    app.angle_grid = Some(grid);
    let began = Instant::now();
    app.close_angles();
    assert!(began.elapsed() < Duration::from_secs(5), "waited for the camera");
    assert!(app.angle_grid.is_none());
    drop(go);
    let thread = app.workers.decoding.pop().expect("waited for on exit");
    thread.join().unwrap();
    assert_eq!(read.load(Relaxed), 1, "the other cameras were read too");
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn the_look_of_a_camera_goes_to_its_other_parts_in_one_undo_step() {
    let (mut app, dir) = two_cameras("grade");
    for (t, angle) in [(SECOND, 1), (2 * SECOND, 0), (3 * SECOND, 1)] {
        app.playhead = t;
        app.show_angle(angle, false);
    }
    let exposure = |app: &App, t| app.editor.project().multicam_at(t).unwrap().look.exposure;
    let part = app.editor.project().multicam_at(SECOND).unwrap().id;
    app.editor.edit(|p| {
        p.set_look(
            part,
            Look {
                exposure: 1.0,
                ..Look::default()
            },
        );
    });
    app.grade_camera(part);
    assert_eq!((exposure(&app, 3 * SECOND), exposure(&app, 0)), (1.0, 0.0));
    app.editor.undo();
    assert_eq!(exposure(&app, 3 * SECOND), 0.0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A camera whose picture breaks the reader once must not freeze the grid.
#[test]
fn the_grid_draws_on_after_a_panic() {
    let (breaks, broke) = std::sync::mpsc::channel();
    let mut broken = true;
    let draw = move |wanted: &[Want], _: &AtomicBool| {
        if std::mem::take(&mut broken) {
            breaks.send(()).unwrap();
            panic!("a broken camera");
        }
        Some(vec![None; wanted.len()])
    };
    let mut grid = Grid::drawing(egui::Context::default(), draw);
    grid.request(vec![want("a")]);
    broke.recv().unwrap();
    grid.request(vec![want("b")]);
    drawn(&grid);
}
