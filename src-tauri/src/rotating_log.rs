//! The rotating appender behind the Action Log and the process log.
//!
//! Each log passes its own path, size cap and kept-file count. Files are
//! `<path>`, `<path>.1`, ..., `<path>.<keep>`: when a write pushes the current
//! file past the cap, it moves to `.1`, older files cascade, and the oldest drops.
//!
//! **ContentLimit::BytesSurpassed** is used instead of `ContentLimit::Bytes`:
//! `Bytes(n)` can split a single write mid-string (documented behavior), which
//! breaks a line. `BytesSurpassed(n)` only rotates *after* a write that pushes
//! past the limit, keeping lines whole.
//!
//! **Thread-safety**: both logs append from many threads. One long-lived
//! `FileRotate` per log path is cached behind a `Mutex`; all writes go through
//! that locked handle so rotation does not race.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use file_rotate::compression::Compression;
use file_rotate::suffix::AppendCount;
use file_rotate::{ContentLimit, FileRotate};

/// Built on first use, outside the map's lock: `FileRotate::new` can panic, and
/// the panic hook writes to the process log through this same map.
type RotatorCell = Arc<OnceLock<Mutex<FileRotate<AppendCount>>>>;

/// One cell per log path. Concurrent `FileRotate::new` plus rotate would race
/// the rename cascade.
static ROTATORS: OnceLock<Mutex<HashMap<PathBuf, RotatorCell>>> = OnceLock::new();

/// Append `line` and a newline to the log at `path`, rotating past `max_bytes`
/// and keeping `keep` rotated files. The first call for a path fixes its limits.
pub fn append_line(path: &Path, max_bytes: usize, keep: usize, line: &str) -> std::io::Result<()> {
    let cell = ROTATORS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(path.to_path_buf())
        .or_default()
        .clone();
    let rotator = cell.get_or_init(|| {
        Mutex::new(FileRotate::new(
            path,
            AppendCount::new(keep),
            ContentLimit::BytesSurpassed(max_bytes),
            Compression::None,
            None,
        ))
    });

    let mut rotator = rotator.lock().unwrap_or_else(PoisonError::into_inner);
    writeln!(rotator, "{line}")?;
    rotator.flush()
}

/// Minimum seconds between two stderr reports of one log's write failures.
const REPORT_INTERVAL_SECS: u64 = 60;

/// One log's write failures on stderr, at most once per [`REPORT_INTERVAL_SECS`]
/// so a failing write loop cannot storm it. Each log keeps its own.
#[derive(Default)]
pub struct FailureReports(Mutex<Option<u64>>);

impl FailureReports {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Print `msg` to stderr unless this log reported within the interval.
    pub fn report(&self, msg: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if admit(&mut self.0.lock().unwrap(), now) {
            eprintln!("{msg}");
        }
    }
}

/// Whether a failure at `now` is reported, given when the last report was.
fn admit(last_report: &mut Option<u64>, now: u64) -> bool {
    let due = last_report.is_none_or(|last| now.saturating_sub(last) >= REPORT_INTERVAL_SECS);
    if due {
        *last_report = Some(now);
    }
    due
}

#[cfg(test)]
mod tests;
