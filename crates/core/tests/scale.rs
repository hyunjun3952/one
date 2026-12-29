//! How quick the timeline model is with a long film of many cuts: finding what shows at a time, an edit with its undo step,
//! a frame of every drag, cutting out silences and the project file. Run with `scripts/dev.sh bench`; compare runs on
//! the same machine. The `ONE_METRIC` lines are what the report keeps.
mod common;
use common::Folder;
use one_core::sample::cut_up;
use one_core::{Cue, Edge, History, Project, SECOND, Time};
use std::hint::black_box;
use std::time::Instant;

/// The cuts of a long film: what grows with them shows.
const CLIPS: usize = 10_000;

/// Times spread over the whole of `p`, the same every run.
fn times(p: &Project, count: usize) -> Vec<Time> {
    let span = p.duration().max(1) as u64;
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    (0..count)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % span) as Time
        })
        .collect()
}

/// Milliseconds of the quickest of `count` runs of `each`: what else the machine does only makes one slower.
fn quickest(count: i64, mut each: impl FnMut(i64)) -> f64 {
    let timed = (1..=count).map(|n| {
        let start = Instant::now();
        each(n);
        start.elapsed().as_secs_f64() * 1000.0
    });
    timed.fold(f64::INFINITY, f64::min)
}

/// A line of the report. Lower is better.
fn metric(name: &str, value: f64) {
    println!("ONE_METRIC|core {name}|{value:.4}");
}

/// This process's resident memory in MB.
#[cfg(not(windows))]
fn memory() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"));
    let kb = line.and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok());
    kb.expect("VmRSS in kB") * 1024.0 / 1e6
}

/// This process's working set in MB.
#[cfg(windows)]
fn memory() -> f64 {
    let script = format!("(Get-Process -Id {}).WorkingSet64", std::process::id());
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .expect("powershell");
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().parse::<f64>().expect("a number of bytes") / 1e6
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn finding_what_shows() {
    const CALLS: usize = 20_000;
    let us = |ms: f64, calls: usize| ms * 1000.0 / calls as f64;
    let p = cut_up("long.mp4".as_ref(), CLIPS, 10);
    let at = times(&p, CALLS);
    let layers = quickest(10, |_| {
        for &t in &at {
            black_box(p.layers(t));
        }
    });
    metric("layers of 10 tracks us", us(layers, CALLS));
    let ids: Vec<u32> = p.clips().map(|c| c.id).step_by(CLIPS / 100).collect();
    let by_id = quickest(20, |_| {
        for &id in &ids {
            black_box(p.clip(id));
        }
    });
    metric("clip by id us", us(by_id, ids.len()));
}

/// Ten thousand subtitles, as a long talk has.
fn talk(p: &mut Project) {
    let cue = |n| Cue {
        start: n * SECOND,
        duration: SECOND / 2,
        text: format!("자막 {n}번, 문장 하나 길이의 말"),
        words: Vec::new(),
        style: Default::default(),
    };
    p.subtitles = (0..10_000).map(cue).collect();
}

/// A setting of one clip changed as the editor does it: a copy from before, the change, the comparison and the undo
/// step. Then what the steps of a hundred such edits hold.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn editing_with_undo() {
    let mut p = cut_up("long.mp4".as_ref(), CLIPS, 1);
    talk(&mut p);
    let clip = p.tracks[0].clips[CLIPS / 2].id;
    let mut history = History::default();
    let before = memory();
    let edit = quickest(100, |n| {
        let before = p.clone();
        p.set_sound(clip, n as f32 / 100.0, 0, 0);
        assert!(p != before);
        history.record(before);
    });
    metric("edit with undo ms", edit);
    metric("undo of 100 edits MB", memory() - before);
    assert!(history.undo(&mut p));
}

/// One frame of every drag of a clip in the middle, written into the shown project as `Editor::drag_clips` does.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn dragging_a_clip() {
    let mut before = cut_up("long.mp4".as_ref(), CLIPS, 1);
    let clip = before.tracks[0].clips[CLIPS / 2].clone();
    // A second of room after the clip, so that a move has somewhere to go.
    before.trim(clip.id, Edge::End, clip.end() - SECOND / 2);
    type Drag = fn(&Project, &one_core::Clip, Time) -> one_core::ClipEdits;
    let drags: [(&str, Drag); 5] = [
        ("move", |p, c, d| p.moved(&[c.group], d, None).1),
        ("trim", |p, c, d| p.trimmed(c.id, Edge::Start, c.start + d)),
        ("roll", |p, c, d| p.rolled(c.id, Edge::Start, c.start + d)),
        ("slip", |p, c, d| p.slipped(c.id, d)),
        ("slide", |p, c, d| p.slid(c.id, d)),
    ];
    for (name, drag) in drags {
        let mut shown = before.clone();
        // The first frame parts the shown tracks from the ones before the drag.
        shown.place(drag(&before, &clip, SECOND / 40));
        let frame = quickest(18, |n| {
            assert!(shown.place(drag(&before, &clip, (n + 1) * SECOND / 40)));
        });
        metric(&format!("{name} frame us"), frame * 1000.0);
    }
}

/// The pauses of a talk of some hours cut out of one long recording at once.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn cutting_out_silences() {
    const PAUSES: i64 = 4000;
    let mut whole = cut_up("long.mp4".as_ref(), 1, 1);
    whole.media[0].duration = PAUSES * 4 * SECOND;
    for t in &mut whole.tracks {
        t.clips[0].duration = PAUSES * 4 * SECOND;
    }
    talk(&mut whole);
    let pauses: Vec<(Time, Time)> = (0..PAUSES).map(|n| (n * 4 * SECOND, (n * 4 + 1) * SECOND)).collect();
    let took = quickest(3, |_| {
        let mut p = whole.clone();
        assert!(p.remove_ranges_saying(&pauses, |_| false));
        assert_eq!(p.clips().count(), 2 * PAUSES as usize);
    });
    metric(&format!("cut {PAUSES} silences ms"), took);
}

/// Edits of every other clip of a long film, and of all of them.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn editing_a_large_selection() {
    let whole = cut_up("long.mp4".as_ref(), CLIPS, 1);
    let all: Vec<u32> = whole.tracks[0].clips.iter().map(|c| c.group).collect();
    let half: Vec<u32> = all.iter().copied().step_by(2).collect();
    let time = |name: &str, edit: &dyn Fn(&mut Project) -> bool| {
        let took = quickest(3, |_| assert!(edit(&mut whole.clone())));
        metric(&format!("{name} ms"), took);
    };
    time("ripple delete every other cut", &|p| p.delete(&half, true));
    // Something stays beside every gap: a locked film.
    let mut beside = whole.clone();
    let mut film = beside.tracks[0].clone();
    film.locked = true;
    film.clips.truncate(1);
    film.clips[0].duration = beside.duration();
    beside.tracks.push(film);
    talk(&mut beside);
    let took = quickest(3, |_| assert!(beside.clone().delete(&half, true)));
    metric("ripple delete under a locked film ms", took);
    let ids: Vec<u32> = whole.tracks[0].clips.iter().map(|c| c.id).collect();
    time("copy and paste all", &|p| {
        !p.paste(&p.copy_clips(&ids), p.duration()).is_empty()
    });
    time("link all", &|p| p.link(&ids));
    time("unlink all", &|p| p.unlink(&all));
    time("layer up all", &|p| p.shift_track(&all, 1));
}

/// The autosave runs on the thread that draws.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn saving_and_loading() {
    let dir = Folder::new("scale");
    let path = dir.0.join("p.one");
    let mut p = cut_up("long.mp4".as_ref(), CLIPS, 1);
    talk(&mut p);
    metric("save ms", quickest(5, |_| one_core::save(&p, &path).unwrap()));
    metric(
        "load ms",
        quickest(5, |_| drop(black_box(one_core::load(&path).unwrap()))),
    );
    metric("project file MB", std::fs::metadata(&path).unwrap().len() as f64 / 1e6);
}
