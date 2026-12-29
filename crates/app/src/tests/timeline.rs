#[test]
fn the_ruler_has_small_ticks_between_the_labels() {
    let mut b = Bench::new();
    b.frame(vec![]);
    // 40 px a second labels every 2 s, so a small tick falls every 20 px.
    let ticks = b.shapes.iter().filter(|s| {
        matches!(s, egui::Shape::LineSegment { points, .. }
                if points[0].x == points[1].x && points[1].y == RULER && points[0].x == HEADER + 20.0)
    });
    assert_eq!(ticks.count(), 1);
}

#[test]
fn a_clip_lights_up_under_the_pointer_and_shows_the_edge_that_can_be_trimmed() {
    let mut b = Bench::new();
    let outlines = |b: &Bench| {
        let lit = |s: &&egui::Shape| matches!(s, egui::Shape::Rect(r) if r.stroke.color == HOVER.dark);
        b.shapes.iter().filter(lit).count()
    };
    let handle = |b: &Bench| {
        let lit = |s: &&egui::Shape| matches!(s, egui::Shape::Rect(r) if r.fill == HANDLE);
        b.shapes.iter().filter(lit).map(|s| s.visual_bounding_rect()).next()
    };
    b.frame(vec![]);
    assert_eq!((outlines(&b), handle(&b)), (0, None));
    b.frame(vec![Event::PointerMoved(pos2(HEADER + 200.0, RULER + 24.0))]);
    b.frame(vec![]);
    assert_eq!((outlines(&b), handle(&b)), (1, None));
    b.frame(vec![Event::PointerMoved(pos2(HEADER + 398.0, RULER + 24.0))]);
    b.frame(vec![]);
    assert!((handle(&b).unwrap().right() - (HEADER + 400.0)).abs() < 1.0);
}

/// Names of tracks and clips, the ruler and the notes of markers, in both themes.
#[test]
fn the_words_of_the_timeline_read_in_both_themes() {
    use super::paint::{MASTER_INK, NAME, NAME_STRIP, RULER_INK, clip_fill};
    use crate::tests::contrast;
    let reads = |what: &str, ink, ground| {
        let ratio = contrast(ink, ground);
        assert!(ratio >= 4.5, "{what}: {ratio:.2}");
    };
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let pick = |c: Themed| if theme == egui::Theme::Dark { c.dark } else { c.light };
        for (what, ink) in [("name", NAME), ("ruler", RULER_INK), ("master", MASTER_INK)] {
            reads(what, pick(ink), pick(PANEL));
        }
        for color in one_core::MarkerColor::ALL {
            reads("marker", pick(marker_color(color)), pick(PANEL));
        }
        for kind in [TrackKind::Video, TrackKind::Audio] {
            for off in [false, true] {
                let clip = pick(WELL).blend(clip_fill(theme, kind, off)).blend(NAME_STRIP);
                reads(&format!("{theme:?} {kind:?} off {off}"), Color32::WHITE, clip);
            }
        }
    }
}

#[test]
fn a_ruler_label_at_the_right_edge_ends_at_its_tick_instead_of_being_cut() {
    assert_eq!(super::ruler_label_x(100.0, 900.0, 24.0), (108.0, false));
    assert_eq!(super::ruler_label_x(890.0, 900.0, 24.0), (887.0, true));
}

use super::*;

#[test]
fn the_view_follows_playback_a_screen_at_a_time_either_way() {
    let span = 10 * SECOND;
    let film = 60 * SECOND;
    assert_eq!(follow(0, span, 5 * SECOND, film), 0);
    assert_eq!(follow(0, span, 11 * SECOND, film), 11 * SECOND);
    assert_eq!(follow(0, span, 70 * SECOND, film), 70 * SECOND, "a take past the end");
    assert_eq!(follow(20 * SECOND, span, 19 * SECOND, film), 9 * SECOND);
    assert_eq!(
        follow(0, span, film, film),
        55 * SECOND,
        "not an empty view after the end"
    );
}

#[test]
fn a_jump_while_paused_brings_the_playhead_into_view_and_a_scroll_away_from_it_stays() {
    let mut b = Bench::new();
    b.timeline.zoom = 400.0;
    b.frame(vec![]);
    let shown = |b: &Bench| {
        let span = b.timeline.span(b.timeline.width);
        (b.timeline.scroll..=b.timeline.scroll + span).contains(&b.playhead)
    };
    b.playhead = 10 * SECOND;
    b.frame(vec![]);
    assert!(shown(&b), "the end key");
    b.timeline.scroll = 0;
    b.frame(vec![]);
    assert_eq!(b.timeline.scroll, 0, "scrolled away by hand");
    b.playhead -= SECOND;
    b.frame(vec![]);
    assert!(shown(&b), "an arrow key");
}
use egui::{Event, Modifiers, PointerButton, RawInput};
use one_core::Project;

/// Runs the widget in a headless egui with scripted pointer events.
struct Bench {
    ctx: egui::Context,
    timeline: Timeline,
    editor: Editor,
    playhead: Time,
    time: f64,
    modifiers: Modifiers,
    /// What the last frame drew.
    shapes: Vec<egui::Shape>,
    /// The part of the screen each of them may draw in.
    clips: Vec<Rect>,
}

impl Bench {
    /// One 10 s clip with sound at 40 px per second.
    fn new() -> Self {
        let mut editor = Editor::new(Project::default(), "unused".into());
        editor.edit(|p| {
            let info = one_core::VideoInfo {
                width: 640,
                height: 360,
                rate: one_core::Rate { num: 60, den: 1 },
            };
            let id = p.add_media("a.mp4".into(), 10 * SECOND, Some(info), 1);
            p.append(id);
        });
        let mut b = Self {
            ctx: egui::Context::default(),
            timeline: Timeline::default(),
            editor,
            playhead: 0,
            time: 0.0,
            modifiers: Modifiers::NONE,
            shapes: Vec::new(),
            clips: Vec::new(),
        };
        b.frame(vec![]);
        b
    }

    /// Returns the texts that were drawn.
    fn frame(&mut self, events: Vec<Event>) -> Vec<String> {
        self.time += 0.1;
        let mut events = events;
        events.insert(0, Event::ModifiersChanged(self.modifiers));
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                self.timeline.show(
                    ui,
                    &mut self.editor,
                    (&Thumbnails::new(), &Peaks::new()),
                    &mut self.playhead,
                    false,
                );
            });
        });
        // Nothing is drawn: there is no GPU to hand the font texture to.
        output.textures_delta.clear();
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        };
        self.shapes = output.shapes.iter().map(|s| s.shape.clone()).collect();
        self.clips = output.shapes.iter().map(|s| s.clip_rect).collect();
        output.shapes.iter().filter_map(text).collect()
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.drag_with(Modifiers::NONE, from, to);
    }

    fn drag_with(&mut self, modifiers: Modifiers, from: Pos2, to: Pos2) {
        self.modifiers = modifiers;
        let button = |pressed, pos| crate::tests::support::pointer(pos, PointerButton::Primary, pressed, modifiers);
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![button(true, from)]);
        self.frame(vec![Event::PointerMoved(from + (to - from) / 2.0)]);
        self.frame(vec![Event::PointerMoved(to)]);
        self.frame(vec![button(false, to)]);
        self.frame(vec![]);
    }

    fn video(&self) -> (f64, f64) {
        let c = &self.editor.project().tracks[0].clips[0];
        (c.start as f64 / SECOND as f64, c.end() as f64 / SECOND as f64)
    }
}

/// Screen position of `seconds` on the first row (video).
fn at(seconds: f32) -> Pos2 {
    pos2(HEADER + seconds * 40.0, RULER + ROW / 2.0)
}

fn button(b: &mut Bench, button: PointerButton, pos: Pos2, pressed: bool) -> Vec<String> {
    b.frame(vec![crate::tests::support::pointer(
        pos,
        button,
        pressed,
        Modifiers::NONE,
    )])
}

fn right_click(b: &mut Bench, pos: Pos2) -> Vec<String> {
    b.frame(vec![Event::PointerMoved(pos)]);
    button(b, PointerButton::Secondary, pos, true);
    button(b, PointerButton::Secondary, pos, false);
    b.frame(vec![])
}

#[test]
fn an_empty_timeline_only_points_at_the_media_list_once_there_is_media_in_it() {
    let mut b = Bench::new();
    let hinted = |texts: Vec<String>| texts.iter().any(|t| t.contains("클립을 끌어다 놓기"));
    b.editor = Editor::new(Project::default(), "unused".into());
    assert!(!hinted(b.frame(vec![])), "the preview already asks for an import");
    b.editor.edit(|p| {
        p.add_media("a.mp4".into(), SECOND, None, 1);
    });
    assert!(hinted(b.frame(vec![])));
}

#[test]
fn the_playhead_at_the_start_is_drawn_whole() {
    let mut b = Bench::new();
    b.frame(vec![]);
    let head = b
        .shapes
        .iter()
        .zip(&b.clips)
        .find(|(s, _)| matches!(s, egui::Shape::Path(p) if p.fill == PLAYHEAD.dark))
        .unwrap();
    assert!(head.1.left() <= HEADER - 6.0, "{:?}", head.1);
}

#[test]
fn a_bar_under_the_tracks_scrolls_a_film_longer_than_the_view() {
    let mut b = Bench::new();
    b.timeline.zoom = 400.0;
    b.frame(vec![]);
    // 10 s at 400 px a second in a view of 880 px.
    b.drag(pos2(HEADER + 5.0, 295.0), pos2(HEADER + 445.0, 295.0));
    let seconds = b.timeline.scroll as f64 / SECOND as f64;
    assert!(seconds > 3.0, "{seconds}");
    assert_eq!(b.video(), (0.0, 10.0));
}

#[test]
fn dragging_the_line_under_a_track_header_makes_the_tracks_taller() {
    let mut b = Bench::new();
    let tallest = |b: &Bench| {
        let clip = |s: &egui::Shape| match s {
            egui::Shape::Rect(r) if r.fill == Color32::from_rgb(52, 86, 140) => Some(r.rect.height()),
            _ => None,
        };
        b.shapes.iter().filter_map(clip).fold(0.0, f32::max)
    };
    b.frame(vec![]);
    assert_eq!(tallest(&b), ROW - 4.0);
    b.drag(pos2(60.0, RULER + ROW), pos2(60.0, RULER + ROW + 40.0));
    assert_eq!(tallest(&b), ROW + 36.0);
}

#[test]
fn a_right_click_offers_something_on_the_ruler_the_headers_and_empty_tracks() {
    for (pos, offered) in [
        (pos2(HEADER + 80.0, RULER / 2.0), "마커"),
        (pos2(20.0, RULER + 14.0), "트랙 끄기"),
        (pos2(HEADER + 600.0, RULER + 24.0), "영상 트랙 추가"),
    ] {
        let mut b = Bench::new();
        let texts = right_click(&mut b, pos);
        assert!(texts.iter().any(|t| t.contains(offered)), "{offered}: {texts:?}");
    }
}

#[test]
fn a_drag_shows_how_far_it_has_gone() {
    let mut b = Bench::new();
    b.frame(vec![Event::PointerMoved(at(5.0))]);
    button(&mut b, PointerButton::Primary, at(5.0), true);
    b.frame(vec![Event::PointerMoved(at(6.0))]);
    let texts = b.frame(vec![Event::PointerMoved(at(7.0))]);
    assert!(texts.iter().any(|t| t.contains("+2.00초")), "{texts:?}");
}

#[test]
fn a_right_click_selects_the_clip_under_it_and_empty_space_selects_nothing() {
    let mut b = Bench::new();
    let click = |b: &mut Bench, pos: Pos2| {
        let button = |pressed| crate::tests::support::pointer(pos, PointerButton::Secondary, pressed, Modifiers::NONE);
        b.frame(vec![Event::PointerMoved(pos)]);
        b.frame(vec![button(true)]);
        b.frame(vec![button(false)]);
    };
    click(&mut b, at(5.0));
    assert_eq!(b.timeline.selected.len(), 1);
    // Beyond the end of the clip, on the same row.
    click(&mut b, at(20.0));
    assert!(b.timeline.selected.is_empty());
}

#[test]
fn dragging_a_clip_moves_picture_and_sound_as_one_undo_step() {
    let mut b = Bench::new();
    b.drag(at(5.0), at(8.0));
    assert_eq!(b.video(), (3.0, 13.0));
    assert_eq!(b.editor.project().tracks[1].clips[0].start, 3 * SECOND);
    b.editor.undo();
    assert_eq!(b.video(), (0.0, 10.0));
}

/// The usual clips, and a subtitle from the first second to the third.
fn with_a_cue() -> Bench {
    let mut b = Bench::new();
    b.editor.edit(|p| {
        p.add_cue(SECOND, 2 * SECOND, "a");
    });
    b
}

#[test]
fn a_subtitle_is_selected_moved_and_stretched_with_the_mouse() {
    let mut b = with_a_cue();
    // The subtitle row is below the video and the audio track.
    let on = |seconds| at(seconds) + vec2(0.0, 2.0 * ROW);
    b.drag(on(2.0), on(2.0));
    assert_eq!(b.timeline.cue, Some(SECOND));
    b.drag(on(2.0), on(5.0));
    let cue = |b: &Bench| {
        let c = &b.editor.project().subtitles[0];
        (c.start / SECOND, c.end() / SECOND)
    };
    assert_eq!((cue(&b), b.timeline.cue), ((4, 6), Some(4 * SECOND)));
    b.drag(on(6.0) - vec2(2.0, 0.0), on(9.0));
    assert_eq!(cue(&b), (4, 9));
    b.editor.undo();
    assert_eq!(cue(&b), (4, 6), "one step per drag");
    assert_eq!(b.video(), (0.0, 10.0), "clips did not move");
    b.drag(at(2.0), at(2.0));
    assert_eq!(b.timeline.cue, None);
}

/// The properties panel shows the selected subtitle: one that is not there would leave it empty.
#[test]
fn a_subtitle_moved_and_put_back_is_not_left_selected_where_it_no_longer_is() {
    let mut b = with_a_cue();
    let on = |seconds| at(seconds) + vec2(0.0, 2.0 * ROW);
    b.drag(on(2.0), on(5.0));
    b.editor.undo();
    b.frame(vec![]);
    assert_eq!(b.timeline.cue, None);
    // Escape in the middle of the drag.
    b.frame(vec![Event::PointerMoved(on(2.0))]);
    button(&mut b, PointerButton::Primary, on(2.0), true);
    b.frame(vec![Event::PointerMoved(on(5.0))]);
    assert_eq!(b.timeline.cue, Some(4 * SECOND));
    assert!(b.timeline.give_up_drag());
    b.editor.cancel_gesture();
    b.frame(vec![]);
    assert_eq!(b.timeline.cue, Some(SECOND));
}

#[test]
fn a_trim_released_on_the_subtitle_row_ends_there() {
    let mut b = Bench::new();
    b.drag(at(10.0) - vec2(2.0, 0.0), at(8.0) + vec2(0.0, 2.0 * ROW));
    assert!(!b.editor.dragging());
    b.drag(at(3.0), at(3.0));
    assert_eq!(b.video(), (0.0, 8.0));
}

#[test]
fn dragging_back_restores_the_original_trim_without_changing_playback_snapshots() {
    let mut b = Bench::new();
    let id = b.editor.project().tracks[0].clips[0].id;
    let original = b.editor.project().clone();
    let held = egui::Id::unique("trim");
    b.editor.start_gesture(held);
    b.editor.drag_trim(held, id, Edge::End, 7 * SECOND, 0, 0);
    let playing = b.editor.snapshot().clone();
    b.editor.drag_trim(held, id, Edge::End, 5 * SECOND, 0, 0);
    assert_eq!(b.video(), (0.0, 5.0));
    assert_eq!(playing.tracks[0].clips[0].end(), 7 * SECOND);
    b.editor.drag_trim(held, id, Edge::End, 10 * SECOND, 0, 0);
    b.editor.finish_gesture();
    assert_eq!(*b.editor.project(), original);
    b.editor.undo();
    assert!(
        b.editor.project().clips().next().is_none(),
        "only the original append was recorded"
    );
}

#[test]
fn dragging_an_edge_trims() {
    let mut b = Bench::new();
    b.drag(at(10.0) - vec2(2.0, 0.0), at(7.0));
    assert_eq!(b.video(), (0.0, 7.0));
    b.drag(at(0.0) + vec2(2.0, 0.0), at(2.0));
    assert_eq!(b.video(), (2.0, 7.0));
}

#[test]
fn the_playhead_is_scrubbed_only_while_it_is_dragged() {
    let mut b = Bench::new();
    let (from, to) = (pos2(at(4.0).x, RULER / 2.0), pos2(at(6.0).x, RULER / 2.0));
    let button = |pressed, pos| crate::tests::support::pointer(pos, PointerButton::Primary, pressed, Modifiers::NONE);
    b.frame(vec![Event::PointerMoved(from)]);
    b.frame(vec![button(true, from)]);
    b.frame(vec![Event::PointerMoved(to)]);
    assert!(b.timeline.scrubbing());
    b.frame(vec![]);
    assert!(b.timeline.scrubbing(), "held still, still held");
    b.frame(vec![button(false, to)]);
    assert!(!b.timeline.scrubbing());
    // A click on the ruler goes straight to the exact picture; dragging a clip is not scrubbing.
    b.frame(vec![button(true, from)]);
    b.frame(vec![button(false, from)]);
    assert!(!b.timeline.scrubbing());
    b.drag(at(5.0), at(6.0));
    b.frame(vec![button(true, at(6.0))]);
    b.frame(vec![Event::PointerMoved(at(7.0))]);
    assert!(!b.timeline.scrubbing());
}

#[test]
fn clicking_the_ruler_moves_the_playhead_and_a_clip_selects_it() {
    let mut b = Bench::new();
    b.drag(pos2(at(4.0).x, RULER / 2.0), pos2(at(6.0).x, RULER / 2.0));
    assert_eq!(b.playhead, 6 * SECOND);
    b.drag(at(2.0), at(2.0));
    assert_eq!(b.timeline.selected.len(), 1);
    assert_eq!(b.video(), (0.0, 10.0));
}

#[test]
fn dragging_a_box_over_empty_space_selects_the_clips_it_touches_and_leaves_the_playhead() {
    let mut b = Bench::new();
    // From empty space right of the clip, across both rows, back over the clip.
    b.drag(
        pos2(HEADER + 12.0 * 40.0, RULER + ROW * 1.5),
        pos2(HEADER + 5.0 * 40.0, RULER + 10.0),
    );
    assert_eq!(b.timeline.selected.len(), 2);
    assert_eq!(b.playhead, 0);
    // A box that touches nothing selects nothing.
    b.drag(
        pos2(HEADER + 20.0 * 40.0, RULER + 10.0),
        pos2(HEADER + 15.0 * 40.0, RULER + 20.0),
    );
    assert!(b.timeline.selected.is_empty());
}

#[test]
fn fitting_an_empty_project_goes_back_to_the_normal_zoom() {
    let mut t = Timeline {
        zoom: 7.0,
        ..Timeline::default()
    };
    t.fit(0);
    assert_eq!(t.zoom, Timeline::default().zoom);
}

#[test]
fn fitting_shows_the_whole_project_with_a_margin_at_the_right() {
    let mut b = Bench::new();
    b.timeline.scroll = 3 * SECOND;
    b.timeline.fit(b.editor.project().duration());
    assert_eq!(b.timeline.scroll, 0);
    let shown = 880.0 / b.timeline.zoom;
    assert!((10.0..11.0).contains(&shown), "{shown}");
}

#[test]
fn the_playhead_sticks_to_a_clip_end_unless_snapping_is_off() {
    let mut b = Bench::new();
    let ruler = |s: f32| pos2(at(s).x, RULER / 2.0);
    b.drag(ruler(4.0), ruler(9.9));
    assert_eq!(b.playhead, 10 * SECOND);
    b.timeline.snapping = false;
    b.drag(ruler(4.0), ruler(9.9));
    assert_eq!(b.playhead, SECOND * 99 / 10);
}

#[test]
fn files_dropped_on_the_timeline_are_laid_over_from_the_pointer_on_as_one_undo_step() {
    let mut b = Bench::new();
    let mut ids = Vec::new();
    b.editor.edit(|p| {
        ids = ["b.wav", "c.wav"]
            .map(|n| p.add_media(n.into(), 2 * SECOND, None, 1))
            .to_vec();
    });
    let steps = b.editor.revision();
    let to = at(5.0);
    let button = |pressed| crate::tests::support::pointer(to, PointerButton::Primary, pressed, Modifiers::NONE);
    b.frame(vec![Event::PointerMoved(to)]);
    egui::DragAndDrop::set_payload(&b.ctx, ids.clone());
    b.frame(vec![button(true)]);
    b.frame(vec![button(false)]);
    b.frame(vec![]);
    let sound = b.editor.project().clips().filter(|c| ids.contains(&c.media));
    let placed: Vec<_> = sound.map(|c| (c.media, c.start / SECOND)).collect();
    assert_eq!(placed, [(ids[0], 5), (ids[1], 7)]);
    assert!(b.editor.revision() > steps);
    b.editor.undo();
    assert!(
        b.editor.project().clips().all(|c| !ids.contains(&c.media)),
        "one undo takes it all back"
    );
}

#[test]
fn a_drag_keeps_an_unfinished_volume_change() {
    let mut b = Bench::new();
    let sound = b.editor.project().tracks[1].clips[0].id;
    b.editor
        .gesture(egui::Id::unique("sound"), |p| p.set_sound(sound, 0.5, 0, 0));
    b.drag(at(5.0), at(8.0));
    assert_eq!(b.video(), (3.0, 13.0));
    assert_eq!(b.editor.project().clip(sound).unwrap().volume, 0.5);
}

/// The 10 s clip cut at 2 s and 6 s.
fn three() -> Bench {
    let mut b = Bench::new();
    b.editor.edit(|p| {
        p.split(2 * SECOND, None);
        p.split(6 * SECOND, None);
    });
    b
}

fn picture(b: &Bench, i: usize) -> (i64, i64, i64) {
    let c = &b.editor.project().tracks[0].clips[i];
    (c.start / SECOND, c.end() / SECOND, c.source_in / SECOND)
}

/// The pointer moves over timeline time, the source under it moves over source time: at another speed the
/// clip shows that much more or less of the file, and a reversed one shows it the other way.
#[test]
fn a_slip_moves_the_source_by_what_the_clip_shows_over_that_stretch() {
    // The drag is one second of the timeline, within the clip at each speed.
    for (speed, from, to, want) in [(100, 4.0, 3.0, 1), (200, 3.5, 2.5, 2), (-100, 4.0, 3.0, -1)] {
        let mut b = three();
        let group = b.editor.project().tracks[0].clips[1].group;
        b.editor.edit(|p| {
            p.set_speed(group, speed);
        });
        let (start, end, before) = picture(&b, 1);
        b.drag_with(Modifiers::ALT, at(from), at(to));
        let (new_start, new_end, after) = picture(&b, 1);
        assert_eq!((new_start, new_end), (start, end), "a slip leaves the clip where it is");
        assert_eq!(after - before, want, "at {speed}%: {before} to {after}");
    }
}

/// Dragged onto the very start it stays there: snapping the end instead would push it off 0 again.
#[test]
fn a_clip_dragged_to_the_start_lands_on_zero() {
    let mut b = three();
    let first = b.editor.project().tracks[0].clips[0].group;
    b.editor.edit(|p| {
        p.delete(&[first], false);
    });
    // The clip that now starts at 2 s is 4 s long, and the playhead sits just past where its end would land.
    assert_eq!(picture(&b, 0), (2, 6, 2));
    b.playhead = 4 * SECOND + SECOND / 10;
    b.drag(at(2.5), at(0.5));
    assert_eq!(b.editor.project().tracks[0].clips[0].start, 0);
}

#[test]
fn ctrl_drag_slides_the_middle_and_rolls_an_edge() {
    let mut b = three();
    b.drag_with(Modifiers::COMMAND, at(4.0), at(5.0));
    assert_eq!(
        (picture(&b, 0), picture(&b, 1), picture(&b, 2)),
        ((0, 3, 0), (3, 7, 2), (7, 10, 7))
    );
    b.drag_with(Modifiers::COMMAND, at(3.0) + vec2(2.0, 0.0), at(4.0));
    assert_eq!((picture(&b, 0), picture(&b, 1)), ((0, 4, 0), (4, 7, 3)));
}

#[test]
fn only_the_switch_in_a_track_header_turns_the_track_off() {
    let mut b = Bench::new();
    let muted = |b: &Bench| b.editor.project().tracks[0].muted;
    let name = pos2(10.0, RULER + ROW / 2.0);
    b.drag(name, name);
    assert!(!muted(&b), "the name is not a button");
    let switch = Timeline::default().switch(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0)), 0);
    b.drag(switch.center(), switch.center());
    assert!(muted(&b));
    b.drag(switch.center(), switch.center());
    assert!(!muted(&b));
}

#[test]
fn the_lock_in_a_track_header_locks_the_track_as_one_undo_step() {
    let mut b = Bench::new();
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0));
    for row in [0, 1] {
        let lock = Timeline::default().lock(area, row).center();
        b.drag(lock, lock);
        assert!(b.editor.project().tracks[row].locked);
        b.drag(lock, lock);
        assert!(!b.editor.project().tracks[row].locked);
    }
    b.editor.undo();
    assert!(b.editor.project().tracks[1].locked);
}

#[test]
fn a_clip_on_a_locked_track_is_selected_but_not_dragged() {
    let mut b = Bench::new();
    b.editor.edit(|p| p.tracks[0].locked = true);
    let before = b.editor.project().clone();
    // Its middle, its end, and with the slip and slide keys: the linked sound stays too.
    for (from, modifiers) in [
        (at(5.0), Modifiers::NONE),
        (at(10.0) - vec2(2.0, 0.0), Modifiers::NONE),
        (at(5.0), Modifiers::ALT),
        (at(5.0), Modifiers::COMMAND),
    ] {
        b.drag_with(modifiers, from, from + vec2(120.0, 0.0));
        assert_eq!(*b.editor.project(), before);
    }
    assert_eq!(b.timeline.selected, [before.tracks[0].clips[0].id]);
}

#[test]
fn solo_and_volume_in_a_sound_track_header() {
    let mut b = Bench::new();
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0));
    let sound = |b: &Bench| b.editor.project().tracks[1].clone();
    let solo = Timeline::default().solo(area, 1);
    b.drag(solo.center(), solo.center());
    assert!(sound(&b).solo);
    b.drag(solo.center(), solo.center());
    assert!(!sound(&b).solo);
    // The picture track has no solo: the same place does nothing.
    let none = Timeline::default().solo(area, 0);
    b.drag(none.center(), none.center());
    assert!(!b.editor.project().tracks[0].solo);
    let bar = Timeline::default().volume_bar(area, 1);
    let y = bar.center().y;
    b.drag(pos2(bar.left() + 2.0, y), pos2(bar.left() + bar.width() * 0.25, y));
    assert!((sound(&b).mix.volume - 0.5).abs() < 0.05, "{}", sound(&b).mix.volume);
    b.drag(pos2(bar.center().x + 1.0, y), pos2(bar.center().x + 1.0, y));
    assert_eq!(sound(&b).mix.volume, 1.0, "a click near the middle snaps to 100 %");
    b.editor.undo();
    assert!((sound(&b).mix.volume - 0.5).abs() < 0.05, "one undo step per press");
}

#[test]
fn the_volume_bar_reaches_400_percent_and_shows_it() {
    let bar = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 6.0));
    assert_eq!(Timeline::volume_at(bar, -5.0), 0.0);
    assert_eq!(Timeline::volume_at(bar, 50.0), 1.0);
    assert_eq!(Timeline::volume_at(bar, 100.0), 4.0);
    for v in [0.0, 0.3, 1.0, 2.0, 3.5, 4.0] {
        let x = Timeline::volume_fill(v) * 100.0;
        assert!((Timeline::volume_at(bar, x) - v).abs() < 0.06, "{v}");
    }
}

#[test]
fn a_meter_rises_at_once_and_falls_back_to_nothing() {
    let mut t = Timeline::default();
    t.hear(&[(1, 0.5)]);
    assert_eq!(t.meters[&1], 0.5);
    t.hear(&[(1, 0.1)]);
    assert!(t.meters[&1] > 0.4, "a quieter block does not drop it at once");
    for _ in 0..100 {
        t.hear(&[]);
    }
    assert!(t.meters.is_empty(), "silence clears it");
    let (quiet, _) = Timeline::meter(0.001);
    let (loud, color) = Timeline::meter(1.0);
    assert!(quiet < 0.4 && loud == 1.0 && color.dark.r() > 200 && color.dark.g() < 100);
}

#[test]
fn shift_click_selects_several() {
    let mut b = three();
    b.drag(at(1.0), at(1.0));
    b.drag_with(Modifiers::SHIFT, at(8.0), at(8.0));
    assert_eq!(b.timeline.selected.len(), 2);
    b.drag_with(Modifiers::SHIFT, at(8.0), at(8.0));
    assert_eq!(b.timeline.selected.len(), 1);
}

#[test]
fn the_volume_tooltip_says_the_level() {
    let mut b = Bench::new();
    let over = Timeline::default()
        .volume_bar(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 300.0)), 1)
        .center();
    b.frame(vec![Event::PointerMoved(over)]);
    let mut texts = Vec::new();
    for _ in 0..20 {
        texts = b.frame(vec![]);
    }
    let tips: Vec<_> = texts.iter().filter(|t| t.starts_with("트랙 볼륨")).collect();
    assert!(tips.len() == 1 && tips[0].contains("100%"), "{tips:?}");
}

#[test]
fn a_box_over_a_recording_ends_on_its_picture() {
    let mut b = Bench::new();
    // From empty space after the clip, over the sound and the picture.
    b.drag(at(12.0) + vec2(0.0, ROW), at(5.0));
    let video = b.editor.project().tracks[0].clips[0].id;
    assert_eq!(b.timeline.selected.len(), 2);
    assert_eq!(b.timeline.selected.last(), Some(&video));
}

#[test]
fn double_clicking_a_subtitle_asks_to_type_in_it() {
    let mut b = with_a_cue();
    let on = at(2.0) + vec2(0.0, 2.0 * ROW);
    b.drag(on, on);
    assert!(!b.timeline.type_cue, "one click only selects");
    // Two clicks quick enough to count as one double click, well after the first one.
    b.time += 1.0;
    for pressed in [true, false, true, false] {
        let button = crate::tests::support::pointer(on, PointerButton::Primary, pressed, Modifiers::NONE);
        b.frame(vec![button]);
    }
    assert!(b.timeline.type_cue);
    assert_eq!(b.editor.project().subtitles.len(), 1);
}

#[test]
fn a_right_click_on_a_gap_offers_to_close_that_gap() {
    let mut b = Bench::new();
    b.editor.edit(|p| {
        let first = p.clips().next().unwrap().group;
        p.split(2 * SECOND, Some(first));
        p.split(4 * SECOND, None);
        let middle = p.clips().find(|c| c.start == 2 * SECOND).unwrap().group;
        p.delete(&[middle], false);
    });
    let offered = |texts: &[String]| texts.iter().any(|t| t == "이 빈자리 당기기");
    assert!(!offered(&right_click(&mut b, at(20.0))), "nothing follows");
    b.frame(vec![crate::tests::support::pointer(
        at(12.0),
        PointerButton::Primary,
        true,
        Modifiers::NONE,
    )]);
    button(&mut b, PointerButton::Primary, at(12.0), false);
    assert!(offered(&right_click(&mut b, at(3.0))));
}

#[test]
fn the_menu_of_a_track_head_switches_the_track() {
    let mut project = one_core::Project::default();
    let id = project.add_media("a.wav".into(), one_core::SECOND, None, 1);
    project.append(id);
    project.tracks[1].mix.volume = 2.0;
    let dir = crate::tests::support::data_dir("head-menu");
    let mut editor = Editor::new(project, dir.join("p.one.json"));
    let mut timeline = Timeline {
        menu: Menu::Header(1),
        ..Timeline::default()
    };
    let mut probe = crate::tests::probe::Probe::default();
    for label in ["트랙 끄기", "트랙 잠그기", "솔로", "볼륨 100%로"] {
        probe.click(label, |ui| timeline.context_menu(ui, &mut editor));
    }
    let track = &editor.project().tracks[1];
    assert!(track.muted && track.locked && track.solo);
    assert_eq!(track.mix.volume, 1.0);
    for label in ["트랙 켜기", "잠금 풀기", "솔로 끄기"] {
        probe.click(label, |ui| timeline.context_menu(ui, &mut editor));
    }
    let track = &editor.project().tracks[1];
    assert!(!(track.muted || track.locked || track.solo));
    // A picture track has no sound to solo.
    timeline.menu = Menu::Header(0);
    assert!(!probe.shows("솔로", |ui| timeline.context_menu(ui, &mut editor)));
}

#[test]
fn the_menu_of_a_sound_track_head_ducks_it() {
    let mut project = one_core::Project::default();
    let id = project.add_media("a.wav".into(), one_core::SECOND, None, 1);
    project.append(id);
    let dir = crate::tests::support::data_dir("head-duck");
    let mut editor = Editor::new(project, dir.join("p.one.json"));
    let mut timeline = Timeline {
        menu: Menu::Header(1),
        ..Timeline::default()
    };
    let mut probe = crate::tests::probe::Probe::default();
    let hovered = probe.hover("덕킹 켜기", |ui| timeline.context_menu(ui, &mut editor));
    assert!(hovered.iter().any(|w| w.0.contains("말하는 동안")), "{hovered:?}");
    probe.click("덕킹 켜기", |ui| timeline.context_menu(ui, &mut editor));
    assert_eq!(editor.project().tracks[1].mix.duck, 1.0);
    probe.click("덕킹 끄기", |ui| timeline.context_menu(ui, &mut editor));
    assert_eq!(editor.project().tracks[1].mix.duck, 0.0);
    // A picture track has nothing to duck.
    timeline.menu = Menu::Header(0);
    assert!(!probe.shows("덕킹", |ui| timeline.context_menu(ui, &mut editor)));
}

#[test]
fn the_menu_of_a_clip_asks_for_what_was_clicked() {
    let dir = crate::tests::support::data_dir("clip-menu");
    let mut editor = Editor::new(Default::default(), dir.join("p.one.json"));
    let mut timeline = Timeline {
        menu: Menu::Clip,
        selected: vec![1, 2],
        ..Timeline::default()
    };
    for (label, want) in [
        ("복사", Pick::Do(Action::Copy)),
        ("묶기", Pick::Do(Action::Link)),
        ("소리로 맞추기", Pick::SyncSound),
        ("천천히 확대", Pick::Zoom(Zoom::SlowIn)),
        ("중첩", Pick::Do(Action::Nest)),
    ] {
        let mut probe = crate::tests::probe::Probe::default();
        probe.click(label, |ui| timeline.context_menu(ui, &mut editor));
        assert!(timeline.picked.take() == Some(want), "{label}");
    }
}

/// The `clipmenu` picture scene: the clip menu hangs at the timeline with the first clip selected.
#[test]
fn the_clip_menu_scene_opens_the_menu_of_the_selected_clip() {
    let mut b = Bench::new();
    b.timeline.open_clip_menu(&b.editor);
    // A popup is laid out in a first pass that draws nothing: it shows from the second frame.
    b.frame(vec![]);
    let texts = b.frame(vec![]);
    assert!(texts.iter().any(|t| t.contains("재생 위치에서 자르기")), "{texts:?}");
    assert!(!b.timeline.selected.is_empty());
    assert!(b.timeline.open_menu);
    assert!(
        b.frame(vec![]).iter().any(|t| t.contains("재생 위치에서 자르기")),
        "it stays open"
    );
}

/// Frame time of the timeline with many one-second clips, idle and while a clip is dragged (each frame of the drag
/// edits the project again from where it was). The frame that takes hold copies the clips, so it counts apart.
/// cargo test --release -p one -- --ignored --nocapture drawing_and_dragging
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn timing_drawing_and_dragging_many_clips() {
    fn timed(b: &mut Bench, events: Vec<Event>) -> f64 {
        let start = std::time::Instant::now();
        b.frame(events);
        start.elapsed().as_secs_f64() * 1000.0
    }
    fn median(mut times: Vec<f64>) -> f64 {
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    }
    for clips in [10_000, 100_000] {
        let mut b = Bench::new();
        b.editor = Editor::new(one_core::sample::cut_up("a.mp4".as_ref(), clips, 1), "unused".into());
        // The middle of the film, 25 clips in view.
        b.timeline.scroll = clips as Time / 2 * SECOND;
        let x = |seconds: f32| pos2(HEADER + seconds * 40.0, RULER + ROW / 2.0);
        b.frame(vec![]);
        let idle = median((0..20).map(|_| timed(&mut b, vec![])).collect());
        let button =
            |pressed, pos| crate::tests::support::pointer(pos, PointerButton::Primary, pressed, Modifiers::NONE);
        // The clips lie end to end: the ends of five are taken back, then the one after each is moved there.
        let (end, body) = (x(6.0) - vec2(2.0, 0.0), x(6.2));
        for (name, first) in [("trim", end), ("move", body)] {
            let (mut holding, mut dragging, mut dropping) = (vec![], vec![], vec![]);
            for clip in 0..5 {
                let from = first + vec2(clip as f32 * 40.0, 0.0);
                let before = b.editor.project().clone();
                b.frame(vec![Event::PointerMoved(from)]);
                b.frame(vec![button(true, from)]);
                let to = |step| from - vec2(step as f32 * 2.0, 0.0);
                holding.push(timed(&mut b, vec![Event::PointerMoved(to(4))]));
                dragging.extend((5..=12).map(|step| timed(&mut b, vec![Event::PointerMoved(to(step))])));
                dropping.push(timed(&mut b, vec![button(false, to(12))]));
                assert!(*b.editor.project() != before, "{name}: nothing changed");
            }
            for (what, times) in [("take hold", holding), ("frame", dragging), ("drop", dropping)] {
                println!(
                    "ONE_METRIC|timeline {clips} clips, {name} {what} ms|{:.4}",
                    median(times)
                );
            }
        }
        println!("ONE_METRIC|timeline {clips} clips, idle frame ms|{idle:.4}");
    }
}

#[test]
fn the_razor_cuts_picture_and_sound_where_clicked_and_the_hand_moves_no_clip() {
    let mut b = Bench::new();
    b.timeline.tool = Tool::Razor;
    b.drag(at(4.0), at(4.0));
    let tracks = &b.editor.project().tracks;
    assert_eq!((tracks[0].clips.len(), tracks[1].clips.len()), (2, 2));
    assert_eq!(tracks[0].clips[1].start, 4 * SECOND);
    b.editor.undo();
    b.timeline.tool = Tool::Hand;
    b.drag(at(8.0), at(5.0));
    assert_eq!(b.video(), (0.0, 10.0));
    assert!(b.timeline.selected.is_empty());
}

#[test]
fn the_razor_over_a_subtitle_neither_selects_nor_moves_it() {
    let mut b = Bench::new();
    b.editor.edit(|p| {
        p.add_cue(SECOND, 2 * SECOND, "자막");
    });
    b.frame(Vec::new());
    b.timeline.tool = Tool::Razor;
    let row = |seconds| at(seconds) + vec2(0.0, 2.0 * ROW);
    b.drag(row(2.0), row(1.0));
    assert_eq!(b.editor.project().subtitles[0].start, SECOND);
    assert!(b.timeline.cue.is_none());
}

#[test]
fn the_hand_over_a_subtitle_neither_selects_nor_moves_it() {
    let mut b = Bench::new();
    b.editor.edit(|p| {
        p.add_cue(SECOND, 2 * SECOND, "자막");
    });
    b.frame(Vec::new());
    b.timeline.tool = Tool::Hand;
    let row = |seconds| at(seconds) + vec2(0.0, 2.0 * ROW);
    b.drag(row(2.0), row(1.0));
    assert_eq!(b.editor.project().subtitles[0].start, SECOND);
    assert!(b.timeline.cue.is_none());
}

#[test]
fn only_the_left_button_drags_clips() {
    for other in [PointerButton::Secondary, PointerButton::Middle] {
        let mut b = Bench::new();
        b.frame(Vec::new());
        let before = b.editor.project().clone();
        b.frame(vec![Event::PointerMoved(at(1.0))]);
        button(&mut b, other, at(1.0), true);
        b.frame(vec![Event::PointerMoved(at(3.0))]);
        b.frame(vec![Event::PointerMoved(at(5.0))]);
        button(&mut b, other, at(5.0), false);
        assert!(before == *b.editor.project(), "{other:?}");
    }
}

#[test]
fn a_three_hour_recording_fits_on_screen() {
    let mut t = Timeline {
        width: 800.0,
        ..Timeline::default()
    };
    t.fit(3 * 3600 * SECOND);
    assert!(t.span(t.width) >= 3 * 3600 * SECOND);
}

#[test]
fn a_drag_given_up_leaves_the_clip_where_it_was() {
    let mut b = Bench::new();
    let before = b.editor.project().clone();
    let at = |x: f32| pos2(HEADER + x, RULER + 24.0);
    let button = |x, pressed| crate::tests::support::pointer(at(x), PointerButton::Primary, pressed, Modifiers::NONE);
    b.frame(vec![Event::PointerMoved(at(100.0))]);
    b.frame(vec![button(100.0, true)]);
    b.frame(vec![Event::PointerMoved(at(300.0))]);
    assert!(*b.editor.project() != before);
    // What Escape does.
    assert!(b.timeline.give_up_drag());
    b.editor.cancel_gesture();
    b.frame(vec![crate::tests::support::key_event(egui::Key::Escape, true)]);
    b.frame(vec![button(300.0, false)]);
    assert!(*b.editor.project() == before);
}

#[test]
fn dragging_one_of_several_selected_clips_moves_them_all_and_a_click_selects_it_alone() {
    let mut b = three();
    let id = |b: &Bench, i: usize| b.editor.project().tracks[0].clips[i].id;
    let both = vec![id(&b, 1), id(&b, 2)];
    let before = [0, 1, 2].map(|i| picture(&b, i).0);
    b.timeline.selected = both.clone();
    let from = at(5.0);
    b.drag(from, from + vec2(200.0, 0.0));
    assert_eq!(b.timeline.selected, both);
    let after = [0, 1, 2].map(|i| picture(&b, i).0);
    assert_eq!(after, [before[0], before[1] + 5, before[2] + 5]);
    b.editor.undo();
    assert_eq!([0, 1, 2].map(|i| picture(&b, i).0), before, "one step");
    button(&mut b, PointerButton::Primary, from, true);
    button(&mut b, PointerButton::Primary, from, false);
    assert_eq!(b.timeline.selected, [id(&b, 1)]);
}

#[test]
fn zooming_keeps_the_playhead_in_sight_where_it_is() {
    let mut t = Timeline {
        width: 400.0,
        zoom: 40.0,
        scroll: 10 * SECOND,
        ..Default::default()
    };
    let x = |t: &Timeline, at: Time| (to_seconds(at - t.scroll) as f32 * t.zoom).round();
    let head = 15 * SECOND;
    for zoom in [80.0, 160.0, 20.0] {
        t.zoom_to(zoom, head);
        assert_eq!((t.zoom, x(&t, head)), (zoom, 200.0));
    }
    let scroll = t.scroll;
    t.zoom_to(40.0, 100 * SECOND);
    assert_eq!(t.scroll, scroll, "out of sight");
}

#[test]
fn double_clicking_a_nested_clip_asks_to_open_it_and_another_clip_does_not() {
    let mut b = three();
    let middle = b.editor.project().tracks[0].clips[1].id;
    b.editor.edit(|p| _ = p.nest(&[middle]));
    for (seconds, want) in [(1.0, None), (4.0, Some(Pick::Do(Action::OpenSequence)))] {
        // Well after the last ones.
        b.time += 5.0;
        for pressed in [true, false, true, false] {
            button(&mut b, PointerButton::Primary, at(seconds), pressed);
        }
        assert_eq!(b.timeline.picked.take(), want, "{seconds}");
    }
}

#[test]
fn a_clip_dragged_up_goes_on_the_track_there_and_its_sound_stays_on_its_own() {
    let mut b = Bench::new();
    b.editor.edit(|p| _ = p.add_track(TrackKind::Video));
    // The new track is the top row now, and the clip is on the one under it.
    let own = at(5.0) + vec2(0.0, ROW);
    let clips = |b: &Bench| {
        [0, 1, 2].map(|t| {
            b.editor.project().tracks[t]
                .clips
                .iter()
                .map(|c| c.start)
                .collect::<Vec<_>>()
        })
    };
    b.drag(own, at(7.0));
    assert_eq!(clips(&b), [vec![], vec![2 * SECOND], vec![2 * SECOND]]);
    b.editor.undo();
    assert_eq!(clips(&b), [vec![0], vec![0], vec![]], "one step");
    // A picture let go over the sound is on the picture track next to it.
    b.drag(own, own + vec2(80.0, ROW));
    assert_eq!(clips(&b), [vec![2 * SECOND], vec![2 * SECOND], vec![]]);
}

#[test]
fn a_clip_held_at_the_side_of_the_tracks_takes_the_view_along() {
    let mut b = Bench::new();
    let (from, side) = (at(5.0), pos2(995.0, at(0.0).y));
    b.frame(vec![Event::PointerMoved(from)]);
    button(&mut b, PointerButton::Primary, from, true);
    b.frame(vec![Event::PointerMoved(side)]);
    let (first, seen) = (b.video().0, b.timeline.scroll);
    // Held still there, both go on.
    for _ in 0..10 {
        b.frame(vec![]);
    }
    assert!(b.timeline.scroll > seen && b.video().0 > first + 1.0, "{:?}", b.video());
    // And back past the other side to the very start.
    b.frame(vec![Event::PointerMoved(pos2(HEADER - 40.0, side.y))]);
    for _ in 0..20 {
        b.frame(vec![]);
    }
    assert_eq!((b.timeline.scroll, b.video().0), (0, 0.0));
    button(&mut b, PointerButton::Primary, side, false);
}

#[test]
fn an_edge_taken_hold_of_near_the_side_does_not_move_the_view_by_itself() {
    let mut b = Bench::new();
    // The clip ends ten pixels before the side.
    b.timeline.zoom = 87.0;
    b.frame(vec![]);
    let edge = pos2(HEADER + 868.0, at(0.0).y);
    b.drag(edge, edge - vec2(8.0, 0.0));
    assert!(b.video().1 < 10.0);
    assert_eq!(b.timeline.scroll, 0);
}

#[test]
fn a_box_dragged_past_the_side_still_holds_the_clips_where_it_began() {
    let mut b = Bench::new();
    b.timeline.zoom = 200.0;
    b.frame(vec![]);
    let empty = pos2(HEADER + 100.0, RULER + 3.0 * ROW + 10.0);
    b.editor.edit(|p| {
        p.split(SECOND, None);
        p.split(9 * SECOND, None);
    });
    b.frame(vec![Event::PointerMoved(empty)]);
    button(&mut b, PointerButton::Primary, empty, true);
    b.frame(vec![Event::PointerMoved(pos2(999.0, RULER + 10.0))]);
    for _ in 0..40 {
        b.frame(vec![]);
    }
    assert!(b.timeline.scroll > 2 * SECOND);
    assert_eq!(b.timeline.selected.len(), 6, "three parts of picture and sound");
}

#[test]
fn files_held_at_the_side_of_the_tracks_take_the_view_along() {
    let mut b = Bench::new();
    let side = pos2(995.0, at(0.0).y);
    b.frame(vec![Event::PointerMoved(side)]);
    button(&mut b, PointerButton::Primary, side, true);
    egui::DragAndDrop::set_payload(&b.ctx, vec![1u32]);
    for _ in 0..10 {
        b.frame(vec![]);
    }
    assert!(b.timeline.scroll > 0);
}

#[test]
fn holding_at_the_side_does_not_scroll_a_short_film_away_or_grow_the_box() {
    let mut b = Bench::new();
    let hold = |b: &mut Bench, from: Pos2| {
        b.frame(vec![Event::PointerMoved(from)]);
        button(b, PointerButton::Primary, from, true);
        let side = pos2(995.0, from.y);
        b.frame(vec![Event::PointerMoved(side)]);
        for _ in 0..20 {
            b.frame(vec![]);
        }
        button(b, PointerButton::Primary, side, false);
    };
    // The playhead, then a box begun past the end of the only clip.
    hold(&mut b, pos2(HEADER + 40.0, 5.0));
    assert_eq!(b.timeline.scroll, 0);
    hold(&mut b, pos2(HEADER + 480.0, RULER + 2.0 * ROW + 10.0));
    assert_eq!((b.timeline.scroll, b.timeline.selected.len()), (0, 0));
}
