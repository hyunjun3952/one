//! Work on a thread of its own that a window waits for and can give up.
use crate::sync::Locked;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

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
        self.0.cancel.store(true, Relaxed);
    }
}

impl<T> Worker<Result<T, String>> {
    /// Does the work and gives what it came to. A panic is a result too: the window waits for one, and
    /// without it the progress stays on the screen for good.
    pub fn run(&self, work: impl FnOnce() -> Result<T, String>) {
        let outcome = caught(work).and_then(|outcome| outcome);
        self.finish(outcome);
    }
}

/// The result of `work`, or what a panic in it said.
pub(crate) fn caught<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|payload| {
        let said = match payload.downcast_ref::<&str>() {
            Some(text) => (*text).to_owned(),
            None => payload.downcast_ref::<String>().cloned().unwrap_or_default(),
        };
        format!("프로그램 안의 오류로 작업이 멈췄습니다 ({said})")
    })
}

/// A thread that serves what is sent to it, and is waited for when dropped: a decoder still being torn down
/// when the process exits crashes it.
pub(crate) struct Server<T> {
    /// None once the thread was told to end.
    requests: Option<Sender<T>>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> Server<T> {
    /// `serve` runs until the channel it is given ends.
    pub fn new(serve: impl FnOnce(Receiver<T>) + Send + 'static) -> Self {
        let (requests, inbox) = channel();
        Self {
            requests: Some(requests),
            thread: Some(std::thread::spawn(move || serve(inbox))),
        }
    }

    pub fn send(&self, request: T) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(request);
        }
    }
}

impl<T> Drop for Server<T> {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "tests/job.rs"]
mod tests;
