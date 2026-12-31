//! Everything that asks the network: updates, and the programs and models the user would have to fetch otherwise.
//! No `unsafe` and no FFmpeg, so that what a server sends is read apart from both.
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "files in a scratch folder"))]
#![forbid(unsafe_code)]

use anyhow::{Context as _, Result, bail, ensure};
use one_core::whisper::PROGRAM;
use one_core::{child, part_path};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError};
use std::time::Duration;

/// whisper.cpp for Windows with CUDA 12 (its zip carries the CUDA runtime DLLs). The v1.9.x tags carry no
/// binaries; build tag b5907 does.
pub const PROGRAM_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip";
pub const PROGRAM_SHA256: &str = "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039";
#[cfg(windows)]
pub const CPU_PROGRAM_URL: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";
#[cfg(windows)]
pub const CPU_PROGRAM_SHA256: &str = "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b";
/// Linux has no CUDA build to fetch: only the processor's.
#[cfg(not(windows))]
pub const CPU_PROGRAM_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-ubuntu-x64.tar.gz";
#[cfg(not(windows))]
pub const CPU_PROGRAM_SHA256: &str = "a6199027fe5b4239c84171d2bca4c0ff44ec86a515494d5a39b237b212d429bd";
/// Multilingual, about 570 MB; good Korean at a size the GPU takes easily.
pub const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin";
pub const MODEL_SHA256: &str = "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2";
/// MODNet, Apache 2.0, as converted to ONNX for transformers.js: 26 MB.
pub const MATTE_MODEL_URL: &str =
    "https://huggingface.co/Xenova/modnet/resolve/fa2fa546052fba4c08921230a26cc69a333fca12/onnx/model.onnx";
pub const MATTE_MODEL_SHA256: &str = "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9";

/// No download is longer, the largest being the model: a server that never ends would fill the disk before the
/// checksum is looked at.
const LONGEST: u64 = if cfg!(test) { 1 << 20 } else { 2 << 30 };

/// Progress: what is being fetched, bytes so far, bytes in all when the server says.
pub type Progress<'a> = dyn FnMut(&str, u64, Option<u64>) + 'a;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The downloads writing their part now, by target: one at a time for each.
static WRITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Held by the one installation of the recognition program that runs.
static RUNNING: Mutex<()> = Mutex::new(());

/// What `get` gives once it gives something: another download has to end first, and that one may be waiting for a
/// silent server. An error as soon as `cancelled`.
fn wait_for<T>(cancelled: &impl Fn() -> bool, mut get: impl FnMut() -> Option<T>) -> Result<T> {
    loop {
        ensure!(!cancelled(), "취소됨");
        if let Some(got) = get() {
            return Ok(got);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Holds the part of `dest` for one download until dropped.
struct Writing(PathBuf);

impl Writing {
    /// Waits while another download writes the part of `dest`.
    fn start(dest: &Path, cancelled: &impl Fn() -> bool) -> Result<Self> {
        wait_for(cancelled, || {
            let mut writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
            if writing.iter().any(|d| d == dest) {
                return None;
            }
            writing.push(dest.to_owned());
            Some(Self(dest.to_owned()))
        })
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        let mut writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        writing.retain(|d| *d != self.0);
    }
}

/// What a small page holds.
pub fn get_text(url: &str) -> Result<String> {
    let request = ureq::get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    let response = request
        .call()
        .with_context(|| format!("{url} 에 연결하지 못했습니다"))?;
    Ok(response.into_body().read_to_string()?)
}

/// Downloads `url` to `dest` through `dest.part`, which is renamed when complete and its SHA-256 is `sha256`.
/// A part left by a download that broke off or was cancelled is gone on from.
pub fn download(
    url: &str,
    sha256: &str,
    dest: &Path,
    label: &str,
    progress: &mut Progress,
    cancelled: &impl Fn() -> bool,
) -> Result<()> {
    let part = part_path(dest);
    let (lock, have, response) = loop {
        let have = std::fs::metadata(&part).map_or(0, |m| m.len());
        // A silent server must not hang the download for ever; the whole body may take as long as it takes.
        let stall = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
        let mut request = ureq::get(url)
            .config()
            .timeout_connect(Some(stall))
            .timeout_recv_response(Some(stall))
            .timeout_per_read(Some(stall))
            .build();
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let response = match request.call() {
            // The part is as long as the file or longer: there is nothing to go on from.
            Err(ureq::Error::StatusCode(416)) => None,
            r => Some(r.with_context(|| format!("{url} 에 연결하지 못했습니다"))?),
        };
        // A cancelled try can still be waiting for its server when the next one starts: whichever writes the
        // part holds it, and one cancelled meanwhile leaves it as it is.
        let lock = Writing::start(dest, cancelled)?;
        if std::fs::metadata(&part).map_or(0, |m| m.len()) != have {
            continue; // Another try wrote meanwhile: ask again from where it got to.
        }
        match response {
            Some(response) => break (lock, have, response),
            None => std::fs::remove_file(&part)?,
        }
    };
    let _writing = lock;
    // Any other answer is the whole file.
    let mut done = if response.status() == 206 { have } else { 0 };
    let total = response.body().content_length().map(|n| n + done);
    let mut body = response.into_body().into_reader();
    let mut file = std::fs::File::options()
        .create(true)
        .write(true)
        .read(true)
        .truncate(false)
        .open(&part)?;
    file.set_len(done)?;
    let mut buf = vec![0u8; 1 << 16];
    let mut hash = Sha256::new();
    // Leaves the position at the end, where the rest goes.
    loop {
        ensure!(!cancelled(), "취소됨");
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    loop {
        ensure!(!cancelled(), "취소됨");
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if done + n as u64 > LONGEST {
            // Not gone on from: it would be too long again.
            drop(file);
            std::fs::remove_file(&part)?;
            bail!("받는 파일이 너무 큽니다");
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        progress(label, done, total);
    }
    ensure!(total.is_none_or(|t| t == done), "받다가 끊겼습니다");
    // On the disk before it is moved into place: a file moved there first is empty after a power cut.
    file.sync_all()?;
    drop(file);
    if !hex(&hash.finalize()).eq_ignore_ascii_case(sha256) {
        std::fs::remove_file(&part)?;
        bail!("받은 파일의 체크섬이 다릅니다");
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Puts every file of the zip straight into `dir`, whatever folder it sits in inside the zip.
pub fn unzip_flat(zip: &Path, dir: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        // Only the last part of the name: one with `..` or `C:` cannot leave `dir`.
        if !entry.is_file() {
            continue;
        }
        let name = entry
            .name()?
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or_default()
            .to_owned();
        if name.is_empty() || name == ".." {
            bail!("zip 안의 파일 이름이 이상합니다");
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "a scratch folder, moved into place when complete"
        )]
        let mut out = std::fs::File::create(dir.join(name))?;
        std::io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

/// A zip, or the .tar.gz of the Linux build, into `dir` without the folder around the files.
fn unpack(archive: &Path, dir: &Path, cancelled: &impl Fn() -> bool) -> Result<()> {
    let mut magic = [0; 2];
    std::fs::File::open(archive)?.read_exact(&mut magic)?;
    if magic != [0x1f, 0x8b] {
        return unzip_flat(archive, dir);
    }
    // The system's tar keeps the links between the libraries. The archive has passed its checksum.
    let mut tar = std::process::Command::new("tar");
    tar.arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(dir)
        .args(["--strip-components", "1"]);
    let status = child::run(&mut tar, || !cancelled()).context("tar")?;
    let Some(status) = status else { bail!("취소됨") };
    ensure!(status.success(), "압축을 풀지 못했습니다: {status}");
    Ok(())
}

/// Unpacks aside, then moves into `dir` with whisper-cli last: its presence says the program is complete.
fn move_in(zip: &Path, dir: &Path, cancelled: &impl Fn() -> bool) -> Result<()> {
    let aside = dir.join("unpack");
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::create_dir(&aside)?;
    let moved = (|| {
        unpack(zip, &aside, cancelled)?;
        let program = aside.join(PROGRAM);
        ensure!(program.is_file(), "받은 묶음에 {PROGRAM}가 없습니다");
        for entry in std::fs::read_dir(&aside)? {
            let from = entry?.path();
            // Whisper-cli's presence says the program is complete, so every file is on the disk before any of
            // them moves in: half a library after a power cut would look like a whole install.
            if from.is_file() {
                std::fs::OpenOptions::new().write(true).open(&from)?.sync_all()?;
            }
            if from != program {
                std::fs::rename(&from, dir.join(from.file_name().context("파일 이름이 없습니다")?))?;
            }
        }
        std::fs::rename(&program, dir.join(PROGRAM))?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&aside);
    moved
}

/// Installs the program and the model into `<data>/whisper`, skipping what is already there.
pub fn install_whisper(
    data: &Path,
    (program_url, program_sha256): (&str, &str),
    (model_url, model_sha256): (&str, &str),
    progress: &mut Progress,
    cancelled: &impl Fn() -> bool,
) -> Result<()> {
    // One at a time: a cancelled run that has not returned yet must not delete the next one's files.
    let _running = wait_for(cancelled, || match RUNNING.try_lock() {
        Ok(held) => Some(held),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    })?;
    let dir = data.join("whisper");
    std::fs::create_dir_all(&dir)?;
    let program = dir.join(PROGRAM);
    if !program.is_file() {
        let zip = dir.join("program.zip");
        download(
            program_url,
            program_sha256,
            &zip,
            "음성 인식 프로그램",
            progress,
            cancelled,
        )?;
        let unpacked = move_in(&zip, &dir, cancelled);
        let _ = std::fs::remove_file(&zip);
        unpacked?;
    }
    let model = dir.join(model_url.rsplit('/').next().unwrap_or("model.bin"));
    if !model.is_file() {
        download(model_url, model_sha256, &model, "음성 인식 모델", progress, cancelled)?;
    }
    Ok(())
}

/// Fetches the background removal model into `<data>/matting` unless it is there. Returns its path.
pub fn install_matting(
    data: &Path,
    (url, sha256): (&str, &str),
    progress: &mut Progress,
    cancelled: &impl Fn() -> bool,
) -> Result<PathBuf> {
    let dir = data.join("matting");
    std::fs::create_dir_all(&dir)?;
    let model = dir.join("modnet.onnx");
    if !model.is_file() {
        download(url, sha256, &model, "배경 제거 모델", progress, cancelled)?;
    }
    Ok(model)
}

#[cfg(test)]
#[path = "tests/setup.rs"]
mod tests;
