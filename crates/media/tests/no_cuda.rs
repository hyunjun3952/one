//! An NVIDIA card whose driver gives no CUDA. A program of its own: the driver reads the variable once.
mod common;

use common::{dir, ffmpeg};
use one_media::{Codec, Cursor, encoder_for, make_proxy};

/// Making a Vulkan device ended the program inside the driver.
#[test]
fn without_cuda_the_processor_decodes_and_nothing_crashes() {
    // SAFETY: the only test of this program, before it starts a thread or loads the driver.
    unsafe { std::env::set_var("CUDA_VISIBLE_DEVICES", "-1") };
    one_media::init().unwrap();
    one_media::note_hardware();
    assert!(!encoder_for(Codec::H264).is_some_and(|name| name.ends_with("_nvenc")));
    let d = dir("no-cuda");
    let (source, proxy) = (d.join("source.mp4"), d.join("proxy.mp4"));
    let film = "testsrc2=s=1920x1080:r=30:d=1";
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        film,
        "-pix_fmt",
        "yuv420p",
        source.to_str().unwrap(),
    ]);
    make_proxy(&source, &proxy, |_| true).unwrap();
    assert_eq!(
        Cursor::open_proxy(&proxy).unwrap().frame_at(0).unwrap().size(),
        (1280, 720)
    );
    std::fs::remove_dir_all(d).unwrap();
}
