//! Background work done one piece at a time: a decoder or an encoder session for every file at once runs
//! out of video memory, and NVENC out of sessions.
use crate::job::caught;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

/// Given whether the line has ended, which a long task looks at as it goes.
type Task = Box<dyn FnOnce(&AtomicBool) + Send>;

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
                    let _ = caught(|| task(&stop));
                }
            }
        });
        Self { tasks, ended, thread }
    }
}

impl Line {
    /// Runs `task` after those pushed before it.
    pub fn push(&self, task: impl FnOnce(&AtomicBool) + Send + 'static) {
        let _ = self.tasks.send(Box::new(task));
    }

    /// Ends the line: what still waits is not run, and the running task is told. The thread returns once it is done.
    pub fn end(self) -> JoinHandle<()> {
        self.ended.store(true, Relaxed);
        self.thread
    }
}

#[cfg(test)]
#[path = "tests/line.rs"]
mod tests;
