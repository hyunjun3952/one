//! Fetches the speech recognition program and a model into the `whisper` folder, so the user does not have to.
use anyhow::{Context as _, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// whisper.cpp for Windows with CUDA 12 (its zip carries the CUDA runtime DLLs). The v1.9.x tags carry no
/// binaries; build tag b5907 does.
pub const PROGRAM_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip";
pub const PROGRAM_SHA256: &str = "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039";
/// Multilingual, about 570 MB; good Korean at a size the GPU takes easily.
pub const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin";
pub const MODEL_SHA256: &str = "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2";

/// Progress: what is being fetched, bytes so far, bytes in all when the server says.
pub type Progress<'a> = dyn FnMut(&str, u64, Option<u64>) + 'a;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
    let part = PathBuf::from(format!("{}.part", dest.display()));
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
        Err(ureq::Error::StatusCode(416)) => {
            std::fs::remove_file(&part)?;
            return download(url, sha256, dest, label, progress, cancelled);
        }
        r => r.with_context(|| format!("{url} 에 연결하지 못했습니다"))?,
    };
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
        ensure!(!cancelled(), "취소했습니다");
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    loop {
        ensure!(!cancelled(), "취소했습니다");
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        progress(label, done, total);
    }
    ensure!(total.is_none_or(|t| t == done), "받다가 끊겼습니다");
    file.flush()?;
    drop(file);
    if !hex(&hash.finalize()).eq_ignore_ascii_case(sha256) {
        std::fs::remove_file(&part)?;
        bail!("받은 파일이 예상과 다릅니다 (체크섬 불일치)");
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Puts every file of the zip straight into `dir`, whatever folder it sits in inside the zip.
pub fn unzip_flat(zip: &Path, dir: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        // Only the last part of the name: a name with `..` cannot leave `dir`.
        if !entry.is_file() {
            continue;
        }
        let name = entry.name()?.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
        if name.is_empty() || name == ".." {
            bail!("zip 안의 파일 이름이 이상합니다");
        }
        let mut out = std::fs::File::create(dir.join(name))?;
        std::io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

/// Unpacks aside, then moves into `dir` with whisper-cli.exe last: its presence says the program is complete.
fn move_in(zip: &Path, dir: &Path) -> Result<()> {
    let aside = dir.join("unpack");
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::create_dir(&aside)?;
    let moved = (|| {
        unzip_flat(zip, &aside)?;
        let program = aside.join("whisper-cli.exe");
        ensure!(program.is_file(), "받은 묶음에 whisper-cli.exe가 없습니다");
        for entry in std::fs::read_dir(&aside)? {
            let from = entry?.path();
            if from != program {
                std::fs::rename(&from, dir.join(from.file_name().context("파일 이름이 없습니다")?))?;
            }
        }
        std::fs::rename(&program, dir.join("whisper-cli.exe"))?;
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
    static RUNNING: Mutex<()> = Mutex::new(());
    let _running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = data.join("whisper");
    std::fs::create_dir_all(&dir)?;
    let program = dir.join("whisper-cli.exe");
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
        let unpacked = move_in(&zip, &dir);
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
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("one-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    /// Serves `body` to every request, saying it is `claimed` bytes long.
    fn serve(body: Vec<u8>, claimed: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        url
    }

    fn zip_of(path: &Path, names: &[&str]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for name in names {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(name.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn download_keeps_the_file_only_when_complete() {
        let dir = temp("download");
        let url = serve(b"hello".to_vec(), 5);
        let mut seen = 0;
        download(
            &url,
            &sha(b"hello"),
            &dir.join("a.bin"),
            "a",
            &mut |_, done, _| seen = done,
            &|| false,
        )
        .unwrap();
        assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), b"hello");
        assert_eq!(seen, 5);
        assert!(!dir.join("a.bin.part").exists());

        let cut = serve(b"hel".to_vec(), 5);
        assert!(
            download(
                &cut,
                &sha(b"hello"),
                &dir.join("b.bin"),
                "b",
                &mut |_, _, _| {},
                &|| false
            )
            .is_err()
        );
        // What did arrive is kept, to go on from.
        assert!(!dir.join("b.bin").exists());
        assert_eq!(std::fs::read(dir.join("b.bin.part")).unwrap(), b"hel");
    }

    #[test]
    fn a_download_goes_on_from_where_it_broke_off() {
        let dir = temp("resume");
        std::fs::write(dir.join("a.bin.part"), b"hel").unwrap();
        // Answers only a request for the rest.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            let mut request = [0u8; 2048];
            let n = stream.read(&mut request).unwrap();
            assert!(
                String::from_utf8_lossy(&request[..n])
                    .to_lowercase()
                    .contains("range: bytes=3-")
            );
            let head = "HTTP/1.1 206 Partial Content\r\nContent-Length: 2\r\nConnection: close\r\n\r\nlo";
            stream.write_all(head.as_bytes()).unwrap();
        });
        let mut seen = (0, None);
        download(
            &url,
            &sha(b"hello"),
            &dir.join("a.bin"),
            "a",
            &mut |_, done, total| seen = (done, total),
            &|| false,
        )
        .unwrap();
        assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), b"hello");
        assert_eq!(seen, (5, Some(5)));

        // A server that does not do ranges sends it all again.
        std::fs::write(dir.join("b.bin.part"), b"junk").unwrap();
        let url = serve(b"hello".to_vec(), 5);
        download(
            &url,
            &sha(b"hello"),
            &dir.join("b.bin"),
            "b",
            &mut |_, _, _| {},
            &|| false,
        )
        .unwrap();
        assert_eq!(std::fs::read(dir.join("b.bin")).unwrap(), b"hello");
    }

    #[test]
    fn download_rejects_a_file_with_the_wrong_checksum() {
        let dir = temp("checksum");
        let url = serve(b"hello".to_vec(), 5);
        let err = download(
            &url,
            &sha(b"other"),
            &dir.join("d.bin"),
            "d",
            &mut |_, _, _| {},
            &|| false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("체크섬"));
        assert!(!dir.join("d.bin").exists() && !dir.join("d.bin.part").exists());
    }

    #[test]
    fn download_stops_when_cancelled() {
        let dir = temp("cancel");
        let url = serve(b"hello".to_vec(), 5);
        assert!(
            download(
                &url,
                &sha(b"hello"),
                &dir.join("c.bin"),
                "c",
                &mut |_, _, _| {},
                &|| true
            )
            .is_err()
        );
        assert!(!dir.join("c.bin").exists());
    }

    #[test]
    fn unzip_puts_files_flat_and_cannot_leave_the_folder() {
        let dir = temp("unzip");
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        zip_of(
            &dir.join("z.zip"),
            &["Release/whisper-cli.exe", "ggml.dll", "../../evil.dll"],
        );
        unzip_flat(&dir.join("z.zip"), &out).unwrap();
        assert!(out.join("whisper-cli.exe").is_file() && out.join("ggml.dll").is_file());
        assert!(out.join("evil.dll").is_file());
        assert!(!dir.join("evil.dll").exists());
    }

    #[test]
    fn install_fetches_program_and_model_once() {
        let data = temp("install");
        let zip = data.join("src.zip");
        zip_of(&zip, &["bin/whisper-cli.exe", "bin/a.dll"]);
        let program = serve(
            std::fs::read(&zip).unwrap(),
            std::fs::metadata(&zip).unwrap().len() as usize,
        );
        let model = format!("{}/ggml-test.bin", serve(b"model".to_vec(), 5).trim_end_matches("/f"));
        install_whisper(
            &data,
            (&program, &sha(&std::fs::read(&zip).unwrap())),
            (&model, &sha(b"model")),
            &mut |_, _, _| {},
            &|| false,
        )
        .unwrap();
        let dir = data.join("whisper");
        assert!(dir.join("whisper-cli.exe").is_file() && dir.join("a.dll").is_file());
        assert_eq!(std::fs::read(dir.join("ggml-test.bin")).unwrap(), b"model");
        assert!(!dir.join("program.zip").exists());
        // A second run needs no server at all.
        install_whisper(
            &data,
            ("http://127.0.0.1:1/x", ""),
            (&model, &sha(b"model")),
            &mut |_, _, _| {},
            &|| false,
        )
        .unwrap();
    }

    #[test]
    fn the_matting_model_is_fetched_once() {
        let data = temp("matting");
        let url = serve(b"onnx".to_vec(), 4);
        let model = install_matting(&data, (&url, &sha(b"onnx")), &mut |_, _, _| {}, &|| false).unwrap();
        assert_eq!(std::fs::read(&model).unwrap(), b"onnx");
        // A second run needs no server at all.
        let again = install_matting(&data, ("http://127.0.0.1:1/x", ""), &mut |_, _, _| {}, &|| false).unwrap();
        assert_eq!(again, model);
    }

    #[test]
    fn a_failed_unpack_leaves_no_program_behind() {
        let data = temp("unpack");
        let zip = data.join("src.zip");
        // The second name is refused, after the program was written.
        zip_of(&zip, &["bin/whisper-cli.exe", "bin/.."]);
        let bytes = std::fs::read(&zip).unwrap();
        let program = serve(bytes.clone(), bytes.len());
        let result = install_whisper(
            &data,
            (&program, &sha(&bytes)),
            ("http://127.0.0.1:1/m", ""),
            &mut |_, _, _| {},
            &|| false,
        );
        assert!(result.is_err());
        assert!(!data.join("whisper/whisper-cli.exe").exists());
    }

    #[test]
    fn a_download_that_stalls_gives_up() {
        let dir = temp("stall");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0u8; 2048]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhe");
            std::thread::sleep(Duration::from_secs(30));
        });
        let began = std::time::Instant::now();
        assert!(download(&url, "", &dir.join("s.bin"), "s", &mut |_, _, _| {}, &|| false).is_err());
        assert!(began.elapsed() < Duration::from_secs(10));
    }
}
