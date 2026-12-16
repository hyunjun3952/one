//! Locks shared with worker threads.
use std::sync::{Mutex, MutexGuard};

/// The lock of a mutex that a panicked thread left behind.
///
/// The data is a message, a position or a result, so it is still fine to read; a dead worker
/// must not turn into a panic of the window.
pub(crate) trait Locked<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> Locked<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
#[path = "tests/sync.rs"]
mod tests;
