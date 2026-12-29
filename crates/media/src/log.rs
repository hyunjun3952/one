//! A file the notes go to. A release build has no console, so what the export tried, what each encoder said, which
//! one wrote the file and why an update failed would otherwise be lost by the time the user asks.
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

/// Where the notes go, and nowhere until [`log_to`] names it.
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Past this the file starts again, so that it cannot fill the data folder.
const MOST: u64 = 256 * 1024;

/// Writes the notes to `path` from now on. None turns them off again.
pub fn log_to(path: Option<PathBuf>) {
    *FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = path;
}

/// Appends one note, with the seconds since 1970 to place it. A write that fails is dropped: a log is not
/// worth failing an export for.
pub fn note(line: std::fmt::Arguments) {
    let kept = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(path) = kept.as_ref() else { return };
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MOST) {
        let _ = std::fs::remove_file(path);
    }
    let seconds = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
    let opened = std::fs::OpenOptions::new().create(true).append(true).open(path);
    if let Ok(mut file) = opened {
        let _ = writeln!(file, "{seconds} {line}");
    }
}

/// Notes what the PC brings to an encode, once, so that every later note can be read against it.
pub fn note_hardware() {
    note(format_args!(
        "gpu {}",
        crate::vulkan::name().unwrap_or_else(|| "unknown".to_owned())
    ));
}
