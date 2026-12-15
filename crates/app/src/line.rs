//! Background work done one piece at a time: a decoder or an encoder session for every file at once runs
//! out of video memory, and NVENC out of sessions.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

type Task = Box<dyn FnOnce() + Send>;

pub struct Line {
    tasks: Sender<Task>,
    ended: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Default for Line {
    fn default() -> Self {
        let (tasks, waiting) = channel::<Task>();
        let ended = Arc::new(AtomicBool::new(false));
        let stop = ended.clone();
        let thread = std::thread::spawn(move || {
            for task in waiting {
                if !stop.load(Relaxed) {
                    // One file that breaks its reader must not stop the files after it.
                    let _ = catch_unwind(AssertUnwindSafe(task));
                }
            }
        });
        Self { tasks, ended, thread }
    }
}

impl Line {
    /// Runs `task` after those pushed before it.
    pub fn push(&self, task: impl FnOnce() + Send + 'static) {
        let _ = self.tasks.send(Box::new(task));
    }

    /// Ends the line: what still waits is not run. The thread returns once the running task is done.
    pub fn end(self) -> JoinHandle<()> {
        self.ended.store(true, Relaxed);
        self.thread
    }
}

#[cfg(test)]
#[path = "tests/line.rs"]
mod tests;
