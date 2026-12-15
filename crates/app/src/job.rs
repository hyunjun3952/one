//! Work on a thread of its own that a window waits for and can give up.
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
