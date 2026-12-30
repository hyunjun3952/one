//! Work on a thread of its own that a window waits for and can give up. Closing the app gives it up too, by dropping
//! the job. Work that waits its turn goes to a `Line`; a thread that answers requests is a `Server`.
use crate::sync::Locked;
use std::panic::{AssertUnwindSafe, catch_unwind};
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
        self.0.result.locked().take()
    }

    /// Tells the thread to stop. What it comes to can still be taken.
    pub fn cancel(&self) {
        self.0.cancel.store(true, Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.0.cancelled()
    }
}

impl<T> Worker<T> {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }

    pub fn finish(&self, outcome: T) {
        *self.result.locked() = Some(outcome);
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl<T> Worker<Result<T, String>> {
    /// Does the work and gives what it came to. A panic is a result too: the window waits for one, and
    /// without it the progress stays on the screen for good.
    pub fn run(&self, work: impl FnOnce() -> Result<T, String>) {
        let outcome = caught(work).flatten();
        self.finish(outcome);
    }
}

/// The result of `work`, or what a panic in it said.
pub(crate) fn caught<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work))
        .map_err(|payload| format!("작업 실패: 내부 오류, {}", crate::crash::payload_text(&payload)))
}

#[cfg(test)]
#[path = "tests/job.rs"]
mod tests;
