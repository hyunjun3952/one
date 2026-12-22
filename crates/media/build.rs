//! On Windows, puts FFmpeg's DLLs beside what cargo builds, so that it starts without them on the PATH.
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os != "windows") {
        return;
    }
    let Some(bin) = std::env::var_os("FFMPEG_DIR").map(|d| PathBuf::from(d).join("bin")) else {
        return;
    };
    println!("cargo:rerun-if-changed={}", bin.display());
    // How deep OUT_DIR is under target/<profile>/build differs between versions of cargo.
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let Some(profile) = out.ancestors().find(|p| p.ends_with("build")).and_then(Path::parent) else {
        return;
    };
    let Ok(files) = std::fs::read_dir(&bin) else { return };
    for dll in files.flatten().map(|f| f.path()) {
        if dll.extension().is_some_and(|e| e == "dll") {
            copy(&dll, profile);
        }
    }
    // one.exe finds the copies beside it. For `cargo run` and `cargo test`, cargo puts a searched folder
    // of its own target on the PATH, which the test programs need.
    println!("cargo:rustc-link-search=native={}", profile.display());
}

fn copy(dll: &Path, to: &Path) {
    let Some(name) = dll.file_name() else { return };
    let target = to.join(name);
    let size = |p: &Path| p.metadata().map(|m| m.len()).ok();
    // A running program holds its DLLs: one already there is left alone.
    if size(&target) != size(dll)
        && let Err(e) = std::fs::copy(dll, &target)
    {
        println!("cargo:warning={}: {e}", target.display());
    }
}
