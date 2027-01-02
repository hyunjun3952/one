//! What happens before the window is up: the data folder, its lock, the font and the window.
use super::*;

pub(crate) fn data_dir() -> PathBuf {
    // Set but empty would put the data in whatever folder the app was started from.
    let var = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("ONE_DATA_DIR")
        .or_else(|| var("APPDATA").map(|d| d.join("one")))
        .or_else(|| var("XDG_DATA_HOME").map(|d| d.join("one")))
        .or_else(|| var("HOME").map(|d| d.join(".local/share/one")))
        .unwrap_or_else(|| PathBuf::from("one-data"))
}

/// Keeps a second copy of the app off the same data: both would autosave one project. Err when another
/// has it. Where files cannot be locked the app runs without.
pub(crate) fn lock_data(data: &std::path::Path) -> Result<Option<std::fs::File>, ()> {
    let mut folder = std::fs::DirBuilder::new();
    // Recordings, autosaves and logs: on Windows nobody else can read them where they are.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    let _ = folder.recursive(true).create(data);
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

/// Takes away the half files of a run that was killed: an hour of speech is 115 MB. Only while no other copy of the app
/// uses `data`. A half download is gone on from, and stays.
pub(crate) fn clear_half_files(data: &Path) {
    // The project of a first start lies in the folder itself.
    for folder in ["", "speech", "mattes", "proxies"] {
        for entry in std::fs::read_dir(data.join(folder)).into_iter().flatten().flatten() {
            let path = entry.path();
            let half = path.extension().is_some_and(|e| e == "part");
            if half || folder == "speech" && entry.file_name().to_string_lossy().starts_with("speech-") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// The interface's font is the one inside the program, so no file has to be found.
pub(crate) fn korean_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("ko".into(), egui::FontData::from_static(one_media::ui_font()).into());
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

/// The window's size for a picture: `small` in `--open` takes it at the smallest the app allows, 960 x 600.
pub(crate) fn shot_window_size(open: &str) -> Option<[f32; 2]> {
    open.split(',').any(|s| s == "small").then_some([960.0, 600.0])
}

/// Where fonts besides the program's own are: the user's folder, then the system's.
pub(crate) fn font_folders(data: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![data.join("fonts")];
    if cfg!(windows) {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        dirs.extend(var("WINDIR").map(|w| w.join("Fonts")));
        dirs.extend(var("LOCALAPPDATA").map(|l| l.join(r"Microsoft\Windows\Fonts")));
    } else {
        dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.extend([home.join(".local/share/fonts"), home.join(".fonts")]);
        }
    }
    dirs
}

pub(crate) fn use_font_folders() {
    one_media::set_font_dirs(font_folders(&data_dir()));
    // Reading the names of the system's fonts takes about a second the first time: not while the picker opens.
    // Nobody waits for it: the names are kept for whoever asks next.
    std::thread::spawn(|| drop(one_media::font_list()));
}

/// Vulkan and DirectX only. The default also tries OpenGL, which on Linux loads Mesa and LLVM: 130 MB of RSS.
pub(crate) fn backends() -> eframe::wgpu::Backends {
    // Not Vulkan on Windows: NVIDIA's driver takes a window that fills the screen into exclusive full
    // screen, which blanks the display on the way in and out.
    let usual = if cfg!(windows) {
        eframe::wgpu::Backends::DX12
    } else {
        eframe::wgpu::Backends::PRIMARY
    };
    eframe::wgpu::Backends::from_env().unwrap_or(usual)
}

pub(crate) fn window_options() -> eframe::NativeOptions {
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backends();
    // Textures as large as the GPU takes, up to 16384, so that a panorama keeps its pixels.
    let usual = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut wanted = usual(adapter);
        wanted.required_limits.max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d.min(16384);
        // The default takes memory in blocks of 128 MB on the card and half that beside it, most of which stays empty.
        // Blocks smaller than these are taken and given back for each picture while a few layers of 4K play.
        wanted.memory_hints = eframe::wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: 32 << 20..128 << 20,
        };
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
            #[expect(clippy::disallowed_methods, reason = "a picture for the developer")]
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
