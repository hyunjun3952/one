//! How the timeline model scales with the number of clips: finding what shows at a time, copying the project
//! for undo, and what undo keeps. Run with `scripts/dev.sh bench`; compare runs on the same machine.
use one_core::sample::cut_up;
use one_core::{Cue, History, Project, SECOND, Time};
use std::hint::black_box;
use std::time::Instant;

const SIZES: [usize; 3] = [1_000, 10_000, 100_000];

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

/// Microseconds per call of `each` over `times`.
fn per_call(times: &[Time], mut each: impl FnMut(Time)) -> f64 {
    let start = Instant::now();
    for &t in times {
        each(t);
    }
    start.elapsed().as_secs_f64() * 1e6 / times.len() as f64
}

/// This process's resident memory and its peak so far, in MB.
#[cfg(not(windows))]
fn memory() -> (f64, f64) {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    let mb = |key: &str| {
        let line = status.lines().find_map(|l| l.strip_prefix(key)).unwrap_or_default();
        line.split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            * 1024.0
            / 1e6
    };
    (mb("VmRSS:"), mb("VmHWM:"))
}

/// This process's working set and its peak so far, in MB, as Windows counts them.
#[cfg(windows)]
fn memory() -> (f64, f64) {
    let script = format!(
        "$p = Get-Process -Id {}; '{{0}} {{1}}' -f $p.WorkingSet64, $p.PeakWorkingSet64",
        std::process::id()
    );
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .expect("powershell");
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.split_whitespace().map(|v| v.parse::<f64>().unwrap_or(0.0) / 1e6);
    (parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0))
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn finding_what_shows() {
    for clips in SIZES {
        for tracks in [1, 10] {
            let p = cut_up("long.mp4".as_ref(), clips, tracks);
            let at = times(&p, 20_000);
            let layers = per_call(&at, |t| {
                black_box(p.layers(t));
            });
            let clip_at = per_call(&at, |t| {
                black_box(p.tracks[0].clip_at(t));
            });
            let ids: Vec<u32> = p.clips().map(|c| c.id).step_by(clips / 100).collect();
            let start = Instant::now();
            for _ in 0..20 {
                for &id in &ids {
                    black_box(p.clip(id));
                }
            }
            let by_id = start.elapsed().as_secs_f64() * 1e6 / (20 * ids.len()) as f64;
            println!(
                "{clips} clips on {tracks} track(s): layers {layers:.2} us, clip_at {clip_at:.2} us, clip by id {by_id:.2} us"
            );
        }
    }
}

#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn copying_for_undo() {
    for clips in SIZES {
        let mut p = cut_up("long.mp4".as_ref(), clips, 1);
        // Ten thousand subtitles, as a long talk has.
        p.subtitles = (0..10_000)
            .map(|n| Cue {
                start: n * SECOND,
                duration: SECOND / 2,
                text: format!("자막 {n}번, 문장 하나 길이의 말"),
                words: Vec::new(),
            })
            .collect();
        let start = Instant::now();
        for _ in 0..10 {
            black_box(p.clone());
        }
        let clone = start.elapsed().as_secs_f64() * 100.0;
        let start = Instant::now();
        for _ in 0..10 {
            black_box(p == p.clone());
        }
        let compare = start.elapsed().as_secs_f64() * 100.0 - clone;
        let mut history = History::default();
        let before = memory();
        let start = Instant::now();
        for n in 0..100 {
            history.record(p.clone());
            p.toggle_marker(n * SECOND);
        }
        let record = start.elapsed().as_secs_f64() * 10.0;
        let after = memory();
        let mut kept = 0;
        while history.undo(&mut p) {
            kept += 1;
        }
        println!(
            "{clips} clips, 10000 subtitles: clone {clone:.1} ms, compare {compare:.1} ms, record {record:.1} ms; \
             100 steps keep {kept}, working set {:.0} -> {:.0} MB, peak {:.0} MB",
            before.0, after.0, after.1
        );
    }
}

/// One frame of dragging the end of a clip in the middle of a long film, as the editor does it: the state
/// from before the drag copied, the trim applied, the result compared with what is shown and put in its place.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn dragging_an_edge() {
    for clips in SIZES {
        let before = cut_up("long.mp4".as_ref(), clips, 1);
        let clip = before.tracks[0].clips[before.tracks[0].clips.len() / 2].clone();
        let mut shown = before.clone();
        let (mut copy, mut trim, mut compare) = (0.0, 0.0, 0.0);
        for n in 1..=20 {
            let start = Instant::now();
            let mut next = before.clone();
            let copied = Instant::now();
            next.trim(clip.id, one_core::Edge::End, clip.end() - n * SECOND / 40);
            let trimmed = Instant::now();
            let changed = next != shown;
            let compared = Instant::now();
            assert!(changed);
            shown = next;
            copy += (copied - start).as_secs_f64();
            trim += (trimmed - copied).as_secs_f64();
            compare += (compared - trimmed).as_secs_f64();
        }
        let ms = |s: f64| s * 1000.0 / 20.0;
        println!(
            "{clips} clips: copy {:.2} ms, trim {:.2} ms, compare {:.2} ms a frame",
            ms(copy),
            ms(trim),
            ms(compare)
        );
    }
}

/// One frame of each other drag, written into the shown project as `Editor::drag_clips` does.
#[test]
#[ignore = "timing; run scripts/dev.sh bench"]
fn dragging_a_clip() {
    for clips in SIZES {
        let mut before = cut_up("long.mp4".as_ref(), clips, 1);
        let clip = before.tracks[0].clips[before.tracks[0].clips.len() / 2].clone();
        // A second of room after the clip, so that a move has somewhere to go.
        before.trim(clip.id, one_core::Edge::End, clip.end() - SECOND / 2);
        type Drag = fn(&Project, &one_core::Clip, Time) -> one_core::ClipEdits;
        let drags: [(&str, Drag); 4] = [
            ("move", |p, c, d| p.moved(&[c.group], d, None).1),
            ("roll", |p, c, d| p.rolled(c.id, one_core::Edge::Start, c.start + d)),
            ("slip", |p, c, d| p.slipped(c.id, d)),
            ("slide", |p, c, d| p.slid(c.id, d)),
        ];
        for (name, drag) in drags {
            let mut shown = before.clone();
            // The first frame parts the shown tracks from the ones before the drag.
            shown.place(drag(&before, &clip, SECOND / 40));
            let start = Instant::now();
            for n in 2..=11 {
                black_box(shown.place(drag(&before, &clip, n * SECOND / 40)));
            }
            println!(
                "{clips} clips: {name} {:.2} ms a frame",
                start.elapsed().as_secs_f64() * 100.0
            );
        }
    }
}
