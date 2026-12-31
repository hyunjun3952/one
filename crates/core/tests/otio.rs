//! The timeline as OpenTimelineIO: every object has the fields that its schema asks for, and says where things are.
mod common;
use common::*;
use one_core::{MarkerColor, Project, TrackKind, Transition, TransitionKind};
use serde_json::Value;

/// The file read back, checked against the schemas. With `ONE_OTIO_DIR` it is also kept there, for the
/// `opentimelineio` package to read.
fn export(p: &Project, name: &str) -> Value {
    let text = p.otio(name).unwrap();
    if let Some(dir) = std::env::var_os("ONE_OTIO_DIR") {
        one_core::write_whole(&std::path::Path::new(&dir).join(format!("{name}.otio")), &text).unwrap();
    }
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(schema(&file), "Timeline.1");
    check(&file);
    file
}

fn schema(v: &Value) -> &str {
    v["OTIO_SCHEMA"].as_str().unwrap_or_default()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().unwrap()
}

/// Every object of the file is of a known schema and has its fields, and what may be inside what.
fn check(v: &Value) {
    const ITEM: &[&str] = &["name", "source_range", "effects", "markers", "enabled", "metadata"];
    let fields: &[&str] = match schema(v) {
        "Timeline.1" => &["name", "global_start_time", "tracks", "metadata"],
        "Stack.1" => &["children"],
        "Track.1" => &["children", "kind"],
        "Clip.2" => &["media_references", "active_media_reference_key"],
        "Transition.1" => &["name", "transition_type", "in_offset", "out_offset", "metadata"],
        "ExternalReference.1" => &["name", "target_url", "available_range", "metadata"],
        "GeneratorReference.1" => &["name", "generator_kind", "parameters", "available_range", "metadata"],
        "LinearTimeWarp.1" | "FreezeFrame.1" => &["name", "effect_name", "time_scalar", "metadata"],
        "Marker.2" => &["name", "color", "marked_range", "metadata"],
        "TimeRange.1" => &["start_time", "duration"],
        "RationalTime.1" => &["value", "rate"],
        // No fields but those of every item; metadata and the list of references have no schema.
        "Gap.1" | "" => &[],
        other => panic!("{other} is not a schema of the format"),
    };
    for field in fields {
        assert!(v.get(field).is_some(), "{} without {field}", schema(v));
    }
    if ["Stack.1", "Track.1", "Clip.2", "Gap.1"].contains(&schema(v)) {
        for field in ITEM {
            assert!(v.get(field).is_some(), "{} without {field}", schema(v));
        }
    }
    if schema(v) == "Stack.1" {
        assert!(list(&v["children"]).iter().all(|c| schema(c) == "Track.1"));
    }
    if schema(v) == "Track.1" {
        for pair in list(&v["children"]).windows(2) {
            let transitions = pair.iter().filter(|c| schema(c) == "Transition.1");
            assert!(
                transitions.count() < 2,
                "a transition needs an item between it and the next"
            );
        }
    }
    match v {
        Value::Array(all) => all.iter().for_each(check),
        Value::Object(all) => all.values().for_each(check),
        _ => {}
    }
}

/// The children of a track, by its place in a stack.
fn track(stack: &Value, i: usize) -> &[Value] {
    list(&stack["children"][i]["children"])
}

fn schemas(items: &[Value]) -> Vec<&str> {
    items.iter().map(schema).collect()
}

/// The start and length of a range in frames.
fn frames(range: &Value) -> (f64, f64) {
    let of = |part: &str| range[part]["value"].as_f64().unwrap();
    (of("start_time"), of("duration"))
}

fn media(clip: &Value) -> &Value {
    &clip["media_references"]["DEFAULT_MEDIA"]
}

#[test]
fn clips_gaps_transitions_and_markers_are_where_they_are_on_the_timeline() {
    let mut p = Project::default();
    let path = if cfg!(windows) {
        r"C:\영상\a b#1.mkv"
    } else {
        "/영상/a b#1.mkv"
    };
    let film = p.add_media(path.into(), 10 * S, Some(video(1920, 1080)), 1);
    p.append(film).unwrap();
    p.split(4 * S, None);
    let right = p.tracks[0].clips[1].id;
    p.set_transition(
        right,
        Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: S,
        }),
    );
    cover(&mut p, 6, 2);
    p.toggle_marker(3 * S);
    p.set_marker(3 * S, MarkerColor::Red, "여기");
    p.tracks[1].muted = true;
    let file = export(&p, "clips");
    let stack = &file["tracks"];

    let picture = track(stack, 0);
    assert_eq!(schemas(picture), ["Clip.2", "Transition.1", "Clip.2"]);
    let [left, transition, right] = picture else {
        unreachable!()
    };
    assert_eq!(frames(&left["source_range"]), (0.0, 240.0));
    assert_eq!(frames(&right["source_range"]), (240.0, 360.0));
    assert_eq!(transition["transition_type"], "SMPTE_Dissolve");
    assert_eq!(transition["in_offset"]["value"], 0.0);
    assert_eq!(transition["out_offset"]["value"], 60.0);
    assert_eq!(right["effects"], serde_json::json!([]));
    let root = if cfg!(windows) { "file:///C:/" } else { "file:///" };
    let url = format!("{root}%EC%98%81%EC%83%81/a%20b%231.mkv");
    assert_eq!(media(left)["target_url"], url);
    assert_eq!(frames(&media(left)["available_range"]), (0.0, 600.0));

    let sound = &stack["children"][1];
    assert_eq!((&sound["kind"], &sound["enabled"]), (&"Audio".into(), &false.into()));
    assert_eq!(schemas(track(stack, 1)), ["Clip.2", "Transition.1", "Clip.2"]);
    let [gap, over] = track(stack, 2) else {
        panic!("a gap and a clip")
    };
    assert_eq!((schema(gap), schema(over)), ("Gap.1", "Clip.2"));
    assert_eq!(frames(&gap["source_range"]), (0.0, 360.0));

    let [marker] = list(&stack["markers"]) else {
        panic!("one marker")
    };
    assert_eq!((&marker["name"], &marker["color"]), (&"여기".into(), &"RED".into()));
    assert_eq!(frames(&marker["marked_range"]), (180.0, 1.0));
}

#[test]
fn a_changed_speed_keeps_the_length_on_the_timeline() {
    let scalar = |change: &dyn Fn(&mut Project, u32)| {
        let (mut p, group) = film(10);
        change(&mut p, group);
        let file = export(&p, "speed");
        let clip = track(&file["tracks"], 0)[0].clone();
        assert_eq!(frames(&clip["source_range"]).1, p.rate.frame_at(p.duration()) as f64);
        let effect = &clip["effects"][0];
        (schema(effect).to_owned(), effect["time_scalar"].as_f64().unwrap())
    };
    let warp = |by| ("LinearTimeWarp.1".to_owned(), by);
    assert_eq!(scalar(&|p, g| assert!(p.set_speed(g, 200))), warp(2.0));
    assert_eq!(scalar(&|p, g| assert!(p.set_speed(g, -50))), warp(-0.5));
    assert_eq!(scalar(&|p, g| assert!(p.set_ramp(g, 100, 300))), warp(2.0));
    // The whole clip is frozen.
    let (mut p, group) = film(10);
    assert!(p.freeze(group, 4 * S));
    let file = export(&p, "freeze");
    let frozen = track(&file["tracks"], 0).iter().flat_map(|c| list(&c["effects"]));
    let frozen: Vec<_> = frozen.map(|e| (schema(e), e["time_scalar"].as_f64())).collect();
    assert_eq!(frozen, [("FreezeFrame.1", Some(0.0))]);
}

#[test]
fn a_nested_sequence_is_a_stack_of_the_tracks_of_its_kind() {
    let (mut p, _) = film(10);
    cover(&mut p, 2, 3);
    let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
    p.nest(&clips).unwrap();
    p.split(4 * S, None);
    let file = export(&p, "nested");
    let kinds = |i: usize| -> Vec<&Value> {
        let [first, second] = track(&file["tracks"], i) else {
            panic!("two pieces")
        };
        assert_eq!((schema(first), schema(second)), ("Stack.1", "Stack.1"));
        assert_eq!(frames(&second["source_range"]), (240.0, 360.0));
        list(&second["children"]).iter().map(|t| &t["kind"]).collect()
    };
    let sound = p.tracks_of(TrackKind::Audio);
    assert_eq!(kinds(0), ["Video", "Video"]);
    assert_eq!(kinds(sound[0]), ["Audio"]);
}

#[test]
fn what_is_no_file_is_named_and_an_adjustment_layer_leaves_its_place_empty() {
    let (mut p, _) = film(10);
    title(&mut p, 0, 2);
    p.add_adjustment(2 * S, S);
    let still = p.add_media("a.png".into(), 0, Some(video(100, 100)), 0);
    p.overlay(still, 4 * S).unwrap();
    let file = export(&p, "made");
    let all: Vec<&Value> = list(&file["tracks"]["children"])
        .iter()
        .flat_map(|t| list(&t["children"]))
        .collect();
    let of = |schema_name: &str| -> Vec<&&Value> { all.iter().filter(|c| schema(media(c)) == schema_name).collect() };
    let [title] = of("GeneratorReference.1")[..] else {
        panic!("one title")
    };
    assert_eq!(media(title)["parameters"]["text"], "제목");
    assert_eq!(
        all.iter().filter(|c| schema(c) == "Clip.2").count(),
        4,
        "the adjustment layer is no clip"
    );
    let picture = of("ExternalReference.1")
        .into_iter()
        .find(|c| c["name"] == "a.png")
        .unwrap();
    assert!(media(picture)["available_range"].is_null() && list(&picture["effects"]).is_empty());
}

/// The format repeats a sequence for each use of it: a project file of some KB became gigabytes of text.
#[test]
fn sequences_used_too_often_are_refused_with_a_reason() {
    let (mut p, _) = film(5);
    for _ in 0..16 {
        let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
        let copy = p.copy_clips(&clips);
        p.paste(&copy, p.duration());
        // Sixteen sequences inside each other is as deep as it goes.
        let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
        p.nest(&clips).unwrap();
    }
    let error = p.otio("many").map(|text| text.len()).unwrap_err();
    assert!(error.to_string().contains("중첩"), "{error}");
}

/// What a sequence holds besides clips is repeated too.
#[test]
fn the_markers_and_titles_of_a_sequence_count_for_each_use() {
    let (mut p, _) = film(5);
    let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
    p.nest(&clips).unwrap();
    let used = p.clips().next().unwrap().media;
    let with = |p: &Project, note: usize, title: usize| {
        let mut p = p.clone();
        let mut inner = p.open_sequence(used).unwrap();
        inner.toggle_marker(S);
        // Longer than the interface takes: a file may say so.
        inner.markers[0].note = "m".repeat(note);
        let text = "t".repeat(title);
        let style = Default::default();
        inner.add_title(0, S, one_core::Title { text, style });
        p.set_sequence(used, inner);
        for _ in 0..11 {
            let clips: Vec<u32> = p.clips().map(|c| c.id).collect();
            let copy = p.copy_clips(&clips);
            p.paste(&copy, p.duration());
        }
        p.otio("text")
    };
    assert!(with(&p, 5, 5).is_ok());
    assert!(with(&p, 40_000, 5).is_err());
    assert!(with(&p, 5, 40_000).is_err());
}
