//! "Project bundle": the project and every file it reads, copied into one new folder.
use crate::App;
use crate::job::{Job, caught};
use eframe::egui;
use one_core::save;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub struct Bundling {
    total: usize,
    done: Arc<AtomicUsize>,
    /// Ends with the message to show, or the reason it failed.
    work: Job<Result<String, String>>,
}

/// Copies a file beside its place and renames it when whole, so that no half file is left under the name.
/// False when `from` cannot be read; an error when `to` cannot be written or on a cancel.
fn copy(from: &Path, to: &Path, cancelled: &impl Fn() -> bool) -> std::io::Result<bool> {
    let mut unreadable = false;
    let copied = one_core::write_aside(to, |part| {
        let mut input = std::fs::File::open(from).inspect_err(|_| unreadable = true)?;
        #[expect(clippy::disallowed_methods, reason = "the part file of write_aside")]
        let mut output = std::fs::File::create(part)?;
        let mut block = vec![0u8; 8 << 20];
        loop {
            if cancelled() {
                return Err(std::io::Error::other("cancelled"));
            }
            let n = input.read(&mut block).inspect_err(|_| unreadable = true)?;
            if n == 0 {
                break;
            }
            output.write_all(&block[..n])?;
        }
        Ok(())
    });
    if unreadable { Ok(false) } else { copied.map(|()| true) }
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

/// Copies every file. The ones that could not be read, or are of no use to a project, are returned: a project made by
/// someone else can name any private file, and a bundle is made to be given away.
/// A full disk or a cancel stops with an error.
pub fn copy_all(
    copies: &[(PathBuf, PathBuf)],
    done: &AtomicUsize,
    cancelled: &impl Fn() -> bool,
) -> std::io::Result<Vec<PathBuf>> {
    let mut missing = Vec::new();
    for (from, to) in copies {
        if !from.is_file() || !one_media::is_material(from) || !copy(from, to, cancelled)? {
            missing.push(from.clone());
        }
        done.fetch_add(1, Relaxed);
    }
    Ok(missing)
}

impl App {
    pub fn bundle_project(&mut self) {
        self.ask_file(
            |dialog| dialog.set_title("묶음을 만들 폴더").pick_folder(),
            |app, parent| app.bundle_into(&parent),
        );
    }

    /// Makes a new folder under `parent` named after the project and starts copying into it.
    pub(crate) fn bundle_into(&mut self, parent: &Path) {
        self.leave_sequences();
        let stem = stem(&self.editor.path);
        let folder = parent.join(format!("{stem} 묶음"));
        if folder.exists() {
            return self.fail(format!(
                "{} 폴더가 이미 있으니 다른 위치를 선택하세요",
                folder.display()
            ));
        }
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return self.fail(format!("폴더 생성 실패: {e}"));
        }
        let (moved, copies) = self.editor.project.bundle(&folder);
        let job = Bundling {
            total: copies.len(),
            done: Default::default(),
            work: Default::default(),
        };
        let (done, worker) = (job.done.clone(), job.work.worker());
        let quitting = self.workers.quitting.clone();
        let project_file = folder.join(format!("{stem}.one.json"));
        let thread = std::thread::spawn(move || {
            let folder = folder;
            let cancelled = || worker.cancelled() || quitting.load(Relaxed);
            let outcome = caught(|| {
                copy_all(&copies, &done, &cancelled)
                    .map_err(|e| e.to_string())
                    .and_then(|missing| {
                        save(&moved, &project_file).map_err(|e| format!("{e:#}"))?;
                        Ok(match missing.len() {
                            0 => format!("모으기 완료: {}", folder.display()),
                            n => format!(
                                "모으기 완료. 없거나 읽을 수 없는 파일 {n}개는 복사 안 됨: {}",
                                folder.display()
                            ),
                        })
                    })
            })
            .flatten();
            if outcome.is_err() {
                // The folder is new, made for this: what was half done is of no use.
                let _ = std::fs::remove_dir_all(&folder);
            }
            worker.finish(outcome);
        });
        // Waited for on exit, which the cancel flag makes quick.
        self.workers.keep(thread);
        self.bundling = Some(job);
    }

    pub(crate) fn bundle_done(&mut self) {
        let Some(outcome) = self.bundling.as_ref().and_then(|job| job.work.take()) else {
            return;
        };
        self.bundling = None;
        match outcome {
            Ok(text) => self.message = text,
            Err(e) => self.fail(format!("모으기 실패: {e}")),
        }
    }

    pub fn bundle_ui(&mut self, ctx: &egui::Context) {
        self.bundle_done();
        let Some(job) = &self.bundling else { return };
        let (done, total) = (job.done.load(Relaxed), job.total);
        let cancel = crate::chrome::progress(ctx, "프로젝트 파일 모으기", |ui| {
            ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!("{done}/{total}")));
        });
        if cancel {
            self.bundling = None;
        }
    }
}

#[cfg(test)]
#[path = "tests/bundle.rs"]
mod tests;
