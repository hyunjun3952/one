//! A large picture when memory is short. A program of its own: it limits what the process may take.
#![cfg(windows)]
mod common;

use common::{dir, ffmpeg};
use one_core::{Project, SECOND, Title};
use one_media::{Cursor, probe, still};
use std::ffi::c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(security: *const c_void, name: *const u16) -> *mut c_void;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn SetInformationJobObject(job: *mut c_void, class: i32, limits: *const [u64; 18], size: u32) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
}

/// What ends the program is an allocation that fails, whichever it is: so each amount of memory is tried.
#[test]
fn a_large_picture_that_does_not_fit_in_memory_is_an_error() {
    one_media::init().unwrap();
    let d = dir("large");
    let path = d.join("clear.png");
    let clear = "color=red@0.5:s=8000x6000,format=rgba";
    ffmpeg(&["-f", "lavfi", "-i", clear, "-frames:v", "1", path.to_str().unwrap()]);
    // A video as large, which each thread of the decoder takes memory for.
    let video = d.join("large.mkv");
    let grey = "color=gray:s=8000x6000:r=30";
    let args = [
        "-f",
        "lavfi",
        "-i",
        grey,
        "-frames:v",
        "30",
        "-c:v",
        "mpeg4",
        video.to_str().unwrap(),
    ];
    ffmpeg(&args);
    let film = "testsrc2=s=1920x1080:r=30:d=1";
    let small = d.join("small.mkv");
    ffmpeg(&["-f", "lavfi", "-i", film, "-c:v", "mpeg4", small.to_str().unwrap()]);
    // SAFETY: a new job, which lasts as long as the process.
    let job = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        assert_ne!(AssignProcessToJobObject(job, GetCurrentProcess()), 0);
        job
    };
    let allow = |megabytes: u64| {
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION: the flag for a limit on each process, and that limit.
        let mut limits = [0; 18];
        (limits[2], limits[14]) = (0x100, megabytes << 20);
        // SAFETY: the array is as long as the structure, which holds only numbers.
        let set = unsafe { SetInformationJobObject(job, 9, &limits, size_of_val(&limits) as u32) };
        assert_ne!(set, 0);
    };
    for megabytes in (100..=600).step_by(25) {
        allow(megabytes);
        let error = Cursor::open(&path).err().expect("too little for it").to_string();
        assert_eq!(error, "메모리가 부족합니다", "{megabytes} MB");
        assert!(probe(&path).is_err(), "{megabytes} MB");
    }
    for megabytes in (100..=1500).step_by(100) {
        allow(megabytes);
        if let Err(error) = Cursor::open(&video).and_then(|mut c| c.frame_at(SECOND / 2)) {
            assert_eq!(error.root_cause().to_string(), "메모리가 부족합니다", "{megabytes} MB");
        } else {
            assert!(megabytes > 600, "{megabytes} MB");
        }
    }
    // Titles on a canvas as large take a file of some kilobytes. The one inside is drawn on a canvas of its own.
    let mut project = Project::default();
    project.size = (8000, 6000);
    let nested = project.add_title(0, SECOND, Title::default());
    project.nest(&[nested]).unwrap();
    for (_, title) in Title::templates() {
        project.add_title(0, SECOND, title);
    }
    let out = d.join("titles.png");
    for megabytes in (100..=1500).step_by(50) {
        allow(megabytes);
        if let Err(error) = still(&project, 0, &out) {
            assert_eq!(error.root_cause().to_string(), "메모리가 부족합니다", "{megabytes} MB");
        } else {
            assert!(megabytes > 600, "{megabytes} MB");
        }
    }
    // Any number of layers may show at once, each with a decoder of its own: the last one leaves some for the rest of
    // the program.
    for megabytes in [1000, 2000] {
        allow(megabytes);
        let mut open = Vec::new();
        let error = loop {
            match Cursor::open(&small) {
                Ok(cursor) => open.push(cursor),
                Err(error) => break error,
            }
        };
        assert_eq!(error.root_cause().to_string(), "메모리가 부족합니다", "{megabytes} MB");
        let rest = Vec::<u8>::new().try_reserve_exact(300 << 20);
        assert!(rest.is_ok(), "{} decoders took all of {megabytes} MB", open.len());
    }
    allow(4000);
    still(&project, 0, &out).unwrap();
    let frame = Cursor::open(&path).unwrap().frame_at(0).unwrap();
    assert_eq!((frame.nv12.width(), frame.alpha.is_some()), (8000, true));
    std::fs::remove_dir_all(d).unwrap();
}
