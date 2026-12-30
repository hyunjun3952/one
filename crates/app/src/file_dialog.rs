//! File dialogs on a thread of their own: the window behind one goes on saving, exporting and playing.
use crate::App;
use crate::job::{Job, caught};

pub(crate) type Then = Box<dyn FnOnce(&mut App) + Send>;

/// The dialog on screen: what to do once a file is chosen, None when it was dismissed.
pub(crate) type Asking = Job<Result<Option<Then>, String>>;

impl App {
    /// Shows a dialog and calls `then` with what was chosen, some frames later: the project may have changed
    /// meanwhile. One at a time: a second one is not opened.
    pub(crate) fn ask_file<T: Send + 'static>(
        &mut self,
        show: impl FnOnce(rfd::FileDialog) -> Option<T> + Send + 'static,
        then: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        if self.asking.is_some() {
            return;
        }
        let job = Asking::default();
        let (worker, dialog, ctx) = (job.worker(), self.file_dialog.clone(), self.ctx.clone());
        // Not joined on exit: only the user ends it.
        std::thread::spawn(move || {
            let chosen = caught(|| show(dialog));
            worker.finish(chosen.map(|c| c.map(|chosen| Box::new(move |app: &mut App| then(app, chosen)) as Then)));
            ctx.request_repaint();
        });
        self.asking = Some(job);
    }

    /// Goes on with what the dialog was for, once it has closed.
    pub(crate) fn file_chosen(&mut self) {
        let Some(answer) = self.asking.as_ref().and_then(Job::take) else {
            return;
        };
        self.asking = None;
        match answer {
            Ok(Some(then)) => then(self),
            Ok(None) => {}
            Err(e) => self.fail(format!("파일 창 열기 실패: {e}")),
        }
    }
}

#[cfg(test)]
#[path = "tests/file_dialog.rs"]
mod tests;
