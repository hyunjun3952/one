//! Programs run for the editor: none is left running, whatever ended the wait for it.
use std::process::{Child, Command, ExitStatus};
use std::time::Duration;

/// Stops the program and waits for it when dropped. Both do nothing once it has ended by itself.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs `command` to its end, asking `go_on` ten times a second: None once that says no, with the program stopped.
pub(crate) fn run(command: &mut Command, mut go_on: impl FnMut() -> bool) -> std::io::Result<Option<ExitStatus>> {
    let mut child = Running(command.spawn()?);
    loop {
        let ended = child.0.try_wait()?;
        // Asked after the end as well: it may look at what the program wrote last.
        if !go_on() || ended.is_some() {
            return Ok(ended);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
#[path = "tests/child.rs"]
mod tests;
