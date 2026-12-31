#[test]
fn backwards_from_past_the_out_point_starts_where_it_was_started() {
    let s = SECOND;
    assert_eq!(looped(8 * s, (2 * s, 5 * s), 0), 8 * s);
}

#[test]
fn going_round_plays_on_to_the_out_point_once_and_then_from_the_in_point() {
    let (s, cycle) = (SECOND, (2 * SECOND, 5 * SECOND));
    assert_eq!(looped(s, cycle, s / 2), s * 3 / 2);
    assert_eq!(looped(s, cycle, 3 * s), 4 * s);
    // The out point is the in point.
    assert_eq!(looped(s, cycle, 4 * s), 2 * s);
    assert_eq!(looped(s, cycle, 4 * s + s / 2), 2 * s + s / 2);
    // Seven seconds in: four to the out point, then one whole round.
    assert_eq!(looped(s, cycle, 7 * s), 2 * s);
    assert_eq!(looped(s, cycle, 9 * s), 4 * s);
}

#[test]
fn going_round_backwards_runs_down_to_the_in_point_and_on_from_the_out_point() {
    let (s, cycle) = (SECOND, (2 * SECOND, 5 * SECOND));
    assert_eq!(looped(4 * s, cycle, -s), 3 * s);
    // The in point is the out point.
    assert_eq!(looped(4 * s, cycle, -2 * s), 5 * s);
    assert_eq!(looped(4 * s, cycle, -3 * s), 4 * s);
    // One whole round after reaching the in point.
    assert_eq!(looped(4 * s, cycle, -5 * s), 5 * s);
}

#[test]
fn the_meter_shows_the_block_being_heard_not_the_ones_queued_ahead() {
    let mut blocks: super::Blocks = [
        (0, 1024, vec![(1, 0.1)]),
        (1024, 2048, vec![(1, 0.5)]),
        (2048, 3072, vec![(1, 0.9)]),
    ]
    .into();
    assert!(super::heard_peaks(&blocks, -5).is_empty(), "nothing heard yet");
    assert_eq!(super::heard_peaks(&blocks, 1000), [(1, 0.1)]);
    assert_eq!(super::heard_peaks(&blocks, 1500), [(1, 0.5)]);
    assert_eq!(super::heard_peaks(&blocks, 3071), [(1, 0.9)]);
    assert!(super::heard_peaks(&blocks, 3072).is_empty(), "past the last block");
    // Played backwards the blocks are visited from the last one, and the same lookup finds them.
    assert_eq!(super::heard_peaks(&blocks, 1024), [(1, 0.5)]);
    blocks.clear();
    assert!(super::heard_peaks(&blocks, 0).is_empty());
}

use super::*;

/// Plays `ticks` of the timeline at 60 a second: the worst number of frames the picture was behind the
/// source time `want` gives, and how many ticks it was more than one frame behind.
fn keeping_up(
    preview: &Preview,
    project: &Arc<Project>,
    ticks: std::ops::Range<i64>,
    want: impl Fn(i64, Time) -> Time,
) -> (i64, u32) {
    let frame = project.rate.frame_time(1);
    let (mut worst, mut late) = (0, 0);
    let mut tick = Instant::now();
    for n in ticks {
        let t = project.rate.frame_time(n);
        preview.request(project.clone(), Default::default(), t, true);
        tick += Duration::from_micros(16_667);
        std::thread::sleep(tick.saturating_duration_since(Instant::now()));
        let behind = (want(n, t) - preview.layers().first().expect("a picture").0.pts) / frame;
        worst = worst.max(behind.abs());
        late += (behind.abs() > 1) as u32;
    }
    (worst, late)
}

/// Encoded with NVENC, as a recorder writes it; the timing checks measure against that.
fn test_pattern(name: &str, seconds: u32) -> std::path::PathBuf {
    pattern(name, seconds, &["-c:v", "h264_nvenc", "-b:v", "12M"])
}

/// The same pattern encoded on the processor, for checks that run where there is no NVIDIA GPU (CI).
/// No B-frames and no keyframes but every 250th, like the NVENC one.
fn cpu_pattern(name: &str, seconds: u32) -> std::path::PathBuf {
    pattern(
        name,
        seconds,
        &["-c:v", "libx264", "-preset", "ultrafast", "-sc_threshold", "0"],
    )
}

/// A 1080p60 test pattern of `seconds`, its keyframes far apart as a recorder's are.
fn pattern(name: &str, seconds: u32, encoder: &[&str]) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("one-{name}-{}.mp4", std::process::id()));
    let source = format!("testsrc2=s=1920x1080:r=60:d={seconds}");
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &source])
        .args(encoder)
        .args(["-g", "250", "-keyint_min", "250", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    path
}

/// The whole of `path` on the timeline.
fn whole(path: &std::path::Path) -> Arc<Project> {
    let mut project = Project::default();
    let info = one_media::probe(path).unwrap();
    let id = project.add_media(path.to_owned(), info.duration, info.video, 0);
    project.append(id);
    Arc::new(project)
}

/// The time of the picture shown once it is `wanted`, or after 10 s of waiting, the last one shown.
fn shown(preview: &Preview, wanted: Time) -> Option<Time> {
    let waiting = Instant::now();
    loop {
        let pts = preview.layers().first().map(|l| l.0.pts);
        if pts == Some(wanted) || waiting.elapsed() > Duration::from_secs(10) {
            return pts;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_scrubbed_picture_is_followed_by_the_exact_one_without_asking_again() {
    one_media::init().unwrap();
    let path = cpu_pattern("scrub", 10);
    let project = whole(&path);
    let preview = Preview::new(egui::Context::default(), Default::default());
    // Keyframes at frames 0, 250 and 500: frame 420 is far from the one before it.
    let t = project.rate.frame_time(420);
    preview.scrub(project, Default::default(), t);
    assert_eq!(shown(&preview, t), Some(t));
    drop(preview);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_still_picture_being_made_is_given_up_for_a_newer_one() {
    one_media::init().unwrap();
    let path = cpu_pattern("give-up", 10);
    let project = whole(&path);
    let preview = Preview::new(egui::Context::default(), Default::default());
    // Some 230 pictures from the keyframe before it, then one close to the start.
    let (far, t) = (project.rate.frame_time(480), project.rate.frame_time(30));
    preview.request(project.clone(), Default::default(), far, false);
    while preview.begun() == 0 {
        std::thread::yield_now();
    }
    preview.request(project, Default::default(), t, false);
    assert_eq!(shown(&preview, t), Some(t));
    assert_eq!(preview.given_up(), 1);
    drop(preview);
    std::fs::remove_file(path).unwrap();
}

/// Closing the window gives up the picture being made, also one of playback, and leaves the ones still waiting.
#[test]
fn quitting_gives_up_the_picture_being_made() {
    one_media::init().unwrap();
    let path = cpu_pattern("quit", 10);
    let project = whole(&path);
    let preview = Preview::new(egui::Context::default(), Default::default());
    let (begun, given_up) = (preview.shared.begun.clone(), preview.shared.given_up.clone());
    preview.request(project.clone(), Default::default(), project.rate.frame_time(480), true);
    while preview.begun() == 0 {
        std::thread::yield_now();
    }
    preview.request(project, Default::default(), 0, true);
    drop(preview);
    assert_eq!((begun.load(Relaxed), given_up.load(Relaxed)), (1, 1));
    std::fs::remove_file(path).unwrap();
}

/// The project is switched after the picture was made and before it is put up.
#[test]
fn a_picture_finished_while_the_project_is_cleared_is_not_shown() {
    let (out, stale) = (Mutex::new(Layers::new()), AtomicU64::new(0));
    let request = Request {
        project: Default::default(),
        proxies: Default::default(),
        t: 0,
        playing: false,
        scrubbing: false,
        generation: 0,
        number: 1,
    };
    let picture = || {
        let frame = Frame {
            pts: 0,
            nv12: Canvas::new((16, 16), Colour::usual(18)).compose(&[]).unwrap(),
            colour: Colour::usual(18),
            turn: 0,
            alpha: None,
        };
        vec![(Arc::new(frame), Transform::default(), 1.0)]
    };
    std::thread::scope(|scope| {
        let clearing = out.lock().unwrap();
        let worker = scope.spawn(|| show(&out, &stale, &request, picture()));
        // Long enough to get to the lock.
        std::thread::sleep(Duration::from_millis(100));
        stale.fetch_add(1, Relaxed);
        drop(clearing);
        assert!(!worker.join().unwrap());
    });
    assert!(out.lock().unwrap().is_empty());
    stale.store(0, Relaxed);
    assert!(show(&out, &stale, &request, picture()));
    assert_eq!(out.lock().unwrap().len(), 1);
}

/// A file whose drive went away: every read of the open file fails from then on, a new one works.
struct Unplugged(bool);

impl Reader for Unplugged {
    fn is_near(&self, _: Time) -> bool {
        true
    }

    fn position(&self) -> Time {
        0
    }

    fn frame_at(&mut self, _: Time) -> Result<Arc<Frame>> {
        unreachable!("the test reads by itself")
    }
}

#[test]
fn a_decoder_that_failed_is_opened_again() {
    let mut pool = vec![("other".into(), Unplugged(false)), ("a".into(), Unplugged(true))];
    let mut read = || {
        let open = |_: &Path| Ok(Unplugged(false));
        read_from(&mut pool, "a".into(), open, 0, 0, |r| {
            anyhow::ensure!(!r.0, "the drive is gone");
            Ok(())
        })
    };
    assert!(read().is_err());
    assert!(read().is_ok());
    assert_eq!(pool.len(), 2, "the decoder of the other file stays");
}

/// Plays across a cut at 60 Hz and reports how far the picture fell behind.
/// A timing measurement, so it runs only on request: cargo test --release -- --ignored --nocapture
#[test]
#[ignore = "timing; needs an NVIDIA GPU and the ffmpeg command"]
fn timing_playing_across_a_cut_keeps_up() {
    one_media::init().unwrap();
    let path = test_pattern("cut", 20);

    // Keep 0..3 s and 11..20 s: the cut jumps forward in the source, far from a keyframe.
    let mut project = Project::default();
    let info = one_media::probe(&path).unwrap();
    let id = project.add_media(path.clone(), info.duration, info.video, 0);
    project.append(id);
    project.split(3 * SECOND, None);
    project.split(11 * SECOND, None);
    let middle = project.tracks[0].clips[1].group;
    project.delete(&[middle], true);
    let project = Arc::new(project);

    let preview = Preview::new(egui::Context::default(), Default::default());
    preview.request(project.clone(), Default::default(), 0, false);
    std::thread::sleep(Duration::from_millis(500));

    // Past 3 s the cut has taken 8 s out of the file.
    let source = |n: i64, t: Time| if n < 180 { t } else { t + 8 * SECOND };
    let (worst, late) = keeping_up(&preview, &project, 0..360, source);
    println!("ONE_METRIC|cut playback late ticks|{late}");
    println!("worst {worst} frames off, {late} of 360 ticks more than one frame off");
    // Back to the start and over the same cut again.
    preview.request(project.clone(), Default::default(), 0, false);
    std::thread::sleep(Duration::from_millis(500));
    let (again, _) = keeping_up(&preview, &project, 0..240, source);
    println!("second pass: worst {again} frames off");
    assert!(again <= 3, "the picture stalled the second time");
    drop(preview);
    std::fs::remove_file(path).unwrap();
    assert!(worst <= 3, "the picture stalled");
}

/// Plays a 1080p60 clip with a blended copy over it and reports how far the picture fell behind.
/// cargo test --release -p one -- --ignored --nocapture
#[test]
#[ignore = "timing; needs an NVIDIA GPU and the ffmpeg command"]
fn timing_playing_a_blended_layer_keeps_up() {
    one_media::init().unwrap();
    let path = test_pattern("blend", 10);
    let mut project = Project::default();
    let info = one_media::probe(&path).unwrap();
    let id = project.add_media(path.clone(), info.duration, info.video, 0);
    project.append(id);
    let over = project.overlay(id, SECOND).unwrap();
    let top = project.group(over).next().unwrap().id;
    project.set_blend(top, one_core::Blend::Screen);
    let project = Arc::new(project);

    let preview = Preview::new(egui::Context::default(), Default::default());
    preview.request(project.clone(), Default::default(), SECOND, false);
    // The first picture takes longer on a busy machine; what is timed starts once there is one.
    let waiting = Instant::now();
    while preview.layers().is_empty() && waiting.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (worst, late) = keeping_up(&preview, &project, 60..420, |_, t| t);
    println!("ONE_METRIC|blend playback late ticks|{late}");
    println!("blend: worst {worst} frames off, {late} of 360 ticks more than one frame off");
    drop(preview);
    std::fs::remove_file(path).unwrap();
    assert!(late < 18, "the blended picture dropped frames");
}

/// Not every device takes f32.
#[test]
fn sound_is_converted_to_what_the_device_takes() {
    let (mut tx, mut rx) = HeapRb::<f32>::new(8).split();
    tx.push_slice(&[1.0, -1.0, 0.5]);
    let mut out = [7i16; 4];
    assert_eq!(fill(&mut rx, &mut out), 3);
    assert_eq!(out, [i16::MAX, i16::MIN, 16384, 0]);
}

#[test]
fn playing_backwards_hears_the_timeline_from_the_end() {
    one_media::init().unwrap();
    let path = std::env::temp_dir().join(format!("one-j-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut wav = one_media::Wav::create(&path, 48_000, 1).unwrap();
    let samples: Vec<f32> = (0..3 * 48_000).map(|i| (i / 48_000 + 1) as f32 * 0.2).collect();
    wav.push(&samples).unwrap();
    wav.finish().unwrap();
    let mut project = Project::default();
    let info = one_media::probe(&path).unwrap();
    let id = project.add_media(path.clone(), info.duration, None, 1);
    project.append(id);

    let (mut mixer, mut sample) = (Mixer::new(48_000), 3 * 48_000);
    let mut tail = sample - 10;
    assert_eq!(
        next_block(&mut mixer, &project, &mut tail, 1, None)
            .unwrap()
            .unwrap()
            .len(),
        20
    );
    assert_eq!(tail, sample);
    let mut heard = Vec::new();
    while let Some(block) = next_block(&mut mixer, &project, &mut sample, -2, None) {
        heard.extend(block.unwrap());
    }
    // Twice as fast: three seconds in one and a half.
    assert_eq!(heard.len(), 3 * 48_000 / 2 * 2);
    for (half, level) in [(0, 0.6), (1, 0.4), (2, 0.2)] {
        let got = heard[(half * 24_000 + 12_000) * 2];
        assert!((got - level * 0.707).abs() < 0.02, "{half}: {got}");
    }
    drop(mixer);
    std::fs::remove_file(path).unwrap();
}

/// At 29.97 fps most lengths are not whole samples: the last one started is played too, or the clock stops short of
/// the end and playback never does. Backwards the same from the start.
#[test]
fn a_length_that_is_not_whole_samples_is_played_to_its_end() {
    for rate in [48_000u32, 44_100] {
        for frames in 1..=5 {
            let mut project = Project::default();
            project.rate = one_core::Rate { num: 30_000, den: 1001 };
            let length = project.rate.frame_time(frames);
            let id = project.add_media("silent".into(), length, None, 1);
            project.append(id);
            project.tracks[1].muted = true;
            for (speed, start) in [(1, 0), (2, 0), (-1, length), (-2, length)] {
                let heard = heard_to_the_end(Arc::new(project.clone()), rate, speed, start);
                let ended = if speed > 0 { heard >= length } else { heard <= 0 };
                assert!(ended, "{frames} frames at {rate}, speed {speed}: {heard} of {length}");
            }
        }
    }
}

/// Where the clock of a player stands once a device took everything the mixer had.
fn heard_to_the_end(project: Arc<Project>, rate: u32, speed: i32, start: Time) -> Time {
    let kept = Arc::new(Mutex::new(None));
    let ring = kept.clone();
    let speaker = Speaker {
        rate,
        channels: 2,
        open: Box::new(move |rx, position, _| {
            *ring.lock().unwrap() = Some((rx, position));
            Ok(Box::new(()))
        }),
    };
    let mut player = Player::start_on(project, start, speed, None, Errors::default(), Ok(speaker));
    player.mixing.take().unwrap().join().unwrap();
    let (rx, position) = kept.lock().unwrap().take().unwrap();
    let long_ago = Instant::now() - Duration::from_secs(60);
    position
        .lock()
        .unwrap()
        .took(rx.occupied_len() as u64 / 2, Duration::ZERO, long_ago);
    player.now()
}

/// Composing on the CPU at full size is too slow for playback.
#[test]
fn a_composed_picture_is_smaller_while_playing_and_whole_when_stopped() {
    let mut project = Project::default();
    project.size = (1920, 1080);
    project.add_title(0, SECOND, Default::default());
    let project = Arc::new(project);
    let preview = Preview::new(egui::Context::default(), Default::default());
    for (playing, size) in [(true, (960, 540)), (false, (1920, 1080))] {
        preview.request(project.clone(), Default::default(), 0, playing);
        let end = Instant::now() + Duration::from_secs(5);
        let shown = || preview.layers().first().map(|l| l.0.size());
        while shown() != Some(size) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(shown(), Some(size), "playing {playing}");
    }
}

/// No file is decoded here: a title is drawn, and goes to the screen as one finished picture.
#[test]
fn a_title_reaches_the_preview_composed() {
    let mut project = Project::default();
    project.size = (320, 180);
    project.add_title(0, SECOND, Default::default());
    let preview = Preview::new(egui::Context::default(), Default::default());
    preview.request(Arc::new(project), Default::default(), 0, false);
    let end = Instant::now() + Duration::from_secs(5);
    while preview.layers().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    let layers = preview.layers();
    assert_eq!(layers.len(), 1);
    assert!(layers[0].0.alpha.is_none());
    assert!(layers[0].0.plane(0).0.iter().any(|&y| y > 200), "white letters");
}

/// A file rendered again under the same name must not be shown through the old decoder.
#[test]
fn reopening_shows_the_file_as_it_is_now() {
    one_media::init().unwrap();
    let dir = crate::tests::support::data_dir("reopen");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.mkv");
    let write = |colour: &str| {
        let next = dir.join("next.mkv");
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c={colour}:s=320x180:r=30:d=1"))
            .args(["-pix_fmt", "yuv420p"])
            .arg(&next)
            .status()
            .expect("ffmpeg command");
        assert!(status.success());
        // Written over in place: Windows does not let an open file be replaced by renaming.
        std::fs::copy(next, &file).unwrap();
    };
    write("black");
    let mut project = Project::default();
    let info = one_core::VideoInfo {
        width: 320,
        height: 180,
        rate: project.rate,
    };
    let id = project.add_media(file.clone(), SECOND, Some(info), 0);
    project.append(id);
    let project = Arc::new(project);
    let preview = Preview::new(egui::Context::default(), Default::default());
    let luma = |want: fn(u8) -> bool| {
        preview.request(project.clone(), Default::default(), 0, false);
        let end = Instant::now() + Duration::from_secs(5);
        while !preview.layers().first().is_some_and(|l| want(l.0.plane(0).0[0])) {
            assert!(Instant::now() < end, "the picture did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    luma(|y| y < 60);
    write("white");
    preview.reopen();
    luma(|y| y > 200);
    drop(preview);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A request sent before `clear` is for the project that is gone, however late the preview thread takes it up.
#[test]
fn a_request_from_before_a_clear_shows_nothing() {
    let mut project = Project::default();
    project.size = (320, 180);
    project.add_title(0, SECOND, Default::default());
    let project = Arc::new(project);
    let preview = Preview::new(egui::Context::default(), Default::default());
    for _ in 0..20 {
        preview.request(project.clone(), Default::default(), 0, false);
        preview.clear();
        std::thread::sleep(Duration::from_millis(30));
        assert!(preview.layers().is_empty(), "the picture of the project before");
    }
}

#[test]
#[ignore = "timing; needs an audio device"]
fn timing_the_audio_clock_advances_in_real_time() {
    let errors = Errors::default();
    let mut project = Project::default();
    // A muted clip gives the timeline a length without needing a file: the mixer produces silence.
    let id = project.add_media("silent".into(), 10 * SECOND, None, 1);
    project.append(id);
    project.tracks[1].muted = true;
    let long = Arc::new(project);
    let player = Player::start(long, 0, 1, None, errors.clone());
    assert_eq!(*errors.lock().unwrap(), None);
    std::thread::sleep(Duration::from_secs(1));
    let first = player.now();
    std::thread::sleep(Duration::from_secs(3));
    let advanced = (player.now() - first) as f64 / SECOND as f64;
    println!("advanced {advanced:.3} s in 3 s");
    assert!((advanced - 3.0).abs() < 0.05);
}

/// A panic while making one picture must not end the thread: it would answer no request again and the preview
/// would stay black until the app is restarted.
#[test]
fn the_preview_thread_outlives_a_panic_in_one_picture() {
    let errors = Errors::default();
    let mut worker = Worker::new(Shared::default());
    worker.showing = 2;
    let shown = worker.survive(&errors, |_| -> u8 { panic!("a broken frame") });
    assert_eq!(shown, None);
    assert_eq!(worker.showing, 0);
    assert!(worker.pool.is_empty());
    let said = errors.lock().unwrap().clone().unwrap();
    assert!(said.contains("a broken frame"), "{said}");
    assert_eq!(worker.survive(&errors, |_| 7), Some(7));
}

/// The clock is what the device took from the sound thread: when that dies it stands still, and the app
/// must pause as for a lost device.
/// A decoder of 4K holds hundreds of megabytes, and a paused window is left alone for minutes.
#[test]
fn a_decoder_that_shows_nothing_is_let_go_at_rest() {
    let path = cpu_pattern("rest", 1);
    let mut worker = Worker::new(Shared::default());
    for _ in 0..3 {
        worker.pool.push((path.clone(), Cursor::open(&path).unwrap()));
    }
    worker.showing = 1;
    let ready = (path.clone(), Cursor::open(&path).ok());
    worker.prepared.0.send(ready).unwrap();
    worker.preparing = Some((path.clone(), SECOND));
    worker.rest();
    assert_eq!((worker.pool.len(), worker.showing), (1, 1));
    assert!(worker.prepared.1.try_recv().is_err() && worker.preparing.is_none());
    drop(worker);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_dead_sound_thread_pauses_playback_like_a_lost_device() {
    let (errors, lost) = (Errors::default(), AtomicBool::new(false));
    sound_died(&errors, &lost, "the sound stopped".to_owned());
    assert!(lost.load(Relaxed));
    assert_eq!(say_of(&errors), "the sound stopped");
}

fn say_of(errors: &Errors) -> String {
    errors.lock().unwrap().clone().unwrap_or_default()
}

/// The device's clock reaches the end of the timeline, or playback never stops there.
#[test]
#[ignore = "timing; needs an audio device"]
fn timing_the_audio_clock_reaches_the_end() {
    let mut project = Project::default();
    let id = project.add_media("silent".into(), SECOND, None, 1);
    project.append(id);
    project.tracks[1].muted = true;
    let project = Arc::new(project);
    for speed in [1, -1, 2] {
        let start = if speed > 0 { 0 } else { SECOND };
        let player = Player::start(project.clone(), start, speed, None, Default::default());
        std::thread::sleep(Duration::from_secs(2));
        let at = player.now();
        println!("speed {speed}: clock at {} ms", at * 1000 / SECOND);
        assert!(if speed > 0 { at >= SECOND } else { at <= 0 }, "speed {speed}: {at}");
    }
}

/// The device keeps asking after the last sample, while that sample is still on its way to the speaker.
#[test]
fn the_clock_runs_on_to_the_end_after_the_last_samples() {
    let (start, latency) = (Instant::now(), Duration::from_millis(30));
    let at = |ms| start + Duration::from_millis(ms);
    let mut p = Position::default();
    p.took(480, latency, at(0));
    for ms in (10..200).step_by(10) {
        p.took(0, latency, at(ms));
        if ms >= 50 {
            assert!((p.seconds(48_000, at(ms)) - 0.01).abs() < 1e-9, "at {ms} ms");
        }
    }
}

fn silent_second() -> Arc<Project> {
    let mut project = Project::default();
    let id = project.add_media("silent".into(), SECOND, None, 1);
    project.append(id);
    project.tracks[1].muted = true;
    Arc::new(project)
}

/// A device that will not start leaves no mixer behind: the picture plays on the system clock.
#[test]
fn no_mixer_runs_for_a_device_that_did_not_start() {
    let errors = Errors::default();
    let refusing = Speaker {
        rate: 48_000,
        channels: 2,
        open: Box::new(|_, _, _| anyhow::bail!("the device refused")),
    };
    let player = Player::start_on(silent_second(), 0, 1, None, errors.clone(), Ok(refusing));
    assert!(player.mixing.is_none());
    assert!(say_of(&errors).contains("the device refused"));
    assert!(player.heard_start().is_some(), "timed by the system clock");
    // A device that starts gets one, which ends with the player.
    let ring = Arc::new(Mutex::new(None));
    let kept = ring.clone();
    let working = Speaker {
        rate: 48_000,
        channels: 2,
        open: Box::new(move |rx, _, _| {
            *kept.lock().unwrap() = Some(rx);
            Ok(Box::new(()))
        }),
    };
    let mut player = Player::start_on(silent_second(), 0, 1, None, Errors::default(), Ok(working));
    let mixing = player.mixing.take().expect("a mixer");
    let end = Instant::now() + Duration::from_secs(5);
    while ring.lock().unwrap().as_ref().is_none_or(|rx| rx.occupied_len() == 0) {
        assert!(Instant::now() < end && !mixing.is_finished(), "nothing was mixed");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(player);
    let end = Instant::now() + Duration::from_secs(1);
    while !mixing.is_finished() {
        assert!(Instant::now() < end, "the mixer outlived the player");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The device's callback never waits for the window: while the window holds the clock, what the device took is
/// counted and handed over next time.
#[test]
fn the_device_never_waits_for_the_clock() {
    let (start, latency) = (Instant::now(), Duration::ZERO);
    let at = |ms| start + Duration::from_millis(ms);
    let shared = Mutex::new(Position::default());
    let mut own = Position::default();
    {
        let _window = shared.lock().unwrap();
        // Would never return if it waited.
        took(&mut own, &shared, 480, latency, at(0));
        took(&mut own, &shared, 480, latency, at(10));
    }
    assert_eq!(shared.lock().unwrap().seconds(48_000, at(10)), 0.0);
    took(&mut own, &shared, 480, latency, at(20));
    assert!((shared.lock().unwrap().seconds(48_000, at(20)) - 0.02).abs() < 1e-9);
}

/// This process's private memory and handle count, and the video memory it holds, in MB.
#[cfg(windows)]
fn held() -> (u64, u64, u64) {
    let pid = std::process::id();
    let out = std::process::Command::new("pwsh")
        .args(["-NoProfile", "-Command"])
        // nvidia-smi does not tell processes apart under Windows' display driver model; Windows' counters do.
        .arg(format!(
            "$p = Get-Process -Id {pid}; \
             $v = ((Get-Counter '\\GPU Process Memory(pid_{pid}_*)\\Dedicated Usage').CounterSamples | \
                   Measure-Object CookedValue -Sum).Sum; \
             \"$($p.PrivateMemorySize64) $($p.HandleCount) $([int64]$v)\""
        ))
        .output()
        .expect("pwsh");
    let text = String::from_utf8_lossy(&out.stdout);
    // Nothing measured must not pass for nothing held.
    let held: Vec<u64> = text.split_whitespace().filter_map(|v| v.parse().ok()).collect();
    let [private, handles, video] = held[..] else {
        panic!("not measured: {text:?} {}", String::from_utf8_lossy(&out.stderr));
    };
    assert!(private > 0 && handles > 0, "not measured: {text:?}");
    (private >> 20, handles, video >> 20)
}

/// A long session in little: 4K layers come and go, with looks, and projects are switched. What the process
/// holds must level off. `cargo test --release -p one -- --ignored --nocapture long_session`.
#[test]
#[ignore = "measurement, in `dev.sh bench`: needs the ffmpeg command and an NVIDIA GPU, half a minute"]
#[cfg(windows)]
fn a_long_session_levels_off() {
    one_media::init().unwrap();
    let dir = crate::tests::support::data_dir("long-session");
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = ["red", "green", "blue"]
        .iter()
        .map(|colour| {
            let file = dir.join(format!("{colour}.mp4"));
            let status = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c={colour}:s=3840x2160:r=30:d=4"))
                .args(["-c:v", "h264_nvenc", "-pix_fmt", "yuv420p"])
                .arg(&file)
                .status()
                .expect("ffmpeg command");
            assert!(status.success());
            file
        })
        .collect();
    let info = one_core::VideoInfo {
        width: 3840,
        height: 2160,
        rate: one_core::Rate { num: 30, den: 1 },
    };
    // `layers` of the files on top of each other, the upper ones darker and blended: put together on the CPU.
    let project = |layers: usize| {
        let mut p = Project::default();
        p.size = (3840, 2160);
        for (i, file) in files.iter().take(layers).enumerate() {
            let m = p.add_media(file.clone(), 4 * SECOND, Some(info.clone()), 0);
            let group = if i == 0 { p.append(m) } else { p.overlay(m, 0) };
            let clip = p.group(group.unwrap()).next().unwrap().id;
            p.set_look(
                clip,
                one_core::Look {
                    exposure: -0.5 * i as f32,
                    ..Default::default()
                },
            );
            if i > 0 {
                p.set_blend(clip, Blend::Screen);
            }
        }
        Arc::new(p)
    };
    let preview = Preview::new(egui::Context::default(), Default::default());
    let mut samples = Vec::new();
    for round in 0..30 {
        let p = project([3, 1, 2][round % 3]);
        for t in [0, SECOND, 3 * SECOND] {
            preview.request(p.clone(), Default::default(), t, false);
            let end = Instant::now() + Duration::from_secs(10);
            while preview
                .layers()
                .first()
                .is_none_or(|l| l.0.pts > t + SECOND / 30 || l.0.pts + SECOND / 30 < t)
            {
                assert!(Instant::now() < end, "round {round}: the picture at {t} did not arrive");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if round % 5 == 4 {
            preview.clear();
            let now = held();
            println!(
                "round {:>2}: private {} MB, handles {}, video {} MB",
                round + 1,
                now.0,
                now.1,
                now.2
            );
            println!("ONE_SAMPLE|{}|{}|{}|{}", round + 1, now.0, now.1, now.2);
            samples.push(now);
        }
    }
    drop(preview);
    let after = held();
    println!("ONE_SAMPLE|closed|{}|{}|{}", after.0, after.1, after.2);
    println!(
        "after the preview is gone: private {} MB, handles {}, video {} MB",
        after.0, after.1, after.2
    );
    // From the second sample on, when every kind of layer has been seen.
    let (first, last) = (samples[1], samples[samples.len() - 1]);
    assert!(last.0 < first.0 + 300, "memory grew: {first:?} to {last:?}");
    // Every clear opens the three files again: fewer than one handle for each time.
    assert!(last.1 < first.1 + 10, "handles grew: {first:?} to {last:?}");
    assert!(last.2 <= first.2 + 200, "video memory grew: {first:?} to {last:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// As the window does it, frame by frame: playback ends by itself, and playing again starts over.
#[test]
#[ignore = "timing; needs an audio device"]
fn timing_playback_stops_at_the_end_and_plays_again_from_the_start() {
    let data = crate::tests::support::data_dir("play-to-end");
    let mut app = crate::App::new(&egui::Context::default(), data);
    app.editor.edit(|p| {
        *p = Project::default();
        let id = p.add_media("silent".into(), SECOND, None, 1);
        p.append(id);
        p.tracks[1].muted = true;
    });
    app.run(crate::Action::PlayPause);
    let waiting = Instant::now();
    while app.follow_player() && waiting.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(app.player.is_none(), "still playing");
    assert!(app.at_end(), "stopped at {}", app.playhead);
    app.run(crate::Action::PlayPause);
    assert!(app.player.is_some() && app.playhead == 0);
}
