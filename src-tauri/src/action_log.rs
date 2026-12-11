//! The Action Log: one JSON line per thing the attached Harness did.
//!
//! Append-only, in the data folder beside settings. It points at the Harness's
//! own session (session id, tool call ids) rather than copying a transcript,
//! which is what GLOSSARY.md asks of it. Settings → Development opens the
//! current file in the user's editor, and `tail -f` is the other way to read it.
//!
//! ## Growth policy
//!
//! Written through [`fidget::rotating_log`] at 2 MB per file with 10 rotated
//! files kept: `action-log.jsonl`, `action-log.jsonl.1`, ..., `action-log.jsonl.10`,
//! a ~22 MB ceiling. Rotation keeps every JSONL line whole.
//!
//! Write failures (including rotation failures) are dropped: the log explains
//! the character after the fact and must never block a Director turn. Rate-limited
//! error reporting (max once per 60s) warns operators without log storms.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

pub const FILE: &str = "action-log.jsonl";

/// The log as it stands now, for anything that opens it rather than writes it.
///
/// Rotated siblings get no accessor: the current file is what a user wants after a session.
pub fn current_path() -> PathBuf {
    fidget_core::paths::data_dir().join(FILE)
}

/// The size bound per log file, in bytes.
///
/// K=10 retention is 11 files, so the disk ceiling is ~22 MB (11 × 2 MB).
const MAX_SIZE_BYTES: usize = 2 * 1024 * 1024;

/// How many rotated files to keep (plus the current file = K+1 total).
const RETENTION_COUNT: usize = 10;

/// Minimum seconds between error reports, to avoid log storms.
const ERROR_REPORT_INTERVAL_SECS: u64 = 60;

/// Rate-limited error state: last error timestamp and consecutive failure count.
static ERROR_STATE: Mutex<Option<(u64, u64)>> = Mutex::new(None);

/// Write one event. Failed writes drop so a turn is never blocked.
///
/// ponytail: seconds since the epoch, so no date crate.
pub fn append(dir: &Path, event: &str, mut fields: Value) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    if let Some(object) = fields.as_object_mut() {
        object.insert("event".into(), json!(event));
        object.insert("ts".into(), json!(ts));
    }

    let log_path = dir.join(FILE);

    // Format JSON to string before writing to avoid serde_json Display issues
    let line = match serde_json::to_string(&fields) {
        Ok(s) => s,
        Err(e) => {
            report_error(&format!("action_log: failed to serialize JSON: {e}"));
            return;
        }
    };

    if let Err(e) =
        fidget::rotating_log::append_line(&log_path, MAX_SIZE_BYTES, RETENTION_COUNT, &line)
    {
        report_error(&format!("action_log: failed to write event: {e}"));
    }
}

/// Rate-limit error reports so a write loop cannot storm stderr.
fn report_error(msg: &str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    fidget::process_log::append(msg);

    let mut state = ERROR_STATE.lock().unwrap();
    let should_report = match *state {
        None => {
            *state = Some((now, 1));
            true
        }
        Some((last_ts, count)) => {
            let elapsed = now.saturating_sub(last_ts);
            if elapsed >= ERROR_REPORT_INTERVAL_SECS {
                *state = Some((now, 1));
                true
            } else {
                *state = Some((last_ts, count + 1));
                false
            }
        }
    };

    if should_report {
        if let Some((_, count)) = *state {
            if count > 1 {
                eprintln!("{msg} ({count} consecutive failures)");
            } else {
                eprintln!("{msg}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The tray row and every writer must land on one file. Two callers joining
    /// the same name are two places for it to stop being the same name.
    #[test]
    fn the_log_the_tray_opens_sits_in_the_data_dir() {
        let opened = current_path();

        assert_eq!(opened.file_name().unwrap(), FILE);
        assert_eq!(
            opened.parent().unwrap(),
            fidget_core::paths::data_dir(),
            "the data folder, not a temp copy"
        );
    }

    /// The rotation itself is `rotating_log`'s suite; this checks the Action Log's
    /// own name and cap reach it.
    #[test]
    fn the_log_rotates_under_its_own_name_past_its_cap() {
        let dir = tempfile::tempdir().unwrap();

        let large_line = "x".repeat(1024);
        for i in 0..=MAX_SIZE_BYTES / 1024 {
            append(
                dir.path(),
                "large",
                json!({"index": i, "data": &large_line}),
            );
        }

        let backup = fs::read_to_string(dir.path().join(format!("{FILE}.1"))).unwrap();
        let first: Value = serde_json::from_str(backup.lines().next().unwrap()).unwrap();
        assert_eq!(first["index"], 0, "the first event rotated into .1");
        assert!(
            fs::metadata(dir.path().join(FILE)).unwrap().len() < MAX_SIZE_BYTES as u64,
            "the current file restarted after the cap"
        );
    }
}
