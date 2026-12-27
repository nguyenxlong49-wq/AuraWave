use crate::models::SharedState;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_WRITE_LOCK: Mutex<()> = Mutex::new(());
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MB rotating log cap

pub fn write_log_line(log_path: &Path, level: &str, message: &str) {
    let _guard = LOG_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(log_path) {
        if meta.len() > MAX_LOG_BYTES {
            let rotated = log_path.with_extension("log.old");
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(log_path, &rotated);
        }
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
        let clean_msg: String = message
            .chars()
            .filter(|c| *c != '\r' && *c != '\n')
            .take(600)
            .collect();
        let _ = writeln!(file, "[{}] [{}] {}", ts, level, clean_msg);
    }
}

pub fn info(state: &SharedState, msg: impl AsRef<str>) {
    write_log_line(&state.log_file_path, "INFO", msg.as_ref());
}

pub fn warn(state: &SharedState, msg: impl AsRef<str>) {
    write_log_line(&state.log_file_path, "WARN", msg.as_ref());
}

#[allow(dead_code)]
pub fn error(state: &SharedState, msg: impl AsRef<str>) {
    write_log_line(&state.log_file_path, "ERROR", msg.as_ref());
}
