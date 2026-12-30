//! An installed Windows copy updates itself: a newer release is downloaded behind the window and installed on exit.
use crate::App;
use crate::job::Job;
use anyhow::{Context as _, Result, ensure};
use minisign_verify::{PublicKey, Signature};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Checks the signatures that the release workflow makes with the secret key only it has.
const KEY: &str = "RWTFHZ6vVejuNyK8Kh7AqwGyUb95llmESqXH+YzfadMtB2CWs7LpT9nC";

const LATEST: &str = "https://api.github.com/repos/hyunjun3952/one/releases/latest";

#[derive(Default)]
pub(crate) struct Update {
    /// Turned off in the menu: nothing is asked for, downloaded or installed.
    pub off: bool,
    job: Job<Found>,
    installer: Option<Found>,
}

/// An installer that was downloaded, and what its signature file says.
#[derive(Debug, PartialEq)]
struct Found {
    version: String,
    setup: PathBuf,
    signature: String,
}

impl Found {
    /// Fails unless this is the installer that was released as this version: the signature covers the version too, so
    /// that an old installer is not taken for a new one.
    fn check(&self) -> Result<()> {
        // The secret key of the tests was thrown away.
        let key = if cfg!(test) {
            "RWS+TgwfPZipskJ2y1EMmIYw8tNMFNjCbx3XE0/Ws31rFnfgyRSEOy26"
        } else {
            KEY
        };
        let signature = Signature::decode(&self.signature)?;
        PublicKey::from_base64(key)?.verify(&std::fs::read(&self.setup)?, &signature, false)?;
        ensure!(
            signature.trusted_comment() == format!("one {}", self.version),
            "다른 버전의 서명입니다"
        );
        Ok(())
    }
}

/// The installer of a newer release: where it and its signature are.
#[derive(Debug, PartialEq)]
struct Offer {
    version: String,
    url: String,
    sha256: String,
    signature: String,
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

/// The installer of a release newer than `current`.
fn newer(release: &str, current: &str) -> Result<Option<Offer>> {
    let release: Release = serde_json::from_str(release)?;
    let version = release.tag_name.trim_start_matches('v');
    if numbers(version).context("버전 형식")? <= numbers(current).context("버전 형식")? {
        return Ok(None);
    }
    let setup = release.assets.iter().find(|a| a.name.ends_with("-setup.exe"));
    let setup = setup.context("설치 파일이 없습니다")?;
    let signature = format!("{}.minisig", setup.name);
    let signature = release.assets.iter().find(|a| a.name == signature);
    let signature = signature.context("서명이 없습니다")?;
    let sha256 = setup.digest.as_deref().and_then(|d| d.strip_prefix("sha256:"));
    Ok(Some(Offer {
        version: version.to_owned(),
        url: setup.browser_download_url.clone(),
        sha256: sha256.context("체크섬이 없습니다")?.to_owned(),
        signature: signature.browser_download_url.clone(),
    }))
}

/// The installer of `release`, unless this is it or a later one.
fn fetch(release: &str, folder: &Path, cancelled: impl Fn() -> bool) -> Result<Option<Found>> {
    let Some(offer) = newer(release, env!("CARGO_PKG_VERSION"))? else {
        // The installer of the version now running is of no more use.
        let _ = std::fs::remove_dir_all(folder);
        return Ok(None);
    };
    std::fs::create_dir_all(folder)?;
    let setup = folder.join(format!("setup-{}.exe", offer.version));
    // Windows lets nobody write to a program that runs: started again too soon, this copy is being replaced now, and a
    // second installer would get in the way of the first.
    if setup.exists() {
        open_to_write(&setup)?;
    }
    let found = Found {
        version: offer.version,
        setup,
        signature: one_fetch::get_text(&offer.signature)?,
    };
    // The program may have ended without installing it.
    if found.check().is_err() {
        let (url, sha256) = (&offer.url, &offer.sha256);
        one_fetch::download(url, sha256, &found.setup, "업데이트", &mut |_, _, _| {}, &cancelled)?;
        found.check()?;
    }
    Ok(Some(found))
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
    // By its whole path: by name alone it is looked for along the PATH.
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join("System32");
    let mut command = std::process::Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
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
        // Not joined on exit: a stalled network must not keep the app open.
        std::thread::spawn(move || {
            match one_fetch::get_text(LATEST).and_then(|r| fetch(&r, &folder, || worker.cancelled())) {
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
        if let Some(found) = self.update.job.take() {
            self.message = format!("새 버전 {}: 종료하면 설치합니다", found.version);
            self.update.installer = Some(found);
        }
    }

    /// The last thing on the way out: the installer replaces the files of this program.
    pub(crate) fn install_update(&mut self) {
        // It may have lain there for days: what runs is what was downloaded.
        if let Some(found) = self.update.installer.take()
            && let Err(e) = found.check().and_then(|()| {
                let mut setup = std::process::Command::new(&found.setup);
                Ok(setup.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).spawn()?)
            })
        {
            one_media::note(format_args!("update: {e}"));
        }
    }
}

#[cfg(test)]
#[path = "tests/update.rs"]
mod tests;
