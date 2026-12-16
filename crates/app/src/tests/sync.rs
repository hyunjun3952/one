use super::Locked;
use std::sync::{Arc, Mutex};

/// A thread that panicked with the lock held must not take the window down with it.
#[test]
fn a_lock_left_by_a_panicked_thread_can_still_be_taken() {
    let value = Arc::new(Mutex::new(1));
    let held = value.clone();
    let _ = std::thread::spawn(move || {
        let _guard = held.lock().unwrap();
        panic!("a thread died holding the lock");
    })
    .join();
    assert!(value.is_poisoned());
    *value.locked() = 2;
    assert_eq!(*value.locked(), 2);
}
