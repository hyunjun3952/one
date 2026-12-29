//! Where libraries are looked for.
use crate::mf::LOAD_LIBRARY_SEARCH_SYSTEM32;
use anyhow::{Context as _, Result, ensure};
use ffmpeg_next::ffi;
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStrExt as _;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetDefaultDllDirectories(flags: u32) -> i32;
    fn SetDllDirectoryW(folder: *const u16) -> i32;
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
}

/// The drivers and the parts of Windows that FFmpeg looks for beside the program first, whatever was set. None of them
/// belongs there, so the program does not start with one.
const ASKED_FOR: [&str; 13] = [
    "amfrt",
    "d3d",
    "dxgi",
    "dxva2",
    "libmfx",
    "libvpl",
    "mfplat",
    "mfxplugin",
    "nvcuda",
    "nvcuvid",
    "nvencodeapi",
    "opencl",
    "vulkan-1",
];

/// FFmpeg from beside the program, and everything else from the system's folder only. Windows also looks beside the
/// program, which may lie among other downloads, in the current folder, which is the project's when one is opened from
/// Explorer, and along the PATH: a `dxcompiler.dll` that came with a project ran.
///
/// Call before anything else that may load a library.
pub(crate) fn only_from_system() -> Result<()> {
    // The programs it starts inherit this one, which takes the current folder out of their search.
    // SAFETY: it does not keep the pointer, and an empty name ends in its zero.
    unsafe { SetDllDirectoryW([0].as_ptr()) };
    // SAFETY: only sets a number.
    let restrict = || unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let program = std::env::current_exe()?;
    // A test program has FFmpeg on the PATH instead, which is searched only until the restriction.
    let beside = program
        .with_file_name(format!("avutil-{}.dll", ffi::LIBAVUTIL_VERSION_MAJOR))
        .is_file();
    if beside {
        restrict();
    }
    for file in program.parent().context("no program folder")?.read_dir()? {
        let name = file?.file_name().to_string_lossy().to_lowercase();
        ensure!(
            !(name.ends_with(".dll") && ASKED_FOR.iter().any(|asked| name.starts_with(asked))),
            "프로그램 폴더에 one의 파일이 아닌 {name}이 있습니다. 지우거나 one을 다른 폴더로 옮기세요."
        );
    }
    // Each after those it needs, which are then found loaded. What they need of Windows comes from the system's folder.
    for (name, version) in [
        ("avutil", ffi::LIBAVUTIL_VERSION_MAJOR),
        ("swresample", ffi::LIBSWRESAMPLE_VERSION_MAJOR),
        ("swscale", ffi::LIBSWSCALE_VERSION_MAJOR),
        ("avcodec", ffi::LIBAVCODEC_VERSION_MAJOR),
        ("avformat", ffi::LIBAVFORMAT_VERSION_MAJOR),
        ("avfilter", ffi::LIBAVFILTER_VERSION_MAJOR),
    ] {
        let name = format!("{name}-{version}.dll");
        let (path, flags) = match beside {
            true => (
                program.with_file_name(&name).into_os_string(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            ),
            false => (OsString::from(&name), 0),
        };
        let path: Vec<u16> = path.encode_wide().chain([0]).collect();
        // SAFETY: the name ends in a zero, and the library is never freed.
        let library = unsafe { LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), flags) };
        if library.is_null() {
            return Err(std::io::Error::last_os_error()).context(name);
        }
    }
    restrict();
    // The program is linked to load it late, and cpal keeps one object of it for good. Without this COM unloads it under
    // that object when the last thread that uses COM ends.
    let sound: Vec<u16> = "mmdevapi.dll\0".encode_utf16().collect();
    // SAFETY: the name ends in a zero, and the library is never freed.
    unsafe { LoadLibraryExW(sound.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    Ok(())
}
