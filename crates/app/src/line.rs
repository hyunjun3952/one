//! Background work done one piece at a time: a decoder or an encoder session for every file at once runs
//! out of video memory, and NVENC out of sessions.
use crate::job::caught;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

/// Given whether the line has ended, which a long task looks at as it goes.
type Task = Box<dyn FnOnce(&AtomicBool) + Send>;

pub struct Line {
    tasks: Sender<Task>,
    ended: Arc<AtomicBool>,
    /// How many tasks wait or run.
    left: Arc<AtomicUsize>,
    thread: JoinHandle<()>,
}

impl Default for Line {
    fn default() -> Self {
        let (tasks, waiting) = channel::<Task>();
        let ended = Arc::new(AtomicBool::new(false));
        let left = Arc::new(AtomicUsize::new(0));
        let (stop, done) = (ended.clone(), left.clone());
        let thread = std::thread::spawn(move || {
            for task in waiting {
                if !stop.load(Relaxed) {
                    // One file that breaks its reader must not stop the files after it.
                    let _ = caught(|| task(&stop));
                }
                done.fetch_sub(1, Relaxed);
            }
        });
        Self {
            tasks,
            ended,
            left,
            thread,
        }
    }
}

impl Line {
    /// Runs `task` after those pushed before it.
    pub fn push(&self, task: impl FnOnce(&AtomicBool) + Send + 'static) {
        self.left.fetch_add(1, Relaxed);
        let _ = self.tasks.send(Box::new(task));
    }

    /// `push` for a task that holds off while `other` has any left, those pushed to it later too.
    pub fn push_after(&self, other: &Line, task: impl FnOnce(&AtomicBool) + Send + 'static) {
        let left = other.left.clone();
        self.push(move |ended| {
            while left.load(Relaxed) > 0 && !ended.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
            }
            task(ended);
        });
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
