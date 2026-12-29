//! Puts the icon in one.exe, which is what the file manager, the taskbar and the shortcuts show, and keeps Windows from
//! loading libraries that somebody else put beside it: the program may lie in a folder of downloads.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/one.ico");
    // winresource is a dependency on a Windows host only, so it must not even be named elsewhere.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon("../../assets/icon/one.ico")
            // Any manifest will do: without one Windows follows a `one.exe.manifest` or `one.exe.local` beside it.
            .set_manifest(
                r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
<requestedExecutionLevel level="asInvoker" uiAccess="false"/>
</requestedPrivileges></security></trustInfo></assembly>"#,
            )
            .compile()
            .expect("the icon goes into the program");
        only_from_system();
    }
}

/// What the program is linked with comes from System32 (0x800). FFmpeg does not lie there, so it is loaded later, by
/// `one_media::init`. So are the parts of Windows that ask for others themselves: before `main` those are still looked for
/// beside the program.
#[cfg(windows)]
fn only_from_system() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let ffmpeg = std::path::PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFMPEG_DIR"));
    let late = ffmpeg.join("lib/late");
    println!("cargo:rerun-if-changed={}", late.display());
    assert!(
        late.exists(),
        "run `sh scripts/dev.sh ffmpeg`: its libraries cannot be loaded late yet"
    );
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    for name in [
        "dwmapi",
        "dwrite",
        "dxgi",
        "mmdevapi",
        "opengl32",
        "setupapi",
        "uiautomationcore",
        "uxtheme",
    ] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{name}.dll");
    }
    for file in std::fs::read_dir(ffmpeg.join("bin"))
        .expect("FFmpeg's libraries")
        .flatten()
    {
        let name = file.file_name().into_string().unwrap_or_default();
        // The program does not use the one for devices, and the linker warns of a library it has no use for.
        if name.ends_with(".dll") && !name.starts_with("avdevice") {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{name}");
        }
    }
}
