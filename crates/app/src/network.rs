//! Files on other computers. Windows signs in to a server as soon as a file on it is asked about, which tells a
//! stranger's server who the user is. So what someone else may have written is asked about first when it names one.
use crate::{App, chrome, file_dialog::Then};
use eframe::egui;
use one_core::{Generated, Project};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Network {
    /// The servers that were agreed to or that the user took files from.
    known: Vec<String>,
    /// There is a file that could not be read: it is not written over.
    unread: bool,
    /// The servers that are asked about, and what waits for the answer.
    pub question: Option<(Vec<String>, Then)>,
}

const FILE: &str = "servers.json";

impl Network {
    pub fn load(data: &Path) -> Self {
        let file = std::fs::read(data.join(FILE));
        Self {
            unread: file.as_ref().is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound),
            known: file
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default(),
            question: None,
        }
    }

    /// The servers of `files` not met before. The one that the project at `project` lies on has been.
    pub fn strange(&self, files: &[PathBuf], project: &Path) -> Vec<String> {
        let home = server(project);
        let mut found: Vec<String> = files.iter().filter_map(|f| server(f)).collect();
        found.retain(|s| Some(s) != home.as_ref() && !self.known.contains(s));
        found.sort();
        found.dedup();
        found
    }

    fn remember(&mut self, servers: Vec<String>, data: &Path) -> std::io::Result<()> {
        if servers.is_empty() {
            return Ok(());
        }
        self.known.extend(servers);
        if self.unread {
            return Err(crate::keys::unread());
        }
        let text = serde_json::to_string_pretty(&self.known).map_err(std::io::Error::other)?;
        one_core::write_whole(&data.join(FILE), text)
    }
}

/// Every path in the project. Also the names of what is made here, which are no files unless someone wrote one there.
pub(crate) fn paths(project: &Project) -> Vec<PathBuf> {
    fn made(p: &Project, paths: &mut Vec<PathBuf>) {
        for m in &p.media {
            paths.push(m.path.clone());
            if let Some(Generated::Sequence(inner)) = &m.generated {
                made(inner, paths);
            }
        }
    }
    let mut paths = project.files_read();
    made(project, &mut paths);
    paths
}

/// The server a path is on, or all of a path to a device, which can lead to a server too. None for a plain file.
fn server(path: &Path) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let path = path.to_string_lossy().to_lowercase();
    // Windows takes these as they are, without following `..`. Spelled with other slashes they are devices below.
    let host = if let Some(rest) = path.strip_prefix(r"\\?\unc\") {
        rest
    } else if let Some(rest) = path.strip_prefix(r"\\?\")
        && let [b'a'..=b'z', b':', b'\\', ..] = rest.as_bytes()
    {
        return None;
    } else if path.starts_with(r"\??\") {
        ""
    } else {
        path.strip_prefix(['\\', '/'])?.strip_prefix(['\\', '/'])?
    };
    match host.split(['\\', '/']).next() {
        Some("" | "." | "?") | None => Some(path),
        Some(host) => Some(host.to_owned()),
    }
}

impl App {
    /// Does `then`, which reads `files`, once the user agrees to the servers they are on that were not met before.
    pub(crate) fn reach(&mut self, files: &[PathBuf], project: &Path, then: impl FnOnce(&mut App) + Send + 'static) {
        self.remember_servers();
        let strange = self.network.strange(files, project);
        if strange.is_empty() {
            then(self);
        } else {
            // One asked about before gives way to what was chosen last.
            self.network.question = Some((strange, Box::new(then)));
        }
    }

    /// Everything in the open project was agreed to or put there by the user: it is not asked about next time.
    pub(crate) fn remember_servers(&mut self) {
        let servers = self.network.strange(&paths(&self.editor.root()), &self.editor.path);
        self.know(servers);
    }

    fn know(&mut self, servers: Vec<String>) {
        if let Err(e) = self.network.remember(servers, &self.data) {
            one_media::note(format_args!("servers: {e}"));
        }
    }

    pub(crate) fn network_ui(&mut self, ctx: &egui::Context) {
        let Some((servers, _)) = &self.network.question else {
            return;
        };
        let (mut open, mut stay) = (false, false);
        chrome::dialog(ctx, "네트워크 파일을 열까요?").show(ctx, |ui| {
            ui.label(
                "다른 컴퓨터에 있는 파일을 사용합니다. 열면 Windows가 그 컴퓨터에 로그인 정보를 보낼 수 있습니다.",
            );
            chrome::dialog_body(ui, |ui| {
                for server in servers {
                    // Someone else wrote it: in quotes and on a line of its own, it does not read as the app's words.
                    let written = server.escape_debug().to_string().replace(r"\\", r"\");
                    ui.label(format!("'{written}'"));
                }
            });
            chrome::footer(ui, |ui| {
                stay = ui.add(chrome::primary("취소")).clicked();
                open = ui.button("열기").clicked();
            });
        });
        if stay {
            self.network.question = None;
        }
        if open && let Some((servers, then)) = self.network.question.take() {
            self.know(servers);
            then(self);
        }
    }
}

#[cfg(test)]
#[path = "tests/network.rs"]
mod tests;
