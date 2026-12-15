use super::*;
use crate::keys::Action;
use one_core::{Look, SECOND, VideoInfo};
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
    let p = &app.editor.project;
    let media = [p.media[0].id, p.media[1].id];
    for m in media {
        app.library.peaks.insert((m, 0), noise.clone());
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
