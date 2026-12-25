//! File + optional console logger. Writes UTF-8 to
//! `%LOCALAPPDATA%\OpenCode-SparkProxy\watcher.log` with simple rotation.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::util;

const MAX_LOG_BYTES: u64 = 2_000_000;

static CONSOLE: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<()> = Mutex::new(());

pub fn init(console: bool) {
    CONSOLE.store(console, Ordering::Relaxed);
    let _ = fs::create_dir_all(util::data_dir());
}

pub fn write(level: &str, msg: &str) {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let line = format!("{} {} {}\n", util::local_stamp(), level, msg);
    let path = util::log_file();
    let _ = fs::create_dir_all(util::data_dir());
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_BYTES {
            let old = path.with_extension("log.1");
            let _ = fs::remove_file(&old);
            let _ = fs::rename(&path, &old);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
    if CONSOLE.load(Ordering::Relaxed) {
        // Best-effort console output; never panic on encoding issues.
        use std::io::Write as _;
        let mut out = std::io::stdout();
        let _ = out.write_all(line.as_bytes());
        let _ = out.flush();
    }
}

macro_rules! info {
    ($($arg:tt)*) => { $crate::log::write("INFO", &format!($($arg)*)) };
}
macro_rules! warning {
    ($($arg:tt)*) => { $crate::log::write("WARN", &format!($($arg)*)) };
}
macro_rules! error {
    ($($arg:tt)*) => { $crate::log::write("ERROR", &format!($($arg)*)) };
}
#[allow(unused_imports)]
pub(crate) use {error, info, warning};
