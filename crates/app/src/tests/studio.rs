use super::*;
use egui::{Event, Modifiers, PointerButton, RawInput, pos2};
use one_core::Transform;

/// Draws a widget in a headless egui, presses at `from` and drags to `to`.
fn drag(from: Pos2, to: Pos2, mut widget: impl FnMut(&mut egui::Ui, &mut Vec<egui::Response>)) {
    let ctx = egui::Context::default();
    let button = |pos, pressed| crate::tests::support::pointer(pos, PointerButton::Primary, pressed, Modifiers::NONE);
    let frames = [
        vec![Event::PointerMoved(from)],
        vec![button(from, true)],
        vec![Event::PointerMoved(to)],
        vec![button(to, false)],
    ];
    for events in frames {
        let input = RawInput {
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| widget(ui, &mut Vec::new()));
        output.textures_delta.clear();
    }
}

/// Where a widget of `size` lands in an empty window.
fn place(size: egui::Vec2) -> egui::Rect {
    let mut rect = egui::Rect::NOTHING;
    let mut output = egui::Context::default().run_ui(RawInput::default(), |ui| {
        rect = egui::Rect::from_min_size(ui.cursor().min, size);
    });
    output.textures_delta.clear();
    rect
}

#[test]
fn dragging_a_wheel_towards_red_adds_red() {
    let rect = place(vec2(64.0, 64.0));
    let mut rgb = [0.0; 3];
    drag(rect.center(), pos2(rect.center().x, rect.top()), |ui, r| {
        wheel(ui, r, &mut rgb);
    });
    assert!(rgb[0] > 0.3 && rgb[1] < 0.0 && rgb[2] < 0.0, "{rgb:?}");
}

#[test]
fn dragging_the_middle_of_a_curve_up_raises_the_middle() {
    let mut available = 0.0;
    let mut output = egui::Context::default().run_ui(RawInput::default(), |ui| {
        available = ui.available_width().min(200.0);
    });
    output.textures_delta.clear();
    let rect = place(vec2(available, available));
    let mut points = [0.0; 5];
    let to = pos2(rect.center().x, rect.top() + rect.height() * 0.25);
    drag(rect.center(), to, |ui, r| curve(ui, r, &mut points));
    assert!((points[2] - 0.25).abs() < 0.05, "{points:?}");
    assert_eq!([points[0], points[1], points[3], points[4]], [0.0; 4]);
}

#[test]
fn scopes_are_measured_again_only_for_another_picture() {
    let data = crate::tests::support::data_dir("scopes");
    let mut app = App::new(&egui::Context::default(), data);
    let frame = Arc::new(one_media::Frame {
        pts: 0,
        nv12: Canvas::new(
            (16, 16),
            Colour {
                bt709: true,
                full_range: false,
            },
        )
        .compose(&[])
        .unwrap(),
        colour: Colour {
            bt709: true,
            full_range: false,
        },
        turn: 0,
        alpha: None,
    });
    let mut layers = vec![(frame, Transform::default(), 1.0)];
    assert!(app.measure(&layers, (640, 360)));
    assert!(!app.measure(&layers, (640, 360)));
    layers[0].2 = 0.5;
    assert!(app.measure(&layers, (640, 360)));
}

#[test]
fn keying_and_masking_are_switched_on_with_their_usual_values() {
    let mut look = Look::default();
    let mut probe = crate::tests::probe::Probe::default();
    let mut responses = Vec::new();
    for label in ["크로마키", "마스크"] {
        probe.click(label, |ui| App::cut_out_controls(ui, &mut responses, &mut look));
    }
    assert_eq!((&look.key, &look.mask), (&Some(Key::default()), &Some(Mask::default())));
    for label in ["타원", "반전"] {
        probe.click(label, |ui| App::cut_out_controls(ui, &mut responses, &mut look));
    }
    let mask = look.mask.unwrap();
    assert!(mask.ellipse && mask.invert);
    for label in ["크로마키", "마스크"] {
        probe.click(label, |ui| App::cut_out_controls(ui, &mut responses, &mut look));
    }
    assert_eq!((look.key, look.mask), (None, None));
}

#[test]
fn the_right_button_leaves_a_wheel_and_a_curve_alone() {
    let rect = place(vec2(64.0, 64.0));
    let at = pos2(rect.center().x, rect.top() + 4.0);
    let mut rgb = [0.0; 3];
    let mut points = [0.0; 5];
    for curved in [false, true] {
        let ctx = egui::Context::default();
        let button = |pressed| crate::tests::support::pointer(at, PointerButton::Secondary, pressed, Modifiers::NONE);
        for events in [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            let input = RawInput {
                events,
                ..Default::default()
            };
            crate::tests::support::frame(&ctx, input, |ui| match curved {
                true => curve(ui, &mut Vec::new(), &mut points),
                false => wheel(ui, &mut Vec::new(), &mut rgb),
            });
        }
    }
    assert_eq!((rgb, points), ([0.0; 3], [0.0; 5]));
}

#[test]
fn a_title_on_a_locked_track_takes_no_typing() {
    let data = crate::tests::support::data_dir("locked-title");
    let mut app = App::new(&egui::Context::default(), data);
    app.add_title(0);
    let media = app.editor.project().media[0].id;
    let title = Title {
        text: "여름 여행".to_owned(),
        ..app.editor.project().title(media).unwrap().clone()
    };
    app.editor.edit(|p| p.set_title(media, title));
    let mut probe = crate::tests::probe::Probe::tall();
    probe.click("여름 여행", |ui| app.inspector(ui));
    probe.type_text("가", |ui| app.inspector(ui));
    assert!(app.editor.dragging(), "typed into");
    app.editor.finish_gesture();
    app.editor.undo();
    app.editor.edit(|p| p.tracks.iter_mut().for_each(|t| t.locked = true));
    let mut probe = crate::tests::probe::Probe::tall();
    assert!(probe.shows("트랙 잠금을 풀면", |ui| app.inspector(ui)));
    probe.click("여름 여행", |ui| app.inspector(ui));
    probe.type_text("가", |ui| app.inspector(ui));
    assert!(!app.editor.dragging());
}

#[test]
fn the_playhead_goes_from_key_to_key_of_the_selected_picture() {
    let data = crate::tests::support::data_dir("key-steps");
    let mut app = App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        p.add_title(2 * SECOND, 4 * SECOND, Title::templates()[0].1.clone());
    });
    let id = app.editor.project().clips().next().unwrap().id;
    let mut probe = crate::tests::probe::Probe::tall();
    app.timeline.selected = vec![id];
    assert!(!probe.shows("이전", |ui| app.inspector(ui)), "no key, nowhere to go");
    app.editor.edit(|p| {
        for at in [3, 5] {
            p.set_key(id, at * SECOND, one_core::Transform::default());
        }
    });
    app.playhead = 4 * SECOND;
    probe.click("다음", |ui| app.inspector(ui));
    assert_eq!(app.playhead, 5 * SECOND);
    probe.click("다음", |ui| app.inspector(ui));
    assert_eq!(app.playhead, 5 * SECOND, "the last one");
    probe.click("이전", |ui| app.inspector(ui));
    assert_eq!(app.playhead, 3 * SECOND);
}
