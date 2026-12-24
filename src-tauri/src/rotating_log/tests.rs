use super::*;
use std::fs;

/// The limits both logs pass today, so this suite checks the shipped policy.
const MAX_SIZE_BYTES: usize = 2 * 1024 * 1024;
const RETENTION_COUNT: usize = 10;
const FILE: &str = "test.log";

fn append(dir: &Path, line: &str) {
    append_line(&dir.join(FILE), MAX_SIZE_BYTES, RETENTION_COUNT, line).expect("append");
}

fn log_paths(dir: &Path) -> Vec<PathBuf> {
    let mut paths = vec![dir.join(FILE)];
    for n in 1..=RETENTION_COUNT {
        paths.push(dir.join(format!("{FILE}.{n}")));
    }
    paths
}

fn existing_log_paths(dir: &Path) -> Vec<PathBuf> {
    log_paths(dir)
        .into_iter()
        .filter(|path| path.exists())
        .collect()
}

#[test]
fn a_small_log_is_not_rotated() {
    let dir = tempfile::tempdir().unwrap();

    for i in 0..10 {
        append(dir.path(), &format!("line {i}"));
    }

    let log = dir.path().join(FILE);
    assert!(log.exists(), "the log file exists");
    assert!(
        fs::metadata(&log).unwrap().len() < MAX_SIZE_BYTES as u64,
        "the log is well under the rotation threshold"
    );
    assert!(
        !dir.path().join(format!("{FILE}.1")).exists(),
        "no backup was created"
    );
}

#[test]
fn a_large_log_is_rotated_when_it_surpasses_max_size() {
    let dir = tempfile::tempdir().unwrap();

    let large_line = "x".repeat(1024);
    for i in 0..2500 {
        append(dir.path(), &format!("{i} {large_line}"));
    }

    let backup_1 = dir.path().join(format!("{FILE}.1"));
    assert!(backup_1.exists(), "a .1 backup was created after rotation");

    // BytesSurpassed rotates after a write that pushes past the limit,
    // so the current file can be slightly over MAX_SIZE_BYTES
    let current_size = fs::metadata(dir.path().join(FILE)).unwrap().len();
    assert!(
        current_size < (MAX_SIZE_BYTES as u64) * 2,
        "the current log is under 2×MAX_SIZE_BYTES: {current_size} bytes"
    );
    assert!(
        fs::read_to_string(&backup_1).unwrap().starts_with("0 xxxx"),
        "the .1 backup contains early events"
    );
}

#[test]
fn rotation_keeps_k_files_and_drops_oldest() {
    let dir = tempfile::tempdir().unwrap();

    let large_line = "x".repeat(1024);
    for i in 0..15_000 {
        append(dir.path(), &format!("{i} {large_line}"));
    }

    let existing = existing_log_paths(dir.path());
    assert!(!existing.is_empty(), "at least the current log exists");
    assert!(
        existing.len() <= RETENTION_COUNT + 1,
        "no more than K+1 files: found {} files",
        existing.len()
    );

    let beyond_k = dir.path().join(format!("{FILE}.{}", RETENTION_COUNT + 1));
    assert!(!beyond_k.exists(), "no file beyond K retention");
}

#[test]
fn a_line_stays_whole_after_rotation() {
    let dir = tempfile::tempdir().unwrap();

    let large_line = "x".repeat(1024);
    for i in 0..2500 {
        append(
            dir.path(),
            &format!(r#"{{"index":{i},"data":"{large_line}"}}"#),
        );
    }

    for path in existing_log_paths(dir.path()) {
        let content = fs::read_to_string(&path).unwrap();

        for (i, line) in content.lines().enumerate() {
            // writeln! can split the newline into its own write, which may land
            // in the next file after a rotation and leave it an empty first line.
            if line.is_empty() {
                continue;
            }
            serde_json::from_str::<serde_json::Value>(line).unwrap_or_else(|e| {
                panic!(
                    "line {i} in {} is not a whole JSON line: {e}\nLine content: {}",
                    path.display(),
                    if line.len() > 200 { &line[..200] } else { line }
                );
            });
        }
    }
}

#[test]
fn concurrent_appends_all_land() {
    let dir = tempfile::tempdir().unwrap();
    let threads = 8usize;
    let per_thread = 100usize;

    std::thread::scope(|scope| {
        for thread in 0..threads {
            let path = dir.path();
            scope.spawn(move || {
                for i in 0..per_thread {
                    append(path, &format!("thread-{thread}-msg-{i}"));
                }
            });
        }
    });

    let mut body = String::new();
    for path in existing_log_paths(dir.path()) {
        body.push_str(&fs::read_to_string(path).unwrap());
    }
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(
        lines.len(),
        threads * per_thread,
        "every concurrent append is one line"
    );

    for thread in 0..threads {
        for i in 0..per_thread {
            let needle = format!("thread-{thread}-msg-{i}");
            assert!(lines.contains(&needle.as_str()), "missing {needle}");
        }
    }
}

#[test]
fn sustained_append_storm_stays_within_disk_bound() {
    let dir = tempfile::tempdir().unwrap();

    let line = "x".repeat(200);
    for i in 0..30_000 {
        append(dir.path(), &format!("{i} {line}"));
    }

    let total_size: u64 = existing_log_paths(dir.path())
        .iter()
        .map(|path| fs::metadata(path).map_or(0, |m| m.len()))
        .sum();

    // BytesSurpassed rotates after a write that pushes past the limit,
    // so each file can be at most MAX_SIZE_BYTES + one max line. Bound:
    // (K+1) * (MAX_SIZE + 250).
    let headroom_per_file = 250;
    let bound = ((RETENTION_COUNT + 1) as u64) * ((MAX_SIZE_BYTES as u64) + headroom_per_file);
    assert!(
        total_size <= bound,
        "total disk footprint {total_size} bytes is within ~(K+1)*MAX_SIZE+headroom bound ({bound} bytes)"
    );
}

/// file-rotate panics when it cannot create a log's directory. That must not
/// stop the other log, which is where the panic hook writes the panic.
#[test]
fn a_log_that_cannot_open_leaves_the_other_log_writing() {
    let dir = tempfile::tempdir().unwrap();
    let not_a_dir = dir.path().join("file");
    fs::write(&not_a_dir, "").unwrap();

    let broken = std::panic::catch_unwind(|| {
        append_line(
            &not_a_dir.join(FILE),
            MAX_SIZE_BYTES,
            RETENTION_COUNT,
            "lost",
        )
    });
    assert!(broken.is_err(), "file-rotate panics on a missing directory");

    append(dir.path(), "still logging");
    assert!(fs::read_to_string(dir.path().join(FILE))
        .unwrap()
        .contains("still logging"));
}

#[test]
fn the_first_failure_is_reported() {
    let mut last = None;

    assert!(admit(&mut last, 1_000));
    assert_eq!(last, Some(1_000));
}

#[test]
fn failures_inside_the_interval_are_not_reported_and_keep_its_start() {
    let mut last = Some(1_000);

    assert!(!admit(&mut last, 1_000));
    assert!(!admit(&mut last, 1_000 + REPORT_INTERVAL_SECS - 1));
    assert_eq!(
        last,
        Some(1_000),
        "a silent failure does not push the next report out"
    );
}

#[test]
fn a_failure_one_interval_on_is_reported_and_starts_the_next() {
    let mut last = Some(1_000);

    assert!(admit(&mut last, 1_000 + REPORT_INTERVAL_SECS));
    assert_eq!(last, Some(1_000 + REPORT_INTERVAL_SECS));
}

/// A clock stepped backwards must not report every failure until it catches up.
#[test]
fn a_clock_that_went_backwards_stays_inside_the_interval() {
    let mut last = Some(1_000);

    assert!(!admit(&mut last, 10));
}
