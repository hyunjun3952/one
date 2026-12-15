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
        move || ran.lock().unwrap().push(n)
    };
    let second = note(2);
    line.push(note(1));
    line.push(move || {
        started.send(()).unwrap();
        wait.recv().unwrap();
        second();
    });
    line.push(note(3));
    has_started.recv().unwrap();
    let thread = line.end();
    go.send(()).unwrap();
    thread.join().unwrap();
    assert_eq!(*ran.lock().unwrap(), [1, 2]);
}
