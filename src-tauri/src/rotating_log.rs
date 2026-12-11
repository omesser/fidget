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
use std::sync::{Arc, Mutex, OnceLock};

use file_rotate::compression::Compression;
use file_rotate::suffix::AppendCount;
use file_rotate::{ContentLimit, FileRotate};

type RotatorHandle = Arc<Mutex<FileRotate<AppendCount>>>;

/// Cached FileRotate instances, one per log path.
///
/// Concurrent `FileRotate::new` plus rotate would race the rename cascade.
static ROTATORS: OnceLock<Mutex<HashMap<PathBuf, RotatorHandle>>> = OnceLock::new();

/// Append `line` and a newline to the log at `path`, rotating past `max_bytes`
/// and keeping `keep` rotated files. The first call for a path fixes its limits.
pub fn append_line(path: &Path, max_bytes: usize, keep: usize, line: &str) -> std::io::Result<()> {
    let rotators = ROTATORS.get_or_init(|| Mutex::new(HashMap::new()));
    let rotator_arc = rotators
        .lock()
        .unwrap()
        .entry(path.to_path_buf())
        .or_insert_with(|| {
            Arc::new(Mutex::new(FileRotate::new(
                path,
                AppendCount::new(keep),
                ContentLimit::BytesSurpassed(max_bytes),
                Compression::None,
                None,
            )))
        })
        .clone();

    let mut rotator = rotator_arc.lock().unwrap();
    writeln!(rotator, "{line}")?;
    rotator.flush()
}

#[cfg(test)]
mod tests;
