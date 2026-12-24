use super::*;
use crate::tests::support::{data_dir, frame, pointer};
use eframe::egui::{Event, PointerButton, RawInput, pos2};
use one_core::{Rate, SECOND, VideoInfo};

/// A 1920x1080 project whose selected clip has a mosaic in the middle half, shown in a 960x540 preview.
fn app(name: &str, adjustment: bool) -> (App, egui::Context, u32) {
    let mut app = App::new(&egui::Context::default(), data_dir(&format!("area-{name}")));
    let mut id = 0;
    app.editor.edit(|p| {
        let video = Some(VideoInfo {
            width: 1920,
            height: 1080,
            rate: Rate { num: 60, den: 1 },
        });
        let media = p.add_media("a.mp4".into(), 10 * SECOND, video, 1);
        p.append(media);
        id = p.tracks[0].clips[0].id;
        if adjustment {
            id = p.add_adjustment(0, 5 * SECOND).unwrap();
        }
        let mut look = p.clip(id).unwrap().look.clone();
        (look.mosaic, look.area) = (0.5, [0.25; 4]);
        p.set_look(id, look);
    });
    app.timeline.selected = vec![id];
    (app, egui::Context::default(), id)
}

fn drag(app: &mut App, ctx: &egui::Context, from: Pos2, to: Pos2) {
    let button = |pos, pressed| pointer(pos, PointerButton::Primary, pressed, egui::Modifiers::NONE);
    let half = from + (to - from) / 2.0;
    let frames = [
        vec![Event::PointerMoved(from)],
        vec![button(from, true)],
        vec![Event::PointerMoved(half)],
        vec![Event::PointerMoved(to)],
        vec![button(to, false)],
    ];
    for events in std::iter::once(vec![]).chain(frames) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 540.0))),
            events,
            ..Default::default()
        };
        frame(ctx, input, |ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| app.viewer(ui));
        });
    }
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} instead of {b}");
}

#[test]
fn the_area_of_an_adjustment_is_moved_and_sized_on_the_preview() {
    let (mut app, ctx, id) = app("adjustment", true);
    // The area spans 240..720 by 135..405: moved by a tenth of the width.
    drag(&mut app, &ctx, pos2(480.0, 270.0), pos2(576.0, 270.0));
    let clip = app.editor.project.clip(id).unwrap();
    near(clip.transform.x, 0.1);
    near(clip.transform.y, 0.0);
    near(clip.look.area[0], 0.25);
    // Its lower right corner, now at 816 by 405, pulled out: the upper left one stays.
    drag(&mut app, &ctx, pos2(816.0, 405.0), pos2(912.0, 459.0));
    let clip = app.editor.project.clip(id).unwrap();
    near(clip.look.area[0], 0.2);
    near(clip.look.area[1], 0.2);
    near(clip.transform.x, 0.15);
    near(clip.transform.y, 0.05);
    // One undo step a drag.
    app.editor.undo();
    near(app.editor.project.clip(id).unwrap().look.area[0], 0.25);
    app.editor.undo();
    near(app.editor.project.clip(id).unwrap().transform.x, 0.0);
}

#[test]
fn the_area_of_a_clip_is_moved_on_its_picture_and_stays_on_it() {
    let (mut app, ctx, id) = app("clip", false);
    drag(&mut app, &ctx, pos2(480.0, 270.0), pos2(950.0, 270.0));
    let clip = app.editor.project.clip(id).unwrap();
    near(clip.look.area[0], 0.5);
    near(clip.look.area[2], 0.0);
    near(clip.look.area[1], 0.25);
    // The picture itself has not moved.
    near(clip.transform.x, 0.0);
}

#[test]
fn a_press_beside_the_area_changes_nothing() {
    let (mut app, ctx, id) = app("beside", true);
    let before = app.editor.project.clip(id).unwrap().clone();
    drag(&mut app, &ctx, pos2(100.0, 60.0), pos2(300.0, 200.0));
    assert_eq!(app.editor.project.clip(id).unwrap(), &before);
}
