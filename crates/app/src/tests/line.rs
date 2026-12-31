use super::*;
use std::sync::Mutex;
use std::sync::mpsc::channel;

#[test]
fn tasks_run_in_turn_and_those_waiting_at_the_end_are_dropped() {
    let line = Line::default();
    let ran = Arc::new(Mutex::new(Vec::new()));
    let (started, has_started) = channel();
    let (go, wait) = channel::<()>();
    let note = |n| {
        let ran = ran.clone();
        move |_: &AtomicBool| ran.lock().unwrap().push(n)
    };
    let second = note(2);
    line.push(note(1));
    line.push(move |ended| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        second(ended);
    });
    line.push(note(3));
    has_started.recv().unwrap();
    let thread = line.end();
    go.send(()).unwrap();
    thread.join().unwrap();
    assert_eq!(*ran.lock().unwrap(), [1, 2]);
}

/// Another project is opened: the proxy being made for the last one stops, or it runs beside the new line's.
#[test]
fn the_running_task_is_told_that_the_line_ended() {
    let line = Line::default();
    let (tell, told) = channel();
    let (started, has_started) = channel();
    line.push(move |ended| {
        started.send(()).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !ended.load(Relaxed) && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        tell.send(ended.load(Relaxed)).unwrap();
    });
    has_started.recv().unwrap();
    line.end().join().unwrap();
    assert!(told.recv().unwrap());
}

#[test]
fn a_task_holds_off_until_another_line_is_through() {
    let (pictures, proxying) = (Line::default(), Line::default());
    let ran = Arc::new(Mutex::new(Vec::new()));
    let (go, wait) = channel::<()>();
    let (tell, told) = channel();
    let note = |n| {
        let ran = ran.clone();
        move |_: &AtomicBool| ran.lock().unwrap().push(n)
    };
    pictures.push(move |_| wait.recv().unwrap());
    proxying.push_after(&pictures, note(3));
    proxying.push(move |_| tell.send(()).unwrap());
    // Pushed later, and still first. One that panics is through too.
    pictures.push(note(1));
    pictures.push(|_| panic!("a file that breaks its reader"));
    pictures.push(note(2));
    go.send(()).unwrap();
    told.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(*ran.lock().unwrap(), [1, 2, 3]);
}
