use super::*;
use std::net::TcpListener;
use std::time::Duration;

/// A folder that goes with the test. A download given up may still hold a file in it for a moment: that one stays.
struct Temp(PathBuf);

impl std::ops::Deref for Temp {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(name: &str) -> Temp {
    let dir = std::env::temp_dir().join(format!("one-setup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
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
fn a_download_that_does_not_end_is_given_up() {
    let dir = temp("endless");
    let url = serve(vec![0; 3 << 20], 3 << 20);
    let mut most = 0;
    let file = dir.join("a.bin");
    let got = download(&url, &sha(b"a"), &file, "a", &mut |_, done, _| most = done, &|| false);
    assert!(got.is_err() && most <= LONGEST, "{most} bytes");
    assert!(!part_path(&file).exists());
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
        &["Release/whisper-cli.exe", "ggml.dll", "../../evil.dll", "C:drive.dll"],
    );
    unzip_flat(&dir.join("z.zip"), &out).unwrap();
    assert!(out.join("whisper-cli.exe").is_file() && out.join("ggml.dll").is_file());
    assert!(out.join("evil.dll").is_file() && out.join("drive.dll").is_file());
    assert!(!dir.join("evil.dll").exists());
}

#[test]
fn install_fetches_program_and_model_once() {
    let data = temp("install");
    let zip = data.join("src.zip");
    zip_of(&zip, &[&format!("bin/{PROGRAM}"), "bin/a.dll"]);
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
    assert!(dir.join(PROGRAM).is_file() && dir.join("a.dll").is_file());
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
    zip_of(&zip, &[&format!("bin/{PROGRAM}"), "bin/.."]);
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
    assert!(!data.join("whisper").join(PROGRAM).exists());
}

/// Serves `head` then waits for `go` before the rest: a slow server, held where the test wants.
fn serve_held(
    head: &'static [u8],
    rest: &'static [u8],
    asked: std::sync::mpsc::Sender<()>,
) -> (String, std::sync::mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/f", listener.local_addr().unwrap());
    let (go, wait) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0u8; 2048]);
        let _ = asked.send(());
        let _ = stream.write_all(head);
        let _ = wait.recv();
        let _ = stream.write_all(rest);
    });
    (url, go)
}

/// A cancelled download whose server answers late, while the next try of the same file is writing, must not touch
/// that file: it used to open the part and cut it to what it had.
#[test]
fn a_cancelled_download_that_answers_late_leaves_the_next_try_alone() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let dir = temp("late");
    let dest = dir.join("m.bin");
    let (asked, heard) = std::sync::mpsc::channel();
    // The first answer is held whole: nothing of it is sent until `old_go`.
    let (old_url, old_go) = serve_held(
        b"",
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nxxxxx",
        asked.clone(),
    );
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let old = {
        let (stop, dest) = (stop.clone(), dest.clone());
        std::thread::spawn(move || {
            download(&old_url, &sha(b"xxxxx"), &dest, "m", &mut |_, _, _| {}, &|| {
                stop.load(Relaxed)
            })
        })
    };
    heard.recv().unwrap();
    stop.store(true, Relaxed);
    // The next try gets three bytes, then waits while the first answer comes.
    let head = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhel";
    let (new_url, new_go) = serve_held(head, b"lo", asked);
    let (wrote, written) = std::sync::mpsc::channel();
    let new = {
        let dest = dest.clone();
        std::thread::spawn(move || {
            let mut progress = |_: &str, done, _| {
                let _ = wrote.send(done);
            };
            download(&new_url, &sha(b"hello"), &dest, "m", &mut progress, &|| false)
        })
    };
    heard.recv().unwrap();
    // The next try holds the part with three bytes in it.
    while written.recv().unwrap() < 3 {}
    old_go.send(()).unwrap();
    // The cancelled one is done with its late answer before the next try goes on.
    assert!(old.join().unwrap().is_err(), "the cancelled one gives up");
    new_go.send(()).unwrap();
    new.join().unwrap().unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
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

/// Another download may be waiting a minute for a silent server: one that waits for its turn and is cancelled
/// must not wait with it.
#[test]
fn a_cancelled_download_does_not_wait_for_the_one_before_it() {
    use std::cell::Cell;
    // Cancelled a moment after it started to wait.
    let soon = || {
        let asked = Cell::new(0);
        move || asked.replace(asked.get() + 1) > 2
    };
    let dir = temp("turn");
    let dest = dir.join("m.bin");
    let held = Writing::start(&dest, &|| false).unwrap();
    assert!(Writing::start(&dest, &soon()).is_err());
    drop(held);
    drop(Writing::start(&dest, &|| false).unwrap());
    let _installing = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let nowhere = ("http://127.0.0.1:1/x", "");
    let waited = install_whisper(&dir, nowhere, nowhere, &mut |_, _, _| {}, &soon());
    assert!(waited.is_err_and(|e| e.to_string().contains("취소")));
}
