//! A log file next to the settings. The app has no console to print to.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 512 * 1024;

struct Logger(Mutex<File>);

static LOGGER: OnceLock<Logger> = OnceLock::new();

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        // Libraries log plenty of their own; keep ours and anything that failed.
        let ours = record.target().starts_with("audiodual");
        if !self.enabled(record.metadata()) || !(ours || record.level() <= log::Level::Warn) {
            return;
        }
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut file = self.0.lock().unwrap();
        // Nowhere left to report a failing log write.
        let _ = writeln!(file, "{seconds} {} {}", record.level(), record.args());
    }

    fn flush(&self) {}
}

/// Starts logging, emptying the file first if it has grown large.
pub fn start(folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join("app.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        std::fs::remove_file(&path)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    log::set_logger(LOGGER.get_or_init(|| Logger(Mutex::new(file)))).map_err(|e| e.to_string())?;
    log::set_max_level(log::LevelFilter::Info);
    std::panic::set_hook(Box::new(|panic| log::error!("crash: {panic}")));
    Ok(())
}
