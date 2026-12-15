//! Work on a thread of its own that a window waits for and can give up.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// The app's side of it. Dropping it tells the thread to stop.
pub(crate) struct Job<T>(Worker<T>);

/// The thread's side of it.
pub(crate) struct Worker<T> {
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<T>>>,
}

impl<T> Clone for Worker<T> {
    fn clone(&self) -> Self {
        Self {
            cancel: self.cancel.clone(),
            result: self.result.clone(),
        }
    }
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self(Worker {
            cancel: Default::default(),
            result: Default::default(),
        })
    }
}

impl<T> Job<T> {
    pub fn worker(&self) -> Worker<T> {
        self.0.clone()
    }

    /// What the thread came to, once.
    pub fn take(&self) -> Option<T> {
        self.0.result.lock().unwrap().take()
    }
}

impl<T> Worker<T> {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }

    pub fn finish(&self, outcome: T) {
        *self.result.lock().unwrap() = Some(outcome);
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.0.cancel.store(true, Relaxed);
    }
}
