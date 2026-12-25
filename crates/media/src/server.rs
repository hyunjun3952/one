//! A thread of its own for a decoder.
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

/// A thread that serves what is sent to it, and is waited for when dropped: a decoder still being torn down
/// when the process exits crashes it.
pub struct Server<T> {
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
