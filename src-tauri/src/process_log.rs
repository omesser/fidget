//! Process diagnostics: stderr and panics, rotated in the data folder.
//!
//! Packaged builds have no console. This file is what those lines become. It is
//! not the Action Log. That file is JSONL Harness events with a different
//! contract.
//!
//! ## Growth policy
//!
//! Written through [`crate::rotating_log`], at the Action Log's limits: 2 MB per
//! file, 10 rotated files kept. Files are `process.log`, `process.log.1`, ...,
//! `process.log.10`. Ceiling is ~22 MB.
//!
//! Write failures drop. A diagnostic that blocks the app is worse than a
//! missing line. Rate-limited error reporting (once per 60s) avoids storms.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The log file name, in the data folder.
pub const FILE: &str = "process.log";

/// The log as it stands now, for anything that opens it rather than writes it.
///
/// Rotated siblings get no accessor: the current file is what a user wants after a crash.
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

/// Install the panic hook and redirect stderr, `eprintln!` included, to the
/// process log. Safe to call more than once; call it before anything can panic.
pub fn init() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            append(&format!("panic: {info}"));
            previous(info);
        }));

        #[cfg(unix)]
        start_stderr_capture_unix();
        #[cfg(windows)]
        start_stderr_capture_windows();
    });
}

/// Append one timestamped line to the process log in the data folder.
///
/// Failures drop so a diagnostic never blocks the app.
pub fn append(msg: &str) {
    append_to(&fidget_core::paths::data_dir(), msg);
}

/// Write to the process log always, and to stderr in debug builds, where the
/// developer's terminal still wants the line. Release packages have no console.
#[macro_export]
macro_rules! eprintln_and_log {
    ($($arg:tt)*) => {{
        let msg = format!($($arg)*);
        #[cfg(debug_assertions)]
        {
            eprintln!("{msg}");
        }
        $crate::process_log::append(&msg);
    }};
}

fn append_to(dir: &Path, msg: &str) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    // Panic payloads and stderr dumps embed newlines. One append must stay
    // one rotation unit or BytesSurpassed cannot keep a line whole.
    let message = msg.replace(['\n', '\r'], " ");
    let line = format!("{ts} {message}");

    // init() can run before anything else creates the data folder. A startup panic
    // still has to land somewhere.
    if let Err(e) = std::fs::create_dir_all(dir) {
        report_error(&format!("process_log: failed to create dir: {e}"));
        return;
    }

    let log_path = dir.join(FILE);
    if let Err(e) =
        crate::rotating_log::append_line(&log_path, MAX_SIZE_BYTES, RETENTION_COUNT, &line)
    {
        report_error(&format!("process_log: failed to write line: {e}"));
    }
}

/// Rate-limit error reports so a write loop cannot storm stderr.
fn report_error(msg: &str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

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

#[cfg(unix)]
fn start_stderr_capture_unix() {
    use std::io::BufRead;
    use std::os::unix::io::FromRawFd;

    // SAFETY: `pipe` fills two valid FDs on success; we return before using them on failure.
    let pipe_result = unsafe {
        let mut fds = [0; 2];
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return;
        }
        (fds[0], fds[1])
    };

    let (read_fd, write_fd) = pipe_result;

    #[cfg(debug_assertions)]
    // SAFETY: dup duplicates a live stderr FD opened by the runtime.
    let original_stderr = unsafe { libc::dup(libc::STDERR_FILENO) };

    // SAFETY: write_fd came from our pipe; dup2 installs it as stderr and we close the spare end.
    unsafe {
        libc::dup2(write_fd, libc::STDERR_FILENO);
        libc::close(write_fd);
    }

    std::thread::spawn(move || {
        // SAFETY: read_fd is the pipe read end; this thread owns it until the loop finishes.
        let reader = unsafe { std::fs::File::from_raw_fd(read_fd) };
        let reader = std::io::BufReader::new(reader);

        for line in reader.lines().map_while(Result::ok) {
            append(&line);

            #[cfg(debug_assertions)]
            // SAFETY: original_stderr is a dup of stderr; forget avoids closing the shared FD.
            unsafe {
                use std::io::Write;
                let mut stderr = std::fs::File::from_raw_fd(original_stderr);
                let _ = writeln!(stderr, "{}", line);
                std::mem::forget(stderr);
            }
        }
    });
}

#[cfg(windows)]
fn start_stderr_capture_windows() {
    use std::io::BufRead;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Pipes::CreatePipe;

    unsafe {
        let mut read_handle: HANDLE = INVALID_HANDLE_VALUE;
        let mut write_handle: HANDLE = INVALID_HANDLE_VALUE;

        if CreatePipe(&mut read_handle, &mut write_handle, std::ptr::null_mut(), 0) == 0 {
            return;
        }

        #[cfg(debug_assertions)]
        let original_stderr = {
            // Inside the block on purpose: release builds compile the block
            // out, and imports hoisted to the fn turn unused there.
            use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS};
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            let stderr_handle = windows_sys::Win32::System::Console::GetStdHandle(
                windows_sys::Win32::System::Console::STD_ERROR_HANDLE,
            );
            let mut dup: HANDLE = INVALID_HANDLE_VALUE;
            DuplicateHandle(
                GetCurrentProcess(),
                stderr_handle,
                GetCurrentProcess(),
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            );
            std::fs::File::from_raw_handle(dup as _)
        };

        windows_sys::Win32::System::Console::SetStdHandle(
            windows_sys::Win32::System::Console::STD_ERROR_HANDLE,
            write_handle,
        );

        let reader = std::fs::File::from_raw_handle(read_handle as _);

        std::thread::spawn(move || {
            let reader = std::io::BufReader::new(reader);

            for line in reader.lines().map_while(Result::ok) {
                append(&line);

                #[cfg(debug_assertions)]
                {
                    use std::io::Write;
                    let mut stderr = &original_stderr;
                    let _ = writeln!(stderr, "{}", line);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Every writer and reader must land on one file.
    #[test]
    fn the_log_sits_in_the_data_dir() {
        let opened = current_path();

        assert_eq!(opened.file_name().unwrap(), FILE);
        assert_eq!(
            opened.parent().unwrap(),
            fidget_core::paths::data_dir(),
            "the data folder, not a temp copy"
        );
    }

    #[test]
    fn append_writes_a_timestamped_line() {
        let dir = tempfile::tempdir().unwrap();

        append_to(dir.path(), "hello from process log");

        let content = fs::read_to_string(dir.path().join(FILE)).expect("the log file exists");
        let line = content
            .lines()
            .next()
            .expect("append writes one line")
            .to_string();
        let (ts, message) = line
            .split_once(' ')
            .expect("a line is a unix timestamp, a space, then the message");
        let ts: u64 = ts
            .parse()
            .expect("the timestamp is seconds since the epoch");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());

        assert_eq!(message, "hello from process log");
        assert!(
            ts <= now && now.saturating_sub(ts) < 60,
            "timestamp {ts} is within a minute of now {now}"
        );
        assert!(content.ends_with('\n'), "the line is terminated");
    }

    #[test]
    fn a_message_with_newlines_stays_one_line() {
        let dir = tempfile::tempdir().unwrap();

        append_to(dir.path(), "hello\nworld\r\nagain");

        let content = fs::read_to_string(dir.path().join(FILE)).unwrap();
        let lines: Vec<&str> = content.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(lines.len(), 1, "one append is one physical line");
        let message = lines[0].split_once(' ').map(|(_, rest)| rest).unwrap();
        assert_eq!(message, "hello world  again");
    }

    /// The rotation itself is `rotating_log`'s suite; this checks the process
    /// log's own name and cap reach it.
    #[test]
    fn the_log_rotates_under_its_own_name_past_its_cap() {
        let dir = tempfile::tempdir().unwrap();

        let large_line = "x".repeat(1024);
        for i in 0..=MAX_SIZE_BYTES / 1024 {
            append_to(dir.path(), &format!("{i} {large_line}"));
        }

        let backup = fs::read_to_string(dir.path().join(format!("{FILE}.1"))).unwrap();
        let first = backup.lines().next().unwrap();
        assert!(
            first.split_once(' ').unwrap().1.starts_with("0 x"),
            "the first line rotated into .1"
        );
        assert!(
            fs::metadata(dir.path().join(FILE)).unwrap().len() < MAX_SIZE_BYTES as u64,
            "the current file restarted after the cap"
        );
    }
}
