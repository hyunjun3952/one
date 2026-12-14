//! "Project bundle": the project and every file it reads, copied into one new folder.
use crate::App;
use eframe::egui;
use one_core::save;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub struct Bundling {
    total: usize,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    /// The message to show when it ends, or the reason it failed.
    result: Arc<Mutex<Option<Result<String, String>>>>,
}

impl Drop for Bundling {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

/// Copies a file beside its place and renames it when whole, so that no half file is left under the name.
fn copy(from: &Path, to: &Path, cancelled: &impl Fn() -> bool) -> std::io::Result<()> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = (|| {
        let mut input = std::fs::File::open(from)?;
        let mut output = std::fs::File::create(&part)?;
        let mut block = vec![0u8; 8 << 20];
        loop {
            if cancelled() {
                return Err(std::io::Error::other("cancelled"));
            }
            let n = input.read(&mut block)?;
            if n == 0 {
                break;
            }
            output.write_all(&block[..n])?;
        }
        output.sync_all()
    })();
    match result {
        Ok(()) => std::fs::rename(&part, to),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// The name of a project without what its file adds to it.
pub(crate) fn stem(project: &Path) -> String {
    project.file_name().map_or_else(
        || "project".to_owned(),
        |n| {
            n.to_string_lossy()
                .trim_end_matches(".json")
                .trim_end_matches(".one")
                .to_owned()
        },
    )
}

/// Copies every file. The ones that could not be read are returned; a full disk or a cancel stops with an error.
pub fn copy_all(
    copies: &[(PathBuf, PathBuf)],
    done: &AtomicUsize,
    cancelled: &impl Fn() -> bool,
) -> std::io::Result<Vec<PathBuf>> {
    let mut missing = Vec::new();
    for (from, to) in copies {
        if !from.is_file() {
            missing.push(from.clone());
        } else {
            copy(from, to, cancelled)?;
        }
        done.fetch_add(1, Relaxed);
    }
    Ok(missing)
}

impl App {
    pub fn bundle_project(&mut self) {
        let Some(parent) = rfd::FileDialog::new().set_title("묶음을 만들 폴더").pick_folder() else {
            return;
        };
        self.bundle_into(&parent);
    }

    /// Makes a new folder under `parent` named after the project and starts copying into it.
    pub(crate) fn bundle_into(&mut self, parent: &Path) {
        self.leave_sequences();
        let stem = stem(&self.editor.path);
        let folder = parent.join(format!("{stem} 묶음"));
        if folder.exists() {
            return self.fail(format!(
                "{} 폴더가 이미 있습니다. 지우거나 다른 곳을 고르세요",
                folder.display()
            ));
        }
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return self.fail(format!("폴더를 만들지 못했습니다: {e}"));
        }
        let (moved, copies) = self.editor.project.bundle(&folder);
        let job = Bundling {
            total: copies.len(),
            done: Default::default(),
            cancel: Default::default(),
            result: Default::default(),
        };
        let (done, cancel, result) = (job.done.clone(), job.cancel.clone(), job.result.clone());
        let quitting = self.quitting.clone();
        let project_file = folder.join(format!("{stem}.one.json"));
        let thread = std::thread::spawn(move || {
            let folder = folder;
            let cancelled = || cancel.load(Relaxed) || quitting.load(Relaxed);
            let outcome = copy_all(&copies, &done, &cancelled)
                .map_err(|e| e.to_string())
                .and_then(|missing| {
                    save(&moved, &project_file).map_err(|e| format!("{e:#}"))?;
                    Ok(match missing.len() {
                        0 => format!("묶었습니다: {}", folder.display()),
                        n => format!(
                            "묶었습니다. 파일 {n}개는 없어서 복사하지 못했습니다: {}",
                            folder.display()
                        ),
                    })
                });
            if outcome.is_err() {
                // The folder is new, made for this: what was half done is of no use.
                let _ = std::fs::remove_dir_all(&folder);
            }
            *result.lock().unwrap() = Some(outcome);
        });
        // Waited for on exit, which the cancel flag makes quick.
        self.decoding.push(thread);
        self.bundling = Some(job);
    }

    pub fn bundle_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.bundling else { return };
        let finished = job.result.lock().unwrap().take();
        if let Some(outcome) = finished {
            self.bundling = None;
            match outcome {
                Ok(text) => self.message = text,
                Err(e) => self.fail(format!("묶지 못했습니다: {e}")),
            }
            return;
        }
        let (done, total) = (job.done.load(Relaxed), job.total);
        let mut cancel = false;
        crate::chrome::dialog(ctx, "프로젝트 묶기").show(ctx, |ui| {
            ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!("{done}/{total}")));
            cancel = crate::chrome::footer(ui, |ui| ui.button("취소").clicked());
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        if cancel {
            self.bundling = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_copied_and_a_missing_one_is_reported() {
        let dir = std::env::temp_dir().join(format!("one-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("a.bin"), b"hello").unwrap();
        let copies = vec![
            (dir.join("a.bin"), dir.join("out/a.bin")),
            (dir.join("gone.bin"), dir.join("out/gone.bin")),
        ];
        let done = AtomicUsize::new(0);
        let missing = copy_all(&copies, &done, &|| false).unwrap();
        assert_eq!(missing, [dir.join("gone.bin")]);
        assert_eq!(std::fs::read(dir.join("out/a.bin")).unwrap(), b"hello");
        assert_eq!(done.load(Relaxed), 2);
        // A cancel leaves no half file behind.
        assert!(copy_all(&copies[..1], &done, &|| true).is_err());
        assert!(!dir.join("out/a.bin.part").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bundle_holds_the_project_and_its_files_and_says_when_one_is_gone() {
        let data = std::env::temp_dir().join(format!("one-bundled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("out")).unwrap();
        std::fs::write(data.join("a.mp4"), b"picture").unwrap();
        let mut app = App::new(&egui::Context::default(), data.clone());
        app.editor.edit(|p| {
            p.add_media(data.join("a.mp4"), one_core::SECOND, None, 1);
            p.add_media(data.join("gone.mp4"), one_core::SECOND, None, 1);
        });
        app.bundle_into(&data.join("out"));
        for thread in app.decoding.drain(..) {
            thread.join().unwrap();
        }
        let ctx = egui::Context::default();
        app.bundle_ui(&ctx);
        assert!(app.bundling.is_none());
        assert!(app.message.contains("파일 1개"), "{}", app.message);
        let folder = data.join("out").join(format!("{} 묶음", stem(&app.editor.path)));
        assert_eq!(std::fs::read(folder.join("a.mp4")).unwrap(), b"picture");
        assert!(folder.join(format!("{}.one.json", stem(&app.editor.path))).is_file());
        // The folder is there now: nothing is written over.
        app.bundle_into(&data.join("out"));
        assert!(app.bundling.is_none());
        assert!(crate::probe::failure(&app).contains("이미 있습니다"));
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn the_bundle_window_shows_progress_cancels_and_reports_a_failure() {
        let data = std::env::temp_dir().join(format!("one-bundle-window-{}", std::process::id()));
        let mut app = App::new(&egui::Context::default(), data);
        let running = || Bundling {
            total: 3,
            done: Arc::new(AtomicUsize::new(1)),
            cancel: Default::default(),
            result: Default::default(),
        };
        let job = running();
        let cancel = job.cancel.clone();
        app.bundling = Some(job);
        let mut probe = crate::probe::Probe::default();
        assert!(probe.shows("1/3", |ui| app.bundle_ui(ui.ctx())));
        probe.click("취소", |ui| app.bundle_ui(ui.ctx()));
        assert!(app.bundling.is_none() && cancel.load(Relaxed));
        let job = running();
        *job.result.lock().unwrap() = Some(Err("디스크가 가득 찼습니다".to_owned()));
        app.bundling = Some(job);
        probe.words(|ui| app.bundle_ui(ui.ctx()));
        assert!(crate::probe::failure(&app).contains("가득"));
    }
}
