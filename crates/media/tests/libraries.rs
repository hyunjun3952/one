//! Which folders a library named without one is loaded from. A program of its own: it changes the current folder.
#![cfg(windows)]
mod common;

use common::dir;
use std::ffi::{c_char, c_void};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
}

#[test]
fn a_library_in_the_current_folder_or_on_the_path_is_not_loaded() {
    let d = dir("planted");
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    for name in ["one_a.dll", "one_b.dll"] {
        std::fs::copy(system.join("version.dll"), d.join(name)).unwrap();
    }
    std::env::set_current_dir(&d).unwrap();
    // SAFETY: loads copies of a library of Windows itself, by names that end in a zero.
    let loads = |name: &std::ffi::CStr| unsafe { !LoadLibraryA(name.as_ptr()).is_null() };
    assert!(loads(c"one_a.dll"), "Windows looks in the current folder");
    one_media::init().unwrap();
    assert!(!loads(c"one_b.dll"), "current folder");
    // SAFETY: the only test of this program, so no other thread reads the environment.
    unsafe { std::env::set_var("PATH", &d) };
    std::env::set_current_dir(&system).unwrap();
    assert!(!loads(c"one_b.dll"), "PATH");
    assert!(loads(c"winmm.dll"), "the system's own");
}
