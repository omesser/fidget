//! One end-to-end scenario from `scripts/scenarios/`, with the binaries its
//! `Usage` line names built and passed in. Without `--go` the script prints
//! its takeover header and exits 2, which is this contract's skip.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::contract::{Outcome, RunReport};

const TEST_BINARY: &str = "<fidget test binary>";

/// One platform's script for a scenario name.
struct Leaf {
    path: PathBuf,
    text: String,
}

/// A scenario name and the host scripts that implement it.
/// macOS is `name.macos.sh`, X11 is `name.x11.sh`, Windows is `name.win.ps1`.
struct IndexedScenario {
    name: String,
    macos: Option<Leaf>,
    linux: Option<Leaf>,
    windows: Option<Leaf>,
}

impl IndexedScenario {
    fn leaf(&self, os: &str) -> Option<&Leaf> {
        match os {
            "macos" => self.macos.as_ref(),
            "linux" => self.linux.as_ref(),
            "windows" => self.windows.as_ref(),
            _ => None,
        }
    }

    /// Header to print when there is no go-ahead. Prefer this host's script,
    /// then macOS, then whichever leaf exists.
    fn header_text(&self, os: &str) -> &str {
        self.leaf(os)
            .or(self.macos.as_ref())
            .or(self.linux.as_ref())
            .or(self.windows.as_ref())
            .map(|leaf| leaf.text.as_str())
            .unwrap_or("")
    }
}

fn host_label(os: &str) -> &str {
    match os {
        "linux" => "X11",
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    }
}

/// `thinking-row.macos.sh` is macOS, `thinking-row.x11.sh` is X11, `thinking-row.win.ps1` is Windows.
fn scenario_file(file_name: &str) -> Option<(String, &'static str)> {
    if let Some(name) = file_name.strip_suffix(".x11.sh") {
        return Some((name.to_string(), "linux"));
    }
    if let Some(name) = file_name.strip_suffix(".win.ps1") {
        return Some((name.to_string(), "windows"));
    }
    if let Some(name) = file_name.strip_suffix(".macos.sh") {
        return Some((name.to_string(), "macos"));
    }
    None
}

/// Run the scenario `name`, taking over the GUI only when `go` is set.
pub fn run(repo_root: &Path, name: &str, go: bool, extra: &[String], report: &mut RunReport) {
    let dir = repo_root.join("scripts/scenarios");
    let known = index_scenarios(&dir);
    let Some(scenario) = known.iter().find(|s| s.name == name) else {
        let names: Vec<&str> = known.iter().map(|s| s.name.as_str()).collect();
        report.check(
            Outcome::Error,
            "scenario",
            &format!("no scenario {name}; known: {}", names.join(", ")),
        );
        return;
    };

    let os = std::env::consts::OS;
    if !go {
        let header = parse_scenario_header(scenario.header_text(os));
        report.say(&header);
        report.check(
            Outcome::Skip,
            name,
            "printed the takeover header; post it, and rerun with --go once the owner says go",
        );
        return;
    }

    let Some(leaf) = scenario.leaf(os) else {
        report.check(
            Outcome::Skip,
            "scenario",
            &format!("no {} scenario {name}", host_label(os)),
        );
        return;
    };

    let Some(binaries) = binaries(repo_root, leaf.text.contains(TEST_BINARY), report) else {
        return;
    };

    let mut script = script_command(&leaf.path);
    script
        .arg("--go")
        .args(binaries)
        .args(extra)
        .current_dir(repo_root);

    let (outcome, detail) = match report.exec(&mut script, None) {
        Some(0) => (Outcome::Pass, "passed".to_string()),
        Some(1) => (
            Outcome::Fail,
            "failed; the script names its evidence".to_string(),
        ),
        Some(2) => (Outcome::Skip, "the script skipped".to_string()),
        Some(c) => (Outcome::Error, format!("exited {c}")),
        None => (Outcome::Error, "could not run bash".to_string()),
    };
    report.check(outcome, name, &detail);
}

/// Parse the scenario header from script text. Extracts consecutive comment
/// lines after the shebang, stripping leading `#` and optional space.
fn parse_scenario_header(text: &str) -> String {
    let lines = text.lines().skip(1);
    let mut header = Vec::new();
    for line in lines {
        if line.starts_with('#') {
            let content = line
                .strip_prefix("# ")
                .unwrap_or_else(|| line.strip_prefix('#').unwrap_or(line));
            header.push(content);
        } else if !line.trim().is_empty() {
            break;
        }
    }
    header.join("\n")
}

/// Leaves live in `ci/` (a CI job runs them) or `manual-only/` (not yet proven
/// by an automatic run); `helpers/` and `fixtures/` sit beside them.
const LEAF_DIRS: [&str; 2] = ["ci", "manual-only"];

/// Every scenario name under `dir`'s leaf folders, sorted, with each host leaf
/// that has a `# Scenario:` header.
fn index_scenarios(dir: &Path) -> Vec<IndexedScenario> {
    let mut by_name: BTreeMap<String, IndexedScenario> = BTreeMap::new();
    let entries = LEAF_DIRS
        .iter()
        .filter_map(|sub| fs::read_dir(dir.join(sub)).ok())
        .flatten();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((name, host)) = scenario_file(file_name) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if !text.lines().any(|line| line.starts_with("# Scenario:")) {
            continue;
        }
        let slot = by_name
            .entry(name.clone())
            .or_insert_with(|| IndexedScenario {
                name,
                macos: None,
                linux: None,
                windows: None,
            });
        let leaf = Leaf { path, text };
        match host {
            "macos" => slot.macos = Some(leaf),
            "linux" => slot.linux = Some(leaf),
            "windows" => slot.windows = Some(leaf),
            _ => {}
        }
    }
    by_name.into_values().collect()
}

fn script_command(path: &Path) -> Command {
    if path.extension().and_then(|ext| ext.to_str()) == Some("ps1") {
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        cmd.arg(path);
        cmd
    } else {
        let mut cmd = Command::new("bash");
        cmd.arg(path);
        cmd
    }
}

/// The app binary, then the test binary when the scenario takes one.
fn binaries(repo_root: &Path, wants_test: bool, report: &mut RunReport) -> Option<Vec<PathBuf>> {
    report.say("scenario: building fidget");
    let mut build = crate::paths::cargo(repo_root);
    build.args(["build", "-p", "fidget"]);
    if report.exec(&mut build, None) != Some(0) {
        report.check(
            Outcome::Error,
            "cargo build",
            "cargo build -p fidget failed",
        );
        return None;
    }
    let mut found = vec![repo_root.join("target/debug/fidget")];
    if wants_test {
        report.say("scenario: building the fixture Harness test binary");
        let out = crate::paths::cargo(repo_root)
            .args(["test", "-p", "fidget", "--no-run", "--message-format=json"])
            .output();
        match out
            .ok()
            .and_then(|out| test_binary(&String::from_utf8_lossy(&out.stdout)))
        {
            Some(path) => found.push(path),
            None => {
                report.check(
                    Outcome::Error,
                    "test binary",
                    "cargo test -p fidget --no-run named no fidget test binary",
                );
                return None;
            }
        }
    }
    Some(found)
}

/// The `fidget` bin's test executable from `cargo --message-format=json`
/// output. It holds `harness::tests::fake_acp_agent`, the fixture Harness.
fn test_binary(messages: &str) -> Option<PathBuf> {
    messages.lines().find_map(|line| {
        let message: serde_json::Value = serde_json::from_str(line).ok()?;
        let target = &message["target"];
        let is_bin = target["kind"].as_array()?.iter().any(|k| k == "bin");
        if message["profile"]["test"] != true || !is_bin || target["name"] != "fidget" {
            return None;
        }
        Some(PathBuf::from(message["executable"].as_str()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_binary_is_the_fidget_bins_test_executable() {
        let messages = [
            r#"{"reason":"compiler-artifact","target":{"kind":["lib"],"name":"fidget_core"},"profile":{"test":true},"executable":"/t/deps/fidget_core-1"}"#,
            r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"fidget"},"profile":{"test":false},"executable":"/t/fidget"}"#,
            r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"fidget"},"profile":{"test":true},"executable":"/t/deps/fidget-5ec"}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");

        assert_eq!(
            test_binary(&messages),
            Some(PathBuf::from("/t/deps/fidget-5ec"))
        );
    }

    #[test]
    fn no_fidget_test_executable_is_none() {
        let messages = r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"fidget"},"profile":{"test":true},"executable":null}"#;

        assert_eq!(test_binary(messages), None);
    }

    #[test]
    fn an_x11_suffix_is_the_linux_leaf_not_a_second_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("ci")).unwrap();
        fs::write(
            dir.path().join("ci/thinking-row.macos.sh"),
            "# Scenario: thinking-row (macOS)\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("ci/thinking-row.x11.sh"),
            "# Scenario: thinking-row (X11)\n",
        )
        .unwrap();
        fs::write(dir.path().join("ci/fixture-harness.sh"), "#!/bin/sh\n").unwrap();

        let indexed = index_scenarios(dir.path());
        assert_eq!(indexed.len(), 1);
        assert_eq!(indexed[0].name, "thinking-row");
        assert!(indexed[0]
            .macos
            .as_ref()
            .unwrap()
            .path
            .ends_with("thinking-row.macos.sh"));
        assert!(indexed[0]
            .linux
            .as_ref()
            .unwrap()
            .path
            .ends_with("thinking-row.x11.sh"));
        assert!(indexed[0].windows.is_none());
        assert!(indexed[0].header_text("linux").contains("(X11)"));
        assert!(indexed[0].header_text("macos").contains("(macOS)"));
    }

    #[test]
    fn a_plain_sh_is_shared_not_a_macos_leaf() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("ci")).unwrap();
        fs::write(
            dir.path().join("ci/thinking-row.sh"),
            "# Scenario: thinking-row (macOS)\n",
        )
        .unwrap();

        assert!(index_scenarios(dir.path()).is_empty());
    }

    #[test]
    fn a_windows_suffix_is_the_windows_leaf() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("manual-only")).unwrap();
        fs::write(
            dir.path().join("manual-only/thinking-row.win.ps1"),
            "# Scenario: thinking-row (Windows)\n",
        )
        .unwrap();

        let indexed = index_scenarios(dir.path());
        assert_eq!(indexed.len(), 1);
        assert!(indexed[0].windows.is_some());
        assert!(indexed[0].leaf("linux").is_none());
        assert!(indexed[0].header_text("linux").contains("(Windows)"));
    }

    #[test]
    fn leaves_come_from_ci_and_manual_only_and_merge_by_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("ci")).unwrap();
        fs::create_dir(dir.path().join("manual-only")).unwrap();
        fs::write(
            dir.path().join("ci/chat-close-pill-type.x11.sh"),
            "# Scenario: chat-close-pill-type (X11)\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("manual-only/chat-close-pill-type.win.ps1"),
            "# Scenario: chat-close-pill-type (Windows)\n",
        )
        .unwrap();
        fs::write(dir.path().join("stray.sh"), "# Scenario: stray (macOS)\n").unwrap();

        let indexed = index_scenarios(dir.path());
        assert_eq!(indexed.len(), 1);
        let leaf = |os| indexed[0].leaf(os).unwrap().path.clone();
        assert!(leaf("linux").ends_with("ci/chat-close-pill-type.x11.sh"));
        assert!(leaf("windows").ends_with("manual-only/chat-close-pill-type.win.ps1"));
    }

    fn repo_scenarios() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/scenarios")
    }

    #[cfg(unix)]
    #[test]
    fn thinking_row_x11_fixture_passes_and_a_wrong_glyph_fails() {
        let scenarios = repo_scenarios();
        let script = scenarios.join("ci/thinking-row.x11.sh");
        let open = scenarios.join("fixtures/thinking-row-open.txt");
        let done = scenarios.join("fixtures/thinking-row-done.txt");
        let ok = Command::new("bash")
            .arg(&script)
            .args(["--go", "/bin/true", "/bin/true"])
            .env("FIDGET_SCENARIO_AX_OPEN", &open)
            .env("FIDGET_SCENARIO_AX_DONE", &done)
            .env_remove("DISPLAY")
            .output()
            .unwrap();
        assert_eq!(
            ok.status.code(),
            Some(0),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&ok.stdout),
            String::from_utf8_lossy(&ok.stderr)
        );

        let bad_dir = tempfile::tempdir().unwrap();
        let bad = bad_dir.path().join("bad.txt");
        fs::write(&bad, "button|x Thinking|\n").unwrap();
        let fail = Command::new("bash")
            .arg(&script)
            .args(["--go", "/bin/true", "/bin/true"])
            .env("FIDGET_SCENARIO_AX_OPEN", &bad)
            .env("FIDGET_SCENARIO_AX_DONE", &done)
            .env_remove("DISPLAY")
            .output()
            .unwrap();
        assert_eq!(fail.status.code(), Some(1));
        let err = String::from_utf8_lossy(&fail.stderr);
        assert!(err.contains("want it to start with"), "stderr was:\n{err}");
    }

    #[cfg(unix)]
    #[test]
    fn thinking_row_x11_without_a_display_skips() {
        let script = repo_scenarios().join("ci/thinking-row.x11.sh");
        let out = Command::new("bash")
            .arg(&script)
            .args(["--go", "/bin/true", "/bin/true"])
            .env_remove("DISPLAY")
            .env_remove("FIDGET_SCENARIO_AX_OPEN")
            .env_remove("FIDGET_SCENARIO_AX_DONE")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("DISPLAY is unset"));
    }

    #[cfg(unix)]
    #[test]
    fn chat_header_narrow_x11_fixture_passes_and_a_wide_page_fails() {
        let scenarios = repo_scenarios();
        let script = scenarios.join("ci/chat-header-narrow.x11.sh");
        let ax420 = scenarios.join("fixtures/chat-header-narrow-420.txt");
        let ax360 = scenarios.join("fixtures/chat-header-narrow-360.txt");
        let ax320 = scenarios.join("fixtures/chat-header-narrow-320.txt");
        let ok = Command::new("bash")
            .arg(&script)
            .args(["--go", "/bin/true", "/bin/true"])
            .env("FIDGET_SCENARIO_AX_420", &ax420)
            .env("FIDGET_SCENARIO_AX_360", &ax360)
            .env("FIDGET_SCENARIO_AX_320", &ax320)
            .env_remove("DISPLAY")
            .output()
            .unwrap();
        assert_eq!(
            ok.status.code(),
            Some(0),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&ok.stdout),
            String::from_utf8_lossy(&ok.stderr)
        );

        let bad = scenarios.join("fixtures/chat-header-narrow-bad-scroll.txt");
        let fail = Command::new("bash")
            .arg(&script)
            .args(["--go", "/bin/true", "/bin/true"])
            .env("FIDGET_SCENARIO_AX_420", &ax420)
            .env("FIDGET_SCENARIO_AX_360", &ax360)
            .env("FIDGET_SCENARIO_AX_320", &bad)
            .env_remove("DISPLAY")
            .output()
            .unwrap();
        assert_eq!(fail.status.code(), Some(1));
        let err = String::from_utf8_lossy(&fail.stderr);
        assert!(err.contains("scrolls sideways"), "stderr was:\n{err}");
    }

    #[cfg(unix)]
    #[test]
    fn chat_header_narrow_x11_without_a_display_skips() {
        let script = repo_scenarios().join("ci/chat-header-narrow.x11.sh");
        let out = Command::new("bash")
            .arg(&script)
            .args(["--go", "/bin/true", "/bin/true"])
            .env_remove("DISPLAY")
            .env_remove("FIDGET_SCENARIO_AX_420")
            .env_remove("FIDGET_SCENARIO_AX_360")
            .env_remove("FIDGET_SCENARIO_AX_320")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("DISPLAY is unset"));
    }

    #[cfg(windows)]
    #[test]
    fn chat_header_narrow_win_fixture_passes_with_web_area_only() {
        let scenarios = repo_scenarios();
        let script = scenarios.join("ci/chat-header-narrow.win.ps1");
        let ax420 = scenarios.join("fixtures/chat-header-narrow-420-win.txt");
        let ax360 = scenarios.join("fixtures/chat-header-narrow-360.txt");
        let ax320 = scenarios.join("fixtures/chat-header-narrow-320.txt");
        let ok = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                script.to_str().unwrap(),
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .env("FIDGET_SCENARIO_AX_420", &ax420)
            .env("FIDGET_SCENARIO_AX_360", &ax360)
            .env("FIDGET_SCENARIO_AX_320", &ax320)
            .output()
            .unwrap();
        assert_eq!(
            ok.status.code(),
            Some(0),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&ok.stdout),
            String::from_utf8_lossy(&ok.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn thinking_row_win_fixture_passes_and_a_wrong_glyph_fails() {
        let scenarios = repo_scenarios();
        let script = scenarios.join("ci/thinking-row.win.ps1");
        let open = scenarios.join("fixtures/thinking-row-open.txt");
        let done = scenarios.join("fixtures/thinking-row-done.txt");
        let ok = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                script.to_str().unwrap(),
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .env("FIDGET_SCENARIO_AX_OPEN", &open)
            .env("FIDGET_SCENARIO_AX_DONE", &done)
            .output()
            .unwrap();
        assert_eq!(
            ok.status.code(),
            Some(0),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&ok.stdout),
            String::from_utf8_lossy(&ok.stderr)
        );
        assert!(
            String::from_utf8_lossy(&ok.stdout).contains("PASS: fixture dumps"),
            "stdout:\n{}",
            String::from_utf8_lossy(&ok.stdout)
        );

        let bad_dir = tempfile::tempdir().unwrap();
        let bad = bad_dir.path().join("bad.txt");
        fs::write(&bad, "button|x Thinking|\n").unwrap();
        let fail = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                script.to_str().unwrap(),
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .env("FIDGET_SCENARIO_AX_OPEN", &bad)
            .env("FIDGET_SCENARIO_AX_DONE", &done)
            .output()
            .unwrap();
        assert_eq!(
            fail.status.code(),
            Some(1),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&fail.stdout),
            String::from_utf8_lossy(&fail.stderr)
        );
        let err = String::from_utf8_lossy(&fail.stderr);
        assert!(err.contains("want it to start with"), "stderr was:\n{err}");
    }

    /// A later turn's rows sit around this turn's, so the first row is the
    /// wrong one in both dumps, and the newest is wrong after the reply.
    #[cfg(windows)]
    #[test]
    fn thinking_row_win_reads_the_row_that_was_open() {
        let out = fixture_run(
            "thinking-row.win.ps1",
            &[
                (
                    "FIDGET_SCENARIO_AX_OPEN",
                    "fixtures/thinking-row-open-two.txt".into(),
                ),
                (
                    "FIDGET_SCENARIO_AX_DONE",
                    "fixtures/thinking-row-done-two.txt".into(),
                ),
            ],
        );
        assert_exit(&out, 0, "");
        assert!(String::from_utf8_lossy(&out.stdout).contains("PASS: fixture dumps"));
    }

    /// Runs a leaf on fixture dumps with no desktop, from whichever leaf folder
    /// holds it. `envs` paths are under `scripts/scenarios/`.
    fn fixture_run(script: &str, envs: &[(&str, PathBuf)]) -> std::process::Output {
        let scenarios = repo_scenarios();
        let path = LEAF_DIRS
            .iter()
            .map(|dir| scenarios.join(dir).join(script))
            .find(|path| path.exists())
            .unwrap_or_else(|| panic!("no leaf {script} in any of {LEAF_DIRS:?}"));
        let mut cmd = if script.ends_with(".ps1") {
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
            cmd.arg(&path).args([
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ]);
            cmd
        } else {
            let mut cmd = Command::new("bash");
            cmd.arg(&path).args(["--go", "/bin/true", "/bin/true"]);
            cmd
        };
        cmd.env_remove("DISPLAY");
        for (key, value) in envs {
            cmd.env(key, scenarios.join(value));
        }
        cmd.output().unwrap()
    }

    fn assert_exit(out: &std::process::Output, code: i32, stderr_has: &str) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(code),
            "stdout:\n{}\nstderr:\n{stderr}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(stderr.contains(stderr_has), "stderr was:\n{stderr}");
    }

    type Mutate = fn(&str) -> String;

    /// `text` without the lines holding `needle`.
    fn drop_lines(text: &str, needle: &str) -> String {
        text.lines()
            .filter(|line| !line.contains(needle))
            .map(|line| format!("{line}\n"))
            .collect()
    }

    /// `text` with `edit` applied to each line holding `needle`.
    fn edit_lines(text: &str, needle: &str, edit: impl Fn(&str) -> String) -> String {
        text.lines()
            .map(|line| {
                let line = if line.contains(needle) {
                    edit(line)
                } else {
                    line.to_string()
                };
                format!("{line}\n")
            })
            .collect()
    }

    fn reframe(line: &str, frame: &str) -> String {
        format!("{}|{frame}", line.rsplit_once('|').unwrap().0)
    }

    fn retype(line: &str, role: &str) -> String {
        format!("{role}|{}", line.split_once('|').unwrap().1)
    }

    /// Runs `script` on the `good` fixtures, then once per case with that
    /// case's fixture mutated, and wants each case to fail with its message.
    /// One case per assertion, so deleting any assertion turns a case red.
    fn fixture_cases(script: &str, good: &[(&str, &str)], cases: &[(&str, Mutate, &str)]) {
        let dir = tempfile::tempdir().unwrap();
        let run = |case: Option<(&str, Mutate)>| {
            let envs: Vec<(&str, PathBuf)> = good
                .iter()
                .enumerate()
                .map(|(i, &(key, file))| {
                    let mut text = fs::read_to_string(repo_scenarios().join(file)).unwrap();
                    if let Some((broken, mutate)) = case {
                        if broken == key {
                            let changed = mutate(&text);
                            assert_ne!(changed, text, "{key}: the mutation changed nothing");
                            text = changed;
                        }
                    }
                    let path = dir.path().join(format!("{i}.txt"));
                    fs::write(&path, text).unwrap();
                    (key, path)
                })
                .collect();
            fixture_run(script, &envs)
        };
        assert_exit(&run(None), 0, "");
        for &(key, mutate, message) in cases {
            let out = run(Some((key, mutate)));
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.code() == Some(1) && stderr.contains(message),
                "{script} with {key} broken, want exit 1 and '{message}', got {:?}:\n{stderr}",
                out.status.code()
            );
            // A PowerShell throw after the FAIL line also exits 1, so the code alone hides it.
            assert!(
                !stderr.contains("FullyQualifiedErrorId"),
                "{script} with {key} broken threw after its FAIL line:\n{stderr}"
            );
        }
    }

    const LANDING: &str = "FIDGET_SCENARIO_AX_LANDING";
    const AFTER: &str = "FIDGET_SCENARIO_AX_AFTER";
    const OPENED: &str = "FIDGET_SCENARIO_OPENED";
    /// Recorded hand-off. `sign-in-button` on Windows still has none and drops
    /// this entry. `landing-link-click` reads it.
    const LANDING_GOOD: &[(&str, &str)] = &[
        (LANDING, "fixtures/landing-link-click-landing.txt"),
        (AFTER, "fixtures/landing-link-click-landing.txt"),
        (OPENED, "fixtures/landing-link-click-opened.txt"),
    ];
    const LANDING_CASES: &[(&str, Mutate, &str)] = &[
        (
            LANDING,
            |t| drop_lines(t, "Codex needs"),
            "Chat shows no Codex needs npx landing",
        ),
        (
            LANDING,
            |t| t.replace("does not bundle npx.", "does not bundle `npx`."),
            "a backtick is left in the landing copy",
        ),
        (
            LANDING,
            |t| drop_lines(t, "|npx|"),
            "npx is not drawn as its own element",
        ),
        (
            LANDING,
            |t| drop_lines(t, "|https://nodejs.org/|"),
            "https://nodejs.org/ is not drawn as its own element",
        ),
        (
            AFTER,
            |t| drop_lines(t, "Codex needs"),
            "Chat left the landing after the click",
        ),
    ];

    const FAILED: &str = "FIDGET_SCENARIO_AX_FAILED";
    const AX_420: &str = "FIDGET_SCENARIO_AX_420";
    const AX_320: &str = "FIDGET_SCENARIO_AX_320";
    const LIVE: &str = "FIDGET_SCENARIO_AX_LIVE";
    const LAUNCHER_GOOD: &[(&str, &str)] = &[
        (FAILED, "fixtures/launcher-dies-at-startup-420.txt"),
        (AX_420, "fixtures/launcher-dies-at-startup-420.txt"),
        (AX_320, "fixtures/launcher-dies-at-startup-320.txt"),
        (LIVE, "fixtures/launcher-dies-at-startup-live.txt"),
    ];
    const LAUNCHER_CASES: &[(&str, Mutate, &str)] = &[
        (
            FAILED,
            |t| drop_lines(t, "Harness couldn't start"),
            "Chat shows no Harness error landing",
        ),
        (AX_420, |t| drop_lines(t, "frame|"), "420: no frame line"),
        (
            AX_420,
            |t| edit_lines(t, "frame|", |l| reframe(l, "0,0,400,560")),
            "420: frame is 400 wide",
        ),
        (
            AX_320,
            |t| drop_lines(t, "dyld[0]"),
            "320: no box holds 'dyld[0]",
        ),
        (
            AX_320,
            |t| edit_lines(t, "dyld[0]", |l| retype(l, "other")),
            "320: no box holds 'dyld[0]",
        ),
        (
            AX_320,
            |t| drop_lines(t, "script=abort-first"),
            "320: no box holds '|/opt/fidget/",
        ),
        (
            AX_320,
            |t| edit_lines(t, "script=abort-first", |l| retype(l, "other")),
            "320: no box holds '|/opt/fidget/",
        ),
        (
            AX_320,
            |t| edit_lines(t, "dyld[0]", |l| reframe(l, "16,252,400,54")),
            "320: a box ends at 416, past the window edge at 320",
        ),
        (
            AX_320,
            |t| edit_lines(t, "script=abort-first", |l| reframe(l, "16,170,401,54")),
            "320: a box ends at 417, past the window edge at 320",
        ),
        (
            AX_320,
            |t| drop_lines(t, "Nothing can answer yet"),
            "320: no composer",
        ),
        (
            AX_320,
            |t| edit_lines(t, "Nothing can answer yet", |l| retype(l, "label")),
            "320: no composer",
        ),
        (
            AX_320,
            |t| edit_lines(t, "Nothing can answer yet", |l| reframe(l, "8,200,304,40")),
            "320: Error output starts at y 252, under the composer at 200",
        ),
        (
            LIVE,
            |t| drop_lines(t, "fixture-harness.sh ·"),
            "after the re-pick the mind line names no live Harness",
        ),
    ];

    const NEEDS_LOGIN: &str = "FIDGET_SCENARIO_AX_NEEDS_LOGIN";
    const WAITING: &str = "FIDGET_SCENARIO_AX_WAITING";
    const SIGNED_IN: &str = "FIDGET_SCENARIO_AX_SIGNED_IN";
    /// Last, and unused on Windows. That leaf records no hand-off.
    const SIGN_IN_GOOD: &[(&str, &str)] = &[
        (NEEDS_LOGIN, "fixtures/sign-in-button-needs-login.txt"),
        (WAITING, "fixtures/sign-in-button-waiting.txt"),
        (SIGNED_IN, "fixtures/sign-in-button-signed-in.txt"),
        (OPENED, "fixtures/sign-in-button-opened.txt"),
    ];
    const SIGN_IN_CASES: &[(&str, Mutate, &str)] = &[
        (
            NEEDS_LOGIN,
            |t| drop_lines(t, "Fake login"),
            "no Fake login button on needs-login",
        ),
        (
            NEEDS_LOGIN,
            |t| edit_lines(t, "Fake login", |l| retype(l, "label")),
            "no Fake login button on needs-login",
        ),
        (
            NEEDS_LOGIN,
            |t| drop_lines(t, "Or run this in a terminal:"),
            "no terminal command hint on needs-login",
        ),
        (
            WAITING,
            |t| drop_lines(t, "Finish signing in"),
            "no waiting line after button press",
        ),
        (
            WAITING,
            |t| edit_lines(t, "Finish signing in", |l| retype(l, "other")),
            "no waiting line after button press",
        ),
        (
            WAITING,
            |t| {
                t.replace(
                    "came from /opt/fidget/scripts/scenarios/fixture-harness.sh,",
                    "came from codex,",
                )
            },
            "waiting line does not name the Harness",
        ),
        (
            SIGNED_IN,
            |t| drop_lines(t, "· session "),
            "mind line does not name the session",
        ),
        (
            SIGNED_IN,
            |t| format!("{t}label|Finish signing in in your browser.|16,140,388,54\n"),
            "waiting line still present after sign-in",
        ),
    ];

    const BEFORE: &str = "FIDGET_SCENARIO_AX_BEFORE";
    const BUBBLE_GOOD: &[(&str, &str)] = &[
        (BEFORE, "fixtures/question-bubble-before.txt"),
        (AFTER, "fixtures/question-bubble-after.txt"),
    ];
    const BUBBLE_CASES: &[(&str, Mutate, &str)] = &[
        (
            BEFORE,
            |t| format!("{t}label|Question for you in the\n"),
            "the question cue showed before the Poke",
        ),
        (
            AFTER,
            |t| drop_lines(t, "Question for you"),
            "the bubble does not read 'Question for you in the'",
        ),
        (
            AFTER,
            |t| edit_lines(t, "Question for you", |l| retype(l, "other")),
            "the bubble does not read 'Question for you in the'",
        ),
        (
            AFTER,
            |t| drop_lines(t, "button|chat"),
            "the bubble has no 'chat' link button",
        ),
        (
            AFTER,
            |t| edit_lines(t, "button|chat", |l| retype(l, "label")),
            "the bubble has no 'chat' link button",
        ),
    ];

    const MENU: &str = "FIDGET_SCENARIO_MENU";
    const MENU_GOOD: &[(&str, &str)] = &[(MENU, "fixtures/control-click-menu-items.txt")];
    const MENU_CASES: &[(&str, Mutate, &str)] = &[
        (MENU, |t| drop_lines(t, "Chat…"), "no 'Chat…' in the menu"),
        (
            MENU,
            |t| t.replace("Settings…", "Settings"),
            "no 'Settings…' in the menu",
        ),
        (MENU, |t| drop_lines(t, "Quit"), "no 'Quit' in the menu"),
    ];

    #[cfg(unix)]
    #[test]
    fn question_bubble_x11_fails_on_each_broken_assertion() {
        fixture_cases("question-bubble.x11.sh", BUBBLE_GOOD, BUBBLE_CASES);
    }

    #[cfg(unix)]
    #[test]
    fn control_click_menu_x11_fails_on_each_broken_assertion() {
        fixture_cases("control-click-menu.x11.sh", MENU_GOOD, MENU_CASES);
    }

    const LIVE_TRACE: &str = "FIDGET_SCENARIO_TRACE";
    const LIVE_LETTER: &str = "FIDGET_SCENARIO_LETTER";
    const LIVE_GOOD: &[(&str, &str)] = &[
        (LIVE_TRACE, "fixtures/possession-live-trace.txt"),
        (LIVE_LETTER, "fixtures/possession-live-letter.txt"),
    ];
    const LIVE_CASES: &[(&str, Mutate, &str)] = &[
        (
            LIVE_TRACE,
            |t| drop_lines(t, "menu: possession on"),
            "possession never turned on",
        ),
        (
            LIVE_TRACE,
            |t| drop_lines(t, "possession: escape"),
            "Escape did not release possession",
        ),
        (
            LIVE_TRACE,
            |t| drop_lines(t, "walk#"),
            "the held Right did not walk the sprite",
        ),
        (
            LIVE_TRACE,
            |t| t.replace("frame: 3300 Grounded", "frame: 3300 Falling"),
            "the pause launched a jump",
        ),
        (
            LIVE_TRACE,
            |t| t.replace("idle#9", "walk#9"),
            "the sprite kept walking after the other window took focus",
        ),
        (
            LIVE_LETTER,
            |_| "q\n".into(),
            "the letter did not reach the other window",
        ),
    ];

    #[cfg(unix)]
    #[test]
    fn possession_live_x11_fails_on_each_broken_assertion() {
        fixture_cases("possession-live.x11.sh", LIVE_GOOD, LIVE_CASES);
    }

    #[cfg(unix)]
    #[test]
    fn possession_live_macos_fails_on_each_broken_assertion() {
        fixture_cases("possession-live.macos.sh", LIVE_GOOD, LIVE_CASES);
    }

    #[cfg(windows)]
    #[test]
    fn question_bubble_win_fails_on_each_broken_assertion() {
        fixture_cases("question-bubble.win.ps1", BUBBLE_GOOD, BUBBLE_CASES);
    }

    #[cfg(windows)]
    #[test]
    fn control_click_menu_win_fails_on_each_broken_assertion() {
        fixture_cases("control-click-menu.win.ps1", MENU_GOOD, MENU_CASES);
    }

    #[cfg(windows)]
    #[test]
    fn possession_live_win_fails_on_each_broken_assertion() {
        fixture_cases("possession-live.win.ps1", LIVE_GOOD, LIVE_CASES);
    }

    #[cfg(unix)]
    #[test]
    fn landing_link_click_x11_fails_on_each_broken_assertion() {
        let opened: &[(&str, Mutate, &str)] = &[(
            OPENED,
            |_| "https://example.test/\n".into(),
            "the click handed 'https://example.test/' to xdg-open, want https://nodejs.org/",
        )];
        fixture_cases(
            "landing-link-click.x11.sh",
            LANDING_GOOD,
            &[LANDING_CASES, opened].concat(),
        );
    }

    #[cfg(unix)]
    #[test]
    fn launcher_dies_at_startup_x11_fails_on_each_broken_assertion() {
        fixture_cases(
            "launcher-dies-at-startup.x11.sh",
            LAUNCHER_GOOD,
            LAUNCHER_CASES,
        );
    }

    /// Live WebKitGTK dumps: each `<pre>` is a section holding all its text,
    /// inside a section that holds the whole landing.
    #[cfg(unix)]
    const LAUNCHER_X11_LIVE: &[(&str, &str)] = &[
        (FAILED, "fixtures/launcher-dies-at-startup-x11-420.txt"),
        (AX_420, "fixtures/launcher-dies-at-startup-x11-420.txt"),
        (AX_320, "fixtures/launcher-dies-at-startup-x11-320.txt"),
        (LIVE, "fixtures/launcher-dies-at-startup-x11-live.txt"),
    ];

    #[cfg(unix)]
    #[test]
    fn launcher_dies_at_startup_x11_measures_the_innermost_section() {
        fixture_cases(
            "launcher-dies-at-startup.x11.sh",
            LAUNCHER_X11_LIVE,
            &[(
                AX_320,
                |t| edit_lines(t, "section|dyld[0]", |l| reframe(l, "1097,442,300,16")),
                "320: a box ends at 1397",
            )],
        );
    }

    #[cfg(unix)]
    #[test]
    fn sign_in_button_x11_fails_on_each_broken_assertion() {
        let opened: &[(&str, Mutate, &str)] = &[(
            OPENED,
            |_| "https://example.test/other\n".into(),
            "Open handed 'https://example.test/other' to xdg-open",
        )];
        fixture_cases(
            "sign-in-button.x11.sh",
            SIGN_IN_GOOD,
            &[SIGN_IN_CASES, opened].concat(),
        );
    }

    /// `chat-close-pill-type.x11.sh` brings its own Xvfb, window manager and
    /// editor, so a host missing any of them skips instead of failing.
    #[cfg(unix)]
    #[test]
    fn chat_close_pill_type_x11_without_its_tools_skips() {
        let bare = tempfile::tempdir().unwrap();
        for tool in ["dirname", "mktemp", "date"] {
            let found = Command::new("/bin/sh")
                .args(["-c", &format!("command -v {tool}")])
                .output()
                .unwrap();
            let path = String::from_utf8(found.stdout).unwrap();
            std::os::unix::fs::symlink(path.trim(), bare.path().join(tool)).unwrap();
        }
        let out = Command::new("/bin/bash")
            .arg(repo_scenarios().join("ci/chat-close-pill-type.x11.sh"))
            .args(["--go", "/bin/true", "/bin/true"])
            .env("PATH", bare.path())
            .output()
            .unwrap();
        assert_exit(&out, 2, "SKIP: Xvfb is not installed");
    }

    #[cfg(unix)]
    #[test]
    fn x11_leaves_without_a_display_skip() {
        for script in [
            "landing-link-click.x11.sh",
            "launcher-dies-at-startup.x11.sh",
            "sign-in-button.x11.sh",
            "question-bubble.x11.sh",
            "control-click-menu.x11.sh",
            "poke-mid-climb.x11.sh",
            "possession-live.x11.sh",
        ] {
            assert_exit(&fixture_run(script, &[]), 2, "DISPLAY is unset");
        }
    }

    #[cfg(windows)]
    #[test]
    fn landing_link_click_win_fails_on_each_broken_assertion() {
        let handed: &[(&str, Mutate, &str)] = &[
            (
                OPENED,
                |_| "https://example.test/\n".into(),
                "the click handed 'https://example.test/' to ShellExecuteW, want https://nodejs.org/",
            ),
            (
                OPENED,
                |_| String::new(),
                "the click handed '' to ShellExecuteW, want https://nodejs.org/",
            ),
            (
                AFTER,
                |t| format!("{t}label|That link did not open: boom.|0,0,1,1\n"),
                "the click did not reach ShellExecuteW",
            ),
        ];
        fixture_cases(
            "landing-link-click.win.ps1",
            LANDING_GOOD,
            &[LANDING_CASES, handed].concat(),
        );
    }

    #[cfg(windows)]
    #[test]
    fn launcher_dies_at_startup_win_fails_on_each_broken_assertion() {
        fixture_cases(
            "launcher-dies-at-startup.win.ps1",
            LAUNCHER_GOOD,
            LAUNCHER_CASES,
        );
    }

    #[cfg(windows)]
    #[test]
    fn sign_in_button_win_fails_on_each_broken_assertion() {
        fixture_cases("sign-in-button.win.ps1", &SIGN_IN_GOOD[..3], SIGN_IN_CASES);
    }

    /// Frame lines after the Poke in `text`, each with its 1-based count.
    /// The fixture traces a frame every 16 ms: frames 1..=143 fall in the
    /// check's 2300 ms pause window, and 163 on in its 2600 ms resume window.
    fn after_poke(text: &str, mut each: impl FnMut(usize, &str) -> Option<String>) -> String {
        let mut frames: Option<usize> = None;
        text.lines()
            .filter_map(|line| {
                if line.starts_with("verbs:") && line.contains("Poke") {
                    frames = Some(0);
                    return Some(line.to_string());
                }
                match frames.as_mut().filter(|_| line.starts_with("frame:")) {
                    Some(n) => {
                        *n += 1;
                        each(*n, line)
                    }
                    None => Some(line.to_string()),
                }
            })
            .map(|line| format!("{line}\n"))
            .collect()
    }

    /// `text` with only the first `keep` frames after the Poke.
    fn keep_after_poke(text: &str, keep: usize) -> String {
        after_poke(text, |n, line| (n <= keep).then(|| line.to_string()))
    }

    /// `text` with the `nth` frame after the Poke put through `edit`.
    fn edit_after_poke(text: &str, nth: usize, edit: fn(&str) -> String) -> String {
        after_poke(text, |n, line| {
            Some(if n == nth {
                edit(line)
            } else {
                line.to_string()
            })
        })
    }

    const TRACE: &str = "FIDGET_SCENARIO_TRACE";
    const CLIMB_GOOD: &[(&str, &str)] = &[(TRACE, "fixtures/poke-mid-climb-trace.txt")];
    const CLIMB_CASES: &[(&str, Mutate, &str)] = &[
        (
            TRACE,
            |t| drop_lines(t, "[Poke]"),
            "no Poke landed on a climbing sprite",
        ),
        (
            TRACE,
            |t| keep_after_poke(t, 20),
            "the trace stops 0.3 s after the Poke",
        ),
        (
            TRACE,
            |t| edit_after_poke(t, 60, |l| l.replace("Climbing", "Falling")),
            "the sprite left the wall during the pause",
        ),
        (
            TRACE,
            |t| edit_after_poke(t, 60, |l| l.replace("pos(0,864)", "pos(0,860)")),
            "the sprite moved during the pause",
        ),
        (
            TRACE,
            |t| edit_after_poke(t, 1, |l| l.replace("react#0", "react#3")),
            "the Poke did not start react over",
        ),
        (
            TRACE,
            |t| edit_after_poke(t, 100, |l| l.replace("climb#0", "climb#3")),
            "the sprite climbed in place during the pause",
        ),
        (
            TRACE,
            |t| keep_after_poke(t, 155),
            "the sprite did not climb on after the cooldown",
        ),
    ];

    #[cfg(unix)]
    #[test]
    fn poke_mid_climb_fails_on_each_broken_assertion() {
        fixture_cases("poke-mid-climb.macos.sh", CLIMB_GOOD, CLIMB_CASES);
    }

    #[cfg(unix)]
    #[test]
    fn poke_mid_climb_x11_fails_on_each_broken_assertion() {
        fixture_cases("poke-mid-climb.x11.sh", CLIMB_GOOD, CLIMB_CASES);
    }

    #[cfg(windows)]
    #[test]
    fn poke_mid_climb_win_fails_on_each_broken_assertion() {
        fixture_cases("poke-mid-climb.win.ps1", CLIMB_GOOD, CLIMB_CASES);
    }

    /// The leaf's verdict on one set of anchor icon readings, taken from
    /// `FIDGET_SCENARIO_ICONS` instead of a live Fidget: nothing launches.
    #[cfg(windows)]
    fn icons_verdict(readings: &str) -> (Option<i32>, String) {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("manual-only/tray-taskbar-icons-hidpi.win.ps1"))
            .args(["--go", "fidget.exe"])
            .env("FIDGET_SCENARIO_ICONS", readings)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code(), text)
    }

    // The small icon is judged against SM_CXSMICON at Fidget's own system DPI,
    // which is what anchor_icons() asked for; a 100% run proves nothing HiDPI.
    #[cfg(windows)]
    #[test]
    fn tray_taskbar_icons_hidpi_win_judges_the_anchor_icons_at_fidgets_dpi() {
        const GOOD: &str =
            "aware=2 dpi=144 taskbar=144 small=24x24 classsmall=24x24 big=256x256 classbig=256x256";
        for readings in [
            GOOD.to_string(),
            GOOD.replace("144", "192").replace("24x24", "32x32"),
            GOOD.replace("aware=2", "aware=1"),
        ] {
            let (code, text) = icons_verdict(&readings);
            assert_eq!(code, Some(0), "{readings}: {text}");
            assert!(text.contains("PASS: fixture icons"), "{readings}: {text}");
        }
        for (from, to, want) in [
            ("small=24x24", "small=16x16", "FAIL: WM_GETICON ICON_SMALL is 16x16, want 24x24 (SM_CXSMICON x SM_CYSMICON at 144 dpi)"),
            ("classsmall=24x24", "classsmall=32x32", "FAIL: GCLP_HICONSM is 32x32, want 24x24"),
            ("small=24x24", "small=none", "FAIL: WM_GETICON ICON_SMALL returned no icon"),
            ("big=256x256", "big=48x48", "FAIL: WM_GETICON ICON_BIG is 48x48, want 256x256"),
            ("classbig=256x256", "classbig=32x32", "FAIL: GCLP_HICON is 32x32, want 256x256"),
            ("aware=2", "aware=0", "FAIL: the anchor window is DPI unaware"),
            ("dpi=144", "dpi=0", "FAIL: could not read Fidget's system DPI"),
        ] {
            let readings = GOOD.replace(from, to);
            let (code, text) = icons_verdict(&readings);
            assert_eq!(code, Some(1), "{readings}: {text}");
            assert!(text.contains(want), "{readings}: {text}");
        }
        let at_100 = GOOD.replace("144", "96").replace("24x24", "16x16");
        let (code, text) = icons_verdict(&at_100);
        assert_eq!(code, Some(2), "{text}");
        assert!(
            text.contains("SKIP: Fidget's system DPI is 96 (100%)"),
            "{text}"
        );
        let stale = at_100.replace("taskbar=96", "taskbar=144");
        let (code, text) = icons_verdict(&stale);
        assert_eq!(code, Some(2), "{text}");
        assert!(text.contains("sign out and back in"), "{text}");
    }

    // Two runs into one evidence dir each get a new folder there, and the dir's
    // earlier contents stay (a second run once died copying BMO over the first).
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_reruns_into_the_same_evidence_dir() {
        let base = tempfile::tempdir().unwrap();
        fs::write(base.path().join("earlier.txt"), "keep").unwrap();
        let mut runs = Vec::new();
        for _ in 0..2 {
            let out = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
                .args([
                    "--go",
                    "C:\\Windows\\System32\\cmd.exe",
                    "C:\\Windows\\System32\\cmd.exe",
                ])
                .arg(base.path())
                .env("FIDGET_SCENARIO_PREPARE_ONLY", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            assert_eq!(
                out.status.code(),
                Some(0),
                "stdout:\n{stdout}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let dir = stdout
                .lines()
                .find_map(|line| line.strip_prefix("prepared: "))
                .unwrap_or_else(|| panic!("no prepared line in:\n{stdout}"))
                .trim()
                .to_string();
            assert!(PathBuf::from(&dir)
                .join("characters/bmo/character.manifest")
                .is_file());
            runs.push(dir);
        }
        assert_ne!(runs[0], runs[1]);
        assert_eq!(
            fs::read_to_string(base.path().join("earlier.txt")).unwrap(),
            "keep"
        );
    }

    /// The Notepad cleanup plan for these tab names, with `ours.txt` as the
    /// run's doc and `before` whether Notepad was open before the run.
    #[cfg(windows)]
    fn notepad_plan(tabs: &str, before: bool) -> (Option<i32>, String) {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
            .args([
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .env("FIDGET_SCENARIO_NOTEPAD_TABS", tabs)
            .env("FIDGET_SCENARIO_DOC", "ours.txt")
            .env(
                "FIDGET_SCENARIO_NOTEPAD_BEFORE",
                if before { "1" } else { "0" },
            )
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code(), text)
    }

    // Windows 11 Notepad is one process for every tab and reopens tabs whose window
    // closed, so a run closes its own tab, and the window only if it opened Notepad.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_closes_only_its_own_notepad_tab() {
        let closes_window =
            "plan: close our tab, then the window this run opened if no tab is left";
        let tab_only = "plan: close our tab only";
        for (tabs, before, want) in [
            ("ours.txt", false, closes_window),
            ("ours.txt", true, tab_only),
            // Other tabs open: the user's own, or restored into the Notepad this run opened.
            ("notes.txt|ours.txt|todo.txt", true, tab_only),
            ("notes.txt|ours.txt", false, closes_window),
        ] {
            let (code, text) = notepad_plan(tabs, before);
            assert_eq!(code, Some(0), "{tabs} before={before}: {text}");
            assert!(text.contains(want), "{tabs} before={before}: {text}");
        }

        let (code, text) = notepad_plan("ours.txt|ours.txt", true);
        assert_eq!(code, Some(1), "{text}");
        assert!(text.contains("already shows ours.txt in 2 tabs"), "{text}");

        let (code, text) = notepad_plan("notes.txt", true);
        assert_eq!(code, Some(1), "{text}");
        assert!(text.contains("no Notepad tab shows ours.txt"), "{text}");
    }

    /// The startup gate's answer for this process.log text.
    #[cfg(windows)]
    fn overlay_ready(log: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("process.log");
        fs::write(&path, log).unwrap();
        let out = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
            .args([
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .env("FIDGET_SCENARIO_READY_LOG", &path)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    // WebView2 starts listening seconds after the Shell's first frame, so the
    // first case waits for the overlay's first report.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_waits_for_the_overlay_not_the_first_frame() {
        let shell_only = "1792238673 frame: 1792238673942 Grounded pos(1720,1392) sprite(1657,1264) react#0 d4\n\
            1792238673 hit-test: cursor(1720,1328) scale 1.0 -> point(1720,1328) on overlay 0 HIT  click-through OFF  <- flipped\n";
        assert_eq!(overlay_ready(shell_only), "ready: no");
        let listening = format!("{shell_only}1792238676 overlay: draft instance=d4 closed\n");
        assert_eq!(overlay_ready(&listening), "ready: yes");
    }

    /// The leaf's stdout for one self-check: `env` set, nothing launched.
    #[cfg(windows)]
    fn pill_self_check(key: &str, value: &std::ffi::OsStr) -> String {
        pill_self_check_with(&[(key, value)])
    }

    #[cfg(windows)]
    fn pill_self_check_with(envs: &[(&str, &std::ffi::OsStr)]) -> String {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
            .args([
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .envs(envs.iter().copied())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    // Each line the leaf waits on, written the way its eprintln! in
    // src-tauri/src prints it, matches only the patterns meant for it.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_waits_on_lines_fidget_prints() {
        for (line, want) in [
            (
                "1792238673 frame: 1792238673942 Grounded pos(1720,1392) sprite(1657,1264) idle#0 d4",
                "frame",
            ),
            (
                "1792238670 overlay: 1 display(s); sprite 126x128; BMO as bmo",
                "size",
            ),
            ("1792238675 overlay: overlay-0 page loaded", "loaded"),
            (
                "1792238676 overlay: draft instance=d4 text=\"\" focused=true",
                "listening opened",
            ),
            (
                "1792238677 overlay: draft instance=d4 text=\"two\" focused=true",
                "listening two",
            ),
            (
                "1792238686 overlay: draft instance=d4 text=\"eight\" focused=true",
                "listening eight",
            ),
            (
                "1792238687 overlay: draft instance=d4 text=\"five\" focused=true",
                "listening five",
            ),
            (
                "1792238686 overlay: draft instance=d4 text=\"eight\" focused=false",
                "listening",
            ),
            (
                "1792238678 overlay: draft instance=d4 text=\"tw\" focused=true",
                "listening",
            ),
            (
                "1792238679 overlay: draft instance=d4 text=\"\" focused=false",
                "listening",
            ),
            (
                "1792238680 overlay: draft instance=d4 closed",
                "listening closed pillGone",
            ),
            (
                "1792238681 overlay: hand back Restore to 0x150e64 -> 0",
                "pillGone restore",
            ),
            (
                "1792238682 overlay overlay-0: window blur foreground=false dnd=off",
                "blurAway",
            ),
            (
                "1792238682 overlay overlay-0: window blur foreground=true dnd=off",
                "",
            ),
            (
                "1792238676 overlay: pill open SetForegroundWindow(0x1a2b) -> 1 GetForegroundWindow() -> 0x1a2b",
                "pillOpen",
            ),
            (
                "1792238676 overlay: pill open SetForegroundWindow(0x1a2b) -> 0 GetForegroundWindow() -> 0x0",
                "pillOpen",
            ),
            (
                "1792238681 overlay: hand back Restore to 0x1a2b -> 1",
                "pillGone restore",
            ),
            (
                "1792238682 overlay: hand back StepAside to 0x3c4d -> 1",
                "pillGone stepAside",
            ),
            ("1792238683 overlay: hand back StepAside to none", "pillGone"),
            ("1792238684 overlay: hand back Stay to none", "pillGone stay"),
            (
                "1792238673 hit-test: cursor(1720,1328) scale 1.0 -> point(1720,1328) on overlay 0 HIT  click-through OFF  <- flipped",
                "hitTest hit",
            ),
            (
                "1792238673 hit-test: cursor(2120,1328) scale 1.0 -> point(2120,1328) on overlay 0 miss click-through on  <- flipped",
                "hitTest miss",
            ),
            (
                "1792238685 hit-test: cursor(1600,1180) scale 1.0 -> point(1600,1180) on overlay 0 miss click-through OFF  <- flipped",
                "hitTest miss control",
            ),
            (
                "1792238674 click: down hits=[true] target=Some(0) cursor=(1720,1328)->(1720,1328) scale=1.0 visible=true sprite=(1657,1264)",
                "down",
            ),
            (
                "1792238674 click: up hits=[false] target=None cursor=(1120,880)->(1120,880) scale=1.0 visible=true sprite=untargeted(1657,1264)",
                "up",
            ),
        ] {
            let got = pill_self_check("FIDGET_SCENARIO_TRACE_LINE", line.as_ref());
            assert_eq!(got, format!("matches: {want}").trim(), "{line}");
        }
    }

    // From the pill opening, a close or hand-back before the typed text fails,
    // even one before the typing. An unfocused line alone decides nothing.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_judges_pill_typing_from_the_pill_opening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("process.log");
        let d = "1792261251 overlay: draft instance=e7";
        let open = "1792261251 overlay: pill open SetForegroundWindow(0x40ec4) -> 1 GetForegroundWindow() -> 0x40ec4";
        let back = "1792261251 overlay: hand back Restore to 0x150e64 -> 0";
        let run4 = format!(
            "{open}\n{d} text=\"\" focused=true\n{d} text=\"\" focused=false\n{back}\n{d} closed\n\
             {open}\n{d} text=\"\" focused=true\n"
        );
        for (log, want) in [
            (run4.clone(), format!("pill: lost {back}")),
            (
                format!("{open}\n{d} text=\"\" focused=true\n{d} closed\n"),
                format!("pill: lost {d} closed"),
            ),
            (
                format!("{open}\n{d} text=\"\" focused=false\n{d} text=\"two\" focused=true\n"),
                "pill: typed".to_string(),
            ),
            (
                format!("{open}\n{d} text=\"two\" focused=true\n{d} closed\n"),
                "pill: typed".to_string(),
            ),
            (
                format!("{open}\n{d} text=\"tw\" focused=true\n"),
                "pill: none".to_string(),
            ),
        ] {
            fs::write(&path, &log).unwrap();
            assert_eq!(
                pill_self_check_with(&[
                    ("FIDGET_SCENARIO_PILL_LOG", path.as_os_str()),
                    ("FIDGET_SCENARIO_PILL_OPENED_AT", "0".as_ref()),
                ]),
                want,
                "{log}"
            );
        }
    }

    // Case 7 opens its own pill by hover, then clicks it: "eight" after the
    // click lines is typed, and a close the click caused fails it.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_judges_the_pill_click_from_its_hover_opening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("process.log");
        let d = "1792261251 overlay: draft instance=e7";
        let open = "1792261251 overlay: pill open SetForegroundWindow(0x40ec4) -> 1 GetForegroundWindow() -> 0x40ec4";
        let click = "1792261252 click: down hits=[true] target=Some(0) cursor=(1720,1300)->(1720,1300) scale=1.0 visible=true sprite=(1657,1264)\n\
             1792261252 click: up hits=[true] target=Some(0) cursor=(1720,1300)->(1720,1300) scale=1.0 visible=true sprite=(1657,1264)";
        for (log, want) in [
            (
                format!("{open}\n{d} text=\"\" focused=true\n{click}\n{d} text=\"eight\" focused=true\n"),
                "pill: typed".to_string(),
            ),
            (
                format!("{open}\n{d} text=\"\" focused=true\n{click}\n{d} closed\n{d} text=\"eight\" focused=true\n"),
                format!("pill: lost {d} closed"),
            ),
        ] {
            fs::write(&path, &log).unwrap();
            assert_eq!(
                pill_self_check_with(&[
                    ("FIDGET_SCENARIO_PILL_LOG", path.as_os_str()),
                    ("FIDGET_SCENARIO_PILL_OPENED_AT", "0".as_ref()),
                    ("FIDGET_SCENARIO_PILL_TYPED", "eight".as_ref()),
                ]),
                want,
                "{log}"
            );
        }
    }

    // The leaf aims at the sprite's middle: its top-left from the frame line and
    // its size from the overlay's startup line, not a fixed offset.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_aims_at_the_sprite_middle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("process.log");
        let frames =
            "1792238673 frame: 1792238673942 Grounded pos(1720,1392) sprite(1657,1264) idle#0 d4\n"
                .repeat(5);
        fs::write(&path, &frames).unwrap();
        assert_eq!(
            pill_self_check("FIDGET_SCENARIO_AIM_LOG", path.as_os_str()),
            "aim: none"
        );
        fs::write(
            &path,
            format!("1792238670 overlay: 1 display(s); sprite 100x80; BMO as bmo\n{frames}"),
        )
        .unwrap();
        assert_eq!(
            pill_self_check("FIDGET_SCENARIO_AIM_LOG", path.as_os_str()),
            "aim: (1707,1304)"
        );
    }

    // Notepad typing goes one character at a time, each checked in the file.
    // One SendInput of "four" repeats as "rrrr" while Notepad is busy.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_checks_notepad_after_each_character() {
        for (before, word, expected, want) in [
            ("abc", "one", "oneabc", "steps: oabc|onabc|oneabc"),
            (
                "oneabc",
                "four",
                "oneabcfour",
                "steps: oneabcf|oneabcfo|oneabcfou|oneabcfour",
            ),
            ("", "x", "x", "steps: x"),
            (
                "abc",
                "three",
                "onethreeabc",
                "steps: fail: \"three\" typed into \"abc\" can't give \"onethreeabc\"",
            ),
        ] {
            let got = pill_self_check_with(&[
                ("FIDGET_SCENARIO_TYPE_BEFORE", before.as_ref()),
                ("FIDGET_SCENARIO_TYPE_WORD", word.as_ref()),
                ("FIDGET_SCENARIO_TYPE_EXPECTED", expected.as_ref()),
            ]);
            assert_eq!(got, want, "{word} into {before:?}");
        }
    }

    // Notepad's file reads through a share that lets Notepad keep writing; a
    // writer that shares nothing means not saved yet, never an error.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_reads_notepads_file_while_it_is_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.txt");
        fs::write(&path, "oneabc").unwrap();
        let read = || pill_self_check("FIDGET_SCENARIO_READ_DOC", path.as_os_str());
        assert_eq!(read(), "doc: oneabc");
        let sharing = std::fs::OpenOptions::new()
            .write(true)
            .share_mode(0x1 | 0x2)
            .open(&path)
            .unwrap();
        assert_eq!(read(), "doc: oneabc", "a writer that shares reading");
        drop(sharing);
        let exclusive = std::fs::OpenOptions::new()
            .write(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert_eq!(read(), "doc: busy", "a writer that shares nothing");
        drop(exclusive);
    }

    // An error the leaf did not expect still ends the run with a FAIL line in
    // results.txt, not only a PowerShell error on the console.
    #[test]
    fn chat_close_pill_type_win_writes_a_fail_line_for_an_unexpected_error() {
        let dir = tempfile::tempdir().unwrap();
        let results = dir.path().join("results.txt");
        let shell = if cfg!(windows) { "powershell" } else { "pwsh" };
        let out = Command::new(shell)
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
            .args(["--go", "fidget.exe", "fidget-test.exe"])
            .env("FIDGET_SCENARIO_UNEXPECTED", &results)
            .output()
            .unwrap_or_else(|e| panic!("{shell} must be on PATH: {e}"));
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let text = fs::read_to_string(&results).unwrap_or_default();
        assert!(
            text.contains("FAIL: unexpected error: boom from the self-check"),
            "{text}"
        );
    }

    // Notepad goes on a monitor no fullscreen app covers, primary first, sized
    // to its work area; with every monitor covered it stays on the primary.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_places_notepad_clear_of_a_fullscreen_app() {
        for (monitors, want) in [
            (
                "DISPLAY2,1,1,0,0,3440,1392;DISPLAY1,0,0,-1200,-209,0,1663",
                "place: DISPLAY1 (-1100,41) 1100x900 free",
            ),
            ("P,1,0,0,0,1920,1152", "place: P (400,250) 1400x900 free"),
            (
                "S,0,1,1920,0,3840,1080;P,1,0,0,0,1920,1152",
                "place: P (400,250) 1400x900 free",
            ),
            (
                "S,0,1,1920,0,3840,1080;P,1,1,0,0,1920,1152",
                "place: P (400,250) 1400x900 covered",
            ),
        ] {
            assert_eq!(
                pill_self_check("FIDGET_SCENARIO_MONITORS", monitors.as_ref()),
                want,
                "{monitors}"
            );
        }
    }

    // Move-Away waits for a hit-test miss only when Fidget last saw the cursor
    // on the sprite; off it, no line comes until the next periodic trace.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_waits_for_the_miss_only_after_a_hit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("process.log");
        let hit = "1792238673 hit-test: cursor(1720,1328) scale 1.0 -> point(1720,1328) on overlay 0 HIT  click-through OFF  <- flipped\n";
        let miss = "1792238674 hit-test: cursor(2120,1328) scale 1.0 -> point(2120,1328) on overlay 0 miss click-through on  <- flipped\n";
        for (log, want) in [
            (String::new(), "away: go"),
            (hit.to_string(), "away: wait"),
            (format!("{hit}{miss}"), "away: go"),
            (format!("{miss}{hit}"), "away: wait"),
        ] {
            fs::write(&path, &log).unwrap();
            assert_eq!(
                pill_self_check("FIDGET_SCENARIO_AWAY_LOG", path.as_os_str()),
                want,
                "{log}"
            );
        }
    }

    /// Whether cleanup may close the window this run opened, from the tabs at
    /// launch and the tabs left once `ours.txt` has closed.
    #[cfg(windows)]
    fn window_verdict(at_launch: &str, left: &str) -> String {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
            .args([
                "--go",
                "C:\\Windows\\System32\\cmd.exe",
                "C:\\Windows\\System32\\cmd.exe",
            ])
            .env("FIDGET_SCENARIO_NOTEPAD_TABS", at_launch)
            .env("FIDGET_SCENARIO_NOTEPAD_LEFT", left)
            .env("FIDGET_SCENARIO_DOC", "ours.txt")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    // Win11 Notepad is one process for every window, so a run that started it
    // closes only its own window, and only when no tab is left in it. Any tab,
    // even an Untitled one, may hold the user's unsaved text.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_closes_its_window_only_with_no_tab_left() {
        assert_eq!(window_verdict("ours.txt", "none"), "window: close");
        for (at_launch, left, want) in [
            // One tab with a blank name ("blank": an empty env var reads as unset).
            ("ours.txt", "blank", "\"\" is still open"),
            ("ours.txt", "Untitled", "\"Untitled\" is still open"),
            (
                "doc.txt|ours.txt",
                "doc.txt",
                "\"doc.txt\" was open at launch",
            ),
            (
                "ours.txt|Untitled",
                "Untitled",
                "\"Untitled\" was open at launch",
            ),
            (
                "notes.txt|ours.txt|Untitled|Untitled",
                "notes.txt|Untitled|Untitled",
                "\"notes.txt\" was open at launch",
            ),
            ("ours.txt", "todo.txt", "\"todo.txt\" is still open"),
            ("ours.txt", "Untitled*", "\"Untitled*\" is still open"),
        ] {
            assert_eq!(
                window_verdict(at_launch, left),
                format!("window: leave: {want}"),
                "{at_launch} -> {left}"
            );
        }
    }

    // A failed UI Automation read of a window that is still there throws, so
    // cleanup leaves it open; a window already gone has no tabs.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_a_failed_tab_read_never_reads_as_no_tabs() {
        for (mode, want) in [
            ("doc.txt|Untitled", "tabs: doc.txt|Untitled"),
            ("error-gone", "tabs: none"),
            (
                "error-open",
                "tabs: throws: Notepad's tabs could not be read: ",
            ),
        ] {
            let got = pill_self_check("FIDGET_SCENARIO_TAB_READ", mode.as_ref());
            assert!(got.starts_with(want), "{mode}: {got}");
        }
    }

    // Leaving Notepad's window open is a note in results.txt, not a cleanup
    // failure. The note must not leak into the return and turn a PASS into FAIL.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_leaving_the_window_is_not_a_cleanup_failure() {
        let dir = tempfile::tempdir().unwrap();
        let results = dir.path().join("results.txt");
        let out = pill_self_check("FIDGET_SCENARIO_LEAVE_NOTE", results.as_os_str());
        assert_eq!(out.lines().last(), Some("why: none"), "{out}");
        let text = fs::read_to_string(&results).unwrap_or_default();
        assert!(
            text.contains("note: cleanup left the Notepad window open: test"),
            "{text}"
        );
    }

    // Before launch the leaf reads WebView2's EBWebView\lockfile: missing and
    // free let the run go on, and so does a reader; held the way Chromium
    // holds it (write access, sharing only reads) is in use, with its pid.
    #[cfg(windows)]
    #[test]
    fn chat_close_pill_type_win_reads_the_webview2_profile_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        let profile = std::env::temp_dir().join(format!("pill-lock-{}", std::process::id()));
        let ebwebview = profile.join("EBWebView");
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&ebwebview).unwrap();
        let lock = |profile: &std::path::Path| {
            let out = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(repo_scenarios().join("manual-only/chat-close-pill-type.win.ps1"))
                .args([
                    "--go",
                    "C:\\Windows\\System32\\cmd.exe",
                    "C:\\Windows\\System32\\cmd.exe",
                ])
                .env("FIDGET_SCENARIO_PROFILE_LOCK", profile)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(0), "{out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        assert_eq!(lock(&profile), "lock: missing");

        let file = ebwebview.join("lockfile");
        // FILE_SHARE_READ, as process_singleton_win.cc opens it.
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0x1)
            .open(&file)
            .unwrap();
        assert_eq!(
            lock(&profile),
            format!("lock: in-use pid {}", std::process::id())
        );

        drop(held);
        assert_eq!(lock(&profile), "lock: free");

        // An indexer or antivirus reading the file does not hold the profile.
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&file)
            .unwrap();
        assert_eq!(lock(&profile), "lock: free", "a reader holds the lockfile");
        drop(reader);
        std::fs::remove_dir_all(&profile).unwrap();
    }

    // Windows PowerShell 5.1 compiles the shared waits' C# and passes their
    // self-check: only a piped line wakes a wait on an empty folder, the log
    // keeps the bytes (UTF-8, LF, non-ASCII), and a wait gives up at its cap.
    #[cfg(windows)]
    #[test]
    fn wait_helpers_win_wake_on_each_piped_line() {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(repo_scenarios().join("helpers/test-wait-helpers.ps1"))
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(0), "{text}");
        assert!(text.contains("all checks passed"), "{text}");
    }
}
