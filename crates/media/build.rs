//! Puts FFmpeg's libraries beside what cargo builds, so that it starts without them on the library path.
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let folder = if windows { "bin" } else { "lib" };
    let Some(bin) = std::env::var_os("FFMPEG_DIR").map(|d| PathBuf::from(d).join(folder)) else {
        return;
    };
    println!("cargo:rerun-if-changed={}", bin.display());
    // How deep OUT_DIR is under target/<profile>/build differs between versions of cargo.
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let Some(profile) = out.ancestors().find(|p| p.ends_with("build")).and_then(Path::parent) else {
        return;
    };
    let Ok(files) = std::fs::read_dir(&bin) else { return };
    for file in files.flatten().map(|f| f.path()) {
        let wanted = if windows {
            file.extension().is_some_and(|e| e == "dll")
        } else {
            // The name a program asks for, "libavcodec.so.63": not the other two links to the same file.
            let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            name.split_once(".so.")
                .is_some_and(|(_, version)| version.bytes().all(|b| b.is_ascii_digit()))
        };
        if wanted {
            copy(&file, profile);
        }
    }
    // one.exe finds the copies beside it. For `cargo run` and `cargo test`, cargo puts a searched folder
    // of its own target on the PATH, which the test programs need.
    println!("cargo:rustc-link-search=native={}", profile.display());
}

fn copy(dll: &Path, to: &Path) {
    let Some(name) = dll.file_name() else { return };
    let target = to.join(name);
    // A running program holds its DLLs: the same one already there is left alone. Two builds may be of one size.
    if std::fs::read(&target).ok() != std::fs::read(dll).ok()
        && let Err(e) = std::fs::copy(dll, &target)
    {
        println!("cargo:warning={}: {e}", target.display());
    }
}
