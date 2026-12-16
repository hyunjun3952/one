//! What happens before the window is up: the data folder, its lock, the font and the window.
use super::*;

pub(crate) fn data_dir() -> PathBuf {
    let var = |k| std::env::var_os(k).map(PathBuf::from);
    var("ONE_DATA_DIR")
        .or_else(|| var("APPDATA").map(|d| d.join("one")))
        .or_else(|| var("XDG_DATA_HOME").map(|d| d.join("one")))
        .or_else(|| var("HOME").map(|d| d.join(".local/share/one")))
        .unwrap_or_else(|| PathBuf::from("one-data"))
}

/// Keeps a second copy of the app off the same data: both would autosave one project. Err when another
/// has it. Where files cannot be locked the app runs without.
pub(crate) fn lock_data(data: &std::path::Path) -> Result<Option<std::fs::File>, ()> {
    let _ = std::fs::create_dir_all(data);
    let Ok(file) = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("lock"))
    else {
        return Ok(None);
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(()),
        Err(std::fs::TryLockError::Error(_)) => Ok(None),
    }
}

pub(crate) fn korean_font(ctx: &egui::Context) {
    let regular = one_media::font_file("Pretendard-Regular.otf")
        .and_then(|p| std::fs::read(p).ok())
        .ok_or(())
        .or_else(|()| std::fs::read("C:/Windows/Fonts/malgun.ttf"))
        .or_else(|_| std::fs::read("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"));
    let Some(bytes) = regular.ok().or_else(one_media::system_font) else {
        eprintln!("no Korean font found");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("ko".into(), egui::FontData::from_owned(bytes).into());
    // Ahead of the built-in face, so that Korean and Latin text share one baseline.
    for (family, faces) in &mut fonts.families {
        let at = if *family == egui::FontFamily::Proportional {
            0
        } else {
            faces.len()
        };
        faces.insert(at, "ko".into());
    }
    ctx.set_fonts(fonts);
}

/// The files to import, and for `--shot FILE` the picture to save the window as before quitting (for
/// checking the UI). `--open a,b` after it first selects a clip or opens windows: see `App::open_for_shot`.
pub(crate) fn arguments(mut files: Vec<PathBuf>) -> (Vec<PathBuf>, Option<PathBuf>, String) {
    let (mut shot, mut open) = (None, String::new());
    if let Some(i) = files.iter().position(|a| a == "--shot") {
        let mut rest = files.split_off(i);
        shot = (rest.len() > 1).then(|| rest.remove(1));
        if rest.get(1).is_some_and(|a| a.as_os_str() == "--open") {
            open = rest
                .get(2)
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        }
    }
    (files, shot, open)
}

/// Fonts are beside the program, in the data folder for the user's own, and in the source tree.
pub(crate) fn use_font_folders() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join("fonts")));
    let source = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts"));
    one_media::set_font_dirs(exe.into_iter().chain([data_dir().join("fonts"), source]).collect());
}

pub(crate) fn window_options() -> eframe::NativeOptions {
    // Vulkan and DirectX only. The default also tries OpenGL, which on Linux loads Mesa and LLVM: 130 MB of RSS.
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    // Not Vulkan on Windows: NVIDIA's driver takes a window that fills the screen into exclusive full
    // screen, which blanks the display on the way in and out.
    let backends = if cfg!(windows) {
        eframe::wgpu::Backends::DX12
    } else {
        eframe::wgpu::Backends::PRIMARY
    };
    setup.instance_descriptor.backends = eframe::wgpu::Backends::from_env().unwrap_or(backends);
    // Textures as large as the GPU takes, up to 16384, so that a panorama keeps its pixels.
    let usual = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut wanted = usual(adapter);
        wanted.required_limits.max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d.min(16384);
        wanted
    });
    eframe::NativeOptions {
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(setup),
            ..Default::default()
        },
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(window_icon())
            .with_title(concat!("one ", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    }
}

/// The picture in the window's corner and the task switcher: the 256 px one of `assets/icon`.
pub(crate) fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon/one-256.png"))
        .expect("the icon in the program is a PNG")
}

/// Saves the window as a PPM once it has settled, and closes it.
pub(crate) fn save_window_and_close(ctx: egui::Context, file: PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        let inner = ctx.clone();
        ctx.request_screenshot(move |image| {
            let mut ppm = format!("P6 {} {} 255\n", image.width(), image.height()).into_bytes();
            ppm.extend(image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]));
            let _ = std::fs::write(&file, ppm);
            inner.send_viewport_cmd(egui::ViewportCommand::Close);
        });
        // An idle window does not redraw, and the picture arrives only with a redraw.
        loop {
            ctx.request_repaint();
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}

#[cfg(test)]
#[path = "tests/startup.rs"]
mod tests;
