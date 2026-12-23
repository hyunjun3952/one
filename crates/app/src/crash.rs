//! Failures the user would otherwise not see. The release build has no console, so an error before the window
//! opens and a panic that ends the app went nowhere: the app closed, or never appeared, without a word.
use std::any::Any;
use std::io::Write as _;
use std::path::{Path, PathBuf};

pub(crate) const LOG: &str = "panic.log";
const LOG_MAX: u64 = 1 << 20;

pub(crate) fn record_panics(data: &Path) {
    let log = data.join(LOG);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let said = entry(now, std::thread::current().name(), &info.to_string(), &backtrace);
        let _ = append(&log, &said);
    }));
}

fn entry(now: u64, thread: Option<&str>, what: &str, backtrace: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let thread = thread.unwrap_or("unnamed");
    format!("--- one {version}, {now} (seconds since 1970, UTC), thread {thread}\n{what}\n{backtrace}\n")
}

fn append(log: &Path, entry: &str) -> std::io::Result<()> {
    if std::fs::metadata(log).is_ok_and(|m| m.len() > LOG_MAX) {
        std::fs::remove_file(log)?;
    }
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?
        .write_all(entry.as_bytes())
}

fn failure_message(why: &str, log: Option<&Path>) -> String {
    match log {
        Some(log) => format!("one에 문제가 생겨 종료합니다.\n\n{why}\n\n기록: {}", log.display()),
        None => format!("one을 시작하지 못했습니다.\n\n{why}"),
    }
}

pub(crate) fn payload_text(payload: &Box<dyn Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "알 수 없는 오류".to_owned())
}

fn tell(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("one")
        .set_description(text)
        .show();
}

pub(crate) fn shown(data: PathBuf, run: impl FnOnce() -> anyhow::Result<()>) -> anyhow::Result<()> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => {
            tell(&failure_message(&format!("{e:#}"), None));
            Err(e)
        }
        Err(payload) => {
            tell(&failure_message(&payload_text(&payload), Some(&data.join(LOG))));
            std::panic::resume_unwind(payload)
        }
    }
}

#[cfg(test)]
#[path = "tests/crash.rs"]
mod tests;
