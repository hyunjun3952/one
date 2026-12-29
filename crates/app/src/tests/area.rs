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
            id = p.add_adjustment(0, 5 * SECOND);
        }
        let mut look = p.clip(id).unwrap().look.clone();
        (look.mosaic, look.area) = (0.5, [0.25; 4]);
        p.set_look(id, look.into_inner());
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
    let clip = app.editor.project().clip(id).unwrap();
    near(clip.transform.x, 0.1);
    near(clip.transform.y, 0.0);
    near(clip.look.area[0], 0.25);
    // Its lower right corner, now at 816 by 405, pulled out: the upper left one stays.
    drag(&mut app, &ctx, pos2(816.0, 405.0), pos2(912.0, 459.0));
    let clip = app.editor.project().clip(id).unwrap();
    near(clip.look.area[0], 0.2);
    near(clip.look.area[1], 0.2);
    near(clip.transform.x, 0.15);
    near(clip.transform.y, 0.05);
    // One undo step a drag.
    app.editor.undo();
    near(app.editor.project().clip(id).unwrap().look.area[0], 0.25);
    app.editor.undo();
    near(app.editor.project().clip(id).unwrap().transform.x, 0.0);
}

#[test]
fn the_area_of_a_clip_is_moved_on_its_picture_and_stays_on_it() {
    let (mut app, ctx, id) = app("clip", false);
    drag(&mut app, &ctx, pos2(480.0, 270.0), pos2(950.0, 270.0));
    let clip = app.editor.project().clip(id).unwrap();
    near(clip.look.area[0], 0.5);
    near(clip.look.area[2], 0.0);
    near(clip.look.area[1], 0.25);
    // The picture itself has not moved.
    near(clip.transform.x, 0.0);
}

#[test]
fn a_press_beside_the_area_changes_nothing() {
    let (mut app, ctx, id) = app("beside", true);
    let before = app.editor.project().clip(id).unwrap().clone();
    drag(&mut app, &ctx, pos2(100.0, 60.0), pos2(300.0, 200.0));
    assert_eq!(app.editor.project().clip(id).unwrap(), &before);
}

/// The clip of `app` without the mosaic: its picture fills the 960x540 preview.
fn plain(name: &str) -> (App, egui::Context, u32) {
    let (mut app, ctx, id) = app(name, false);
    app.editor.edit(|p| p.set_look(id, Default::default()));
    (app, ctx, id)
}

#[test]
fn a_picture_is_moved_and_scaled_on_the_preview_in_its_shape() {
    let (mut app, ctx, id) = plain("picture");
    let now = |app: &App| app.editor.project().clip(id).unwrap().transform;
    // Pulled at its lower right corner to half its size: the upper left one stays where it is.
    drag(&mut app, &ctx, pos2(960.0, 540.0), pos2(480.0, 270.0));
    near(now(&app).scale, 0.5);
    near(now(&app).x, -0.25);
    near(now(&app).y, -0.25);
    drag(&mut app, &ctx, pos2(240.0, 135.0), pos2(336.0, 189.0));
    near(now(&app).x, -0.15);
    near(now(&app).y, -0.15);
    near(now(&app).scale, 0.5);
    app.editor.undo();
    near(now(&app).x, -0.25);
    app.editor.undo();
    assert_eq!(now(&app), Default::default(), "one step a drag");
}

#[test]
fn a_cropped_picture_is_held_at_what_is_left_of_it() {
    let (mut app, ctx, id) = plain("cropped");
    app.editor.edit(|p| {
        let crop = [0.5, 0.0, 0.0, 0.0];
        p.set_transform(
            id,
            Transform {
                crop,
                ..Default::default()
            },
        );
    });
    let before = app.editor.project().clone();
    drag(&mut app, &ctx, pos2(200.0, 270.0), pos2(300.0, 270.0));
    assert_eq!(*app.editor.project(), before, "nothing is seen there");
    // The right half, 480..960, pulled at its lower left corner to half its size.
    drag(&mut app, &ctx, pos2(480.0, 540.0), pos2(720.0, 270.0));
    let t = app.editor.project().clip(id).unwrap().transform;
    near(t.scale, 0.5);
    // Its right edge and its top are still those of the canvas.
    near(t.x + t.scale / 2.0, 0.5);
    near(t.y - t.scale / 2.0, -0.5);
}

#[test]
fn a_moving_picture_gets_a_keyframe_where_it_is_dragged() {
    let (mut app, ctx, id) = plain("keyed");
    app.editor.edit(|p| p.set_key(id, 0, Transform::default()));
    app.playhead = 2 * SECOND;
    drag(&mut app, &ctx, pos2(480.0, 270.0), pos2(576.0, 270.0));
    let clip = app.editor.project().clip(id).unwrap();
    assert_eq!(clip.keys.iter().map(|k| k.at).collect::<Vec<_>>(), [0, 2 * SECOND]);
    near(clip.keys[0].transform.x, 0.0);
    near(clip.keys[1].transform.x, 0.1);
}

#[test]
fn a_title_is_held_at_its_text() {
    let (mut app, ctx, _) = plain("title");
    let mut id = 0;
    app.editor
        .edit(|p| id = p.add_title(0, 5 * SECOND, one_core::Title::templates()[0].1.clone()));
    app.timeline.selected = vec![id];
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(960.0, 540.0));
    let (_, _, text) = app.area_on(canvas).unwrap();
    assert!(text.size.x < 900.0 && text.size.y < 270.0, "{:?}", text.size);
    drag(&mut app, &ctx, text.centre, text.centre + vec2(96.0, 0.0));
    near(app.editor.project().clip(id).unwrap().transform.x, 0.1);
}

#[test]
fn escape_and_a_double_click_leave_the_picture_where_it_was() {
    let (mut app, ctx, _) = plain("escape");
    let before = app.editor.project().clone();
    let mut time = 0.0;
    let mut show = |app: &mut App, events: Vec<Event>| {
        time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 540.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        frame(&ctx, input, |ui| {
            app.keyboard(ui.ctx());
            app.viewer(ui);
        });
    };
    let (from, to) = (pos2(480.0, 270.0), pos2(576.0, 270.0));
    let button = |pos, pressed| pointer(pos, PointerButton::Primary, pressed, egui::Modifiers::NONE);
    show(&mut app, vec![Event::PointerMoved(from)]);
    show(&mut app, vec![button(from, true)]);
    show(&mut app, vec![Event::PointerMoved(to)]);
    assert_ne!(*app.editor.project(), before);
    let escape = Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    show(&mut app, vec![escape]);
    show(&mut app, vec![Event::PointerMoved(to + vec2(20.0, 0.0))]);
    show(&mut app, vec![button(to, false)]);
    assert_eq!(*app.editor.project(), before);
    for _ in 0..20 {
        show(&mut app, vec![]);
    }
    // The hand shakes by a point between the two clicks.
    let near_by = from + vec2(1.0, 0.0);
    show(&mut app, vec![Event::PointerMoved(from)]);
    show(&mut app, vec![button(from, true)]);
    show(&mut app, vec![Event::PointerMoved(near_by), button(near_by, false)]);
    show(&mut app, vec![button(near_by, true)]);
    show(&mut app, vec![button(near_by, false)]);
    assert!(app.view.fullscreen);
    assert_eq!(*app.editor.project(), before);
}
