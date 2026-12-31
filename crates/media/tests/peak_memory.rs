//! What the program takes at most. A program of its own: Windows counts that from its start.
#![cfg(windows)]
use std::ffi::c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut [usize; 10], size: u32) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
}

/// Asked for each file that is opened.
#[test]
fn asking_whether_memory_is_left_takes_none() {
    let most = || {
        // PROCESS_MEMORY_COUNTERS_EX, whose ninth field is `PeakPagefileUsage`.
        let mut counters = [0; 10];
        // SAFETY: the array is as long as the structure, which holds only numbers.
        let got = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, 80) };
        assert_ne!(got, 0);
        counters[8]
    };
    let before = most();
    one_media::leave_some(64 << 20).unwrap();
    let more = (most() - before) >> 20;
    assert!(more < 64, "{more} MB");
}
