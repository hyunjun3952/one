//! Keeps Media Foundation started. FFmpeg starts it for each of its encoders and shuts it down with each, and
//! a shutdown on one thread while another lists the encoders locks both for good.
use std::ffi::{c_char, c_void};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(library: *mut c_void, name: *const c_char) -> Option<unsafe extern "system" fn()>;
}

/// `MF_VERSION` of Windows 7 and later.
const VERSION: u32 = 0x0002_0070;

/// Starts it once for the life of the process. Loaded by hand: Windows N has no `mfplat.dll` until the user
/// adds the media features, and the app has to start there too.
pub(crate) fn keep_started() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    // SAFETY: the names end in a zero, and `MFStartup` has the signature it is cast to. The library is never
    // freed, so its count of starts holds.
    STARTED.call_once(|| unsafe {
        let library = LoadLibraryA(c"mfplat.dll".as_ptr());
        if library.is_null() {
            return;
        }
        if let Some(found) = GetProcAddress(library, c"MFStartup".as_ptr()) {
            let start: unsafe extern "system" fn(u32, u32) -> i32 = std::mem::transmute(found);
            // A failure leaves FFmpeg to report it when it opens an encoder.
            start(VERSION, 0);
        }
    });
}
