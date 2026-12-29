//! Libraries that somebody else put beside the program: a zip unpacked among other downloads.
#![cfg(windows)]
use std::process::Command;

#[test]
fn libraries_beside_the_program_are_not_loaded() {
    let d = std::env::temp_dir().join(format!("one-planted-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let program = d.join("one.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_one"), &program).unwrap();
    for file in std::fs::read_dir(std::path::Path::new(env!("FFMPEG_DIR")).join("bin"))
        .unwrap()
        .flatten()
    {
        std::fs::copy(file.path(), d.join(file.file_name())).unwrap();
    }
    let start = || {
        Command::new(&program)
            .arg("--smoke-test")
            .env("ONE_DATA_DIR", &d)
            .output()
            .unwrap()
    };

    // None of them is a library, so one that Windows takes from here ends the program.
    for name in [
        "bcrypt",
        "cryptbase",
        "d2d1",
        "dwmapi",
        "dwrite",
        "glu32",
        "umpdc",
        "userenv",
        "uxtheme",
        "version",
    ] {
        one_core::write_whole(&d.join(format!("{name}.dll")), b"planted").unwrap();
    }
    let started = start();
    assert!(started.status.success(), "{started:?}");

    // FFmpeg would take this one all the same.
    one_core::write_whole(&d.join("nvcuda.dll"), b"planted").unwrap();
    let refused = start();
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("nvcuda.dll"),
        "{refused:?}"
    );
    std::fs::remove_dir_all(d).unwrap();
}
