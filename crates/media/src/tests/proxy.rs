use super::*;
use one_core::SECOND;

#[test]
fn a_proxy_made_on_the_processor_matches_its_source() {
    crate::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-proxy-cpu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi"])
        .args([
            "-i",
            "color=black:s=1920x1080:r=30:d=1,format=yuv420p,geq=lum='28+N*6':cb=90:cr=160",
        ])
        .args(["-c:v", "ffv1"])
        .arg(&source)
        .status()
        .expect("ffmpeg command");
    assert!(status.success());
    let proxy = dir.join("proxy.mp4");
    write(&source, &proxy, &mut |_| true, &["libopenh264"], &mut None).unwrap();
    let mut a = Cursor::open(&source).unwrap();
    let mut b = Cursor::open_proxy(&proxy).unwrap();
    for n in [0, 1, 14, 29] {
        let t = n * SECOND / 30 + SECOND / 90;
        let (a, b) = (a.frame_at(t).unwrap(), b.frame_at(t).unwrap());
        assert_eq!((b.nv12.width(), b.nv12.height()), (1280, 720));
        let (ya, yb) = (a.nv12.data(0)[0], b.nv12.data(0)[0]);
        assert!(ya.abs_diff(yb) <= 4, "frame {n} luma {ya} {yb}");
        let (ca, cb) = (&a.nv12.data(1)[..2], &b.nv12.data(1)[..2]);
        assert!(
            ca[0].abs_diff(cb[0]) <= 4 && ca[1].abs_diff(cb[1]) <= 4,
            "frame {n} chroma {ca:?} {cb:?}"
        );
    }
    drop((a, b));
    std::fs::remove_dir_all(dir).unwrap();
}
