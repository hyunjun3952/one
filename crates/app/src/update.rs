//! An installed Windows copy updates itself: a newer release is downloaded behind the window and installed on exit.
use crate::App;
use crate::job::Job;
use anyhow::{Context as _, Result};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

const LATEST: &str = "https://api.github.com/repos/hyunjun3952/one/releases/latest";

#[derive(Default)]
pub(crate) struct Update {
    /// Turned off in the menu: nothing is asked for, downloaded or installed.
    pub off: bool,
    job: Job<(String, PathBuf)>,
    installer: Option<PathBuf>,
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// `head.yearweek.build`, so that versions compare as numbers.
fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|n| n.parse().ok()).collect()
}

/// The version, address and SHA-256 of the installer of a release newer than `current`.
fn newer(release: &str, current: &str) -> Result<Option<(String, String, String)>> {
    let release: Release = serde_json::from_str(release)?;
    let version = release.tag_name.trim_start_matches('v');
    if numbers(version).context("버전 형식")? <= numbers(current).context("버전 형식")? {
        return Ok(None);
    }
    let setup = release.assets.into_iter().find(|a| a.name.ends_with("-setup.exe"));
    let setup = setup.context("설치 파일이 없습니다")?;
    let sha256 = setup.digest.as_deref().and_then(|d| d.strip_prefix("sha256:"));
    let sha256 = sha256.context("체크섬이 없습니다")?.to_owned();
    Ok(Some((version.to_owned(), setup.browser_download_url, sha256)))
}

/// The version and installer of `release`, unless this is it or a later one.
fn fetch(release: &str, folder: &Path, cancelled: impl Fn() -> bool) -> Result<Option<(String, PathBuf)>> {
    let Some((version, url, sha256)) = newer(release, env!("CARGO_PKG_VERSION"))? else {
        // The installer of the version now running is of no more use.
        let _ = std::fs::remove_dir_all(folder);
        return Ok(None);
    };
    std::fs::create_dir_all(folder)?;
    let setup = folder.join(format!("setup-{version}.exe"));
    // It has this name only once it is whole. The program may have ended without installing it.
    if !setup.is_file() {
        one_media::download(&url, &sha256, &setup, "업데이트", &mut |_, _, _| {}, &cancelled)?;
    }
    // Windows lets nobody write to a program that runs: started again too soon, this copy is being replaced now, and a
    // second installer would get in the way of the first.
    open_to_write(&setup)?;
    Ok(Some((version, setup)))
}

/// Only the installed copy: the installer's uninstaller lies beside it. A zip or a build stays as it is.
pub(crate) fn installed() -> bool {
    cfg!(windows) && std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").is_file())
}

/// Set for the copy that `reopen` starts: it opens whatever the installer does, so that this cannot go round for ever.
const REOPENED: &str = "ONE_REOPENED";

/// Started while the installer replaces this program, which would be closed without a word: it opens again, with the
/// same files, once the installer is done. True when this copy is to end.
pub(crate) fn reopens_later(data: &Path) -> bool {
    if !installed() || std::env::var_os(REOPENED).is_some() {
        return false;
    }
    let (Some(setup), Ok(exe)) = (installing(&data.join("update")), std::env::current_exe()) else {
        return false;
    };
    let files: Vec<_> = std::env::args_os().skip(1).collect();
    reopen(&setup, &exe, &files).is_ok()
}

/// Fails for a program that runs. Not opened to append, which Windows allows even then.
fn open_to_write(program: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::options().write(true).open(program)
}

/// The installer that runs now, of those downloaded to `folder`.
fn installing(folder: &Path) -> Option<PathBuf> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let found = std::fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path());
    found
        .filter(|path| path.extension().is_some_and(|e| e == "exe"))
        .find(|path| open_to_write(path).is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION)))
}

/// Leaves a hidden PowerShell behind, since this program must not run meanwhile. An installer that hangs is waited
/// for no longer than two minutes.
fn reopen(setup: &Path, exe: &Path, files: &[OsString]) -> std::io::Result<()> {
    const WAIT: &str = "Get-Process $env:ONE_SETUP -ErrorAction Ignore | Wait-Process -Timeout 120 -ErrorAction Ignore; \
                        $files = $env:ONE_FILES -split '\\|' -ne ''; & $env:ONE_EXE $files";
    let mut command = std::process::Command::new("powershell.exe");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", WAIT])
        .env("ONE_SETUP", setup.file_stem().unwrap_or_default())
        .env("ONE_EXE", exe)
        // No name of a file has this character.
        .env("ONE_FILES", files.join(OsStr::new("|")))
        .env(REOPENED, "1")
        .spawn()?;
    Ok(())
}

impl App {
    pub(crate) fn check_update(&self) {
        if self.update.off || !installed() {
            return;
        }
        let (worker, ctx, folder) = (self.update.job.worker(), self.ctx.clone(), self.data.join("update"));
        std::thread::spawn(move || {
            match one_media::get_text(LATEST).and_then(|r| fetch(&r, &folder, || worker.cancelled())) {
                Ok(Some(found)) => {
                    worker.finish(found);
                    ctx.request_repaint();
                }
                Ok(None) => {}
                // Offline is usual and says nothing to the person: the next start asks again.
                Err(e) => one_media::note(format_args!("update: {e:#}")),
            }
        });
    }

    /// Off also gives up the download under way and what was found; on looks for a release again.
    pub(crate) fn switch_updates(&mut self, on: bool) {
        self.update = Update {
            off: !on,
            ..Default::default()
        };
        self.check_update();
    }

    pub(crate) fn update_found(&mut self) {
        if let Some((version, setup)) = self.update.job.take() {
            self.message = format!("새 버전 {version}: 종료하면 설치합니다");
            self.update.installer = Some(setup);
        }
    }

    /// The last thing on the way out: the installer replaces the files of this program.
    pub(crate) fn install_update(&mut self) {
        if let Some(setup) = self.update.installer.take()
            && let Err(e) = std::process::Command::new(setup)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
                .spawn()
        {
            one_media::note(format_args!("update: {e}"));
        }
    }
}

#[cfg(test)]
#[path = "tests/update.rs"]
mod tests;
