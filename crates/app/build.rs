//! Puts the icon in one.exe, which is what the file manager, the taskbar and the shortcuts show.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/one.ico");
    // winresource is a dependency on a Windows host only, so it must not even be named elsewhere.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon("../../assets/icon/one.ico")
            .compile()
            .expect("the icon goes into the program");
    }
}
