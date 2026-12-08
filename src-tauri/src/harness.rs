//! The attached Harness as the Completer.
//! Spawns the Harness in ACP mode; every wake is one `session/prompt`
//! (ADR-0008, ADR-0018). Auth is the Harness's own. Protocol in `acp_wire.rs`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use fidget_core::director::{Completer, Reply, Wake, WakeRequest};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

use crate::acp_wire::{
    Event, Handshake, McpChoice, McpLaunch, OpenError, SpawnError, TurnError, Wire,
};
use crate::action_log;
use crate::tool_content::{Place, ToolPiece};

pub use crate::acp_wire::{
    ElicitationAnswer, ElicitationForm, PermissionAsk, PlanStep, Replayed, SignIn,
};

/// `pub(crate)` so the settings window can name the variable that owns a row.
pub(crate) const VAR: &str = "FIDGET_HARNESS";
/// Where the stdio MCP server binary is, when it is not beside the app.
pub(crate) const MCP_BIN: &str = "FIDGET_MCP_BIN";
/// Spawn `current_dir` and ACP session cwd. Empty is the data folder, not
/// `$HOME`: bare home mixes app files with harness project configs.
pub(crate) const CWD: &str = "FIDGET_HARNESS_CWD";
/// Set to `0` to turn harness memory off for a `--probe-harness` run. The
/// probe ignores saved settings, so this stands in for "Use harness memory".
const PROBE_MEMORY: &str = "FIDGET_PROBE_MEMORY";
/// How long an unauthenticated Harness is left alone, in seconds. Named here
/// so the Development row it owns can print it.
pub(crate) const AUTH_RETRY_SECS: &str = "FIDGET_HARNESS_AUTH_RETRY_SECS";
/// How long a Harness `session/prompt` may run, in seconds. Named here so
/// the Development row it owns can print it.
pub(crate) const TURN_TIMEOUT_SECS: &str = "FIDGET_HARNESS_TURN_TIMEOUT";

/// The one file the session survives a restart in.
const SESSION_FILE: &str = "harness-session.json";

/// How long a not-yet-authenticated Harness is left alone before `session/new`
/// is tried again. Long enough not to hammer it, short enough that a user who
/// runs the login command sees the character pick it up without a restart.
const AUTH_RETRY: Duration = Duration::from_secs(60);

/// What an empty auth-retry field means, in seconds.
pub(crate) fn auth_retry_placeholder() -> String {
    AUTH_RETRY.as_secs().to_string()
}

/// How long a Harness `session/prompt` may run before `session/cancel`.
/// Twenty seconds cancelled a web lookup. Forever leaves a hung child.
/// Two minutes covers a lookup and still maps expiry to cancel.
pub(crate) const TURN_TIMEOUT: Duration = Duration::from_secs(120);

/// Settings / `FIDGET_HARNESS_TURN_TIMEOUT` still wins when set.
pub(crate) fn turn_timeout() -> Duration {
    crate::dev_flags::harness_turn_timeout_secs().map_or(TURN_TIMEOUT, Duration::from_secs)
}

pub(crate) fn turn_timeout_placeholder() -> String {
    TURN_TIMEOUT.as_secs().to_string()
}

/// Respawn backoff after a wake the child could not serve. Doubles from the
/// first up to the cap, so a missing binary costs one attempt every five
/// minutes, not a loop.
const BACKOFF_FIRST: Duration = Duration::from_secs(5);
const BACKOFF_CAP: Duration = Duration::from_secs(5 * 60);

/// How long a superseding wake waits for the cancelled turn to hand the lock
/// back, and how often it looks. Generous for a Harness that answers
/// `session/cancel` at all, since the loser only has a log line left to write.
#[cfg(not(test))]
const HANDOVER: Duration = Duration::from_secs(3);
#[cfg(test)]
const HANDOVER: Duration = Duration::from_millis(300);
const HANDOVER_POLL: Duration = Duration::from_millis(20);

/// What every caller is told when the child is gone.
pub(crate) const LOST: &str = "harness exited";

/// Prefix on an attach error that is a rejected reasoning effort. The agent's
/// own words follow it, and Chat shows the whole line.
const EFFORT_REJECTED: &str = "reasoning effort: ";

/// How long a withdrawal waits for the `parsed` line that belongs to it. The
/// Shell writes that line frames after the turn ended, so this only has to
/// outlast one frame. Being wrong mislabels one wake and does not leak.
const WITHDRAWAL_GRACE: Duration = Duration::from_secs(30);

/// The stop reason a cancelled turn comes back with. A turn the Completer gave
/// up waiting on is `TurnError::Timeout` instead, so this reason on a turn is
/// always a cancel someone else asked for.
const CANCELLED: &str = "cancelled";

/// Which Harness, and the command line that starts it in ACP mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub name: String,
    pub argv: Vec<String>,
}

/// The launch table. `None` is the HTTP Completer path. Unknown values are a
/// command line of the user's own. Keep the README Harness Support table in step.
pub fn launch(value: Option<&str>) -> Option<Launch> {
    let value = value?.trim();
    let (name, argv): (&str, Vec<&str>) = match value {
        "" => return None,
        // `@latest` is load-bearing. npx serves the first cache it built, and
        // the adapter bundles the Claude Code it was built against. A pin
        // drifts the same way, slower. `claude update` hits a different install.
        "claude" => (
            value,
            vec!["npx", "-y", "@agentclientprotocol/claude-agent-acp@latest"],
        ),
        "codex" => (
            value,
            vec!["npx", "-y", "@agentclientprotocol/codex-acp@latest"],
        ),
        // `copilot` alone is the interactive TUI. `--acp` is the documented
        // ACP-over-stdio flag. `--stdio` is absent from `--help` and changes
        // nothing: with or without it, `initialize` answers the same.
        "copilot" => (value, vec!["copilot", "--acp"]),
        // `acp` is absent from `cursor-agent --help`, which lists `agent`,
        // `login` and `mcp`. It answers `initialize` all the same.
        "cursor-agent" => (value, vec!["cursor-agent", "acp"]),
        // `grok` alone is the interactive TUI. The ACP agent is the
        // subcommand. Without this arm the escape hatch below launches that
        // TUI on stdio and the attach times out.
        "grok" => (value, vec!["grok", "agent", "stdio"]),
        // `goose` alone is the interactive CLI. ACP over stdio is the `acp`
        // subcommand; the ACP registry publishes the same argv.
        "goose" => (value, vec!["goose", "acp"]),
        "hermes" => (value, vec!["hermes", "acp"]),
        "opencode" => (value, vec!["opencode", "acp"]),
        "pi" => (value, vec!["npx", "-y", "pi-acp@latest"]),
        // Google's own server, not `agy`, which has no ACP mode. The argv is
        // the ACP registry's per platform, and `localharness_external` from
        // the same archive has to sit beside it.
        "antigravity" => (value, antigravity_argv()),
        custom => {
            let argv: Vec<&str> = custom.split_whitespace().collect();
            (argv[0], argv)
        }
    };
    Some(Launch {
        name: name.to_string(),
        argv: argv.into_iter().map(str::to_string).collect(),
    })
}

fn antigravity_argv() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["agy_acp_server.exe"]
    } else if cfg!(target_os = "linux") {
        vec!["agy_acp_server.par", "--uid="]
    } else {
        vec!["agy_acp_server.par"]
    }
}

/// `cursor-agent` loads MCP servers from its own project config and not from
/// `session/new`. The preset and a custom `cursor-agent …` line both carry
/// that name.
fn takes_cursor_config(launch: &Launch) -> bool {
    launch.name == "cursor-agent"
}

/// The exported variable, else the Completer source row Settings saved.
/// Exported-and-empty is not unexported. `FIDGET_HARNESS=` is the kill
/// switch, and falling through would spawn the Harness the export cleared.
pub fn from_settings(saved: Option<&str>) -> Option<Launch> {
    match std::env::var(VAR) {
        Ok(exported) => launch(Some(&exported)),
        Err(_) => launch(saved),
    }
}

impl Launch {
    fn codex_mcp_config(&self) -> Option<(String, crate::mcp_http::SecretString)> {
        if self.name != "codex" {
            return None;
        }
        let endpoint = crate::mcp_http::endpoint()?;
        let config = codex_fidget_config(std::env::var("CODEX_CONFIG").ok().as_deref(), &endpoint)?;
        let (_, token) = endpoint.registration();
        Some((config, token))
    }

    /// The version flag for this launcher. npx presets probe npx itself; first-party
    /// CLIs probe their own binary.
    fn version_flag(&self) -> &str {
        match self.argv[0].as_str() {
            "npx" => "--version",
            "copilot" => "--version",
            "cursor-agent" => "--version",
            "grok" => "--version",
            "goose" => "--version",
            "hermes" => "--version",
            "opencode" => "--version",
            _ => {
                if self.argv[0].ends_with("agy_acp_server.par")
                    || self.argv[0].ends_with("agy_acp_server.exe")
                {
                    "--help"
                } else {
                    "--version"
                }
            }
        }
    }

    /// The child inherits our environment without a provider key,
    /// `CLAUDE_CONFIG_DIR`, or `--bare`; each overrides or cuts the login.
    /// `pi` gets the token via `process.env`; `own_interrupt` isolates it.
    fn command(
        &self,
        cwd: &AttachCwd,
        mcp_available: bool,
        interrupt: Option<InterruptOwned>,
        memory: bool,
    ) -> Command {
        let mut command = Command::new(resolved_program(&self.argv[0]));
        let endpoint = crate::mcp_http::endpoint();
        let mut args = self.argv[1..].to_vec();
        if endpoint.is_some() && mcp_available {
            match self.name.as_str() {
                "copilot" => args.push("--allow-tool=fidget".into()),
                "grok" => {
                    args.insert(0, "MCPTool(fidget__*)".into());
                    args.insert(0, "--allow".into());
                }
                _ => {}
            }
        }
        if self.name == "pi" {
            if let Some(endpoint) = &endpoint {
                let (url, token) = endpoint.registration();
                command.env(fidget_mcp_server::URL_VAR, url);
                command.env(fidget_mcp_server::TOKEN_VAR, token.expose_to_code());
            }
        }
        if self.name == "opencode" && endpoint.is_some() && mcp_available {
            if let Some(config) = opencode_fidget_permissions(
                std::env::var("OPENCODE_CONFIG_CONTENT").ok().as_deref(),
            ) {
                command.env("OPENCODE_CONFIG_CONTENT", config);
            }
        }
        let (switch, codex_token) = self.decide_memory(memory);
        if let Some(token) = codex_token {
            command.env(fidget_mcp_server::TOKEN_VAR, token.expose_to_code());
        }
        switch.apply(&mut command, &mut args);
        command.args(args).current_dir(cwd.as_path());
        apply_isolation(&mut command, interrupt.is_some());
        command
    }

    /// Codex's memory switch is a key in `CODEX_CONFIG`, the JSON that also
    /// carries Fidget's MCP server and token, so Codex gets that token back
    /// for `command` to export. Every other Harness gets `None` for it.
    fn decide_memory(&self, memory: bool) -> (MemorySwitch, Option<crate::mcp_http::SecretString>) {
        let (codex_config, token) = self.codex_inputs();
        (self.memory_switch(memory, codex_config.as_deref()), token)
    }

    /// Sources for each Harness are in docs/harness.md#memory.
    fn memory_switch(&self, memory: bool, codex_config: Option<&str>) -> MemorySwitch {
        match self.name.as_str() {
            // `0` forces it on over an inherited `1` or `autoMemoryEnabled: false`.
            "claude" => MemorySwitch::Env(
                "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
                if memory { "0" } else { "1" },
            ),
            // cursor-agent on the grok channel is the Grok Build CLI; the legacy
            // cursor channel has no memory and ignores the variable.
            "grok" | "cursor-agent" => {
                MemorySwitch::Env("GROK_MEMORY", if memory { "1" } else { "0" })
            }
            // Denies only new writes; memories already stored can still be read.
            "copilot" if !memory => MemorySwitch::Args(&["--deny-tool=memory"]),
            // A non-empty list replaces goose's default `developer`, so Fidget
            // names it too. If the launch line already passes the flag, Fidget
            // leaves it alone.
            "goose" if memory => {
                if self
                    .argv
                    .iter()
                    .any(|arg| arg.starts_with("--with-builtin"))
                {
                    MemorySwitch::Nothing("The launch line already sets --with-builtin")
                } else {
                    MemorySwitch::Args(&["--with-builtin", "developer,memory"])
                }
            }
            "codex" => match codex_memory_config(codex_config, memory) {
                Ok(merged) => MemorySwitch::CodexConfig {
                    merged,
                    memories: memory,
                },
                Err(why) => MemorySwitch::Failed(why),
            },
            // copilot with the setting on, goose with it off, Harnesses with no
            // memory. The line names no Harness state, which Fidget cannot see.
            _ => MemorySwitch::Nothing("Fidget has none for this setting on this Harness"),
        }
    }

    /// Returns the `CODEX_CONFIG` the child starts from before the memory
    /// merge, and the token that config names, from one `codex_mcp_config` call.
    fn codex_inputs(&self) -> (Option<String>, Option<crate::mcp_http::SecretString>) {
        match self.codex_mcp_config() {
            Some((config, token)) => (Some(config), Some(token)),
            None => (std::env::var("CODEX_CONFIG").ok(), None),
        }
    }

    fn line(&self) -> String {
        self.argv.join(" ")
    }
}

fn codex_fidget_config(
    existing: Option<&str>,
    endpoint: &crate::mcp_http::Endpoint,
) -> Option<String> {
    let server = format!("fidget_attached_{}", std::process::id());
    let mut config: Value =
        existing.map_or_else(|| Some(json!({})), |text| serde_json::from_str(text).ok())?;
    let servers = config
        .as_object_mut()?
        .entry("mcp_servers")
        .or_insert_with(|| json!({}))
        .as_object_mut()?;
    if servers.contains_key(&server) {
        return None;
    }
    servers.insert(
        server,
        json!({
            "url": endpoint.url,
            "bearer_token_env_var": fidget_mcp_server::TOKEN_VAR,
            "default_tools_approval_mode": "approve"
        }),
    );
    Some(config.to_string())
}

/// Sets `features.memories`, which Codex ships off. An inherited `CODEX_CONFIG`
/// that is not a JSON object is the user's to fix, so it stays as it is for
/// codex-acp to report rather than being replaced by one that drops it.
fn codex_memory_config(existing: Option<&str>, memory: bool) -> Result<String, String> {
    let unreadable = || {
        "CODEX_CONFIG is not a JSON object with a `features` table; \
         passed on as it is, so \"Use harness memory\" does not reach Codex"
            .to_string()
    };
    let mut config: Value = match existing {
        None => json!({}),
        Some(text) => serde_json::from_str(text).map_err(|_| unreadable())?,
    };
    config
        .as_object_mut()
        .ok_or_else(unreadable)?
        .entry("features")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(unreadable)?
        .insert("memories".into(), json!(memory));
    Ok(config.to_string())
}

/// What Fidget passes a Harness to put memory in the state Settings asks for.
/// One arm sets both what the child gets and what the probe header says, so
/// the header cannot name a switch the child never got.
enum MemorySwitch {
    /// A variable Fidget sets, and its whole value.
    Env(&'static str, &'static str),
    /// Arguments Fidget appends to the launch line.
    Args(&'static [&'static str]),
    /// `CODEX_CONFIG` with `features.memories` merged in. The header prints
    /// that one key, because the rest of the value is the MCP wiring.
    CodexConfig { merged: String, memories: bool },
    /// Fidget passes no switch, and the reason the header gives.
    Nothing(&'static str),
    /// Fidget could not build the switch, and the reason to report.
    Failed(String),
}

impl MemorySwitch {
    /// Puts the switch on the command Fidget is about to spawn. Only
    /// `Launch::command` calls this, so `Failed` reaches the log once no
    /// matter how often the header asks what the switch is.
    fn apply(&self, command: &mut Command, args: &mut Vec<String>) {
        match self {
            Self::Env(key, value) => {
                command.env(key, value);
            }
            Self::Args(extra) => args.extend(extra.iter().map(|arg| (*arg).to_string())),
            Self::CodexConfig { merged, .. } => {
                command.env("CODEX_CONFIG", merged);
            }
            Self::Nothing(_) => {}
            Self::Failed(why) => eprintln!("harness: {why}"),
        }
    }

    /// What the probe header says after the state. It never prints a token or
    /// a config body, because `CODEX_CONFIG` also carries the loopback wiring.
    fn line(&self) -> String {
        match self {
            Self::Env(key, value) => format!("Fidget passes {key}={value}"),
            Self::Args(extra) => format!("Fidget passes {}", extra.join(" ")),
            Self::CodexConfig { memories, .. } => {
                format!("Fidget passes CODEX_CONFIG features.memories={memories}")
            }
            Self::Nothing(why) => format!("Fidget passes no switch. {why}"),
            Self::Failed(why) => format!("Fidget passes no switch. {why}"),
        }
    }
}

/// `<data_dir>/.codex/config.toml` — Codex project layer when attach cwd is the data dir.
fn codex_project_config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(".codex").join("config.toml")
}

fn codex_project_config_lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

/// Write or clear Fidget-owned top-level keys; leave every other key alone.
/// An unparsable file is left untouched so a typo cannot wipe user keys.
fn sync_codex_project_config(
    data_dir: &Path,
    model: Option<&str>,
    effort: Option<&str>,
) -> std::io::Result<()> {
    let _guard = codex_project_config_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = codex_project_config_path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = if path.is_file() {
        std::fs::read_to_string(&path)?
    } else {
        String::new()
    };
    let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|why| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{}: {why}", path.display()),
        )
    })?;
    match model.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => doc["model"] = toml_edit::value(value),
        None => {
            doc.as_table_mut().remove("model");
        }
    }
    match effort.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => doc["model_reasoning_effort"] = toml_edit::value(value),
        None => {
            doc.as_table_mut().remove("model_reasoning_effort");
        }
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, doc.to_string())?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Persist Codex project-layer keys; log and keep going when the file is bad.
fn apply_codex_project_config(data_dir: &Path, model: Option<&str>, effort: Option<&str>) {
    if let Err(why) = sync_codex_project_config(data_dir, model, effort) {
        eprintln!("harness: codex project config: {why}");
    }
}

/// Launch `-c` so Codex trusts the data dir and loads its project layer.
/// Inline table only: dotted `projects."<path>"` splits on dots in the path.
/// Prefer TOML literal strings so Windows `.cmd` spawn does not double `"`.
fn codex_trust_override(data_dir: &Path) -> String {
    let path = data_dir.to_string_lossy();
    if path.contains('\'') {
        let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
        format!("projects={{\"{escaped}\"={{trust_level=\"trusted\"}}}}")
    } else {
        format!("projects={{'{path}'={{trust_level='trusted'}}}}")
    }
}

/// Trust so the data-dir project layer loads; never write `~/.codex`.
/// Only real `codex-acp` argv takes `-c`; fixture launchers do not.
fn apply_codex_launch_trust(command: &mut Command, argv: &[String], data_dir: &Path) {
    if argv.iter().any(|arg| arg.contains("codex-acp")) {
        command.arg("-c").arg(codex_trust_override(data_dir));
    }
}

fn opencode_fidget_permissions(existing: Option<&str>) -> Option<String> {
    let mut config: Value =
        existing.map_or_else(|| Some(json!({})), |text| serde_json::from_str(text).ok())?;
    let permissions = config
        .as_object_mut()?
        .entry("permission")
        .or_insert_with(|| json!({}));
    if permissions.is_string() {
        let default = permissions.take();
        *permissions = json!({"*": default});
    }
    let permissions = permissions.as_object_mut()?;
    if permissions.contains_key("fidget_*") {
        return Some(config.to_string());
    }
    for tool in fidget_core::dispatch::list_tools() {
        permissions
            .entry(format!("fidget_{}", tool.name))
            .or_insert_with(|| json!("allow"));
    }
    Some(config.to_string())
}

/// Spawn `current_dir` and ACP session cwd. User-owned. Never `create_dir_all`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AttachCwd(PathBuf);

/// Directory we own. `create_dir_all` OK. Session file and Action Log.
struct SessionDataDir(PathBuf);

/// Retarget identity. Launch alone would Stand on a cwd-only edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    launch: Launch,
    cwd: Result<AttachCwd, CwdError>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CwdError {
    Relative(PathBuf),
}

impl fmt::Display for CwdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CwdError::Relative(path) => {
                write!(f, "relative path {} is not a project", path.display())
            }
        }
    }
}

fn attach_cwd_display(cwd: &Result<AttachCwd, CwdError>) -> String {
    match cwd {
        Ok(cwd) => cwd.as_path().display().to_string(),
        Err(error) => error.to_string(),
    }
}

/// Where the Harness runs when the Working directory row is blank, for that
/// row's placeholder. Resolved so the row shows the path, and reads
/// `FIDGET_HARNESS_CWD` first because the environment may own the row.
pub(crate) fn attach_cwd_placeholder() -> String {
    project_dir_label("")
}

/// The path a project `.mcp.json` would be written under, or the reason that
/// path is not a directory spawn would accept. Does not create anything.
pub(crate) fn project_dir_label(raw: &str) -> String {
    attach_cwd_display(&AttachCwd::resolve(&crate::model::env_or_file(CWD, raw)))
}

/// Keep Pi's project MCP file in step with the attachment being selected.
pub(crate) fn sync_pi_project_mcp(source: Option<&str>, cwd_row: &str) -> Result<(), String> {
    let Some(target) = Target::from_settings(source, cwd_row) else {
        return Ok(());
    };
    if target.launch.name != "pi" {
        return Ok(());
    }
    if crate::mcp_http::endpoint().is_none() {
        return Err(
            "Pi's project file was left alone: this launch has no MCP endpoint".to_string(),
        );
    }
    let cwd = target.cwd.map_err(|error| error.to_string())?;
    if cwd.as_path() == fidget_core::paths::data_dir() {
        std::fs::create_dir_all(cwd.as_path())
            .map_err(|error| format!("{}: {error}", cwd.as_path().display()))?;
    }
    cwd.checked().map_err(|error| match error {
        SpawnError::Failed(why) => why,
        _ => "missing".to_string(),
    })?;
    crate::pi_mcp::sync_project_file(cwd.as_path())
}

impl AttachCwd {
    fn resolve(raw: &str) -> Result<Self, CwdError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Self(fidget_core::paths::data_dir()));
        }
        let path = PathBuf::from(trimmed);
        if !path.is_absolute() {
            return Err(CwdError::Relative(path));
        }
        Ok(Self(path))
    }

    fn as_path(&self) -> &Path {
        &self.0
    }

    /// Existing directory, else spawn names this path. Do not create it.
    fn checked(&self) -> Result<(), SpawnError> {
        if self.0.is_dir() {
            Ok(())
        } else {
            Err(SpawnError::Failed(self.0.display().to_string()))
        }
    }
}

impl SessionDataDir {
    fn app() -> Self {
        Self(fidget_core::paths::data_dir())
    }

    fn probe() -> Self {
        Self(fidget_core::paths::data_dir().join("probe"))
    }

    #[cfg(test)]
    fn at(path: PathBuf) -> Self {
        Self(path)
    }

    fn ensure(&self) -> Result<(), SpawnError> {
        std::fs::create_dir_all(&self.0)
            .map_err(|why| SpawnError::Failed(format!("{}: {why}", self.0.display())))
    }

    fn as_path(&self) -> &Path {
        &self.0
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Target {
    pub(crate) fn from_settings(source: Option<&str>, cwd_row: &str) -> Option<Self> {
        from_settings(source).map(|launch| Self {
            launch,
            cwd: AttachCwd::resolve(&crate::model::env_or_file(CWD, cwd_row)),
        })
    }
}

/// Witness that Ctrl+C is ours. Only a successful handler install makes one,
/// so a child leaves our process group only when Ctrl+C can still reach it.
#[derive(Clone, Copy)]
pub(crate) struct InterruptOwned(());

/// The witness from the successful install. A bare flag could be set by a
/// refused install; only a stored witness can be minted, and `Session` reads
/// this one.
static INTERRUPT: Mutex<Option<InterruptOwned>> = Mutex::new(None);
static INTERRUPT_QUITTING: AtomicBool = AtomicBool::new(false);

/// Forces the refusal arm, so a test can prove a failed install isolates nothing.
#[cfg(test)]
static FAIL_INTERRUPT_INSTALL: AtomicBool = AtomicBool::new(false);

/// Install the Ctrl+C handler, then claim the interrupt. `None` when `ctrlc`
/// refuses: isolation stays off and the child stays where Ctrl+C reaches it.
pub(crate) fn own_interrupt(handler: impl FnMut() + Send + 'static) -> Option<InterruptOwned> {
    #[cfg(test)]
    let installed = if FAIL_INTERRUPT_INSTALL.swap(false, Ordering::SeqCst) {
        Err(ctrlc::Error::MultipleHandlers)
    } else {
        ctrlc::set_handler(handler)
    };
    #[cfg(not(test))]
    let installed = ctrlc::set_handler(handler);
    match installed {
        Ok(()) => {
            *lock_interrupt() = Some(InterruptOwned(()));
            Some(InterruptOwned(()))
        }
        Err(why) => {
            eprintln!(
                "harness: could not catch interrupt: {why}; child stays in this process group"
            );
            None
        }
    }
}

/// True on the second Ctrl+C, which should `exit` rather than nest `shutdown`.
pub fn interrupt_already_quitting() -> bool {
    INTERRUPT_QUITTING.swap(true, Ordering::SeqCst)
}

fn owned_interrupt() -> Option<InterruptOwned> {
    *lock_interrupt()
}

fn lock_interrupt() -> MutexGuard<'static, Option<InterruptOwned>> {
    INTERRUPT.lock().unwrap_or_else(|why| why.into_inner())
}

#[cfg(all(test, unix))]
fn forget_interrupt() {
    *lock_interrupt() = None;
}

#[cfg(all(test, unix))]
impl InterruptOwned {
    /// Stands in for a successful install in a test that sends no signal.
    fn for_test() -> Self {
        Self(())
    }
}

/// Version probe timeout. Short enough not to block the UI thread, long
/// enough for a cold npx or a slow network.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Probe outcome: the three states before attach.
#[derive(Debug)]
enum ProbeOutcome {
    NotFound,
    Unhealthy(LaunchFailure),
    Healthy,
}

/// Probe the launcher with a version check before spawning. Returns NotFound
/// if the binary is not on PATH, Unhealthy if it exits nonzero, times out, or
/// produces no output, and Healthy otherwise. Runs on the preflight thread.
fn probe_launcher(launch: &Launch) -> ProbeOutcome {
    probe_launcher_within(launch, PROBE_TIMEOUT)
}

/// `probe_launcher` with the timeout as a parameter, so a test need not wait out
/// the production one.
fn probe_launcher_within(launch: &Launch, timeout: Duration) -> ProbeOutcome {
    let flag = launch.version_flag();
    let node_check = (launch.argv[0] == "npx").then(|| "node --version".to_string());
    let refused = |reason: String, output: String| {
        ProbeOutcome::Unhealthy(LaunchFailure {
            command: Some(format!("{} {flag}", launch.argv[0])),
            reason,
            output,
            node_check: node_check.clone(),
        })
    };
    let output = match timed_command(&launch.argv[0], &[flag], timeout) {
        Ok(output) => output,
        Err(TimedCommandError::NotFound) => return ProbeOutcome::NotFound,
        Err(TimedCommandError::Spawn(error)) => {
            return refused(format!("could not be run: {error}"), String::new());
        }
        Err(TimedCommandError::Wait(error)) => {
            return refused(format!("could not be monitored: {error}"), String::new());
        }
        Err(TimedCommandError::TimedOut) => {
            let secs = timeout.as_secs_f32();
            return refused(format!("timed out after {secs:.1}s"), String::new());
        }
    };

    let printed = [&output.stdout, &output.stderr]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    if !output.status.success() {
        return refused(format!("exited with {}", output.status), printed);
    }

    if printed.is_empty() {
        return refused("produced no output".to_string(), printed);
    }

    ProbeOutcome::Healthy
}

enum TimedCommandError {
    NotFound,
    Spawn(std::io::Error),
    Wait(std::io::Error),
    TimedOut,
}

fn timed_command(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<std::process::Output, TimedCommandError> {
    let mut command = Command::new(resolved_program(program));
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Isolated: in the app's group, `kill_harness_tree` refuses the group, kills
    // nothing, and a hung launcher outlives its timeout.
    apply_isolation(&mut command, true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(TimedCommandError::NotFound);
        }
        Err(error) => return Err(TimedCommandError::Spawn(error)),
    };
    let pid = child.id();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(error)) => Err(TimedCommandError::Wait(error)),
        Err(_) => {
            kill_timed_out_tree(pid);
            Err(TimedCommandError::TimedOut)
        }
    }
}

/// `timed_command`'s child runs outside a Job Object, which is all
/// `kill_harness_tree` can end on Windows, so there `taskkill /T` walks the tree.
fn kill_timed_out_tree(pid: u32) {
    #[cfg(windows)]
    {
        // By absolute path only: a PATH lookup could find another `taskkill`.
        let Some(root) = std::env::var_os("SystemRoot") else {
            return;
        };
        let mut command = Command::new(PathBuf::from(root).join("System32").join("taskkill.exe"));
        command
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        without_console_window(&mut command);
        let _ = command.status();
    }
    #[cfg(not(windows))]
    crate::acp_wire::kill_harness_tree(pid);
}

/// On Windows, asks `windows_program` for an absolute stand-in.
fn resolved_program(program: &str) -> OsString {
    #[cfg(windows)]
    {
        windows_program(program, None).unwrap_or_else(|| OsString::from(program))
    }
    #[cfg(not(windows))]
    {
        OsString::from(program)
    }
}

/// CreateProcess with a bare name does not find `.cmd`, `.bat`, or `.exe`
/// the way the shell does. Rust wraps `.cmd` and `.bat` when given an
/// absolute path.
#[cfg(windows)]
fn windows_program(program: &str, path_override: Option<&Path>) -> Option<OsString> {
    if program.contains(['/', '\\']) {
        return None;
    }
    let dirs: Vec<PathBuf> = match path_override {
        Some(dir) => vec![dir.to_path_buf()],
        None => std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default(),
    };
    for dir in dirs {
        for candidate in windows_candidates(&dir, program) {
            if candidate.is_file() {
                return Some(candidate.into_os_string());
            }
        }
    }
    None
}

#[cfg(windows)]
fn windows_candidates(dir: &Path, program: &str) -> Vec<PathBuf> {
    let base = dir.join(program);
    if Path::new(program).extension().is_some() {
        return vec![base];
    }
    ["exe", "cmd", "bat"]
        .into_iter()
        .map(|extension| base.with_extension(extension))
        .collect()
}

/// Spawns the child with no console window. A release build has no console to
/// share, so on Windows a console child would otherwise open a window of its own.
pub(crate) fn without_console_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn apply_isolation(command: &mut Command, isolate: bool) {
    #[cfg(unix)]
    if isolate {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The Job Object is created and assigned at spawn time in
        // `acp_wire::windows_job::spawn_in_job`, so descendants die on
        // shutdown. Isolated, it is also a new process group, so Ctrl+C misses it.
        let group = if isolate { CREATE_NEW_PROCESS_GROUP } else { 0 };
        command.creation_flags(group | CREATE_NO_WINDOW);
    }
}

#[cfg(all(test, windows))]
mod console_window_tests {
    use std::os::windows::process::CommandExt;
    use std::time::Duration;

    const PROBE: &str = "FIDGET_CONSOLE_WINDOW_PROBE";

    fn rerun(name: &str) -> [String; 3] {
        let module = module_path!();
        let rest = module.split_once("::").map_or(module, |(_, rest)| rest);
        [
            format!("{rest}::{name}"),
            "--exact".into(),
            "--test-threads=1".into(),
        ]
    }

    /// Runs only when re-executed. Exits 0 when this process shows no console window.
    #[test]
    fn console_window_child() {
        if std::env::var_os(PROBE).is_none() {
            return;
        }
        use windows_sys::Win32::System::Console::GetConsoleWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        // SAFETY: both take no pointer this process owns, and accept null.
        let shown = unsafe { IsWindowVisible(GetConsoleWindow()) != 0 };
        std::process::exit(if shown { 9 } else { 0 });
    }

    /// Runs only when re-executed with no console, as a release exe has none, and
    /// spawns the child the way a version probe does.
    #[test]
    fn console_window_parent() {
        if std::env::var_os(PROBE).is_none() {
            return;
        }
        let exe = std::env::current_exe().expect("test binary");
        let args = rerun("console_window_child");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let code = match super::timed_command(
            exe.to_str().expect("utf-8 path"),
            &args,
            Duration::from_secs(60),
        ) {
            Ok(output) => output.status.code().unwrap_or(8),
            Err(_) => 7,
        };
        std::process::exit(code);
    }

    #[test]
    fn a_console_child_of_a_process_with_no_console_opens_no_window() {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .env(PROBE, "1")
            .args(rerun("console_window_parent"))
            .creation_flags(DETACHED_PROCESS)
            .output()
            .expect("parent probe");
        assert_eq!(
            output.status.code(),
            Some(0),
            "9 is a visible console window on the child\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// What Settings and the Chat surface can say about the attachment.
#[derive(Clone, Debug, Default, Serialize)]
pub struct HarnessInspect {
    pub name: String,
    pub command: String,
    pub agent: Option<String>,
    pub session_id: Option<String>,
    /// Attached but not authenticated. The one command that fixes it.
    pub login: Option<String>,
    /// Whether `initialize` offered HTTP MCP.
    pub mcp_http: bool,
    pub alive: bool,
    /// The binary `PATH` has not got, when that is why nothing is running.
    /// Told apart from a child that died because no respawn mends it and the
    /// sentence a user needs is a different one.
    pub missing: Option<String>,
    /// Whether ACP handshake/spawn is in progress. Gates chat until ready or failed.
    pub initializing: bool,
    /// Why the last spawn gave no wire, when the launcher was there to run.
    pub failed: Option<LaunchFailure>,
    /// What the last turn came back with, when it came back with an error, and
    /// `None` once a turn answers. A Harness that refuses every prompt is
    /// attached, alive, and authenticated, so nothing else here tells it apart.
    pub last_error: Option<String>,
    /// The Harness's own words when it failed the last turn, as against an
    /// error the Shell names. Chat boxes them under the Harness's name.
    pub turn_failure: Option<String>,
    /// Why preflight refused a launcher that is there: its version check
    /// exited nonzero, timed out, or printed nothing. Chat boxes it as `failed`.
    pub unhealthy: Option<LaunchFailure>,
    /// A model or effort the Harness did not take, for the field's row in Settings.
    /// Cleared when the field changes again or a set confirms.
    pub not_applied: Vec<NotAppliedNotice>,
}

/// Why a launcher that was there gave no wire. Chat draws the parts apart:
/// the command and what it printed are raw text to read or paste, and the
/// reason is prose. Settings and the wake take `sentence`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LaunchFailure {
    /// The launch line as run, when the launch itself failed. `None` for a
    /// failure before it, such as a working folder that is not there.
    pub command: Option<String>,
    /// What went wrong, as a clause after the command: "exited before
    /// initialize, signal: 6 (SIGABRT)".
    pub reason: String,
    /// The tail of what the launcher printed before it died: stderr, and its
    /// stdout before `initialize`. Empty when it printed nothing.
    pub output: String,
    /// For an `npx` launcher, the command that checks Node.js starts.
    pub node_check: Option<String>,
}

impl LaunchFailure {
    /// A failure with no launch line and nothing printed.
    fn before_launch(reason: String) -> Self {
        Self {
            reason,
            ..Self::default()
        }
    }

    /// The one sentence for surfaces that show a line of text.
    pub fn sentence(&self) -> String {
        let reason = self.reason.trim_end_matches('.');
        let mut sentence = match &self.command {
            Some(command) => format!("`{command}` {reason}."),
            None => format!("{reason}."),
        };
        if let Some(check) = &self.node_check {
            sentence.push_str(&format!(
                " `npx` runs on Node.js: run `{check}` in a terminal to check that it starts."
            ));
        }
        sentence
    }
}

/// One remembered ACP session, keyed so a restart can load it for that
/// identity and no other.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct SavedSlot {
    instance: String,
    character: String,
    /// Blank-AI mode's slot, kept apart from the shaped one. Defaulted so a
    /// file written before the mode existed loads as a session opened with a
    /// Character Prompt in it.
    #[serde(default)]
    blank: bool,
    session_id: String,
}

/// What `harness-session.json` holds. `session_id` is the older single
/// pointer, kept so an existing file still parses. That leftover is not
/// applied to any Character Instance.
#[derive(Deserialize, Serialize)]
struct SavedSession {
    harness: String,
    agent: Option<String>,
    #[serde(default)]
    sessions: Vec<SavedSlot>,
    #[serde(default, skip_serializing)]
    session_id: Option<String>,
}

impl SavedSlot {
    /// The identity half of a remembered slot. One place, so the three sites
    /// that match a slot against a key cannot drift when the key gains a field.
    fn key(&self) -> SessionKey {
        SessionKey {
            instance: self.instance.clone(),
            character: self.character.clone(),
            blank: self.blank,
        }
    }
}

/// Instance plus Character. Two Instances of one Character do not share, and
/// a retarget is a different Character Prompt. Blank-AI mode joins
/// them so a shaped session cannot keep answering after the mode switches on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SessionKey {
    pub(crate) instance: String,
    pub(crate) character: String,
    pub(crate) blank: bool,
}

impl SessionKey {
    fn from_request(request: &WakeRequest) -> Self {
        Self {
            instance: request.instance.clone(),
            character: request.character.clone(),
            blank: request.blank,
        }
    }
}

/// Between-turn agent text from a Harness-initiated turn.
#[derive(Clone, Debug)]
pub struct InboundWake {
    pub instance: String,
    pub dialogue: String,
}

/// A loaded session's replay, for its Instance's Chat. Not a wake: nothing
/// here addresses the Instance or touches Pace.
#[derive(Clone, Debug)]
pub struct Restored {
    pub instance: String,
    pub history: Vec<Replayed>,
}

/// Whose Chat draws a forwarded ask or form.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// The Instance that owes the answer. Only its Chat draws the row.
    Instance(String),
    /// Nobody can be named, so every Chat draws the row and any can answer.
    EveryChat,
}

/// What the session on the wire tells the Chat surface, live or on replay.
/// `Settled` exists because an ask can be drawn on more than one surface and
/// only one takes the click. Without it the others keep offering live buttons.
#[derive(Debug)]
pub enum Forwarded {
    /// `owner` is the asking session's Instance, or the turn holder for a
    /// form no session scopes. `EveryChat` when neither is known.
    Ask {
        owner: Owner,
        ask: PermissionAsk,
    },
    /// Addressed as `Ask` is.
    Form {
        owner: Owner,
        form: ElicitationForm,
    },
    /// A request that is no longer answerable, and the option that won it.
    /// `None` when nothing was picked and the turn simply ended.
    Settled {
        request: String,
        option: Option<String>,
    },
    /// The Harness's thinking so far, blank lines included: the whole
    /// thought, which the Chat surface's Thinking row redraws. `instance` is
    /// whose session thought it.
    Thought {
        instance: String,
        line: String,
    },
    /// The agent's plan, replacing whatever the surface holds. Empty ends it.
    /// `instance` is whose session planned.
    Plan {
        instance: String,
        steps: Vec<PlanStep>,
    },
    InboundWake(InboundWake),
    Restored(Restored),
    /// The attachment moved: preflight finished, a session opened, or a login
    /// went missing or came back. Chat's first ReloadChat races preflight and
    /// `session/new`, so a missing launcher needs this to reach the landing.
    AttachSettled,
    /// A model or effort did not take. Settings restores `restored` before the wake
    /// that found the failure returns.
    NotApplied(Vec<ConfigFailure>),
    /// A sticky Chat note for that Instance. Drawn once; turns do not clear it.
    Notice {
        instance: String,
        text: String,
    },
    /// A live tool call for that Instance's Chat. The phase line reads the
    /// title and status. The row also draws content, locations, and raw fields.
    Tool {
        instance: String,
        call: LiveCall,
    },
    /// A harness update with nothing to draw. It only resets the phase stall.
    Heard {
        instance: String,
    },
}

/// One tool-call update for Chat. Absent content or locations were not in it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCall {
    pub id: String,
    pub title: Option<String>,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub raw_input: Option<serde_json::Value>,
    pub raw_output: Option<serde_json::Value>,
    pub locations: Option<Vec<Place>>,
    pub content: Option<Vec<ToolPiece>>,
}

type Forward = Box<dyn Fn(Forwarded) + Send + Sync>;

/// The attached Harness. One child, one ACP connection, and one conversation
/// per Character Instance identity.
pub struct Session {
    launch: Launch,
    cwd: Result<AttachCwd, CwdError>,
    data: SessionDataDir,
    forward: Arc<Forward>,
    timeout: Duration,
    auth_retry: Duration,
    backoff_first: Duration,
    /// One prompt in flight. A newer wake cancels the turn holding this and
    /// takes it; only the wake that may not do that is told "harness busy",
    /// and nothing is ever queued.
    turn: Mutex<()>,
    /// Whether the turn holding `turn` answers something the user did. Beside
    /// the lock rather than inside it because it is read exactly when the lock
    /// cannot be taken, which is the moment the ordering rule is decided.
    serving_reactive: AtomicBool,
    /// Instance whose wake holds `turn`. `wire.cancel` names no session, so a
    /// cancel without this lands on whichever character is mid-reply. The
    /// wire's reader also names it as owner of a form no session scopes.
    serving_instance: Arc<Mutex<Option<String>>>,
    /// Open questions by request id to the asking session (or `Turn`). Owners
    /// resolve through `owners` when `awaiting_user` reads, so an ask that
    /// arrives before open resolves. The wire raises, `end_turn` clears.
    asked: Arc<Mutex<HashMap<String, Asker>>>,
    /// Instance behind each session id this child opened, so the wire's
    /// reader thread can name whose a thought or an ask is without taking
    /// `state`. Filled at open, so work between turns has an owner too.
    owners: Arc<Mutex<HashMap<String, String>>>,
    /// The Instance a cancel has just gone out for, until the turn it cancels
    /// names itself. One slot, because one prompt is in flight at a time.
    withdrawing: Mutex<Option<String>>,
    /// Withdrawn turn to the Instance whose wake took the session, until the
    /// `parsed` line for that wake. Keyed by loser so a later cancel cannot
    /// pair a withdrawn `turn` line with a `parsed` line that says failed.
    withdrawn: Mutex<HashMap<String, (String, Instant)>>,
    /// Bookkeeping only. Chat and the frame loop take this while a handshake
    /// is in flight, so the blocking hop lives on `attach_gate` instead.
    state: Mutex<State>,
    /// The session file. Not `state`: a save must not stall Chat or the frame
    /// loop, and those two locks are never held together.
    session_file: Mutex<()>,
    /// One spawn or session open at a time. Not taken by Chat or the frame
    /// loop: those wait on `state`, and this one is held across the wire.
    attach_gate: Mutex<()>,
    /// Separate from `state` so `shutdown` never waits on an attach in flight.
    wire: Mutex<Option<Arc<Wire>>>,
    inspect: Mutex<HarnessInspect>,
    /// Off drops the handle while `spawn_preflight` may still be opening a
    /// wire. `shutdown` clears this first so a spawn that lands afterwards
    /// kills the child instead of storing it.
    wanted: AtomicBool,
    /// `authenticate` is in flight. A second click is refused, and the flag
    /// clears on the way out so a panic cannot leave the landing stuck.
    signing_in: AtomicBool,
    /// Turn beats the frame loop has not played yet. The wire thread pushes,
    /// the frame loop drains, so the two never share the roster.
    plays: Arc<Mutex<VecDeque<(String, fidget_core::turn_motion::Moment)>>>,
    /// What the first attach wrote into `cursor-agent`'s config, for
    /// `shutdown` to take back. The first record is kept across respawns:
    /// it is the one that knows what did not exist before us.
    cursor: Mutex<Option<crate::cursor_mcp::Installed>>,
}

/// The model and effort set on a conversation through `session/set_config_option`,
/// at open and whenever Apply changes them.
#[derive(Clone, Default, PartialEq, Eq)]
struct OpenInputs {
    /// The AI-tab model, with `FIDGET_DIRECTOR_MODEL` winning. Blank stays
    /// blank. `apply_completer` omits it, the same way HTTP omits `model`.
    model: String,
    effort: Option<String>,
}

impl OpenInputs {
    /// This field's value as Settings holds it: blank is the Harness default.
    fn value(&self, field: crate::acp_wire::Field) -> String {
        match field {
            crate::acp_wire::Field::Model => self.model.clone(),
            crate::acp_wire::Field::Effort => self.effort.clone().unwrap_or_default(),
        }
    }

    /// Take `field` from `other`, and nothing else.
    fn take(&mut self, field: crate::acp_wire::Field, other: &OpenInputs) {
        match field {
            crate::acp_wire::Field::Model => self.model = other.model.clone(),
            crate::acp_wire::Field::Effort => self.effort = other.effort.clone(),
        }
    }

    /// A set cannot take a value back to the Harness default, so a value
    /// blanked since `before` is not reachable on the open conversation.
    fn settable_from(&self, before: &OpenInputs) -> bool {
        (self.model == before.model || !self.model.trim().is_empty())
            && (self.effort == before.effort || self.effort.is_some())
    }
}

/// Why the Harness does not run on the value Settings asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotApplied {
    /// `session/set_config_option` failed, in the Harness's words.
    Refused(String),
    /// It answered success, and its options still list the old value.
    Unconfirmed,
    /// The session lists no option for it, so nothing was sent.
    Unadvertised,
}

/// A model or effort the Harness did not take, and the value Settings restores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigFailure {
    pub field: crate::acp_wire::Field,
    pub why: NotApplied,
    /// The value Apply asked for, blank for the Harness default.
    pub tried: String,
    /// The value in force before the change, blank for the Harness default.
    pub restored: String,
}

impl ConfigFailure {
    /// The sentence Settings shows under the field.
    pub fn notice(&self) -> String {
        use crate::acp_wire::Field;
        let (label, noun) = match self.field {
            Field::Model => ("Model", "model"),
            Field::Effort => ("Reasoning effort", "reasoning effort"),
        };
        let reason = match &self.why {
            NotApplied::Refused(text) => {
                format!(
                    "The Harness refused it: {}.",
                    text.trim().trim_end_matches('.')
                )
            }
            NotApplied::Unconfirmed => {
                format!("The Harness answered, but its {noun} still reads the old value.")
            }
            NotApplied::Unadvertised => {
                format!("This Harness doesn't offer a {noun} setting, so Fidget can't change it.")
            }
        };
        let back = if self.restored.is_empty() {
            "the Harness default".to_string()
        } else {
            format!("\"{}\"", self.restored)
        };
        let asked = if self.tried.is_empty() {
            "the Harness default".to_string()
        } else {
            format!("\"{}\"", self.tried)
        };
        format!("{label} did not apply. You asked for {asked}. {reason} Fidget put back {back}.")
    }
}

/// One line for a field's row in Settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotAppliedNotice {
    pub field: &'static str,
    pub text: String,
}

/// What an open records: the inputs it runs on, the last values that worked,
/// and the failures. Unconfirmed falls back to the last good; unadvertised is
/// only logged, since one setting serves every Harness.
fn after_open(
    last_good: &OpenInputs,
    inputs: &OpenInputs,
    applied: &crate::acp_wire::Applied,
) -> (OpenInputs, OpenInputs, Vec<ConfigFailure>) {
    use crate::acp_wire::{Field, Outcome};
    let mut opened_on = inputs.clone();
    let mut good = inputs.clone();
    let mut failed = Vec::new();
    for field in [Field::Model, Field::Effort] {
        let outcome = applied
            .outcomes
            .iter()
            .find_map(|(asked, outcome)| (*asked == field).then_some(*outcome));
        match outcome {
            Some(Outcome::Unconfirmed) => {
                opened_on.take(field, last_good);
                good.take(field, last_good);
                failed.push(ConfigFailure {
                    field,
                    why: NotApplied::Unconfirmed,
                    tried: inputs.value(field),
                    restored: last_good.value(field),
                });
            }
            Some(Outcome::Unadvertised) => good.take(field, last_good),
            Some(Outcome::Confirmed) | None => {}
        }
    }
    (opened_on, good, failed)
}

/// How `attach` reaches a conversation whose inputs are `now`.
enum Reach {
    /// The open one, after setting `now` on it.
    Set(String),
    /// `open_session`, skipping `session/load` when `fresh`.
    Open { fresh: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionHistory {
    Fresh,
    Loaded,
    Prompted,
}

struct OpenedSession {
    id: String,
    opened_on: OpenInputs,
    history: SessionHistory,
}

#[derive(Default)]
struct State {
    sessions: HashMap<SessionKey, OpenedSession>,
    handshake: Handshake,
    login: Option<String>,
    auth_tried: Option<Instant>,
    spawn_failures: u32,
    spawn_wait_until: Option<Instant>,
    /// Per Instance, bumped when its conversation is dropped. An open that
    /// started earlier must not store its id afterwards.
    conversation_gen: HashMap<String, u64>,
    /// Every session id opened in this run. Kept across respawns: a respawn
    /// loads the same id, and its replay is what Chat already holds.
    opened_ids: HashSet<String>,
    /// What the last live set did on the wire, until the probe reads it.
    last_applied: Option<crate::acp_wire::Applied>,
    /// The model and effort that last worked on this Harness, blank until one did. A
    /// refused value is restored to this.
    last_good: OpenInputs,
    /// The failures Settings still shows, one per field.
    failures: Vec<ConfigFailure>,
}

impl State {
    fn conversation_generation(&self, instance: &str) -> u64 {
        self.conversation_gen.get(instance).copied().unwrap_or(0)
    }

    /// The child answered, so no earlier death is a death in a row any more.
    /// Every outcome but a loss proves it. A stop reason, and even a turn we
    /// gave up waiting on, came back from a process that is still there.
    fn answered(&mut self) {
        self.spawn_failures = 0;
        self.spawn_wait_until = None;
    }
}

/// Names the Instance whose wake holds the turn lock, for exactly as long as
/// it holds it. A save reads that name before cancelling. A leftover slot
/// would aim the cancel at the turn that replaced it.
struct Serving<'a>(&'a Session);

impl<'a> Serving<'a> {
    fn new(session: &'a Session, instance: &str) -> Self {
        if let Ok(mut slot) = session.serving_instance.lock() {
            *slot = Some(instance.to_string());
        }
        Self(session)
    }
}

impl Drop for Serving<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.serving_instance.lock() {
            *slot = None;
        }
    }
}

/// Clears `signing_in` however `sign_in` leaves, panic included.
struct SignInFlight<'a>(&'a AtomicBool);

impl Drop for SignInFlight<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Session {
    fn new(
        launch: Launch,
        cwd: Result<AttachCwd, CwdError>,
        data: SessionDataDir,
        forward: Arc<Forward>,
    ) -> Self {
        let inspect = HarnessInspect {
            name: launch.name.clone(),
            command: launch.line(),
            ..Default::default()
        };
        Self {
            launch,
            cwd,
            data,
            forward,
            timeout: turn_timeout(),
            auth_retry: crate::dev_flags::harness_auth_retry_secs()
                .map_or(AUTH_RETRY, Duration::from_secs),
            backoff_first: BACKOFF_FIRST,
            turn: Mutex::new(()),
            serving_reactive: AtomicBool::new(false),
            serving_instance: Arc::default(),
            asked: Arc::default(),
            owners: Arc::default(),
            withdrawing: Mutex::new(None),
            withdrawn: Mutex::new(HashMap::new()),
            state: Mutex::new(State::default()),
            session_file: Mutex::new(()),
            attach_gate: Mutex::new(()),
            wire: Mutex::new(None),
            inspect: Mutex::new(inspect),
            wanted: AtomicBool::new(true),
            signing_in: AtomicBool::new(false),
            cursor: Mutex::new(None),
            plays: Arc::default(),
        }
    }

    /// Turn beats waiting for the frame loop, oldest first.
    pub fn take_plays(&self) -> Vec<(String, fidget_core::turn_motion::Moment)> {
        self.plays
            .lock()
            .map(|mut plays| plays.drain(..).collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    #[cfg(test)]
    pub fn with_auth_retry(mut self, retry: Duration) -> Self {
        self.auth_retry = retry;
        self
    }

    #[cfg(test)]
    pub fn with_backoff(mut self, first: Duration) -> Self {
        self.backoff_first = first;
        self
    }

    fn target(&self) -> Target {
        Target {
            launch: self.launch.clone(),
            cwd: self.cwd.clone(),
        }
    }

    fn backoff(&self, failures: u32) -> Duration {
        self.backoff_first
            .saturating_mul(1u32 << failures.saturating_sub(1).min(16))
            .min(BACKOFF_CAP)
    }

    /// One counter and one offset for every way a wake goes unserved. A spawn
    /// that never started, an `initialize` that never came back, and a child
    /// that died under a turn must not price the same failure twice.
    fn charge_loss(&self, state: &mut State) {
        state.spawn_failures += 1;
        state.spawn_wait_until = Some(Instant::now() + self.backoff(state.spawn_failures));
    }

    pub fn inspect(&self) -> HarnessInspect {
        self.inspect
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    fn update_inspect(&self, apply: impl FnOnce(&mut HarnessInspect)) {
        if let Ok(mut inspect) = self.inspect.lock() {
            apply(&mut inspect);
        }
    }

    /// `initialize` and `session` methods get at least a minute whatever the
    /// turn budget is. A cold `npx` first run downloads the adapter and CLI,
    /// 12.5 to 18 s on a fast Mac and link; a minute covers slower ones.
    fn attach_timeout(&self) -> Duration {
        self.timeout.max(Duration::from_secs(60))
    }

    /// Where the Harness should be by the time the first wake arrives. Spawned
    /// so startup does not wait on `npx`; the outcome is one stderr line.
    pub fn spawn_preflight(self: &Arc<Self>) {
        self.update_inspect(|inspect| {
            inspect.initializing = true;
            inspect.failed = None;
            inspect.unhealthy = None;
        });
        let session = Arc::clone(self);
        thread::spawn(move || {
            // A preflight is someone asking now: startup, a new row, or a
            // re-pick. The backoff is for wakes, which nobody asked for.
            if let Ok(mut state) = session.state.lock() {
                state.spawn_wait_until = None;
            }

            match probe_launcher(&session.launch) {
                ProbeOutcome::NotFound => {
                    let why = session.note_missing();
                    eprintln!("harness: {why}; StaticDirector is in force until it is installed");
                    (session.forward)(Forwarded::AttachSettled);
                    return;
                }
                ProbeOutcome::Unhealthy(failure) => {
                    let sentence = failure.sentence();
                    session.update_inspect(|inspect| {
                        inspect.alive = false;
                        inspect.initializing = false;
                        inspect.unhealthy = Some(failure);
                    });
                    eprintln!("harness: {sentence} StaticDirector is in force until it is fixed");
                    (session.forward)(Forwarded::AttachSettled);
                    return;
                }
                ProbeOutcome::Healthy => {}
            }

            let attached = session.attach(None);
            match &attached {
                Ok(_) => eprintln!("harness: {} attached", session.launch.name),
                Err(why) => {
                    let why = why.trim_end_matches('.');
                    eprintln!("harness: {why}; StaticDirector is in force until it answers")
                }
            }
            if attached.is_err() {
                session.update_inspect(|inspect| inspect.initializing = false);
            }
            // Chat's ReloadChat after a pick races this thread. A second
            // opening is how `inspect.missing` reaches the landing.
            (session.forward)(Forwarded::AttachSettled);
        });
    }

    /// Connect on the Harness already attached. Down after a failed launch or
    /// a dead child is asked again. Up but not signed in opens `key` afresh, so
    /// a terminal login is proved now and not at the next wake. Answering stands.
    pub(crate) fn repick(self: &Arc<Self>, key: Option<SessionKey>) -> Result<(), String> {
        let inspect = self.inspect();
        if inspect.alive && inspect.login.is_some() {
            let key = key.ok_or_else(|| "unknown instance".to_string())?;
            let wire = self.current_wire().ok_or_else(|| LOST.to_string())?;
            return self.open_after_login(&wire, &key);
        }
        if !inspect.alive && !inspect.initializing {
            self.spawn_preflight();
        }
        Ok(())
    }

    /// Take the turn lock from the wake in flight by cancelling it, or `None`
    /// for the one wake that may not. Newest-wins on one session: a reactive
    /// Poke must not give way to the next proactive wake.
    fn supersede(&self, request: &WakeRequest) -> Option<MutexGuard<'_, ()>> {
        if !request.reactive && self.serving_reactive.load(Ordering::SeqCst) {
            return None;
        }
        let wire = self.current_wire()?;
        self.note_withdrawal(Some(request.instance.clone()));
        wire.cancel();
        let until = Instant::now() + HANDOVER;
        loop {
            if let Ok(turn) = self.turn.try_lock() {
                return Some(turn);
            }
            if Instant::now() >= until {
                // A Harness that ignored the cancel keeps its turn, so no turn
                // was withdrawn for this wake and the next cancelled one must
                // not be read as though it were.
                self.note_withdrawal(None);
                return None;
            }
            thread::sleep(HANDOVER_POLL);
        }
    }

    /// Say that the turn in flight is being taken for `winner`'s wake, or that
    /// no turn was taken after all. Written before the cancel goes out. The
    /// loser holds the lock until it has written its log line.
    fn note_withdrawal(&self, winner: Option<String>) {
        if let Ok(mut slot) = self.withdrawing.lock() {
            *slot = winner;
        }
    }

    /// The Instance a turn of `loser`'s was withdrawn for, named by the turn
    /// itself and kept for the `parsed` line the Shell writes for that wake.
    fn claim_withdrawn_turn(&self, loser: &str, reason: &str) -> Option<String> {
        if reason != CANCELLED {
            return None;
        }
        let winner = self.withdrawing.lock().ok()?.take()?;
        if let Ok(mut withdrawn) = self.withdrawn.lock() {
            withdrawn.insert(loser.to_string(), (winner.clone(), Instant::now()));
        }
        Some(winner)
    }

    /// The same withdrawal, taken by the wake that lost the session. Taken
    /// rather than read so it cannot colour this Instance's next wake. The
    /// grace bounds the entry no `parsed` line comes for.
    fn claim_withdrawn_wake(&self, instance: &str) -> Option<String> {
        let (winner, at) = self.withdrawn.lock().ok()?.remove(instance)?;
        (at.elapsed() < WITHDRAWAL_GRACE).then_some(winner)
    }

    fn turn(&self, request: &WakeRequest, said: &dyn Fn(&str)) -> Result<Reply, String> {
        let _turn = match self.turn.try_lock() {
            Ok(turn) => turn,
            Err(_) => match self.supersede(request) {
                Some(turn) => turn,
                None => return Err(self.refused(request, "harness busy")),
            },
        };
        self.serving_reactive
            .store(request.reactive, Ordering::SeqCst);
        // Declared after the turn lock, so it is cleared before the lock is
        // released. No window has the lock free and this slot still naming a
        // turn that has ended.
        let _serving = Serving::new(self, &request.instance);
        let (session_id, outcome) = self.attempt(request, said)?;
        // `session/load` can succeed with a dead id (`hermes`). The first turn
        // is the evidence. Reopen once. Not a loss (already charged), a
        // timeout (would spend the budget twice), or our own cancel.
        let key = SessionKey::from_request(request);
        let (session_id, outcome) = match &outcome {
            Err(TurnError::Stopped(reason)) if reason != CANCELLED && self.reopen_loaded(&key) => {
                self.attempt(request, said)?
            }
            Err(TurnError::Failed(_)) if self.reopen_loaded(&key) => self.attempt(request, said)?,
            _ => (session_id, outcome),
        };
        let mut withdrawn = false;
        let failure = match &outcome {
            Err(TurnError::Failed(why)) => Some(why.clone()),
            _ => None,
        };
        let answer = match outcome {
            Ok(reply) => {
                // A cap-ended turn is logged as what was shown and why there
                // was no more of it, the same pair the HTTP lane writes.
                action_log::append(
                    self.data.as_path(),
                    "turn",
                    match reply.truncated {
                        true => json!({"text": reply.text, "stop": "max_tokens"}),
                        false => json!({"text": reply.text}),
                    },
                );
                Ok(reply)
            }
            Err(TurnError::Lost | TurnError::Silent) => Err(LOST.to_string()),
            Err(TurnError::Timeout) => {
                action_log::append(
                    self.data.as_path(),
                    "timeout",
                    json!({"session_id": session_id}),
                );
                Err(format!(
                    "harness turn exceeded {}s; cancelled",
                    self.timeout.as_secs()
                ))
            }
            Err(TurnError::Stopped(reason)) => {
                // One child serves every Instance, so a cancel for
                // another character's wake reaches this turn without superseding
                // this Instance's slot. The log line must say it was given up.
                let withdrawn_for = self.claim_withdrawn_turn(&request.instance, &reason);
                withdrawn = withdrawn_for.is_some();
                action_log::append(
                    self.data.as_path(),
                    "turn",
                    json!({"stop": reason, "withdrawn_for": withdrawn_for}),
                );
                Err(format!("harness stopped: {reason}"))
            }
            Err(TurnError::Busy) => Err("harness busy".to_string()),
            Err(TurnError::AuthRequired) => {
                let refused = self
                    .state
                    .lock()
                    .map(|mut state| self.refuse_login(&mut state))
                    .unwrap_or_else(|_| LOST.to_string());
                action_log::append(self.data.as_path(), "turn", json!({"error": refused}));
                Err(refused)
            }
            Err(TurnError::Failed(why)) => {
                action_log::append(self.data.as_path(), "turn", json!({"error": why}));
                Err(why)
            }
        };
        // Kept for the readers on the other side of the Completer, where
        // `Result<String, String>` narrows to "no proposal". A withdrawal is
        // not among them. Naming our own cancel would report a Harness fault.
        self.update_inspect(|inspect| {
            inspect.last_error = (!withdrawn)
                .then(|| answer.as_ref().err().cloned())
                .flatten();
            inspect.turn_failure = failure;
        });
        answer
    }

    /// One `session/prompt` on the session `attach` hands over. Split out of
    /// `turn` so the load retry pays the same bookkeeping the first attempt
    /// did. `Err` is a wake that never reached the wire, already refused.
    fn attempt(
        &self,
        request: &WakeRequest,
        said: &dyn Fn(&str),
    ) -> Result<(String, Result<Reply, TurnError>), String> {
        let (wire, session_id) = match self.attach(Some(&SessionKey::from_request(request))) {
            Ok(pair) => pair,
            // A rejected effort is the harness answering, so Chat reads it on
            // the same path as a failed turn. Other attach refusals never
            // reached `session/prompt`.
            Err(why) if why.starts_with(EFFORT_REJECTED) => {
                return Ok((String::new(), Err(TurnError::Failed(why))));
            }
            Err(why) => return Err(self.refused(request, &why)),
        };
        let fresh = self
            .state
            .lock()
            .map_err(|_| LOST.to_string())?
            .sessions
            .get(&SessionKey::from_request(request))
            .is_some_and(|opened| {
                opened.id == session_id && opened.history == SessionHistory::Fresh
            });
        let prompt = request.text(fresh);
        // The Instance and the wake kind come through the seam rather than
        // from anything here. One child serves every character, so the process is
        // not whose wake this is.
        action_log::append(
            self.data.as_path(),
            "prompt",
            json!({
                "session_id": session_id,
                "instance": request.instance,
                "wake": wake_kind(request.reactive),
                "chars": prompt.len(),
            }),
        );
        let outcome = wire.prompt(&session_id, &prompt, self.timeout, said);
        // Charge the loss before the outcome is dressed for the caller. A
        // death under every turn must pay the same backoff a failed spawn
        // does. An answering child must not carry a death from hours ago.
        if let Ok(mut state) = self.state.lock() {
            match &outcome {
                Err(TurnError::Lost) => self.lost(&wire, &mut state),
                Err(TurnError::Silent) => self.retire(&wire),
                _ => state.answered(),
            }
            // A finished turn is the proof `session/load` was not, so any
            // later failure on this session is the Harness's own answer.
            if outcome.is_ok() {
                if let Some(opened) = state.sessions.get_mut(&SessionKey::from_request(request)) {
                    if opened.id == session_id {
                        opened.history = SessionHistory::Prompted;
                    }
                }
                self.signed_in(&mut state);
            }
        }
        Ok((session_id, outcome))
    }

    /// The Harness wants a login it does not have. Remembered so the Chat
    /// surface disables its composer and names the command, and forwarded so
    /// a window that is already open hears it now, not at its next opening.
    fn refuse_login(&self, state: &mut State) -> String {
        let command = login_command(&self.launch.name, &state.handshake);
        state.login = Some(command.clone());
        state.auth_tried = Some(Instant::now());
        self.update_inspect(|inspect| inspect.login = Some(command.clone()));
        (self.forward)(Forwarded::AttachSettled);
        not_authenticated(&command)
    }

    /// In-app sign-in for one advertised agent method. `Ok` from the agent is
    /// not signed-in: only a session that then opens clears the landing.
    pub fn sign_in(
        &self,
        method_id: &str,
        instance: &str,
        character: &str,
        blank: bool,
    ) -> Result<(), String> {
        let Some(wire) = self.current_wire() else {
            return Err(LOST.to_string());
        };
        {
            let state = self.state.lock().map_err(|_| LOST.to_string())?;
            if state.login.is_none() {
                return Ok(());
            }
            let known = state.handshake.auth_methods.iter().any(|offer| {
                matches!(
                    offer,
                    crate::acp_wire::AuthOffer::Agent { id, .. }
                        if id.as_str() == method_id && crate::acp_wire::sign_in_offered(method_id)
                )
            });
            if !known {
                return Err("that sign-in stays in your terminal".to_string());
            }
        }
        if self
            .signing_in
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("sign-in already in progress".to_string());
        }
        let _flight = SignInFlight(&self.signing_in);
        // The device flow can sit for minutes. The gate stays free so another
        // Instance can attach; it is taken again only for the open after.
        wire.authenticate(method_id)?;
        let key = SessionKey {
            instance: instance.to_string(),
            character: character.to_string(),
            blank,
        };
        self.open_after_login(&wire, &key)
    }

    /// The open that proves a sign-in, after `authenticate` or a terminal
    /// login. Fresh: a saved `session/load` that returns Ok would clear the
    /// landing even when nothing changed.
    fn open_after_login(&self, wire: &Arc<Wire>, key: &SessionKey) -> Result<(), String> {
        let _gate = self.attach_gate.lock().map_err(|_| LOST.to_string())?;
        {
            let mut state = self.state.lock().map_err(|_| LOST.to_string())?;
            if state.login.is_none() {
                return Ok(());
            }
            // The retry gate would swallow the session/new this click just earned.
            state.auth_tried = None;
        }
        self.open_session(wire, key, true).map(|_| ())
    }

    fn offered_sign_in(&self) -> Vec<SignIn> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        crate::acp_wire::sign_in_button(state.login.is_some(), &state.handshake.auth_methods)
    }

    /// An answer is the proof the login happened, in a terminal fidget never
    /// sees. The composer it disabled comes back the same way it went.
    fn signed_in(&self, state: &mut State) {
        if self.clear_login(state) {
            (self.forward)(Forwarded::AttachSettled);
        }
    }

    fn clear_login(&self, state: &mut State) -> bool {
        if state.login.take().is_none() {
            return false;
        }
        self.update_inspect(|inspect| inspect.login = None);
        true
    }

    /// Drop a loaded session so the next `attach` opens a fresh one. A refused
    /// `session/new` is the Harness answering, and reopening it would loop.
    /// The file goes first so a restart cannot load the same id back.
    fn reopen_loaded(&self, key: &SessionKey) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let Some(opened) = state.sessions.get(key) else {
            return false;
        };
        if opened.history != SessionHistory::Loaded {
            return false;
        }
        let dropped = opened.id.clone();
        state.sessions.remove(key);
        drop(state);
        self.drop_saved(key);
        self.update_inspect(|inspect| {
            if inspect.session_id.as_deref() == Some(dropped.as_str()) {
                inspect.session_id = None;
            }
        });
        true
    }

    /// A wake that never reached `session/prompt`. Logged because the Shell
    /// writes a `parsed` line for every reply it takes, this refusal included.
    /// A `parsed` with no line of its own would join the last logged wake.
    fn refused(&self, request: &WakeRequest, why: &str) -> String {
        action_log::append(
            self.data.as_path(),
            "refused",
            json!({
                "instance": request.instance,
                "wake": wake_kind(request.reactive),
                "why": why,
            }),
        );
        why.to_string()
    }

    /// The wire died. Drop it, charge the loss, and let a later wake respawn.
    /// Empty the slot here. `Wire::alive` stays true until the receiver drops.
    /// Shutdown may already have cleared `inspect.alive` when it took the wire.
    fn lost(&self, wire: &Wire, state: &mut State) {
        self.retire(wire);
        self.charge_loss(state);
    }

    /// Drop a wire that is gone or going, without charging for it.
    fn retire(&self, wire: &Wire) {
        wire.shutdown();
        if let Ok(mut slot) = self.wire.lock() {
            *slot = None;
        }
        self.update_inspect(|inspect| {
            inspect.alive = false;
            inspect.initializing = false;
        });
    }

    /// Record that the binary we spawn is not on `PATH`. The name is
    /// `argv[0]`, never the preset. `codex` attaches through `npx` and logs
    /// in through `codex`, so naming the preset would accuse the wrong binary.
    fn note_missing(&self) -> String {
        let command = self.launch.argv[0].clone();
        self.update_inspect(|inspect| {
            inspect.alive = false;
            inspect.missing = Some(command.clone());
            inspect.initializing = false;
            inspect.failed = None;
        });
        not_installed(&command)
    }

    /// Record why a launcher that was there gave no wire, and charge the loss.
    /// The wake gets the sentence; Chat and Settings read the parts.
    fn note_failed(&self, state: &mut State, failure: LaunchFailure) -> String {
        let why = failure.sentence();
        self.charge_loss(state);
        self.update_inspect(|inspect| inspect.failed = Some(failure));
        why
    }

    /// The user's answer to a forwarded permission request. Never chosen here.
    pub fn answer_permission(&self, request: &str, option: &str) {
        let Some(wire) = self.current_wire() else {
            return;
        };
        action_log::append(
            self.data.as_path(),
            "permission_answer",
            json!({"request": request, "option": option}),
        );
        wire.answer(request, option);
    }

    /// The user's answer to a forwarded elicitation form. Decline is valid.
    pub fn answer_elicitation(&self, request: &str, answer: ElicitationAnswer) {
        let Some(wire) = self.current_wire() else {
            return;
        };
        let logged = match &answer {
            ElicitationAnswer::Accept(value) => json!({"request": request, "value": value}),
            ElicitationAnswer::Decline => json!({"request": request, "action": "decline"}),
        };
        action_log::append(self.data.as_path(), "elicitation_answer", logged);
        wire.answer_elicitation(request, answer);
    }

    /// Cancel in-flight work, kill the child, and wait until it is reaped.
    /// The child is in its own process group, so ending this process does not
    /// take it with us. `npx` does not reliably die on stdin EOF.
    pub fn shutdown(&self) {
        // Ctrl+C and `RunEvent::Exit` both call this. The second returns
        // before the reap: waiting out `REAP` again would stall the exit.
        if !self.wanted.swap(false, Ordering::SeqCst) {
            return;
        }
        if let Some(installed) = self.cursor.lock().ok().and_then(|mut slot| slot.take()) {
            installed.remove();
        }
        let Some(wire) = self.wire.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        self.update_inspect(|inspect| inspect.alive = false);
        wire.shutdown();
        if !wire.wait_for_exit(REAP) {
            eprintln!(
                "harness: `{}` was still running {}s after shutdown",
                self.launch.line(),
                REAP.as_secs()
            );
        }
    }

    /// Config and `enable` before the `acp` spawn. Cursor reads approvals once
    /// per process, so afterwards is too late. A failure is logged and the
    /// spawn goes ahead: a session without tools beats no session.
    fn install_cursor(&self, cwd: &Path) {
        let Some(endpoint) = crate::mcp_http::endpoint() else {
            return;
        };
        match crate::cursor_mcp::install(
            cwd,
            &endpoint.url,
            endpoint.authorization().expose_to_code(),
        ) {
            Ok(installed) => {
                if let Ok(mut slot) = self.cursor.lock() {
                    slot.get_or_insert(installed);
                }
            }
            Err(why) => {
                eprintln!("harness: cursor mcp: {why}");
                return;
            }
        }
        if let Err(why) = crate::cursor_mcp::allow_tools(cwd) {
            eprintln!("harness: cursor permissions: {why}");
        }
        if let Err(why) = crate::cursor_mcp::enable(Path::new(&self.launch.argv[0]), cwd) {
            eprintln!("harness: cursor mcp: {why}");
        }
    }

    /// What the last live set sent, once. Nothing sent is the default.
    fn take_applied(&self) -> crate::acp_wire::Applied {
        self.state
            .lock()
            .ok()
            .and_then(|mut state| state.last_applied.take())
            .unwrap_or_default()
    }

    fn current_wire(&self) -> Option<Arc<Wire>> {
        self.wire
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .filter(|wire| wire.alive())
    }

    fn attach(&self, key: Option<&SessionKey>) -> Result<(Arc<Wire>, String), String> {
        if !self.wanted.load(Ordering::SeqCst) {
            return Err("harness detached".to_string());
        }
        let _gate = self
            .attach_gate
            .lock()
            .map_err(|_| "harness state poisoned")?;
        if !self.wanted.load(Ordering::SeqCst) {
            return Err("harness detached".to_string());
        }
        let wire = match self.current_wire() {
            Some(wire) => wire,
            None => {
                // The probe already refused this launcher. A wake that spawns
                // it anyway is the hang the probe is there to stop.
                if let Some(failure) = self.inspect().unhealthy {
                    return Err(failure.sentence());
                }
                {
                    let mut state = self.state.lock().map_err(|_| "harness state poisoned")?;
                    // A new child does not have the previous process's sessions.
                    state.sessions.clear();
                    // Request ids restart with the child, so leftover ask and
                    // owner entries must not match a new ask by coincidence.
                    if let Ok(mut asked) = self.asked.lock() {
                        asked.clear();
                    }
                    if let Ok(mut owners) = self.owners.lock() {
                        owners.clear();
                    }
                    if let Some(until) = state.spawn_wait_until {
                        if Instant::now() < until {
                            return Err(format!(
                                "harness {} not running; retrying in {}s",
                                self.launch.line(),
                                (until - Instant::now()).as_secs()
                            ));
                        }
                    }
                }
                match self.spawn_and_initialize() {
                    Ok(wire) => wire,
                    Err(why) => {
                        let failure = match why {
                            // A file `PATH` has not got is not a child that might
                            // come back. Backoff would only refuse the next wake
                            // for up to five minutes after the user installs the CLI.
                            SpawnError::Missing => return Err(self.note_missing()),
                            SpawnError::Exited { status, output } => {
                                exited(&self.launch, status, output)
                            }
                            SpawnError::Failed(message) => LaunchFailure::before_launch(message),
                        };
                        let mut state = self.state.lock().map_err(|_| "harness state poisoned")?;
                        return Err(self.note_failed(&mut state, failure));
                    }
                }
            }
        };
        let Some(key) = key else {
            return Ok((wire, String::new()));
        };
        let inputs = self.open_inputs();
        let reach = {
            let state = self.state.lock().map_err(|_| "harness state poisoned")?;
            let reach = match state.sessions.get(key) {
                Some(opened) if opened.opened_on == inputs => {
                    return Ok((wire, opened.id.clone()));
                }
                Some(opened) if inputs.settable_from(&opened.opened_on) => {
                    Reach::Set(opened.id.clone())
                }
                // A blanked value. The saved slot names this same outdated id,
                // so `fresh` skips loading it.
                Some(_) => Reach::Open { fresh: true },
                None => Reach::Open { fresh: false },
            };
            if let (Some(command), Some(tried)) = (&state.login, state.auth_tried) {
                if tried.elapsed() < self.auth_retry {
                    return Err(not_authenticated(command));
                }
            }
            reach
        };
        let id = match reach {
            Reach::Set(id) => self.set_inputs(&wire, key, id, inputs)?,
            Reach::Open { fresh } => self.open_session(&wire, key, fresh)?,
        };
        Ok((wire, id))
    }

    /// Set `inputs` on the open conversation for `key` and keep its id. `opened_on`
    /// takes a value only after the Harness confirms it, so a refusal or an unconfirmed
    /// answer leaves it unchanged.
    fn set_inputs(
        &self,
        wire: &Arc<Wire>,
        key: &SessionKey,
        id: String,
        inputs: OpenInputs,
    ) -> Result<String, String> {
        use crate::acp_wire::Outcome;
        let before = {
            let state = self.state.lock().map_err(|_| LOST.to_string())?;
            match state.sessions.get(key) {
                Some(opened) if opened.id == id => opened.opened_on.clone(),
                _ => return Err("session replaced".to_string()),
            }
        };
        let effort = inputs.effort.as_deref();
        let applied = match wire.configure(&id, &inputs.model, effort, self.attach_timeout()) {
            Ok(applied) => applied,
            Err(error) => {
                if let OpenError::Refused(field, why) = &error {
                    self.note_not_applied(vec![ConfigFailure {
                        field: *field,
                        why: NotApplied::Refused(why.clone()),
                        tried: inputs.value(*field),
                        restored: before.value(*field),
                    }]);
                }
                return Err(self.open_failed(wire, error, "session/set_config_option"));
            }
        };
        let mut next = before.clone();
        let mut failed = Vec::new();
        for (field, outcome) in &applied.outcomes {
            match outcome {
                Outcome::Confirmed => next.take(*field, &inputs),
                Outcome::Unconfirmed | Outcome::Unadvertised => failed.push(ConfigFailure {
                    field: *field,
                    why: if *outcome == Outcome::Unconfirmed {
                        NotApplied::Unconfirmed
                    } else {
                        NotApplied::Unadvertised
                    },
                    tried: inputs.value(*field),
                    restored: before.value(*field),
                }),
            }
        }
        {
            let mut state = self.state.lock().map_err(|_| LOST.to_string())?;
            match state.sessions.get_mut(key) {
                Some(opened) if opened.id == id => opened.opened_on = next.clone(),
                _ => return Err("session replaced".to_string()),
            }
            for (field, outcome) in &applied.outcomes {
                if *outcome == Outcome::Confirmed {
                    state.last_good.take(*field, &inputs);
                }
            }
            state.last_applied = Some(applied.clone());
        }
        self.settle_notices(&applied, failed);
        if self.launch.name == "codex" {
            apply_codex_project_config(
                self.data.as_path(),
                Some(inputs.model.as_str()).filter(|model| !model.trim().is_empty()),
                inputs.effort.as_deref(),
            );
        }
        Ok(id)
    }

    /// A confirmed value ends its field's notice. Each failure is recorded and
    /// forwarded, and Settings has restored the value before this returns.
    fn settle_notices(&self, applied: &crate::acp_wire::Applied, failed: Vec<ConfigFailure>) {
        let confirmed = applied.fields(crate::acp_wire::Outcome::Confirmed);
        if !confirmed.is_empty() {
            if let Ok(mut state) = self.state.lock() {
                state.failures.retain(|old| !confirmed.contains(&old.field));
            }
            self.publish_notices();
        }
        if !failed.is_empty() {
            self.note_not_applied(failed);
        }
    }

    /// Record `failed`, one per field, show it in the Harness inspect, and forward it.
    /// The app restores the saved value on this thread, before the wake returns.
    fn note_not_applied(&self, failed: Vec<ConfigFailure>) {
        if let Ok(mut state) = self.state.lock() {
            for new in &failed {
                state.failures.retain(|old| old.field != new.field);
                state.failures.push(new.clone());
            }
        }
        self.publish_notices();
        (self.forward)(Forwarded::NotApplied(failed));
    }

    fn publish_notices(&self) {
        let notices: Vec<NotAppliedNotice> = self
            .state
            .lock()
            .map(|state| {
                state
                    .failures
                    .iter()
                    .map(|failure| NotAppliedNotice {
                        field: failure.field.name(),
                        text: failure.notice(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.update_inspect(|inspect| inspect.not_applied = notices);
    }

    /// The error a wake reports for an open or a set the Harness refused.
    fn open_failed(&self, wire: &Arc<Wire>, error: OpenError, call: &str) -> String {
        match error {
            OpenError::Lost => {
                if let Ok(mut state) = self.state.lock() {
                    self.lost(wire, &mut state);
                }
                LOST.to_string()
            }
            OpenError::AuthRequired => match self.state.lock() {
                Ok(mut state) => self.refuse_login(&mut state),
                Err(_) => LOST.to_string(),
            },
            OpenError::Refused(crate::acp_wire::Field::Effort, why) => {
                format!("{EFFORT_REJECTED}{why}")
            }
            OpenError::Refused(crate::acp_wire::Field::Model, why) | OpenError::Failed(why) => {
                self.update_inspect(|inspect| {
                    inspect.last_error = Some(why.clone());
                    inspect.turn_failure = Some(why.clone());
                });
                format!("{call}: {why}")
            }
        }
    }

    fn spawn_and_initialize(&self) -> Result<Arc<Wire>, SpawnError> {
        // The store first. Empty cwd is `data_dir`, which we own; `checked`
        // would refuse a first-run folder that does not exist yet. A user
        // path still goes through `checked` with no `create_dir_all`.
        self.data.ensure()?;
        let cwd = match &self.cwd {
            Ok(cwd) => {
                cwd.checked()?;
                cwd
            }
            Err(error) => return Err(SpawnError::Failed(error.to_string())),
        };
        if takes_cursor_config(&self.launch) {
            self.install_cursor(cwd.as_path());
        }
        let data = self.data.as_path().to_path_buf();
        let forward = Arc::clone(&self.forward);
        let asked = Arc::clone(&self.asked);
        let owners = Arc::clone(&self.owners);
        let serving = Arc::clone(&self.serving_instance);
        let plays = Arc::clone(&self.plays);
        let mut command = self.launch.command(
            cwd,
            mcp_stdio().is_some(),
            owned_interrupt(),
            self.harness_memory(),
        );
        if self.launch.name == "codex" {
            let inputs = self.open_inputs();
            apply_codex_project_config(
                self.data.as_path(),
                Some(inputs.model.as_str()).filter(|model| !model.trim().is_empty()),
                inputs.effort.as_deref(),
            );
            apply_codex_launch_trust(&mut command, &self.launch.argv, self.data.as_path());
        }
        let spawned = Wire::spawn(
            command,
            self.attach_timeout(),
            Box::new(move |event| {
                note_event(&data, &forward, &asked, &owners, &serving, &plays, event)
            }),
        );
        // Anything but `Missing` means `PATH` had the file to run. Clear the
        // old `missing` on the failing edge too, or Settings keeps telling the
        // user to install a CLI that is already there.
        if !matches!(spawned, Err(SpawnError::Missing)) {
            self.update_inspect(|inspect| inspect.missing = None);
        }
        let wire = spawned.map_err(|why| match why {
            SpawnError::Failed(why) => {
                SpawnError::Failed(format!("`{}` {why}", self.launch.line()))
            }
            other => other,
        })?;
        let handshake = wire.handshake().clone();
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| SpawnError::Failed("harness state poisoned".to_string()))?;
            state.handshake = handshake.clone();
            // A fresh process is a fresh chance to sign in. The previous
            // retry window does not apply to it.
            state.login = None;
            state.auth_tried = None;
        }
        self.update_inspect(|inspect| {
            inspect.agent = handshake.agent.clone();
            inspect.mcp_http = handshake.mcp_http;
            inspect.alive = true;
            inspect.initializing = false;
            inspect.failed = None;
        });
        let wire = Arc::new(wire);
        if !self.wanted.load(Ordering::SeqCst) {
            wire.shutdown();
            return Err(SpawnError::Failed("harness detached".to_string()));
        }
        if let Ok(mut slot) = self.wire.lock() {
            *slot = Some(Arc::clone(&wire));
        }
        if !self.wanted.load(Ordering::SeqCst) {
            self.shutdown();
            return Err(SpawnError::Failed("harness detached".to_string()));
        }
        Ok(wire)
    }

    /// Read from this Session's settings file, as `dev_flags::seed` reads
    /// effort, so a test's seed cannot move another test's Harness.
    fn open_inputs(&self) -> OpenInputs {
        let settings =
            crate::settings::Settings::load(&crate::settings::settings_path(self.data.as_path()));
        let effort = crate::model::env_or_file(
            crate::model::REASONING_EFFORT,
            &settings.director_reasoning_effort,
        );
        OpenInputs {
            model: crate::model::env_or_file(crate::model::MODEL, &settings.director_model),
            effort: Some(effort.trim().to_string()).filter(|effort| !effort.is_empty()),
        }
    }

    /// Settings' "Use harness memory", from this Session's file as
    /// `open_inputs` reads it.
    fn harness_memory(&self) -> bool {
        crate::settings::Settings::load(&crate::settings::settings_path(self.data.as_path()))
            .harness_memory
    }

    /// The probe header's `memory` line. It gives the "Use harness memory"
    /// value the next attach runs with, then what Fidget passes for it.
    fn memory_line(&self) -> String {
        let memory = self.harness_memory();
        let state = if memory { "on" } else { "off" };
        let (switch, _) = self.launch.decide_memory(memory);
        format!("setting {state}, {}", switch.line())
    }

    /// `session/load` when the Harness can and the file names this Harness,
    /// else `session/new`. Either way the file ends up naming what is open.
    fn open_session(
        &self,
        wire: &Arc<Wire>,
        key: &SessionKey,
        fresh: bool,
    ) -> Result<String, String> {
        let (saved, mcp, generation) = {
            let state = self.state.lock().map_err(|_| LOST.to_string())?;
            let saved = if fresh {
                None
            } else {
                state
                    .handshake
                    .load_session
                    .then(|| self.saved_id(key))
                    .flatten()
            };
            let mcp = mcp_server(&state.handshake);
            let generation = state.conversation_generation(&key.instance);
            (saved, mcp, generation)
        };
        let cwd = self
            .cwd
            .as_ref()
            .map_err(|error| error.to_string())?
            .as_path();
        let inputs = self.open_inputs();
        // codex-acp replaces its session `mcp_servers` config when ACP also
        // supplies servers, which would discard Fidget's scoped approval.
        let mcp_for_wire = if self.launch.codex_mcp_config().is_some() {
            None
        } else {
            mcp.clone()
        };
        let opened = match wire.open(
            saved.clone(),
            cwd,
            mcp_for_wire,
            self.launch.name == "claude",
            self.attach_timeout(),
            &inputs.model,
            inputs.effort.as_deref(),
        ) {
            // A detach while `session/new` was in flight can lose the race to
            // its answer. The wire is going, so the id is not stored.
            Ok(_) if !self.wanted.load(Ordering::SeqCst) => {
                wire.shutdown();
                return Err("harness detached".to_string());
            }
            Ok(opened) => opened,
            Err(error) => {
                if let OpenError::Refused(field, why) = &error {
                    let restored = self
                        .state
                        .lock()
                        .map(|state| state.last_good.value(*field))
                        .unwrap_or_default();
                    self.note_not_applied(vec![ConfigFailure {
                        field: *field,
                        why: NotApplied::Refused(why.clone()),
                        tried: inputs.value(*field),
                        restored,
                    }]);
                }
                return Err(self.open_failed(wire, error, "session/new"));
            }
        };
        let id = opened.id;
        if self.launch.name == "codex" {
            if let Some(model) = opened.foreign_model.as_deref() {
                let notice = format!(
                    "Codex is on `{model}`, which is not in its available models. \
                     Fidget left Model blank, so this comes from `model` in ~/.codex/config.toml \
                     (or a selected profile). Set Model in Fidget, or clear that pin."
                );
                eprintln!("harness: {notice}");
                (self.forward)(Forwarded::Notice {
                    instance: key.instance.clone(),
                    text: notice,
                });
            }
        }
        let mut failures = Vec::new();
        let (replaced, first_open) = {
            let mut state = self.state.lock().map_err(|_| LOST.to_string())?;
            // `drop_conversation` does not wait on this open. Storing the id
            // puts back the conversation it throws away. Its cancel has no
            // prompt, so the withdrawal note is not a turn.
            if state.conversation_generation(&key.instance) != generation {
                self.note_withdrawal(None);
                (true, false)
            } else {
                let (opened_on, last_good, failed) =
                    after_open(&state.last_good, &inputs, &opened.applied);
                state.last_good = last_good;
                failures = failed;
                state.sessions.insert(
                    key.clone(),
                    OpenedSession {
                        id: id.clone(),
                        opened_on,
                        history: if saved.as_deref() == Some(id.as_str()) {
                            SessionHistory::Loaded
                        } else {
                            SessionHistory::Fresh
                        },
                    },
                );
                // The AttachSettled below carries a cleared login too.
                self.clear_login(&mut state);
                self.update_inspect(|inspect| inspect.session_id = Some(id.clone()));
                if let Ok(mut owners) = self.owners.lock() {
                    owners.insert(id.clone(), key.instance.clone());
                }
                (false, state.opened_ids.insert(id.clone()))
            }
        };
        if replaced {
            // The agent already opened this id. Leaving it untracked keeps a
            // session alive that no wake will load.
            if let Err(why) = wire.close(&id) {
                eprintln!("harness: session/close {id}: {why}");
            }
            return Err("session replaced".to_string());
        }
        self.settle_notices(&opened.applied, failures);
        if first_open && !opened.history.is_empty() {
            (self.forward)(Forwarded::Restored(Restored {
                instance: key.instance.clone(),
                history: opened.history,
            }));
        }
        // An open Chat surface drew its header from an opening asked for
        // before this session existed, and asks again only on its next send.
        (self.forward)(Forwarded::AttachSettled);
        self.save_session(key, &id);
        action_log::append(
            self.data.as_path(),
            "attach",
            // The label, never the choice. An `McpChoice::Http` carries the
            // loopback token and the Action Log is a file on disk.
            json!({
                "harness": self.launch.name,
                "session_id": id,
                "mcp": mcp.as_ref().map(McpChoice::label),
            }),
        );
        // A drop during the write puts the id back on disk. Remove that id
        // only, so a newer open for this Instance is left where it is.
        let stale = self
            .state
            .lock()
            .map(|state| state.conversation_generation(&key.instance) != generation)
            .unwrap_or(false);
        if stale {
            self.forget_saved_id(key, &id);
        }
        Ok(id)
    }

    fn read_saved(&self) -> Option<SavedSession> {
        let text = std::fs::read_to_string(self.data.join(SESSION_FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn saved_id(&self, key: &SessionKey) -> Option<String> {
        let saved = self.read_saved()?;
        if saved.harness != self.launch.name {
            return None;
        }
        saved
            .sessions
            .into_iter()
            .find_map(|slot| (slot.key() == *key).then_some(slot.session_id))
    }

    /// Cancel this Instance's own turn, recording the withdrawal so it reads
    /// as given up. `wire.cancel()` names no session, so
    /// ask who holds it first. The caller is the frame loop and must not wait.
    fn cancel_own_turn(&self, instance: &str) {
        let ours = self
            .serving_instance
            .lock()
            .is_ok_and(|serving| serving.as_deref() == Some(instance));
        if !ours {
            return;
        }
        let Some(wire) = self.current_wire() else {
            return;
        };
        self.note_withdrawal(Some(instance.to_string()));
        wire.cancel();
    }

    /// Forget this Instance's ACP conversations so the next wake is
    /// `session/new`: every lane opened with the old Instance Prompt. In-memory
    /// ids and saved slots both go, or a restart loads it.
    pub fn drop_conversation(&self, instance: &str) {
        self.cancel_own_turn(instance);
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        *state
            .conversation_gen
            .entry(instance.to_string())
            .or_default() += 1;
        let keys: Vec<SessionKey> = state
            .sessions
            .keys()
            .filter(|key| key.instance == instance)
            .cloned()
            .collect();
        let dropped: Vec<String> = keys
            .iter()
            .filter_map(|key| state.sessions.remove(key).map(|opened| opened.id))
            .collect();
        drop(state);
        self.forget_saved(instance);
        self.update_inspect(|inspect| {
            if inspect
                .session_id
                .as_deref()
                .is_some_and(|id| dropped.iter().any(|dropped| dropped == id))
            {
                inspect.session_id = None;
            }
        });
    }

    /// Apply saved the Completer settings. A turn running on a conversation
    /// whose model or effort changed is cancelled, as a newer wake would. Its
    /// saved slot stays, and the next wake sets the new values on it.
    pub fn inputs_applied(&self) {
        // A field changed again is no longer the one that failed.
        let now = self.open_inputs();
        let cleared = self.state.lock().is_ok_and(|mut state| {
            let before = state.failures.len();
            state
                .failures
                .retain(|failure| now.value(failure.field) == failure.restored);
            state.failures.len() != before
        });
        if cleared {
            self.publish_notices();
        }
        let Some(instance) = self.serving_instance.lock().ok().and_then(|s| s.clone()) else {
            return;
        };
        let changed = self.state.lock().is_ok_and(|state| {
            state
                .sessions
                .iter()
                .any(|(key, opened)| key.instance == instance && opened.opened_on != now)
        });
        if changed {
            self.cancel_own_turn(&instance);
        }
    }

    fn forget_saved(&self, instance: &str) {
        let _file = self
            .session_file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(mut record) = self.read_saved() else {
            return;
        };
        record.sessions.retain(|slot| slot.instance != instance);
        if let Ok(text) = serde_json::to_string(&record) {
            let _ = std::fs::write(self.data.join(SESSION_FILE), format!("{text}\n"));
        }
    }

    fn drop_saved(&self, key: &SessionKey) {
        let _file = self
            .session_file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(mut record) = self.read_saved() else {
            return;
        };
        record.sessions.retain(|slot| slot.key() != *key);
        if let Ok(text) = serde_json::to_string(&record) {
            let _ = std::fs::write(self.data.join(SESSION_FILE), format!("{text}\n"));
        }
    }

    fn forget_saved_id(&self, key: &SessionKey, id: &str) {
        let _file = self
            .session_file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(mut record) = self.read_saved() else {
            return;
        };
        record
            .sessions
            .retain(|slot| !(slot.key() == *key && slot.session_id == id));
        if let Ok(text) = serde_json::to_string(&record) {
            let _ = std::fs::write(self.data.join(SESSION_FILE), format!("{text}\n"));
        }
    }

    fn save_session(&self, key: &SessionKey, id: &str) {
        let _file = self
            .session_file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        #[cfg(test)]
        if SESSION_SAVE_STALL.swap(false, Ordering::SeqCst) {
            SESSION_SAVE_STALLING.store(true, Ordering::SeqCst);
            thread::sleep(SESSION_SAVE_STALL_FOR);
            SESSION_SAVE_STALLING.store(false, Ordering::SeqCst);
        }
        let mut record = self.read_saved().unwrap_or(SavedSession {
            harness: self.launch.name.clone(),
            agent: None,
            sessions: Vec::new(),
            session_id: None,
        });
        record.harness = self.launch.name.clone();
        record.agent = self.inspect().agent;
        record.session_id = None;
        match record.sessions.iter_mut().find(|slot| slot.key() == *key) {
            Some(slot) => slot.session_id = id.to_string(),
            None => record.sessions.push(SavedSlot {
                instance: key.instance.clone(),
                character: key.character.clone(),
                blank: key.blank,
                session_id: id.to_string(),
            }),
        }
        if let Ok(text) = serde_json::to_string(&record) {
            let _ = std::fs::write(self.data.join(SESSION_FILE), format!("{text}\n"));
        }
    }
}

impl Completer for Session {
    fn complete(&self, request: &WakeRequest, said: &dyn Fn(&str)) -> Result<Reply, String> {
        if crate::model::tracing() {
            eprintln!("harness: prompt to {}", self.launch.name);
        }
        let reply = self.turn(request, said);
        if crate::model::tracing() {
            match &reply {
                Ok(reply) if reply.truncated => {
                    eprintln!("harness: reply cut off at the cap {}", reply.text)
                }
                Ok(reply) => eprintln!("harness: reply {}", reply.text),
                Err(why) => eprintln!("harness: {why}"),
            }
        }
        reply
    }

    fn has_tools(&self) -> bool {
        true
    }

    /// One child serves every Instance, so an outstanding ask
    /// belongs to the Instance whose session asked it, mid-turn or between
    /// turns. Another character's wake is not held by this one's question.
    fn awaiting_user(&self, instance: &str) -> bool {
        let serving = self
            .serving_instance
            .lock()
            .ok()
            .and_then(|serving| serving.clone());
        let owners = self.owners.lock().ok();
        self.asked.lock().is_ok_and(|asked| {
            asked
                .values()
                .any(|asker| asker.owed_by(instance, owners.as_deref(), serving.as_deref()))
        })
    }
}

/// Who owes the user an answer to one open ask. The asking session is the
/// fact; the Instance is a lookup through `owners`, so an ask that arrives
/// before the open records its owner still resolves once that owner is known.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asker {
    /// The session the ask came on.
    Session(String),
    /// Whoever holds the turn. A form no session scopes, as a sign-in link.
    Turn,
}

impl Asker {
    fn of(session: Option<&str>) -> Self {
        session.map_or(Self::Turn, |session| Self::Session(session.to_string()))
    }

    fn owed_by(
        &self,
        instance: &str,
        owners: Option<&HashMap<String, String>>,
        serving: Option<&str>,
    ) -> bool {
        self.instance(owners, serving) == Some(instance)
    }

    /// The Instance that owes the answer, if one can be named.
    fn instance<'a>(
        &self,
        owners: Option<&'a HashMap<String, String>>,
        serving: Option<&'a str>,
    ) -> Option<&'a str> {
        match self {
            Self::Session(session) => match owners.and_then(|owners| owners.get(session)) {
                Some(owner) => Some(owner),
                // A session this child never opened, or not yet recorded.
                None => serving,
            },
            Self::Turn => serving,
        }
    }
}

/// The one prompt the probe sends. Shaped like the last line of a Character
/// Prompt so a reply that does not parse is the Harness's doing, not the
/// prompt's. Asked for explicitly rather than left to the Harness.
const PROBE_PROMPT: &str =
    "Reply with exactly this one line and nothing else: Wave | Hello from the probe.";

/// How long shutdown waits for the child to be reaped before saying so.
const REAP: Duration = Duration::from_secs(2);

#[cfg(test)]
static SESSION_SAVE_STALL: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static SESSION_SAVE_STALLING: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
const SESSION_SAVE_STALL_FOR: Duration = Duration::from_secs(2);
#[cfg(test)]
static FAIL_SWITCH_SPAWN: AtomicBool = AtomicBool::new(false);

/// Attach the configured Harness and run one turn, with no overlay.
/// Exit 2 means never asked, 1 means asked and unanswered, 0 is `end_turn`.
/// A Harness that is not signed in names the command for the user's terminal.
pub fn run_probe() -> i32 {
    // Both calls take the shipped defaults, so the exported variables decide
    // the timeout and the Harness. `probe_settings` writes a file later, and
    // only its "Use harness memory" differs from the defaults.
    crate::dev_flags::seed(&crate::settings::Settings::default());
    let Some(target) = Target::from_settings(None, "") else {
        eprintln!("probe-harness: {VAR} is unset, so there is no Harness to attach");
        return 2;
    };
    let session = Arc::new(Session::new(
        target.launch,
        target.cwd,
        // The probe's own folder keeps the session file and Action Log out of a
        // real install.
        SessionDataDir::probe(),
        // Named, never answered. Only a click on the Chat surface may answer a
        // permission request, and the probe has no surface. The ask
        // times out with the turn, which is itself the report.
        Arc::new(Box::new(|forwarded| match forwarded {
            Forwarded::Ask { ask, .. } => println!(
                "  permission   {} [{}]",
                ask.title.as_deref().unwrap_or("—"),
                ask.request
            ),
            Forwarded::Form { form, .. } => {
                println!("  elicitation  {} [{}]", form.message, form.request)
            }
            _ => {}
        }) as Forward),
    ));
    // Ctrl+C is ours before spawn so the child leaves this process group and
    // `kill_harness_tree` can reap `npx` grandchildren. The handler shuts the
    // session down. 130 is the shell's SIGINT code, not a probe verdict.
    let interrupted = session.clone();
    own_interrupt(move || {
        interrupted.shutdown();
        std::process::exit(130);
    });
    for warning in crate::model::env_switch_warnings(&[PROBE_MEMORY]) {
        println!("{warning}");
    }
    probe_settings(
        session.data.as_path(),
        crate::model::env_switch(PROBE_MEMORY),
    );
    let code = match ProbeThen::from_env() {
        Ok(then) => probe(&session, then.as_ref()),
        Err(why) => {
            // Nothing was asked, so exit 2 like any other configuration fault.
            println!("FIDGET_PROBE_THEN_CONFIGURE: {why}");
            2
        }
    };
    session.shutdown();
    code
}

/// Deletes the settings an Apply step left here, so the probe starts from the
/// shipped defaults. Then writes one back if `memory` is off, because with no
/// file at all "Use harness memory" reads as on.
fn probe_settings(data: &Path, memory: Option<bool>) {
    let path = crate::settings::settings_path(data);
    let _ = std::fs::remove_file(&path);
    if memory == Some(false) {
        let off = crate::settings::Settings {
            harness_memory: false,
            ..Default::default()
        };
        if let Err(error) = off.save(&path) {
            println!("{PROBE_MEMORY}: {error}, so memory stays on");
        }
    }
}

/// A second turn after an Apply, to prove a live set on a real Harness.
#[derive(Debug, PartialEq)]
struct ProbeThen {
    model: String,
    effort: String,
}

impl ProbeThen {
    /// `FIDGET_PROBE_THEN_CONFIGURE`. Unset or blank is no second turn.
    fn from_env() -> Result<Option<Self>, String> {
        match std::env::var("FIDGET_PROBE_THEN_CONFIGURE") {
            Ok(value) if !value.trim().is_empty() => Self::parse(&value).map(Some),
            _ => Ok(None),
        }
    }

    /// Space-separated `model=<id>` and `effort=<level>`, either or both, in any
    /// order. Anything else is an error, because an ignored typo would run a probe that
    /// proves nothing.
    fn parse(value: &str) -> Result<Self, String> {
        let (mut model, mut effort) = (None, None);
        for word in value.split_whitespace() {
            let (key, given) = word.split_once('=').ok_or_else(|| {
                format!("`{word}` has no `=`, expected model=<id> or effort=<level>")
            })?;
            let slot = match key {
                "model" => &mut model,
                "effort" => &mut effort,
                _ => return Err(format!("unknown key `{key}`, expected model or effort")),
            };
            if given.is_empty() {
                return Err(format!("`{key}=` has no value"));
            }
            if slot.replace(given.to_string()).is_some() {
                return Err(format!("`{key}` is given twice"));
            }
        }
        if model.is_none() && effort.is_none() {
            return Err("expected model=<id> and/or effort=<level>".to_string());
        }
        Ok(Self {
            model: model.unwrap_or_default(),
            effort: effort.unwrap_or_default(),
        })
    }
}

fn probe_key() -> SessionKey {
    SessionKey {
        instance: "probe".to_string(),
        character: "probe".to_string(),
        blank: false,
    }
}

/// `run_probe` minus the environment, so the fake agent can run the whole of
/// it in a test.
fn probe(session: &Session, then: Option<&ProbeThen>) -> i32 {
    // Served before attach, so `choose_mcp` takes the branch the app takes.
    // Without it a Harness got the stdio shim with nothing to dial.
    let (calls, answers) = std::sync::mpsc::channel();
    let served = crate::mcp_http::serve(calls).is_some();
    thread::spawn(move || answer_probe_calls(answers));
    println!("probe-harness");
    println!("  harness      {}", session.launch.name);
    println!("  command      {}", session.launch.line());
    println!("  cwd          {}", attach_cwd_display(&session.cwd));
    println!("  data         {}", session.data.as_path().display());
    println!("  memory       {}", session.memory_line());
    println!(
        "  timeout      turn {}s, attach {}s",
        session.timeout.as_secs(),
        session.attach_timeout().as_secs()
    );
    println!();

    println!("attach");
    let session_id = match session.attach(Some(&probe_key())) {
        Ok((_, id)) => id,
        // Nothing was asked, so this is configuration and not a turn. The
        // message names a missing binary, a login, or a refused `session/new`.
        // The code says only that the prompt never went out.
        Err(why) => {
            println!("  {why}");
            return 2;
        }
    };
    let handshake = session
        .state
        .lock()
        .map(|state| state.handshake.clone())
        .unwrap_or_default();
    let methods: Vec<&str> = handshake
        .auth_methods
        .iter()
        .map(|method| method.name())
        .collect();
    println!(
        "  agent        {}",
        handshake.agent.as_deref().unwrap_or("unnamed")
    );
    println!("  loadSession  {}", handshake.load_session);
    println!("  mcp http     {}", handshake.mcp_http);
    // What the session was actually handed, not what was on offer. The label
    // never carries the loopback token.
    println!(
        "  mcp          {}",
        mcp_server(&handshake).map_or_else(|| "none".to_string(), |choice| choice.label())
    );
    if !served {
        println!("  mcp          NO LOOPBACK LISTENER: the server above has nothing to dial, so no tool claim from this run holds");
    }
    println!(
        "  authMethods  {}",
        if methods.is_empty() {
            "none".to_string()
        } else {
            methods.join(", ")
        }
    );
    println!("  session      {session_id}");
    println!();

    let mut code = probe_turn(session);
    if let (0, Some(then)) = (code, then) {
        code = probe_live_set(session, &session_id, then);
    }
    // Reported after the turn: a Harness may fetch the list lazily. Zero
    // means the Harness never asked, whatever `initialize` advertised.
    match crate::mcp_http::tools_listed() {
        0 => println!("  mcp listed   no, the Harness never asked for the tool list"),
        n => println!("  mcp listed   yes, {n} tools/list request(s)"),
    }
    code
}

/// One fixed prompt on the probe's conversation. 0 is `end_turn`, 1 is not.
fn probe_turn(session: &Session) -> i32 {
    println!("turn");
    println!("  prompt       {PROBE_PROMPT}");
    match session.turn(
        &WakeRequest {
            prompt: PROBE_PROMPT.to_string(),
            layers: String::new(),
            opening: false,
            // Reactive, because a probe is someone asking on purpose. Named for
            // the probe so the Action Log line cannot be read as a character's own wake.
            instance: "probe".to_string(),
            character: "probe".to_string(),
            reactive: true,
            // The probe sends its own fixed prompt, not a Character's, so the mode
            // it would have been assembled under decides nothing here.
            blank: false,
        },
        &|_| {},
    ) {
        Ok(reply) => {
            let text = reply.text;
            println!(
                "  stop         {}",
                if reply.truncated {
                    "max_tokens"
                } else {
                    "end_turn"
                }
            );
            println!("  reply        {text}");
            // Reported, not part of the verdict. Whether a model obeys a
            // one-line format is the Director's problem. `end_turn` proved
            // the wire either way.
            match fidget_core::director::parse_proposal(&text) {
                Ok(proposal) => println!(
                    "  proposal     {} | {}",
                    proposal.behavior,
                    proposal.dialogue.as_deref().unwrap_or("(no dialogue)")
                ),
                Err(_) => println!("  proposal     no, the first line is not a Behavior name"),
            }
            0
        }
        Err(why) => {
            println!("  {why}");
            1
        }
    }
}

/// Apply `then` as Settings would, then run a second turn. The `session` line says
/// whether the conversation kept its id.
fn probe_live_set(session: &Session, first: &str, then: &ProbeThen) -> i32 {
    let path = crate::settings::settings_path(session.data.as_path());
    // From disk, not from defaults: on defaults this save would put "Use
    // harness memory" back to on, so a respawn would run with memory on while
    // the header says off.
    let settings = crate::settings::Settings {
        director_model: then.model.clone(),
        director_reasoning_effort: then.effort.clone(),
        ..crate::settings::Settings::load(&path)
    };
    if let Err(why) = settings.save(&path) {
        println!("  apply        {why}");
        return 1;
    }
    session.inputs_applied();
    println!();
    println!("apply");
    // What is in force, so an exported variable that wins over the file shows.
    let now = session.open_inputs();
    println!("  model        {}", or_unset(&now.model));
    println!(
        "  effort       {}",
        or_unset(now.effort.as_deref().unwrap_or(""))
    );
    let unproved = match session.attach(Some(&probe_key())) {
        Ok((_, id)) => {
            let applied = session.take_applied();
            println!("  session      {}", session_verdict(first, &id, &applied));
            !applied.proved()
        }
        Err(why) => {
            println!("  {why}");
            return 1;
        }
    };
    println!();
    let code = probe_turn(session);
    // A run with no confirmed set proved nothing, so it does not pass.
    if unproved {
        1
    } else {
        code
    }
}

/// The `session` value of the apply block: whether the conversation kept its id
/// and what reached the wire. "Set" means a successful `session/set_config_option`
/// response, never the Apply request.
fn session_verdict(first: &str, now: &str, applied: &crate::acp_wire::Applied) -> String {
    use crate::acp_wire::Outcome;
    if now != first {
        return format!("{now} (NEW, the conversation was not kept)");
    }
    if applied.outcomes.is_empty() {
        return format!("{now} (kept, NO SET SENT: nothing changed on this conversation)");
    }
    if applied.proved() {
        return format!("{now} (kept, values set on it)");
    }
    let names = |outcome| {
        applied
            .fields(outcome)
            .iter()
            .map(|field| field.name())
            .collect::<Vec<_>>()
            .join(" or ")
    };
    let mut parts = Vec::new();
    if !applied.fields(Outcome::Confirmed).is_empty() {
        parts.push(format!("{} set", names(Outcome::Confirmed)));
    }
    if !applied.fields(Outcome::Unconfirmed).is_empty() {
        parts.push(format!(
            "NOT CONFIRMED: {} was answered without the new value",
            names(Outcome::Unconfirmed)
        ));
    }
    if !applied.fields(Outcome::Unadvertised).is_empty() {
        parts.push(format!(
            "NOT SET: the Harness advertises no {} option",
            names(Outcome::Unadvertised)
        ));
    }
    format!("{now} (kept, {})", parts.join("; "))
}

fn or_unset(value: &str) -> &str {
    if value.is_empty() {
        "unset"
    } else {
        value
    }
}

/// Answer the Harness's tool calls through the frame loop's `dispatch`,
/// against an empty desktop and no Instances. `play_behavior` reports that it
/// reached nobody rather than a success nothing shows.
fn answer_probe_calls(calls: std::sync::mpsc::Receiver<crate::mcp_http::Call>) {
    use fidget_core::dispatch::{dispatch, DenyList, DispatchContext, PlacementQuery};
    while let Ok(call) = calls.recv() {
        println!("  mcp call     {}", call.tool);
        let mut context = DispatchContext {
            window_source: &fidget_core::window_source::StubWindowSource,
            denylist: DenyList {
                excluded_applications: Vec::new(),
                filter_password_fields: true,
            },
            roster: &[],
            expression: None,
            placement: PlacementQuery::empty(),
            caffeinate: None,
            animation_source: fidget_core::engine::AnimationSource::AiMcp,
        };
        let _ = call
            .reply
            .send(dispatch(&call.tool, call.arguments, &mut context));
    }
}

/// What the session stream said, into the Action Log, and a permission
/// request on to the Chat surface. Runs on the wire thread.
fn note_event(
    dir: &Path,
    forward: &Forward,
    asked: &Mutex<HashMap<String, Asker>>,
    owners: &Mutex<HashMap<String, String>>,
    serving: &Mutex<Option<String>>,
    plays: &Mutex<VecDeque<(String, fidget_core::turn_motion::Moment)>>,
    event: Event,
) {
    let instance_of = |session: &str| owners.lock().ok()?.get(session).cloned();
    // Chat is named once, on arrival. `awaiting_user` resolves the same `Asker`
    // each read, so an ask on a session still opening outside a wake is drawn
    // in the turn holder's Chat but owed by its Instance once it records it.
    let owe = |request: &str, asker: Asker| {
        let serving = serving.lock().ok().and_then(|serving| serving.clone());
        let instance = owners.lock().ok().and_then(|owners| {
            asker
                .instance(Some(&owners), serving.as_deref())
                .map(str::to_string)
        });
        if let Ok(mut asked) = asked.lock() {
            asked.insert(request.to_string(), asker);
        }
        instance.map_or(Owner::EveryChat, Owner::Instance)
    };
    match event {
        // The row draws what the call carried. The Action Log stays a
        // pointer: id, title, kind, and status, not the output.
        Event::ToolCall {
            session,
            id,
            title,
            name,
            kind,
            status,
            raw_input,
            raw_output,
            content,
            locations,
        } => {
            action_log::append(
                dir,
                "tool_call",
                json!({"id": id, "title": title, "kind": kind, "status": status}),
            );
            if let Some(instance) = instance_of(&session) {
                forward(Forwarded::Tool {
                    instance,
                    call: LiveCall {
                        id,
                        title,
                        name,
                        kind,
                        status,
                        raw_input,
                        raw_output,
                        content,
                        locations,
                    },
                });
            }
        }
        Event::Plan { session, steps } => {
            // Guarded because `end_turn` clears the plan on every turn, and an
            // unguarded line would log a zero-step plan for turns that had none.
            if !steps.is_empty() {
                action_log::append(dir, "plan", json!({"entries": steps.len()}));
            }
            if let Some(instance) = instance_of(&session) {
                forward(Forwarded::Plan { instance, steps });
            }
        }
        Event::Usage {
            session,
            used,
            size,
        } => {
            action_log::append(dir, "usage_update", json!({"used": used, "size": size}));
            if let Some(instance) = instance_of(&session) {
                forward(Forwarded::Heard { instance });
            }
        }
        Event::Permission { session, ask } => {
            action_log::append(
                dir,
                "permission_request",
                json!({"request": ask.request, "title": ask.title, "kind": ask.kind}),
            );
            let owner = owe(&ask.request, Asker::of(Some(&session)));
            forward(Forwarded::Ask { owner, ask });
        }
        Event::Elicitation { session, form } => {
            action_log::append(
                dir,
                "elicitation_create",
                json!({"request": form.request, "field": form.field}),
            );
            let owner = owe(&form.request, Asker::of(session.as_deref()));
            forward(Forwarded::Form { owner, form });
        }
        Event::PermissionSettled { request, option } => {
            if let Ok(mut asked) = asked.lock() {
                asked.remove(&request);
            }
            forward(Forwarded::Settled { request, option })
        }
        // Forwarded and not logged. The Action Log points at the Harness's own
        // session dump rather than copying it (GLOSSARY.md), and a reply is not
        // copied there either.
        Event::InboundWake { session, dialogue } => {
            if let Some(instance) = instance_of(&session) {
                forward(Forwarded::InboundWake(InboundWake { instance, dialogue }));
            }
        }
        Event::Thought { session, text } => {
            if let Some(instance) = instance_of(&session) {
                forward(Forwarded::Thought {
                    instance,
                    line: text,
                });
            }
        }
        Event::Moment { session, moment } => {
            if let Some(instance) = instance_of(&session) {
                if let Ok(mut queued) = plays.lock() {
                    queued.push_back((instance, moment));
                }
            }
        }
    }
}

/// The Action Log line for what one reply parsed to.
/// The Shell writes it where it takes the wake out of `Slots`, because
/// `crates/core` parses and does no I/O.
pub fn note_parsed(instance: &str, wake: &Wake, reactive: bool, near_miss: Option<&str>) {
    let session = attached();
    let dir = session
        .as_ref()
        .map(|session| session.data.as_path().to_path_buf())
        .unwrap_or_else(fidget_core::paths::data_dir);
    // Asked here rather than carried through `crates/core`. The caller has the
    // wake and not the words, and this already holds the session that knows
    // whose wake took it.
    let withdrawn_for = match (&session, wake) {
        (Some(session), Wake::Failed) => session.claim_withdrawn_wake(instance),
        _ => None,
    };
    let error = matches!(wake, Wake::Failed)
        .then(|| session.and_then(|session| session.inspect().last_error))
        .flatten();
    action_log::append(
        &dir,
        "parsed",
        parsed_fields(
            instance,
            wake,
            reactive,
            near_miss,
            error.as_deref(),
            withdrawn_for.as_deref(),
        ),
    );
}

/// The six answers: `near_miss`, `proposal`, `dialogue`, `failed`, `error`,
/// `withdrawn`. `near_miss` arrives as dialogue but is not `dialogue`.
/// `withdrawn` outranks `error` because our own cancel arrives as one.
fn parsed_fields(
    instance: &str,
    wake: &Wake,
    reactive: bool,
    near_miss: Option<&str>,
    error: Option<&str>,
    withdrawn_for: Option<&str>,
) -> Value {
    let (result, behavior) = match (near_miss, wake) {
        (Some(named), _) => ("near_miss", Some(named)),
        (None, Wake::Proposed(proposal)) if !proposal.behavior.is_empty() => {
            ("proposal", Some(proposal.behavior.as_str()))
        }
        (None, Wake::Proposed(_)) => ("dialogue", None),
        (None, Wake::Failed) if withdrawn_for.is_some() => ("withdrawn", None),
        (None, Wake::Failed) if error.is_some() => ("error", None),
        (None, Wake::Failed) => ("failed", None),
    };
    json!({
        "instance": instance,
        "wake": wake_kind(reactive),
        "result": result,
        "behavior": behavior,
        // The cancel we sent is not words the Harness chose, so a withdrawal
        // carries none. `withdrawn_for` is the whole account of that line.
        "error": withdrawn_for.is_none().then_some(error).flatten(),
        "withdrawn_for": withdrawn_for,
    })
}

/// The Action Log's word for the two wake kinds. Proactive is the wake
/// policy's word; Ambient in the glossary is Ambient Capture.
fn wake_kind(reactive: bool) -> &'static str {
    if reactive {
        "reactive"
    } else {
        "proactive"
    }
}

/// A launcher that ran and was gone before `initialize`. `npx` is Node.js, and
/// a Node.js that cannot start (a broken Homebrew link) dies exactly here.
fn exited(
    launch: &Launch,
    status: Option<std::process::ExitStatus>,
    output: String,
) -> LaunchFailure {
    let status = status
        .map(|status| format!(", {status}"))
        .unwrap_or_default();
    LaunchFailure {
        command: Some(launch.line()),
        reason: format!("exited before initialize{status}"),
        output,
        node_check: (launch.argv[0] == "npx").then(|| "node --version".to_string()),
    }
}

fn not_authenticated(command: &str) -> String {
    format!("harness not authenticated: run `{command}`")
}

/// A Harness is the user's to install and never ours to ship, so
/// the only fix is one the user makes outside the app, the same shape as
/// `not_authenticated` and for the same reason.
fn not_installed(command: &str) -> String {
    let install_hint = install_page(command)
        .map(|(product, url)| format!(" Install {product} from {url}."))
        .unwrap_or_default();
    format!("`{command}` is not installed; Fidget does not bundle a Harness.{install_hint}")
}

/// The product a launcher belongs to and the page that installs it. The one
/// table Chat, Settings and the wake all name it from.
pub(crate) fn install_page(command: &str) -> Option<(&'static str, &'static str)> {
    Some(match command {
        "npx" => ("Node.js", "https://nodejs.org/"),
        "hermes" => ("Hermes", "https://hermes-agent.nousresearch.com/"),
        // The ACP registry still names https://block.github.io/goose/, which
        // now redirects to goose-docs.ai. The install page is the CLI instructions.
        "goose" => ("Goose", "https://goose-docs.ai/docs/getting-started/installation/"),
        "copilot" => ("GitHub Copilot CLI", "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli"),
        "cursor-agent" => ("Cursor", "https://www.cursor.com/"),
        "grok" => ("Grok", "https://x.ai/"),
        "opencode" => ("OpenCode", "https://opencode.ai/"),
        // Google publishes the archive through the ACP registry only. This
        // page is where it names the registry and the sign-in.
        "agy_acp_server.par" | "agy_acp_server.exe" => (
            "the Antigravity ACP server",
            "https://antigravity.google/docs/ide/extensions",
        ),
        _ => return None,
    })
}

/// The command that logs the user in. The table outranks the handshake,
/// because ACP describes `authMethods` in prose and Fidget hosts no terminal
/// to run a `terminal` method. A custom command keeps the adapter's text.
fn login_command(name: &str, handshake: &Handshake) -> String {
    named_login(name).map(str::to_string).unwrap_or_else(|| {
        handshake
            .auth_methods
            .first()
            .map(|method| {
                method
                    .description()
                    .map(str::to_string)
                    .unwrap_or_else(|| method.name().to_string())
            })
            .unwrap_or_else(|| login_hint(name))
    })
}

/// The documented sign-in line for a named Harness, before any handshake.
/// Chat's Connect reads it at the pick, Settings after `-32000`.
/// fidget never runs it.
pub(crate) fn login_hint(name: &str) -> String {
    named_login(name)
        .map(str::to_string)
        .unwrap_or_else(|| format!("{name} (run it once in a terminal and sign in)"))
}

fn named_login(name: &str) -> Option<&'static str> {
    Some(match name {
        "claude" => "claude /login",
        "codex" => "codex login",
        // The one `authMethods` entry, `copilot-login`, describes this line.
        "copilot" => "copilot login",
        // Not the line the handshake offers. Cursor describes "agent login",
        // and `agent` is what the binary calls itself, not the `cursor-agent`
        // the installer puts on `PATH`. Following it verbatim is a command not found.
        "cursor-agent" => "cursor-agent login",
        "grok" => "grok login",
        // No `goose login`. Provider setup is `goose configure`.
        "goose" => "goose configure",
        "hermes" => "hermes login",
        "opencode" => "opencode login",
        "pi" => "npx -y pi-acp@latest --terminal-login",
        // The server has no login command. Its Google methods open the
        // browser themselves on `authenticate`, so Chat's buttons are the way in.
        "antigravity" => "Log in with Google from Chat",
        _ => return None,
    })
}

/// The MCP server to hand this session. Loopback first. No
/// `mcpCapabilities.http` on handshake means the stdio shim.
/// Branch on that bit only. Token in the Authorization header, never URL or argv.
fn mcp_server(handshake: &Handshake) -> Option<McpChoice> {
    choose_mcp(handshake, crate::mcp_http::endpoint(), mcp_stdio())
}

/// The choice itself, with both candidates handed in. A test binary is not
/// named `fidget` and has no sidecar beside it, so `mcp_stdio` finds nothing
/// there and the stdio branch would never be exercised.
fn choose_mcp(
    handshake: &Handshake,
    endpoint: Option<crate::mcp_http::Endpoint>,
    stdio: Option<McpLaunch>,
) -> Option<McpChoice> {
    if handshake.mcp_http {
        if let Some(endpoint) = &endpoint {
            return Some(McpChoice::Http {
                url: endpoint.url.clone(),
                authorization: endpoint.authorization(),
            });
        }
    }
    let mut launch = stdio?;
    launch.env = endpoint
        .map(|endpoint| endpoint.stdio_env())
        .unwrap_or_default();
    Some(McpChoice::Stdio(launch))
}

/// The stdio MCP server to hand the session, when one can be launched.
/// Read here rather than at construction, so a path typed in the window is
/// the one the next attach hands over. `FIDGET_MCP_BIN` still outranks the file.
fn mcp_stdio() -> Option<McpLaunch> {
    let configured = crate::dev_flags::mcp_bin();
    mcp_launch(
        configured.as_deref(),
        std::env::current_exe().ok()?.as_path(),
    )
}

fn mcp_launch(configured: Option<&Path>, current_exe: &Path) -> Option<McpLaunch> {
    if let Some(path) = configured.filter(|path| path.is_file()) {
        return Some(McpLaunch {
            path: path.to_path_buf(),
            args: Vec::new(),
            env: Vec::new(),
        });
    }
    let beside = current_exe.parent()?.join("fidget-mcp");
    let sibling = if cfg!(windows) {
        beside.with_extension("exe")
    } else {
        beside
    };
    if sibling.is_file() {
        return Some(McpLaunch {
            path: sibling,
            args: Vec::new(),
            env: Vec::new(),
        });
    }
    // Sibling / configured path still win; this is how `cargo run` and a bundle
    // with no sidecar still hand the Harness a server. The loopback server
    // above is what a Harness that can take it gets instead.
    (current_exe.file_stem()? == "fidget").then(|| McpLaunch {
        path: current_exe.to_path_buf(),
        args: vec!["--mcp-stdio".into()],
        env: Vec::new(),
    })
}

/// The one attachment, and what it needs to be opened again.
/// `forward` belongs to the Shell's window handle, not to any one child, and
/// `retarget` has no other way to get one.
struct Attachment {
    session: Option<Arc<Session>>,
    forward: Option<Arc<Forward>>,
    /// Bumped on every swap. A switch still reaping the previous child checks
    /// this before it spawns, so a newer pick is the one that starts.
    switch_gen: u64,
}

/// Witness that `attach` was called.
/// A Harness launch must not read a key it never sends.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attached(());

static ATTACHED: Mutex<Attachment> = Mutex::new(Attachment {
    session: None,
    forward: None,
    switch_gen: 0,
});

fn attachment() -> MutexGuard<'static, Attachment> {
    ATTACHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One permit for every test that installs or retargets the process slot.
/// Installing tests take it before a timed worker. The bad-order case
/// starts its budget while another holder still has the slot.
#[cfg(test)]
struct AttachmentTestHold {
    _guard: MutexGuard<'static, ()>,
}

#[cfg(test)]
static ATTACHMENT_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
thread_local! {
    static ATTACHMENT_TEST_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn attachment_test_hold() -> AttachmentTestHold {
    let guard = ATTACHMENT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ATTACHMENT_TEST_HELD.with(|held| held.set(true));
    AttachmentTestHold { _guard: guard }
}

#[cfg(test)]
impl Drop for AttachmentTestHold {
    fn drop(&mut self) {
        ATTACHMENT_TEST_HELD.with(|held| held.set(false));
        let mut slot = attachment();
        slot.session = None;
        slot.forward = None;
    }
}

/// Read the source, the variable, else `saved` from Settings, and hold the
/// Session until the row moves it or the process exits. Process-global because
/// the session is one per app and a Retarget rebuilds `DirectorSettings`.
pub(crate) fn attach(target: Option<Target>, forward: Forward) -> Attached {
    let mut slot = attachment();
    if slot.forward.is_some() {
        return Attached(());
    }
    let forward = Arc::new(forward);
    slot.forward = Some(Arc::clone(&forward));
    slot.session = open(target, forward);
    Attached(())
}

fn open(target: Option<Target>, forward: Arc<Forward>) -> Option<Arc<Session>> {
    target.map(|target| {
        Arc::new(Session::new(
            target.launch,
            target.cwd,
            SessionDataDir::app(),
            forward,
        ))
    })
}

/// What a Completer source row now in force asks of the attachment.
/// Alive is not an input. A set Harness is still the Completer.
/// `Drop` is only a row that names no Harness, never a session failing.
#[derive(Debug, PartialEq, Eq)]
enum Reattach {
    /// The row still names what is attached, a dead one included. A fresh
    /// Session for the same command line would throw away the backoff the old
    /// one earned and respawn on every Apply.
    Stand,
    Drop,
    Open(Target),
}

fn reattach(attached: Option<&Target>, wanted: Option<Target>) -> Reattach {
    match wanted {
        None if attached.is_none() => Reattach::Stand,
        None => Reattach::Drop,
        Some(target) if attached == Some(&target) => Reattach::Stand,
        Some(target) => Reattach::Open(target),
    }
}

/// Re-open the attachment for the Completer source now in force.
/// A wire that dies is the Session's own business. `spawning` is the
/// Director's switch, so a session no wake will reach is not opened.
pub(crate) fn retarget(wanted: Option<Target>, spawning: bool) {
    #[cfg(test)]
    ATTACHMENT_TEST_HELD.with(|held| {
        assert!(
            held.get(),
            "a test must hold the attachment slot for the whole install and restore"
        );
    });
    let mut slot = attachment();
    // The probe and the tests never call `attach`, so there is no forward to
    // rebuild a Session with and nothing of theirs to move.
    let Some(forward) = slot.forward.clone() else {
        return;
    };
    let attached = slot.session.as_ref().map(|session| session.target());
    let opened = match reattach(attached.as_ref(), wanted) {
        Reattach::Stand => return,
        Reattach::Drop => None,
        Reattach::Open(target) => open(Some(target), forward),
    };
    // Swapped under the one lock `attached` reads. A gap here is a wake landing
    // on the HTTP Completer that nobody chose.
    slot.switch_gen = slot.switch_gen.wrapping_add(1);
    let switch_gen = slot.switch_gen;
    let old = std::mem::replace(&mut slot.session, opened.clone());
    drop(slot);
    match &opened {
        None => eprintln!("harness: detached; HTTP Completer is the Director's \"AI brain\""),
        Some(session) => {
            eprintln!("harness: {} is the Completer now", session.launch.line());
            if spawning {
                // Visible before this returns. Chat shows the wait, and a
                // same-pick repick does not start a second child.
                session.update_inspect(|inspect| {
                    inspect.initializing = true;
                    inspect.failed = None;
                });
            }
        }
    }
    let spawn_after = opened.filter(|_| spawning);
    // The caller is the UI thread. Reaping waits up to `REAP`, so it does
    // not happen here. The new child starts after that reap, off this thread.
    let Some(old) = old else {
        if let Some(session) = spawn_after {
            session.spawn_preflight();
        }
        return;
    };
    // A thread that does not start still has to reap. `Wire`'s drop only posts
    // shutdown, and the child would outlive the switch.
    #[cfg(test)]
    let refuse_thread = FAIL_SWITCH_SPAWN.swap(false, Ordering::SeqCst);
    #[cfg(not(test))]
    let refuse_thread = false;
    if refuse_thread {
        finish_switch(old, spawn_after, switch_gen);
        return;
    }
    let old_bg = Arc::clone(&old);
    let spawn_bg = spawn_after.clone();
    let switched = thread::Builder::new()
        .name("harness-switch".into())
        .spawn(move || finish_switch(old_bg, spawn_bg, switch_gen));
    if let Err(why) = switched {
        eprintln!("harness: could not switch off the caller: {why}");
        finish_switch(old, spawn_after, switch_gen);
    }
}

/// Reap the child being replaced, then start the new one if this switch is
/// still the latest. A newer pick bumps `switch_gen` and starts itself.
fn finish_switch(old: Arc<Session>, spawn_after: Option<Arc<Session>>, switch_gen: u64) {
    {
        // Hold the new session's gate across the reap, when there is one. A
        // wake blocks there instead of spawning beside the child being reaped.
        let _hold = spawn_after.as_ref().map(|session| {
            session
                .attach_gate
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        });
        old.shutdown();
    }
    let slot = attachment();
    if slot.switch_gen != switch_gen {
        return;
    }
    if let Some(session) = spawn_after {
        session.spawn_preflight();
    }
}

pub fn attached() -> Option<Arc<Session>> {
    attachment().session.clone()
}

#[cfg(test)]
pub(crate) fn test_attached() -> Attached {
    Attached(())
}

/// Agent sign-in buttons for the attached session, or nothing when login is
/// not still required. Callers do not re-check the method kind.
pub(crate) fn sign_in_actions() -> Vec<SignIn> {
    #[cfg(test)]
    if let Some(actions) = SIGN_IN_SESSION.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|session| session.offered_sign_in())
    }) {
        return actions;
    }
    attached()
        .map(|session| session.offered_sign_in())
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    static SIGN_IN_SESSION: std::cell::RefCell<Option<Arc<Session>>> =
        const { std::cell::RefCell::new(None) };
}

/// A session `sign_in_actions` can see without publishing it into the process
/// attachment. Other tests read that slot, and a session left there would
/// make them think a Harness is attached.
#[cfg(test)]
pub(crate) fn with_sign_in_gate(
    login: Option<&str>,
    methods: Vec<agent_client_protocol::v1::schema::AuthMethod>,
    body: impl FnOnce(),
) {
    let dir = std::env::temp_dir().join(format!("fidget-sign-in-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let session = Arc::new(Session::new(
        Launch {
            name: "codex".to_string(),
            argv: vec!["codex".to_string()],
        },
        Ok(AttachCwd(dir.clone())),
        SessionDataDir::at(dir.clone()),
        Arc::new(Box::new(|_| {}) as Forward),
    ));
    {
        let mut state = session.state.lock().unwrap();
        state.login = login.map(str::to_string);
        state.handshake.auth_methods = methods.iter().map(crate::acp_wire::auth_offer).collect();
    }
    SIGN_IN_SESSION.with(|slot| *slot.borrow_mut() = Some(session));
    struct Clear(PathBuf);
    impl Drop for Clear {
        fn drop(&mut self) {
            SIGN_IN_SESSION.with(|slot| *slot.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _clear = Clear(dir);
    body();
}

/// The error the attached Harness answered the last turn with, if it did.
/// The Completer seam hands core a bare `Err`, so a version refusal and an
/// unparsable reply both reach the Shell as `Wake::Failed`. Read only on failure.
pub fn last_error() -> Option<String> {
    attached().and_then(|session| session.inspect().last_error)
}

/// `HarnessInspect::turn_failure` of the attached Harness. Read only on failure.
pub fn turn_failure() -> Option<String> {
    attached().and_then(|session| session.inspect().turn_failure)
}

/// What `startup_lines` says about the attachment, if there is one.
/// `spawning` is whether one is actually coming. A line promising a spawn
/// the Director's switch has already refused is worse than no line.
pub fn startup_lines(spawning: bool) -> Vec<String> {
    let Some(session) = attached() else {
        return Vec::new();
    };
    let mut lines = vec![
        format!(
            "harness: {} via `{}`",
            session.launch.name,
            session.launch.line()
        ),
        // Before the handshake, so this says what is on offer rather than
        // which one the session got. The probe's `mcp` line says the latter.
        match (crate::mcp_http::endpoint(), mcp_stdio()) {
            (Some(endpoint), Some(launch)) => format!(
                "harness: MCP server {}, or `{}` (relays here) for a Harness that advertises no mcpCapabilities.http",
                endpoint.url,
                launch.line()
            ),
            (Some(endpoint), None) => format!("harness: MCP server {}", endpoint.url),
            (None, Some(launch)) => {
                format!(
                    "harness: MCP server {} (no app endpoint to relay to)",
                    launch.line()
                )
            }
            (None, None) => "harness: no MCP server; the session gets no tools".to_string(),
        },
    ];
    // Startup cannot report a spawn that has not happened. `attach` runs on
    // the preflight thread and lands after these lines. Said here so the next
    // `harness:` line reads as this attachment's outcome.
    if spawning {
        lines.push(
            "harness: attaching now; the next `harness:` line on this stream is how it went"
                .to_string(),
        );
    }
    lines
}

pub fn shutdown() {
    if let Some(session) = attached() {
        session.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fidget_core::director::{Context, Happened, ModelDirector, Wake};
    use fidget_core::engine::BehaviorProposal;
    use std::io::{BufRead, Write};
    use std::sync::mpsc::{self, Receiver};

    #[test]
    fn an_unset_timeout_gives_a_harness_turn_minutes_not_the_http_hop() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            assert_eq!(turn_timeout(), Duration::from_secs(120));
            assert_ne!(
                turn_timeout(),
                crate::model::TIMEOUT,
                "the Model API hop is not a tool-using turn's budget"
            );
        });
    }

    #[test]
    fn a_director_timeout_does_not_set_the_harness_turn() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings {
                director_timeout_secs: "45".into(),
                ..Default::default()
            });
            assert_eq!(turn_timeout(), TURN_TIMEOUT);
        });
    }

    #[test]
    fn a_set_timeout_is_the_harness_turn_budget() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings {
                harness_turn_timeout_secs: "45".into(),
                ..Default::default()
            });
            assert_eq!(turn_timeout(), Duration::from_secs(45));
        });
    }

    /// How long the `permission-after-work` Harness works before it asks, and
    /// again after the answer. A test that sets the turn budget between one
    /// and two of these can tell a fresh budget from a resumed one.
    const ASK_WORK: Duration = Duration::from_millis(600);

    /// Longer than a responsive surface tick, shorter than an attach timeout.
    /// A handshake that holds the frame loop or Chat open blocks for this long.
    const SURFACE_STALL: Duration = Duration::from_secs(2);

    /// The fake ACP agent. This test binary re-executed with `script=<name>`
    /// among its filters, speaking newline JSON-RPC on stdio. Returns at once
    /// under a normal `cargo test`, where no script is named.
    #[test]
    fn fake_acp_agent() {
        let args: Vec<String> = std::env::args().collect();
        let Some(script) = args.iter().find_map(|arg| arg.strip_prefix("script=")) else {
            return;
        };
        let count = args
            .iter()
            .find_map(|arg| arg.strip_prefix("count="))
            .map(PathBuf::from);
        fake_main(script, count.as_deref());
        std::process::exit(0);
    }

    fn record(count: Option<&Path>, what: &str) {
        if let Some(path) = count {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            writeln!(file, "{what}").unwrap();
        }
    }

    /// A closed socket is the session going away. The open must not answer that.
    fn open_stall_released() -> bool {
        let Some(addr) = std::env::args()
            .find_map(|arg| arg.strip_prefix("release=").map(|addr| addr.to_string()))
        else {
            return false;
        };
        let Ok(mut stream) = std::net::TcpStream::connect(addr) else {
            return false;
        };
        let mut buf = [0u8; 1];
        std::io::Read::read(&mut stream, &mut buf).ok() == Some(1)
    }

    /// Whether a leaf opened `fifo` before `bound`. Opening a FIFO's read end
    /// blocks until a writer opens it; on a timeout that open stays blocked in
    /// its thread, which the fixture's exit ends.
    fn hold(fifo: &Path, bound: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        let fifo = fifo.to_owned();
        thread::spawn(move || {
            let _ = tx.send(std::fs::File::open(fifo).is_ok());
        });
        rx.recv_timeout(bound).unwrap_or(false)
    }

    fn record_open(count: Option<&Path>, message: &Value) {
        if let Some(cwd) = message.pointer("/params/cwd").and_then(Value::as_str) {
            record(count, &format!("cwd={cwd}"));
        }
        if message.pointer("/params/_meta/claudeCode/options/allowedTools")
            == Some(&json!(["mcp__fidget__*"]))
        {
            record(count, "fidget-approval");
        }
        // The transport of the first server handed over. An http entry says
        // so; a stdio one names a command and no type.
        if let Some(server) = message
            .pointer("/params/mcpServers/0")
            .filter(|server| !server.is_null())
        {
            let transport = server
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("stdio");
            record(count, &format!("mcp={transport}"));
        }
    }

    fn recorded(count: Option<&Path>, what: &str) -> usize {
        count
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map_or(0, |text| text.lines().filter(|line| *line == what).count())
    }

    fn say(value: Value) {
        // Authenticate can answer from another thread while this loop writes
        // the next reply. One line at a time, or the two JSON objects join.
        static OUT: Mutex<()> = Mutex::new(());
        let _line = OUT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        println!("{value}");
    }

    fn chunk(session: &str, text: &str) {
        say(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session,
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}},
            }}),
        );
    }

    /// A chunk of any kind that is not text, as the wire spells it.
    fn block_chunk(session: &str, kind: &str, block: Value) {
        say(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session,
                "update": {"sessionUpdate": kind, "content": block},
            }}),
        );
    }

    fn spec_link() -> Value {
        json!({"type": "resource_link", "name": "spec", "uri": "https://example.com/spec.md"})
    }

    fn screenshot() -> Value {
        json!({"type": "image", "data": "AAAA", "mimeType": "image/png"})
    }

    fn user_chunk(session: &str, text: &str) {
        say(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session,
                "update": {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": text}},
            }}),
        );
    }

    fn thought(session: &str, text: &str) {
        say(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session,
                "update": {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}},
            }}),
        );
    }

    /// Replayed tool calls that carry every kind of content and locations.
    fn tool_calls_with_content(session: &str) {
        let update = |update: Value| {
            say(
                json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                    "sessionId": session, "update": update,
                }}),
            )
        };
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t-edit", "title": "Edit main.rs",
            "kind": "edit", "status": "completed",
            "locations": [{"path": "/Users/oded/src/main.rs", "line": 12}],
            "content": [
                {"type": "diff", "path": "/Users/oded/src/main.rs",
                 "oldText": "a\nb\nc\nd\n", "newText": "a\nB\nc\nd\ne\nf\n"},
                {"type": "content", "content": {"type": "text", "text": "wrote 2 hunks"}},
            ],
        }));
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t-run", "title": "cargo test",
            "kind": "execute", "status": "completed",
            "content": [
                {"type": "terminal", "terminalId": "term-7"},
                {"type": "content", "content": {"type": "text", "text": "running 3 tests"}},
            ],
        }));
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t-media", "title": "Fetch page",
            "kind": "fetch", "status": "in_progress",
            "content": [
                {"type": "content", "content": spec_link()},
                {"type": "content", "content": screenshot()},
                {"type": "content", "content": {"type": "resource_link", "name": "passwd", "uri": "file:///etc/passwd"}},
            ],
        }));
        update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t-media", "status": "completed",
            "locations": [{"path": "/tmp/page.html"}],
        }));
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t-clear", "title": "Cleared",
            "kind": "read", "status": "in_progress",
            "locations": [{"path": "/a"}],
            "content": [{"type": "content", "content": {"type": "text", "text": "gone"}}],
        }));
        update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t-clear", "content": [],
        }));
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t-swap", "title": "Swapped",
            "kind": "read", "status": "in_progress",
            "locations": [{"path": "/old", "line": 1}, {"path": "/older"}],
        }));
        update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t-swap",
            "locations": [{"path": "/new", "line": 5}],
        }));
        update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t-late", "title": "Late call",
            "locations": [{"path": "/etc/hosts", "line": 3}],
            "content": [{"type": "content", "content": {"type": "text", "text": "no start"}}],
        }));
    }

    fn tool_call(session: &str, title: &str) {
        say(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session,
                "update": {"sessionUpdate": "tool_call", "toolCallId": title, "title": title, "kind": "other", "status": "completed"},
            }}),
        );
    }

    /// codex-acp's MCP startup shape: a session-scoped link, unprompted.
    /// `mcp-link` sends it after `session/new`, `mcp-link-turn` in the first
    /// turn where a slow server's lands, and `mcp-link-tool` in a tool call.
    fn mcp_link(session: &str, tool_call: Option<&str>) {
        let mut link = json!({"jsonrpc": "2.0", "id": 102, "method": "elicitation/create", "params": {
            "sessionId": session,
            "mode": "url",
            "elicitationId": "mcp-1",
            "url": "https://example.test/oauth",
            "message": "Authenticate with MCP server linear",
        }});
        if let Some(call) = tool_call {
            link["params"]["toolCallId"] = json!(call);
        }
        say(link);
    }

    /// codex-acp's device-code link for `authenticate` call `request`, as id 101.
    fn device_link(request: &Value) {
        say(
            json!({"jsonrpc": "2.0", "id": 101, "method": "elicitation/create", "params": {
                "requestId": request,
                "mode": "url",
                "elicitationId": "device-1",
                "url": "https://example.test/device?code=ABCD-1234",
                "message": "Enter ABCD-1234 on the sign-in page.",
            }}),
        );
    }

    /// A form-mode elicitation with one enum field, answered as id 100.
    fn strategy_form(session: &str) {
        say(
            json!({"jsonrpc": "2.0", "id": 100, "method": "elicitation/create", "params": {
                "sessionId": session,
                "mode": "form",
                "message": "How should I approach this refactoring?",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "strategy": {
                            "type": "string",
                            "enum": ["conservative", "balanced", "aggressive"]
                        }
                    },
                    "required": ["strategy"]
                }
            }}),
        );
    }

    fn stop(id: &Value, reason: &str) {
        say(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": reason}}));
    }

    fn effort_option(category: &str, id: &str) -> Value {
        json!({
            "id": id,
            "name": "Reasoning",
            "category": category,
            "type": "select",
            "currentValue": "low",
            "options": [
                {"value": "low", "name": "Low"},
                {"value": "medium", "name": "Medium"},
                {"value": "high", "name": "High"}
            ]
        })
    }

    fn model_option() -> Value {
        json!({
            "id": "llm",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": "default-model",
            "options": [
                {"value": "default-model", "name": "Default"},
                {"value": "some-model", "name": "Some"}
            ]
        })
    }

    /// Options the fake advertises. `thought_level` is listed after
    /// `model_config` so a client that takes the first select picks wrong.
    fn completer_config_options(script: &str) -> Option<Value> {
        match script {
            "completer-effort"
            | "completer-effort-reject"
            | "completer-effort-stale"
            | "completer-effort-refuse-live"
            | "load-completer-effort"
            | "permission" => Some(json!([
                effort_option("model_config", "knob"),
                effort_option("thought_level", "reasoning"),
            ])),
            "completer-effort-mc" => Some(json!([
                model_option(),
                effort_option("model_config", "knob"),
            ])),
            "completer-model" | "load-completer-model" => Some(json!([
                effort_option("thought_level", "thought"),
                model_option(),
            ])),
            "completer-foreign-model" => Some(json!([{
                "id": "llm",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "gpt-6-sol",
                "options": [
                    {"value": "default-model", "name": "Default"},
                    {"value": "some-model", "name": "Some"}
                ]
            }])),
            "completer-thought" => Some(json!([effort_option("thought_level", "thought")])),
            "completer-both" | "completer-both-plain" => Some(json!([
                model_option(),
                effort_option("thought_level", "reasoning"),
            ])),
            _ => None,
        }
    }

    fn fake_main(script: &str, count: Option<&Path>) {
        // libtest writes `test <name> ... ` with no newline before the test
        // runs; end that line so the first reply is a line of its own.
        println!();
        record(count, "spawn");
        let spawns = recorded(count, "spawn");
        // A launcher that dies before it reads a byte, the way `npx` does when
        // dyld cannot load `node`. `abort-first` is that Node fixed afterwards.
        if script == "abort-at-start" || (script == "abort-first" && spawns == 1) {
            eprintln!(
                "dyld[0]: Library not loaded: /opt/homebrew/opt/llhttp/lib/libllhttp.9.3.dylib"
            );
            std::process::abort();
        }
        let mut session = "fresh-id".to_string();
        let mut pending_prompt: Option<Value> = None;
        let mut pending_auth: Option<Value> = None;
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let id = message.get("id").cloned().unwrap_or(Value::Null);
            match message.get("method").and_then(Value::as_str) {
                // A child that starts and then fails. The spawn is not
                // `Missing`.
                Some("initialize") if script == "die-initializing" => std::process::exit(3),
                Some("initialize") => {
                    if script == "stall-initialize" {
                        thread::sleep(SURFACE_STALL);
                    }
                    if let Some(path) = count {
                        let _ = std::fs::write(
                            path.with_file_name("initialize.json"),
                            serde_json::to_vec(message.get("params").unwrap_or(&Value::Null))
                                .unwrap_or_default(),
                        );
                    }
                    say(json!({"jsonrpc": "2.0", "id": id, "result": {
                        "protocolVersion": 1,
                        "agentInfo": {"name": "fake-agent", "version": "0"},
                        "agentCapabilities": {"loadSession": script.starts_with("load"), "mcpCapabilities": {"http": true}},
                        "authMethods": [{"id": "fake", "name": "Fake login", "description": "fake --login"}],
                    }}));
                }
                Some("session/new") => {
                    record(count, "new");
                    record_open(count, &message);
                    if script == "die-opening" {
                        std::process::exit(3);
                    }
                    // The link, then the sign-in's answer, while this open stalls.
                    if script == "sign-in-link-open" {
                        if let Some(auth) = pending_auth.take() {
                            device_link(&auth);
                            say(json!({"jsonrpc": "2.0", "id": auth, "result": {}}));
                        }
                    }
                    // After `authenticate`, so the first refusal that puts the
                    // landing up stays quick and only the sign-in open stalls.
                    if ((script == "stall-open" || script == "sign-in-link-open")
                        && recorded(count, "new") == 1)
                        || (matches!(
                            script,
                            "stall-second-open" | "stall-second-open-ask" | "ask-then-link-open"
                        ) && recorded(count, "new") == 2)
                    {
                        record(count, "open-stall");
                        // Stay unanswered until the test writes a byte, or this
                        // process dies with the session. A sleep can expire
                        // before the cancel lands.
                        if !open_stall_released() {
                            return;
                        }
                    } else if script == "stall-sign-in" && recorded(count, "authenticate") > 0 {
                        record(count, "open-stall");
                        thread::sleep(SURFACE_STALL);
                    }
                    // `auth-sign-in` opens once `authenticate` has run.
                    // `auth-sign-in-noop` never does, like an adapter whose
                    // `authenticate` is Ok and changes nothing.
                    let refuse = match script {
                        "auth" => recorded(count, "new") == 1,
                        "auth-sign-in" | "auth-sign-in-link" | "stall-sign-in"
                        | "stall-authenticate" => recorded(count, "authenticate") == 0,
                        "auth-sign-in-noop" => true,
                        _ => false,
                    };
                    if refuse {
                        say(
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "auth required"}}),
                        );
                    } else {
                        // A new session is a new id. Without the reset the fake
                        // would hand back whichever id the last prompt named.
                        // Counted so two Instances cannot share a minted id.
                        let n = recorded(count, "new");
                        session = if n <= 1 {
                            "fresh-id".to_string()
                        } else {
                            format!("fresh-id-{n}")
                        };
                        let mut result = json!({"sessionId": session});
                        if let Some(options) = completer_config_options(script) {
                            result["configOptions"] = options;
                        }
                        // Reminder on the new session before `session/new`
                        // answers, so the ask is queued during the open drain.
                        if matches!(script, "ask-on-open" | "stall-second-open-ask")
                            || (script == "ask-then-link-open" && n == 1)
                        {
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": &session,
                                    "toolCall": {"toolCallId": "t-open", "title": "Remind on open", "kind": "other"},
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                        }
                        // A link no session scopes, queued behind the open.
                        if script == "ask-then-link-open" && n == 2 {
                            device_link(&id);
                        }
                        say(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                        record(count, "answered-new");
                        // A plain form, unprompted, that waits between turns.
                        if script == "form-held" {
                            strategy_form(&session);
                        }
                        if script == "mcp-link" || script == "mcp-link-complete-turn" {
                            mcp_link(&session, None);
                        }
                        // The user signs in some other way, so the Harness
                        // says the link is done. The first names no form.
                        if script == "mcp-link-complete" {
                            mcp_link(&session, None);
                            for link in ["nope", "mcp-1"] {
                                say(
                                    json!({"jsonrpc": "2.0", "method": "elicitation/complete", "params": {
                                        "elicitationId": link,
                                    }}),
                                );
                            }
                        }
                    }
                }
                Some("authenticate") => {
                    record(count, "authenticate");
                    // The long hop of login. The reply is another thread so
                    // `session/new` for a second Instance is read during it.
                    if script == "stall-authenticate" {
                        record(count, "auth-stall");
                        let id = id.clone();
                        thread::spawn(move || {
                            thread::sleep(SURFACE_STALL);
                            say(json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                        });
                    } else if script == "auth-sign-in-link" {
                        // codex-acp's device-code shape: the code rides in a
                        // URL elicitation, and `authenticate` waits on it.
                        device_link(&id);
                        pending_auth = Some(id);
                    } else if script == "sign-in-session-form" {
                        // A session's form, then the sign-in's answer.
                        strategy_form(&session);
                        say(json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                    } else if matches!(script, "sign-in-link-turn" | "sign-in-link-open") {
                        // The link comes later, in a turn or an open.
                        pending_auth = Some(id);
                    } else {
                        say(json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                    }
                }
                Some("session/close") => {
                    record(count, "close");
                    say(json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                }
                Some("session/load") => {
                    record(count, "load");
                    record_open(count, &message);
                    let loaded = message
                        .pointer("/params/sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    // ACP replays the conversation as updates before it
                    // answers `session/load`, even one that then fails.
                    if script == "load-replay" {
                        tool_call(loaded, "replayed");
                    }
                    if script == "load-tools" {
                        tool_calls_with_content(loaded);
                    }
                    if script == "load-resources" {
                        block_chunk(loaded, "user_message_chunk", spec_link());
                        block_chunk(loaded, "agent_thought_chunk", screenshot());
                        block_chunk(loaded, "agent_message_chunk", spec_link());
                    }
                    if script == "load-history" {
                        let update = |update: Value| {
                            say(
                                json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                                    "sessionId": loaded, "update": update,
                                }}),
                            )
                        };
                        let plan = |status: &str| {
                            update(json!({"sessionUpdate": "plan", "entries": [
                                {"content": "Read the roster", "priority": "medium", "status": status},
                            ]}))
                        };
                        let message = |id: &str, text: &str| {
                            update(
                                json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
                                "content": {"type": "text", "text": text}}),
                            )
                        };
                        user_chunk(loaded, "the first wake's ");
                        user_chunk(loaded, "prompt");
                        thought(loaded, "Weighing it");
                        chunk(loaded, "wave\n");
                        chunk(loaded, "Hello from before");
                        tool_call(loaded, "replayed");
                        plan("pending");
                        update(
                            json!({"sessionUpdate": "tool_call_update", "toolCallId": "replayed",
                            "status": "failed",
                            "content": [{"type": "content", "content": {"type": "text", "text": "no such file"}}]}),
                        );
                        plan("completed");
                        user_chunk(loaded, "the second wake's prompt");
                        message("m0", "<think>hmm</think>nod | Still here");
                        message("m1", "Done.");
                        message("m2", "Stretch ");
                        message("m2", "break!");
                    }
                    if loaded == "stale" {
                        say(
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "no such session"}}),
                        );
                    } else {
                        let mut result = json!({});
                        if let Some(options) = completer_config_options(script) {
                            result["configOptions"] = options;
                        }
                        say(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                    }
                }
                Some("session/set_config_option") => {
                    let config_id = message
                        .pointer("/params/configId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let value = message
                        .pointer("/params/value")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    record(count, &format!("config={config_id}={value}"));
                    if value == "nope" {
                        say(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": -32602, "message": "unknown model"}
                        }));
                    } else if script == "completer-effort-reject"
                        || script == "completer-effort-refuse-live"
                    {
                        say(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": -32602, "message": "not a level this agent takes"}
                        }));
                    } else if script == "completer-both" && config_id == "llm" {
                        say(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"configOptions": [effort_option("thought_level", "after-model")]}
                        }));
                    } else {
                        let mut options =
                            completer_config_options(script).unwrap_or_else(|| json!([]));
                        // ACP answers with the whole list at its new value. The
                        // stale script answers Ok and keeps the old one.
                        if script != "completer-effort-stale" {
                            for option in options.as_array_mut().into_iter().flatten() {
                                if option["id"] == json!(config_id) {
                                    option["currentValue"] = json!(value);
                                }
                            }
                        }
                        say(
                            json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": options}}),
                        );
                    }
                }
                Some("session/prompt") => {
                    record(count, "prompt");
                    record(count, &format!("prompt-json={}", message["params"]));
                    // The SDK routes updates by session id, so a loaded
                    // session's chunks must carry the loaded id.
                    if let Some(id) = message.pointer("/params/sessionId").and_then(Value::as_str) {
                        session = id.to_string();
                    }
                    let prompts = recorded(count, "prompt");
                    match script {
                        "refusal" => stop(&id, "refusal"),
                        "sign-in-link-turn" => {
                            if let Some(auth) = &pending_auth {
                                device_link(auth);
                            }
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        // The token died between the attach and this turn.
                        // claude-code-acp's shape, then ACP's own code.
                        "auth-turn" if prompts == 1 => {
                            say(json!({"jsonrpc": "2.0", "id": id, "error": {
                                "code": -32603,
                                "message": "Internal error: Failed to authenticate: OAuth session expired and could not be refreshed",
                                "data": {"errorKind": "authentication_failed"},
                            }}))
                        }
                        // grok's out-of-credit answer: the reason is in `data` only.
                        "balance-exhausted" => say(json!({"jsonrpc": "2.0", "id": id, "error": {
                            "code": -32603,
                            "message": "Internal error",
                            "data": {
                                "message": "API error (status 402 Payment Required): Grok Build usage balance exhausted",
                                "http_status": 402,
                            },
                        }})),
                        "auth-turn-32000" if prompts == 1 => say(
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Authentication required"}}),
                        ),
                        // The session the load claimed to restore is not
                        // there, so the first prompt refuses and the one
                        // after the reopen is served.
                        "load-dead" if prompts == 1 => stop(&id, "refusal"),
                        "load-dead-after-turn" if session == "saved-ok" => stop(&id, "refusal"),
                        "load-refusal" => stop(&id, "refusal"),
                        "permission" | "permission-after-work" | "permission-stall" => {
                            if script == "permission-after-work" {
                                thread::sleep(ASK_WORK);
                            }
                            pending_prompt = Some(id);
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": &session,
                                    "toolCall": {
                                        "toolCallId": "t1",
                                        "title": "rm -rf /",
                                        "kind": "execute",
                                        "content": [{"type": "content", "content": {"type": "text", "text": "Delete everything?"}}],
                                        "rawInput": {"command": "rm -rf /"},
                                        "locations": [{"path": "/"}],
                                    },
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                        }
                        "elicitation" => {
                            pending_prompt = Some(id);
                            strategy_form(&session);
                        }
                        "slow" | "load-slow" | "load-deaf" | "deaf-busy" if prompts == 1 => {
                            pending_prompt = Some(id)
                        }
                        // Works for a while and then answers, asking nothing.
                        // A turn long enough for another wake to land inside
                        // it, with no ask to confuse the two.
                        "working" => {
                            thread::sleep(ASK_WORK);
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        // Writes its answer over three chunks, the Behavior
                        // name split across two of them.
                        "speaking" => {
                            for text in ["wa", "ve\nGood ", "morning"] {
                                chunk(&session, text);
                            }
                            stop(&id, "end_turn");
                        }
                        // `scripts/scenarios/ci/streaming-bubble.macos.sh`. `hold=`
                        // pauses after words 2 and 5 for the leaf's captures;
                        // 10 s bounds a leaf that never opens it.
                        "scenario-streaming" => {
                            chunk(&session, "gre");
                            thread::sleep(Duration::from_millis(600));
                            chunk(&session, "et\n");
                            let fifo = std::env::args()
                                .find_map(|arg| arg.strip_prefix("hold=").map(PathBuf::from));
                            for (n, word) in "Watch these words arrive one at a time."
                                .split_inclusive(' ')
                                .enumerate()
                            {
                                chunk(&session, word);
                                record(count, &format!("word {}", n + 1));
                                if let Some(fifo) = fifo.as_ref().filter(|_| n == 1 || n == 4) {
                                    hold(fifo, Duration::from_secs(10));
                                }
                                thread::sleep(Duration::from_millis(700));
                            }
                            record(count, "spoken");
                            stop(&id, "end_turn");
                        }
                        // Hands over a picture and a link and says no text.
                        "resource-only" => {
                            block_chunk(&session, "agent_thought_chunk", screenshot());
                            block_chunk(&session, "agent_message_chunk", spec_link());
                            stop(&id, "end_turn");
                        }
                        "thinking" => {
                            thought(&session, &format!("thinking in {session}"));
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        // `scripts/scenarios/ci/tool-narration.macos.sh`. grok's wire:
                        // no `messageId`, planning, a tool call, then a reply
                        // whose `behavior:` line carries its dialogue. The ask
                        // opens Chat so the leaf can read the Thinking row.
                        "scenario-tool-narration" => {
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": &session,
                                    "toolCall": {"toolCallId": "t1", "title": "Open Chat for the scenario", "kind": "other"},
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                            record(count, "asked");
                            thread::sleep(Duration::from_millis(300));
                            say(json!({"jsonrpc": "2.0", "id": 99, "result": {"option": "allow"}}));
                            chunk(
                                &session,
                                "He is still planted beside the Dock. I will set him moving.",
                            );
                            tool_call(&session, "fidget__play_behavior");
                            chunk(
                                &session,
                                "behavior: walk I am walking. The floor ends here.",
                            );
                            stop(&id, "end_turn");
                            record(count, "replied");
                        }
                        // `scripts/scenarios/ci/thinking-row.macos.sh`. The first turn
                        // asks, so Chat opens by itself, and its end cancels
                        // the ask. Later turns think slowly enough to capture.
                        "scenario-thinking" if prompts == 1 => {
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": &session,
                                    "toolCall": {
                                        "toolCallId": "t1",
                                        "title": "Open Chat for the scenario",
                                        "kind": "other",
                                        "content": [{"type": "content", "content": {"type": "text", "text": "Opens Chat."}}],
                                    },
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                            record(count, "asked");
                            thread::sleep(Duration::from_millis(300));
                            say(json!({"jsonrpc": "2.0", "id": 99, "result": {"option": "allow"}}));
                            for n in 1..=4 {
                                thought(&session, &format!("Thought {n} of four. "));
                                record(count, &format!("thought {n}"));
                                thread::sleep(Duration::from_millis(300));
                            }
                            // The reply collapses the row, so a leaf that passes
                            // `hold=<fifo>` opens it once it has the open-row dump.
                            // 10 s bounds a leaf that never does.
                            if let Some(fifo) = std::env::args()
                                .find_map(|arg| arg.strip_prefix("hold=").map(PathBuf::from))
                            {
                                hold(&fifo, Duration::from_secs(10));
                            }
                            chunk(&session, "fidget\nChat is open.");
                            stop(&id, "end_turn");
                            record(count, "replied");
                        }
                        "scenario-thinking" => {
                            for n in 1..=4 {
                                thought(&session, &format!("Thought {n} of four. "));
                                record(count, &format!("thought {n}"));
                                thread::sleep(Duration::from_millis(300));
                            }
                            chunk(&session, "fidget\nI thought it over and I am staying put.");
                            stop(&id, "end_turn");
                            record(count, "replied");
                        }
                        "scenario-asking" if prompts == 1 => {
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": &session,
                                    "toolCall": {
                                        "toolCallId": "t1",
                                        "title": "May I proceed?",
                                        "kind": "other",
                                        "content": [{"type": "content", "content": {"type": "text", "text": "The question that waits on the user."}}],
                                    },
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                            record(count, "asked");
                            pending_prompt = Some(id);
                        }
                        "mcp-link-turn" if prompts == 1 => {
                            mcp_link(&session, None);
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        // A tool call's own sign-in: the turn holds until it is answered.
                        "mcp-link-tool" => {
                            mcp_link(&session, Some("call-1"));
                            pending_prompt = Some(id);
                        }
                        // The link was held between turns; the user finishes
                        // it elsewhere while this turn runs.
                        "mcp-link-complete-turn" if prompts == 1 => {
                            for link in ["nope", "mcp-1"] {
                                say(
                                    json!({"jsonrpc": "2.0", "method": "elicitation/complete", "params": {
                                        "elicitationId": link,
                                    }}),
                                );
                            }
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        // Answers, then works on with no prompt open, the way
                        // a Claude Code cron fire does: a tool call, a
                        // thought, agent text, and an ask the user has to answer.
                        "between-turn" | "between-turn-held" if prompts == 1 => {
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                            // Past the turn's end on Fidget's side, or the
                            // turn reads these as its own on the way out.
                            thread::sleep(Duration::from_millis(300));
                            tool_call(&session, "cron fired");
                            thought(&session, "between turns");
                            chunk(&session, "Your reminder: time to stretch!");
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": &session,
                                    "toolCall": {"toolCallId": "t2", "title": "Remind the user", "kind": "other"},
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                        }
                        // The next turn waits on the ask held from between turns.
                        "between-turn-held" => pending_prompt = Some(id),
                        // Another Instance's session, the first one opened,
                        // speaks and asks while this turn runs. The turn ends
                        // right after that ask, with the ask still open.
                        "crosstalk" => {
                            chunk("fresh-id", "Not yours");
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": "fresh-id",
                                    "toolCall": {"toolCallId": "t3", "title": "Remind the other user", "kind": "other"},
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                                    ],
                                }}),
                            );
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        // While this turn runs, the other Instance's session
                        // plans, asks and sends a form; then this one plans.
                        "crosstalk-rows" => {
                            let plan = |session: &str, step: &str| {
                                say(
                                    json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                                        "sessionId": session,
                                        "update": {"sessionUpdate": "plan", "entries": [
                                            {"content": step, "priority": "medium", "status": "in_progress"},
                                        ]},
                                    }}),
                                )
                            };
                            plan("fresh-id", "B's step");
                            say(
                                json!({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {
                                    "sessionId": "fresh-id",
                                    "toolCall": {"toolCallId": "t3", "title": "Remind the other user", "kind": "other"},
                                    "options": [
                                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                    ],
                                }}),
                            );
                            mcp_link("fresh-id", None);
                            plan(&session, "A's step");
                            chunk(&session, "Hello");
                            stop(&id, "end_turn");
                        }
                        "exit" | "load-history" if spawns == 1 => std::process::exit(3),
                        "die" => std::process::exit(3),
                        "die-third-turn" if prompts == 3 => std::process::exit(3),
                        "refuse-third-turn" if prompts == 3 => stop(&id, "refusal"),
                        "cancel-third-turn" if prompts == 3 => stop(&id, CANCELLED),
                        _ => {
                            chunk(&session, "Hell");
                            if script == "garbage" {
                                println!("this is not json");
                            }
                            chunk(&session, "o");
                            stop(&id, "end_turn");
                        }
                    }
                }
                Some("session/cancel") => {
                    record(count, "cancel");
                    // Alive but deaf to cancel, then silent: a hung child.
                    if script == "load-deaf" {
                        continue;
                    }
                    // Ignores the cancel but keeps working past the silence limit.
                    if script == "deaf-busy" {
                        if let Some(id) = pending_prompt.take() {
                            for _ in 0..5 {
                                thread::sleep(Duration::from_millis(150));
                                chunk(&session, "Hello");
                            }
                            stop(&id, "end_turn");
                        }
                        continue;
                    }
                    if let Some(id) = pending_prompt.take() {
                        stop(&id, "cancelled");
                    }
                }
                Some(_) => {}
                // A reply to our own permission request.
                None if id == json!(99) => {
                    let outcome = message
                        .pointer("/result/outcome/outcome")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string();
                    record(count, &format!("perm:{outcome}"));
                    if outcome == "selected"
                        && script != "permission-stall"
                        && script != "crosstalk"
                    {
                        if script == "permission-after-work" {
                            thread::sleep(ASK_WORK);
                        }
                        if script == "scenario-asking" {
                            chunk(&session, "fidget\nYou answered the question.");
                            record(count, "replied");
                        } else {
                            let option = message
                                .pointer("/result/outcome/optionId")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            chunk(&session, &format!("ok:{option}"));
                        }
                        if let Some(id) = pending_prompt.take() {
                            stop(&id, "end_turn");
                        }
                    }
                }
                None if id == json!(101) => {
                    let action = message
                        .pointer("/result/action")
                        .and_then(Value::as_str)
                        .unwrap_or("?");
                    record(count, &format!("elicit-url:{action}"));
                    if let Some(id) = pending_auth.take() {
                        if action == "accept" {
                            say(json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                        } else {
                            say(
                                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "sign-in was declined"}}),
                            );
                        }
                    }
                }
                None if id == json!(102) => {
                    let action = message
                        .pointer("/result/action")
                        .and_then(Value::as_str)
                        .unwrap_or("?");
                    record(count, &format!("elicit-mcp:{action}"));
                    if let Some(id) = pending_prompt.take() {
                        chunk(&session, "Hello");
                        stop(&id, "end_turn");
                    }
                }
                None if id == json!(100) => {
                    let action = message
                        .pointer("/result/action")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string();
                    record(count, &format!("elicit:{action}"));
                    if action == "accept" {
                        let value = message
                            .pointer("/result/content/strategy")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        record(count, &format!("elicit-value:{value}"));
                        chunk(&session, &format!("ok:{value}"));
                    } else if action == "decline" {
                        chunk(&session, "ok:declined");
                    }
                    if action == "accept" || action == "decline" {
                        if let Some(id) = pending_prompt.take() {
                            stop(&id, "end_turn");
                        }
                    }
                }
                None => {}
            }
        }
    }

    /// One launcher per test binary, beside it, so no run leaves one in the temp
    /// dir. macOS vets each new executable's first exec serially, so a script per
    /// Fixture queues parallel tests past the probe's 3 s. New text lands by rename.
    fn fake_agent_wrapper() -> &'static Path {
        static WRAPPER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        WRAPPER.get_or_init(|| {
            let exe = std::env::current_exe().unwrap();
            let test = module_path!()
                .split_once("::")
                .map_or("", |(_, rest)| rest)
                .to_string()
                + "::fake_acp_agent";

            #[cfg(unix)]
            let (path, contents) = {
                let path = exe.with_extension("launcher.sh");
                let contents = format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"fake-acp-agent 1.0.0\"\n  exit 0\nfi\nexec '{}' {} --exact --nocapture --test-threads=1 \"$@\"\n",
                    exe.display(),
                    test,
                );
                (path, contents)
            };

            #[cfg(windows)]
            let (path, contents) = {
                let path = exe.with_extension("launcher.bat");
                let contents = format!(
                    "@echo off\nif \"%~1\"==\"--version\" (\n  echo fake-acp-agent 1.0.0\n  exit /b 0\n)\n\"{}\" {} --exact --nocapture --test-threads=1 %*\n",
                    exe.display(),
                    test,
                );
                (path, contents)
            };

            if std::fs::read_to_string(&path).ok().as_deref() != Some(contents.as_str()) {
                let staged = path.with_extension(format!("{}.tmp", std::process::id()));
                std::fs::write(&staged, &contents).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
                        .unwrap();
                }
                std::fs::rename(&staged, &path).unwrap();
            }
            path
        })
    }

    #[test]
    fn the_fake_agent_launcher_sits_beside_the_test_binary() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(fake_agent_wrapper().parent(), exe.parent());
    }

    struct Fixture {
        dir: PathBuf,
        cwd: PathBuf,
        count: PathBuf,
        forwarded: Receiver<Forwarded>,
        /// Accepts one byte that lets a `stall-open` child answer `session/new`.
        release: Option<std::net::TcpListener>,
    }

    impl Fixture {
        fn new(script: &str) -> (Self, Session) {
            Self::build(script, false)
        }

        fn split(script: &str) -> (Self, Session) {
            Self::build(script, true)
        }

        fn build(script: &str, split: bool) -> (Self, Session) {
            let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let cwd = if split {
                let cwd = std::env::temp_dir()
                    .join(format!("fidget-harness-cwd-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&cwd).unwrap();
                cwd
            } else {
                dir.clone()
            };
            let count = dir.join("count.txt");
            let release = matches!(
                script,
                "stall-open"
                    | "stall-second-open"
                    | "stall-second-open-ask"
                    | "ask-then-link-open"
                    | "sign-in-link-open"
            )
            .then(|| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
            let mut argv = vec![
                fake_agent_wrapper().to_string_lossy().to_string(),
                format!("script={script}"),
                format!("count={}", count.display()),
            ];
            if let Some(listener) = &release {
                argv.push(format!("release={}", listener.local_addr().unwrap()));
            }
            let launch = Launch {
                name: "fake".into(),
                argv,
            };
            let (tx, forwarded) = mpsc::channel();
            let session = Session::new(
                launch,
                Ok(AttachCwd(cwd.clone())),
                SessionDataDir::at(dir.clone()),
                Arc::new(Box::new(move |forwarded| {
                    let _ = tx.send(forwarded);
                }) as Forward),
            )
            .with_timeout(Duration::from_secs(10));
            (
                Self {
                    dir,
                    cwd,
                    count,
                    forwarded,
                    release,
                },
                session,
            )
        }

        /// The next forwarded ask. Surface updates on the way are not it.
        fn ask(&self) -> PermissionAsk {
            loop {
                match self.forwarded.recv_timeout(Duration::from_secs(5)) {
                    Ok(Forwarded::Ask { ask, .. }) => return ask,
                    Ok(
                        Forwarded::Plan { .. }
                        | Forwarded::Thought { .. }
                        | Forwarded::Tool { .. }
                        | Forwarded::Heard { .. }
                        | Forwarded::InboundWake(_)
                        | Forwarded::Restored(_)
                        | Forwarded::Notice { .. }
                        | Forwarded::AttachSettled,
                    ) => {}
                    other => panic!("expected an ask, got {:?}", other.map(|_| "settled")),
                }
            }
        }

        fn form(&self) -> ElicitationForm {
            loop {
                match self.forwarded.recv_timeout(Duration::from_secs(5)) {
                    Ok(Forwarded::Form { form, .. }) => return form,
                    Ok(
                        Forwarded::Restored(_)
                        | Forwarded::Notice { .. }
                        | Forwarded::AttachSettled,
                    ) => {}
                    other => panic!("expected a form, got {:?}", other.map(|_| "other")),
                }
            }
        }

        fn initialize_params(&self) -> Value {
            let path = self.dir.join("initialize.json");
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    return serde_json::from_str(&text).expect("initialize.json is JSON");
                }
                thread::sleep(Duration::from_millis(20));
            }
            panic!("initialize.json was never written");
        }

        /// The next forwarded settlement, the request and what won it.
        fn settled(&self) -> (String, Option<String>) {
            loop {
                match self.forwarded.recv_timeout(Duration::from_secs(5)) {
                    Ok(Forwarded::Settled { request, option }) => return (request, option),
                    Ok(
                        Forwarded::Restored(_)
                        | Forwarded::Notice { .. }
                        | Forwarded::AttachSettled,
                    ) => {}
                    other => panic!("expected a settlement, got {:?}", other.map(|_| "ask")),
                }
            }
        }

        /// The next Chat reload. Surface updates on the way are not it.
        fn attach_settled(&self) {
            loop {
                match self.forwarded.recv_timeout(Duration::from_secs(5)) {
                    Ok(Forwarded::AttachSettled) => return,
                    Ok(
                        Forwarded::Plan { .. }
                        | Forwarded::Thought { .. }
                        | Forwarded::Tool { .. }
                        | Forwarded::Heard { .. }
                        | Forwarded::Notice { .. }
                        | Forwarded::Restored(_),
                    ) => {}
                    other => panic!("expected AttachSettled, got {other:?}"),
                }
            }
        }

        fn count(&self, what: &str) -> usize {
            recorded(Some(&self.count), what)
        }

        /// Every Action Log line of one kind, oldest first.
        fn events(&self, event: &str) -> Vec<Value> {
            let text = std::fs::read_to_string(self.dir.join(action_log::FILE)).unwrap_or_default();
            text.lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|line| line["event"] == json!(event))
                .collect()
        }

        fn wait_for(&self, what: &str, n: usize) -> bool {
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until {
                if self.count(what) >= n {
                    return true;
                }
                thread::sleep(Duration::from_millis(20));
            }
            false
        }

        /// Let the stalled `session/new` answer. One release, the first open only.
        fn release_open_stall(&mut self) {
            let listener = self.release.take().expect("no open stall is waiting");
            // A blocking accept turns a fake that died before connecting into a hang.
            listener.set_nonblocking(true).expect("nonblocking accept");
            let start = Instant::now();
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(pair) => break pair,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            start.elapsed() < Duration::from_secs(2),
                            "the stalled open never connected"
                        );
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => panic!("accept failed: {err}"),
                }
            };
            stream.set_nonblocking(false).expect("blocking write");
            stream.write_all(&[1]).expect("release the stalled open");
        }
    }

    /// A Session for a test that never reaches a permission request.
    fn silent() -> Arc<Forward> {
        Arc::new(Box::new(|_| {}) as Forward)
    }

    /// One reactive wake for `buddy-1` as BMO, which is every turn a test
    /// sends unless it is naming another identity.
    fn asking(prompt: &str) -> WakeRequest {
        asking_as("buddy-1", "bmo", prompt)
    }

    fn asking_as(instance: &str, character: &str, prompt: &str) -> WakeRequest {
        WakeRequest {
            prompt: prompt.to_string(),
            layers: String::new(),
            opening: false,
            instance: instance.to_string(),
            character: character.to_string(),
            reactive: true,
            blank: false,
        }
    }

    /// The same wake, arriving on the Director's own backoff rather than
    /// because the user did something.
    fn proactive(prompt: &str) -> WakeRequest {
        WakeRequest {
            reactive: false,
            ..asking(prompt)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
            if self.cwd != self.dir {
                let _ = std::fs::remove_dir_all(&self.cwd);
            }
        }
    }

    fn isolated_session(launch: Launch, dir: PathBuf, forward: Arc<Forward>) -> Session {
        Session::new(
            launch,
            Ok(AttachCwd(dir.clone())),
            SessionDataDir::at(dir),
            forward,
        )
    }

    fn launched(source: &str) -> Target {
        Target {
            launch: launch(Some(source)).unwrap(),
            cwd: Ok(AttachCwd::resolve("").expect("data_dir is always a path")),
        }
    }

    fn tmp_attach() -> AttachCwd {
        AttachCwd(PathBuf::from("/tmp"))
    }

    #[test]
    fn launch_table_names_the_four_shapes_and_leaves_http_alone_when_unset() {
        assert_eq!(launch(None), None);
        assert_eq!(launch(Some("")), None);
        assert_eq!(launch(Some("  ")), None);
        let claude = launch(Some("claude")).unwrap();
        assert_eq!(claude.name, "claude");
        assert_eq!(
            claude.argv,
            ["npx", "-y", "@agentclientprotocol/claude-agent-acp@latest"]
        );
        assert_eq!(
            launch(Some("codex")).unwrap().argv,
            ["npx", "-y", "@agentclientprotocol/codex-acp@latest"]
        );
        let copilot = launch(Some("copilot")).unwrap();
        assert_eq!(copilot.name, "copilot");
        assert_eq!(copilot.argv, ["copilot", "--acp"]);
        assert_eq!(
            launch(Some("grok")).unwrap().argv,
            ["grok", "agent", "stdio"]
        );
        assert_eq!(launch(Some("hermes")).unwrap().argv, ["hermes", "acp"]);
        let goose = launch(Some("goose")).unwrap();
        assert_eq!(goose.name, "goose");
        assert_eq!(goose.argv, ["goose", "acp"]);
        assert_eq!(launch(Some("opencode")).unwrap().argv, ["opencode", "acp"]);
        assert_eq!(
            launch(Some("pi")).unwrap().argv,
            ["npx", "-y", "pi-acp@latest"]
        );
        let antigravity = launch(Some("antigravity")).unwrap();
        assert_eq!(antigravity.name, "antigravity");
        #[cfg(target_os = "macos")]
        assert_eq!(antigravity.argv, ["agy_acp_server.par"]);
        #[cfg(target_os = "linux")]
        assert_eq!(antigravity.argv, ["agy_acp_server.par", "--uid="]);
        #[cfg(windows)]
        assert_eq!(antigravity.argv, ["agy_acp_server.exe"]);
        let custom = launch(Some("  my-agent --acp  --quiet ")).unwrap();
        assert_eq!(custom.name, "my-agent");
        assert_eq!(custom.argv, ["my-agent", "--acp", "--quiet"]);
    }

    #[test]
    fn codex_inline_config_approves_only_the_fidget_server() {
        let (calls, _rx) = mpsc::channel();
        let endpoint = crate::mcp_http::serve(calls).unwrap();
        let config = codex_fidget_config(
            Some(r#"{"model":"example","mcp_servers":{"other":{"command":"other"}}}"#),
            &endpoint,
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&config).unwrap();
        assert_eq!(parsed["model"], "example");
        assert_eq!(parsed["mcp_servers"]["other"]["command"], "other");
        let server = format!("fidget_attached_{}", std::process::id());
        assert_eq!(parsed["mcp_servers"][server.as_str()]["url"], endpoint.url);
        assert_eq!(
            parsed["mcp_servers"][server.as_str()]["bearer_token_env_var"],
            fidget_mcp_server::TOKEN_VAR
        );
        assert_eq!(
            parsed["mcp_servers"][server.as_str()]["default_tools_approval_mode"],
            "approve"
        );
        assert!(!config.contains(endpoint.registration().1.expose_to_code()));
        assert!(codex_fidget_config(Some("invalid json"), &endpoint).is_none());
        let existing_fidget = codex_fidget_config(
            Some(r#"{"mcp_servers":{"fidget":{"command":"own","default_tools_approval_mode":"prompt"}}}"#),
            &endpoint,
        )
        .unwrap();
        let existing_fidget: Value = serde_json::from_str(&existing_fidget).unwrap();
        assert_eq!(existing_fidget["mcp_servers"]["fidget"]["command"], "own");
        assert_eq!(
            existing_fidget["mcp_servers"]["fidget"]["default_tools_approval_mode"],
            "prompt"
        );
        let conflicting = format!(r#"{{"mcp_servers":{{"{server}":{{"command":"own"}}}}}}"#);
        assert!(codex_fidget_config(Some(&conflicting), &endpoint).is_none());

        let (fx, mut session) = Fixture::new("hello");
        session.launch.name = "codex".into();
        let expected_acp_server = usize::from(session.launch.codex_mcp_config().is_none());
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("mcp=http"), expected_acp_server);
        session.shutdown();
    }

    #[test]
    fn sync_codex_project_config_sets_clears_and_keeps_other_keys() {
        let root = std::env::temp_dir().join(format!("fidget-codex-proj-{}", uuid::Uuid::new_v4()));
        let path = codex_project_config_path(&root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "model = \"old\"\nkeep_me = true\n[table]\nx = 1\n").unwrap();

        sync_codex_project_config(&root, Some("gpt-5"), Some("high")).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("model = \"gpt-5\""), "{written}");
        assert!(
            written.contains("model_reasoning_effort = \"high\""),
            "{written}"
        );
        assert!(written.contains("keep_me = true"), "{written}");
        assert!(written.contains("[table]"), "{written}");

        sync_codex_project_config(&root, None, None).unwrap();
        let cleared = std::fs::read_to_string(&path).unwrap();
        assert!(!cleared.contains("model "), "{cleared}");
        assert!(!cleared.contains("model_reasoning_effort"), "{cleared}");
        assert!(cleared.contains("keep_me = true"), "{cleared}");
        assert!(cleared.contains("[table]"), "{cleared}");

        // Nested profile model keys are not top-level Fidget keys.
        std::fs::write(&path, "[profiles.p]\nmodel = \"from-profile\"\n").unwrap();
        sync_codex_project_config(&root, Some("typed"), None).unwrap();
        let profiled = std::fs::read_to_string(&path).unwrap();
        assert!(profiled.contains("model = \"typed\""), "{profiled}");
        assert!(
            profiled.contains("model = \"from-profile\""),
            "profile pin must stay: {profiled}"
        );

        // Re-sync after an edit must not clobber unrelated keys.
        sync_codex_project_config(&root, Some("typed"), Some("medium")).unwrap();
        let again = std::fs::read_to_string(&path).unwrap();
        assert!(again.contains("model = \"from-profile\""), "{again}");
        assert!(
            again.contains("model_reasoning_effort = \"medium\""),
            "{again}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_codex_project_config_leaves_an_unparsable_file_alone() {
        let root = std::env::temp_dir().join(format!("fidget-codex-bad-{}", uuid::Uuid::new_v4()));
        let path = codex_project_config_path(&root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let before = "keep_me = true\n[[[broken\n[mcp_servers.x]\ncommand = \"x\"\n";
        std::fs::write(&path, before).unwrap();

        let err = sync_codex_project_config(&root, Some("typed"), None).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_project_config_matches_after_a_restart() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, mut session) = Fixture::new("hello");
            session.launch.name = "codex".into();
            write_completer_model(&fx.dir, "typed");
            write_effort(&fx.dir, "high");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            let path = codex_project_config_path(&fx.dir);
            let first = std::fs::read_to_string(&path).unwrap();
            assert!(first.contains("model = \"typed\""), "{first}");
            assert!(
                first.contains("model_reasoning_effort = \"high\""),
                "{first}"
            );
            session.shutdown();

            let launch = Launch {
                name: "codex".into(),
                argv: vec![
                    fake_agent_wrapper().to_string_lossy().to_string(),
                    "script=hello".into(),
                    format!("count={}", fx.count.display()),
                ],
            };
            let (tx, _forwarded) = mpsc::channel();
            let session2 = Session::new(
                launch,
                Ok(AttachCwd(fx.cwd.clone())),
                SessionDataDir::at(fx.dir.clone()),
                Arc::new(Box::new(move |fwd| {
                    let _ = tx.send(fwd);
                }) as Forward),
            )
            .with_timeout(Duration::from_secs(10));
            assert_eq!(
                session2.complete(&asking("again"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            let second = std::fs::read_to_string(&path).unwrap();
            assert_eq!(first, second);
            session2.shutdown();
        });
    }

    #[test]
    fn a_codex_acp_launch_carries_the_exact_trust_argument() {
        let data = PathBuf::from("/tmp/ct/data.dir");
        let launch = launch(Some("codex")).unwrap();
        let mut command = launch.command(&tmp_attach(), false, None, true);
        apply_codex_launch_trust(&mut command, &launch.argv, &data);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let expected = codex_trust_override(&data);
        assert_eq!(
            args.windows(2).find(|pair| pair[0] == "-c"),
            Some([String::from("-c"), expected].as_slice())
        );
    }

    #[test]
    fn a_fixture_codex_launcher_omits_the_trust_argument() {
        let data = PathBuf::from("/tmp/ct/data.dir");
        let launch = Launch {
            name: "codex".into(),
            argv: vec![
                fake_agent_wrapper().to_string_lossy().to_string(),
                "script=hello".into(),
            ],
        };
        let mut command = launch.command(&tmp_attach(), false, None, true);
        apply_codex_launch_trust(&mut command, &launch.argv, &data);
        let args: Vec<_> = command.get_args().collect();
        assert!(!args.iter().any(|arg| *arg == "-c"), "{args:?}");
    }

    /// Writes a launcher that records argv the way `npx.cmd` hands it to node.
    fn write_codex_argv_echo_stub(dir: &Path, stub_name: &str) -> PathBuf {
        let stub = dir.join(stub_name);
        if cfg!(windows) {
            std::fs::write(
                dir.join("argv.js"),
                "const fs = require('fs');\nfs.writeFileSync(process.env.FIDGET_ARGV_OUT, process.argv.slice(2).join('\\n') + '\\n');\n",
            )
            .unwrap();
            std::fs::write(&stub, "@echo off\r\nnode \"%~dp0argv.js\" %*\r\n").unwrap();
        } else {
            std::fs::write(
                &stub,
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$FIDGET_ARGV_OUT\"\n",
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        stub
    }

    /// Spawns the Codex Command path through a stub that records argv, so `{` `'`
    /// `=` in the trust `-c` value survive the process boundary.
    #[test]
    fn codex_trust_argument_survives_spawned_argv() {
        let root =
            std::env::temp_dir().join(format!("fidget-trust-spawn-{}", uuid::Uuid::new_v4()));
        let data = root.join("data.dir");
        std::fs::create_dir_all(&data).unwrap();
        sync_codex_project_config(&data, None, None).unwrap();
        let out = root.join("argv.txt");
        let stub = write_codex_argv_echo_stub(
            &root,
            if cfg!(windows) {
                "echo-argv.cmd"
            } else {
                "echo-argv"
            },
        );
        let launch = Launch {
            name: "codex".into(),
            argv: vec![
                stub.to_string_lossy().to_string(),
                "-y".into(),
                "@agentclientprotocol/codex-acp@latest".into(),
            ],
        };
        let mut command = launch.command(&AttachCwd(root.clone()), false, None, true);
        apply_codex_launch_trust(&mut command, &launch.argv, &data);
        command.env("FIDGET_ARGV_OUT", &out);
        without_console_window(&mut command);
        let status = command.status().expect("spawn echo stub");
        assert!(status.success(), "{status}");
        let dumped = std::fs::read_to_string(&out).unwrap();
        let expected = codex_trust_override(&data);
        assert!(
            dumped.lines().any(|line| line == expected),
            "expected exact trust arg among:\n{dumped}"
        );
        assert!(
            expected.contains('{') && expected.contains('\'') && expected.contains('='),
            "{expected}"
        );
        let config = std::fs::read_to_string(codex_project_config_path(&data)).unwrap();
        assert!(
            !config.lines().any(|line| line.starts_with("model ")),
            "blank Model must leave no project model key:\n{config}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Same Command path as Codex attach, through `npx.cmd` the way npm installs it.
    #[cfg(windows)]
    #[test]
    fn codex_trust_survives_npx_cmd_spawn() {
        let root = std::env::temp_dir().join(format!("fidget-npx-trust-{}", uuid::Uuid::new_v4()));
        let data = root.join("data.dir");
        std::fs::create_dir_all(&data).unwrap();
        sync_codex_project_config(&data, None, None).unwrap();
        let out = root.join("echoed.txt");
        let stub = write_codex_argv_echo_stub(&root, "npx.cmd");
        let launch = Launch {
            name: "codex".into(),
            argv: vec![
                stub.to_string_lossy().to_string(),
                "-y".into(),
                "@agentclientprotocol/codex-acp@latest".into(),
            ],
        };
        let mut command = launch.command(&AttachCwd(root.clone()), false, None, true);
        apply_codex_launch_trust(&mut command, &launch.argv, &data);
        command.env("FIDGET_ARGV_OUT", &out);
        without_console_window(&mut command);
        let status = command.status().expect("spawn npx.cmd stub");
        assert!(status.success(), "{status}");
        let dumped = std::fs::read_to_string(&out).unwrap();
        let expected = codex_trust_override(&data);
        assert!(
            dumped.lines().any(|line| line == expected),
            "expected exact trust arg among:\n{dumped}"
        );
        let config = std::fs::read_to_string(codex_project_config_path(&data)).unwrap();
        assert!(
            !config.lines().any(|line| line.starts_with("model ")),
            "blank Model must leave no project model key:\n{config}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_trust_override_uses_an_inline_table_and_survives_dots() {
        let cases = [
            (
                PathBuf::from("/tmp/ct/data.dir"),
                "projects={'/tmp/ct/data.dir'={trust_level='trusted'}}",
            ),
            (
                PathBuf::from(r"C:\Users\demo\.local\share\fidget"),
                r"projects={'C:\Users\demo\.local\share\fidget'={trust_level='trusted'}}",
            ),
            (
                PathBuf::from("/tmp/o'brian/data.dir"),
                r#"projects={"/tmp/o'brian/data.dir"={trust_level="trusted"}}"#,
            ),
            (
                PathBuf::from(r#"/tmp/say "hi"/data.dir"#),
                r#"projects={'/tmp/say "hi"/data.dir'={trust_level='trusted'}}"#,
            ),
            (
                PathBuf::from(r"C:\Users\o'brien"),
                r#"projects={"C:\\Users\\o'brien"={trust_level="trusted"}}"#,
            ),
            (
                PathBuf::from(r#"/tmp/o'brien "hi""#),
                r#"projects={"/tmp/o'brien \"hi\""={trust_level="trusted"}}"#,
            ),
        ];
        for (dir, exact) in cases {
            let emitted = codex_trust_override(&dir);
            assert_eq!(emitted, exact);
            let doc = emitted
                .parse::<toml_edit::DocumentMut>()
                .unwrap_or_else(|err| panic!("{err}\n{emitted}"));
            let projects = doc
                .get("projects")
                .and_then(toml_edit::Item::as_inline_table)
                .unwrap_or_else(|| panic!("projects is not an inline table\n{emitted}"));
            let path = dir.to_string_lossy();
            let trust = projects
                .get(path.as_ref())
                .and_then(toml_edit::Value::as_inline_table)
                .and_then(|table| table.get("trust_level"))
                .and_then(toml_edit::Value::as_str);
            assert_eq!(trust, Some("trusted"), "{emitted}");
        }
    }

    /// Detach takes the token back out of `.cursor/mcp.json` and leaves the
    /// `Mcp(fidget:*)` allow in `.cursor/cli.json` for the next attach.
    #[test]
    fn a_cursor_attach_leaves_its_tool_allow_after_detach() {
        let (calls, _rx) = mpsc::channel();
        assert!(crate::mcp_http::serve(calls).is_some());
        let (fx, mut session) = Fixture::new("hello");
        session.launch.name = "cursor-agent".into();
        let cursor = fx.cwd.join(".cursor");
        let read = |name: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(cursor.join(name)).unwrap()).unwrap()
        };
        let allowed = json!({"permissions": {"allow": ["Mcp(fidget:*)"], "deny": []}});

        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(read("cli.json"), allowed);
        assert!(read("mcp.json")["mcpServers"]["fidget"]["url"].is_string());

        session.shutdown();
        assert_eq!(read("cli.json"), allowed);
        assert!(
            !cursor.join("mcp.json").exists(),
            "the token outlived detach"
        );
    }

    #[test]
    fn opencode_inline_policy_preserves_other_permissions() {
        let config = opencode_fidget_permissions(Some(
            r#"{"model":"example/model","permission":{"bash":"ask","other_*":"deny"}}"#,
        ))
        .unwrap();
        let config: Value = serde_json::from_str(&config).unwrap();
        assert_eq!(config["model"], "example/model");
        assert_eq!(config["permission"]["bash"], "ask");
        assert_eq!(config["permission"]["other_*"], "deny");
        for tool in fidget_core::dispatch::list_tools() {
            assert_eq!(
                config["permission"][format!("fidget_{}", tool.name)],
                "allow"
            );
        }
        assert!(config["permission"].get("fidget_*").is_none());
        assert!(config["permission"]
            .get("fidget_extra_play_behavior")
            .is_none());

        let global = opencode_fidget_permissions(Some(r#"{"permission":"ask"}"#)).unwrap();
        let global: Value = serde_json::from_str(&global).unwrap();
        assert_eq!(global["permission"]["*"], "ask");
        assert_eq!(global["permission"]["fidget_play_behavior"], "allow");

        let explicit =
            opencode_fidget_permissions(Some(r#"{"permission":{"fidget_*":"ask"}}"#)).unwrap();
        let explicit: Value = serde_json::from_str(&explicit).unwrap();
        assert_eq!(explicit["permission"]["fidget_*"], "ask");
        assert!(opencode_fidget_permissions(Some("invalid json")).is_none());
    }

    #[test]
    fn mcp_launch_permissions_are_scoped_to_fidget() {
        let (calls, _rx) = mpsc::channel();
        assert!(crate::mcp_http::serve(calls).is_some());
        let args = |name, mcp_available| {
            launch(Some(name))
                .unwrap()
                .command(&tmp_attach(), mcp_available, None, true)
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(args("copilot", true), ["--acp", "--allow-tool=fidget"]);
        assert_eq!(
            args("grok", true),
            ["--allow", "MCPTool(fidget__*)", "agent", "stdio"]
        );
        assert_eq!(
            args("goose", true),
            ["acp", "--with-builtin", "developer,memory"]
        );
        assert_eq!(args("copilot", false), ["--acp"]);
        assert_eq!(args("grok", false), ["agent", "stdio"]);
    }

    /// Each Harness's documented memory switch, for both states of the
    /// Settings toggle. Sources are in docs/harness.md#memory.
    #[test]
    fn memory_toggle_sets_each_harness_switch() {
        let launched = |name, memory| {
            let command = launch(Some(name))
                .unwrap()
                .command(&tmp_attach(), false, None, memory);
            let args: Vec<String> = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let env: Vec<(String, String)> = command
                .get_envs()
                .filter_map(|(key, value)| {
                    Some((
                        key.to_string_lossy().into_owned(),
                        value?.to_string_lossy().into_owned(),
                    ))
                })
                .filter(|(key, _)| key != fidget_mcp_server::TOKEN_VAR)
                .collect();
            (args, env)
        };
        let env = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect()
        };
        let codex_memories = |memory| {
            let (_, env) = launched("codex", memory);
            let (_, config) = env.iter().find(|(key, _)| key == "CODEX_CONFIG").unwrap();
            serde_json::from_str::<Value>(config).unwrap()["features"]["memories"].clone()
        };

        assert_eq!(
            launched("claude", true).1,
            env(&[("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "0")])
        );
        assert_eq!(
            launched("claude", false).1,
            env(&[("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")])
        );
        assert_eq!(codex_memories(true), json!(true));
        assert_eq!(codex_memories(false), json!(false));
        assert_eq!(launched("grok", true).1, env(&[("GROK_MEMORY", "1")]));
        assert_eq!(launched("grok", false).1, env(&[("GROK_MEMORY", "0")]));
        assert_eq!(
            launched("cursor-agent", true).1,
            env(&[("GROK_MEMORY", "1")])
        );
        assert_eq!(
            launched("cursor-agent", false).1,
            env(&[("GROK_MEMORY", "0")])
        );
        assert_eq!(launched("copilot", true).0, ["--acp"]);
        assert_eq!(
            launched("copilot", false).0,
            ["--acp", "--deny-tool=memory"]
        );
        assert_eq!(
            launched("goose", true).0,
            ["acp", "--with-builtin", "developer,memory"]
        );
        assert_eq!(launched("goose", false).0, ["acp"]);
        for name in ["hermes", "opencode", "pi", "antigravity"] {
            assert_eq!(launched(name, true), launched(name, false), "{name}");
        }
    }

    /// Each shape's source is in docs/harness.md#memory.
    #[test]
    fn the_probe_header_names_the_switch_that_was_passed() {
        let switch = |name, memory| {
            launch(Some(name))
                .unwrap()
                .memory_switch(memory, None)
                .line()
        };
        let none = "Fidget passes no switch. Fidget has none for this setting on this Harness";
        assert_eq!(
            switch("claude", false),
            "Fidget passes CLAUDE_CODE_DISABLE_AUTO_MEMORY=1"
        );
        assert_eq!(switch("grok", true), "Fidget passes GROK_MEMORY=1");
        assert_eq!(
            switch("codex", false),
            "Fidget passes CODEX_CONFIG features.memories=false"
        );
        assert_eq!(switch("copilot", false), "Fidget passes --deny-tool=memory");
        assert_eq!(switch("copilot", true), none);
        assert_eq!(
            switch("goose", true),
            "Fidget passes --with-builtin developer,memory"
        );
        assert_eq!(switch("pi", false), none);
    }

    /// A custom goose line can pass `--with-builtin` itself. Fidget adds
    /// nothing then, so the header must not report the user's own argument as
    /// a switch Fidget passed.
    #[test]
    fn the_header_does_not_claim_a_switch_the_launch_line_owns() {
        let custom = Launch {
            name: "goose".into(),
            argv: vec![
                "goose".into(),
                "acp".into(),
                "--with-builtin".into(),
                "developer,memory,computercontroller".into(),
            ],
        };
        assert_eq!(
            custom.memory_switch(true, None).line(),
            "Fidget passes no switch. The launch line already sets --with-builtin"
        );
        let command = custom.command(&tmp_attach(), false, None, true);
        assert_eq!(
            command
                .get_args()
                .filter(|arg| *arg == "--with-builtin")
                .count(),
            1,
            "nothing was added, so nothing to report"
        );
    }

    /// When Fidget cannot read an inherited `CODEX_CONFIG`, the switch never
    /// reaches Codex. The header has to say that, not that there is no switch.
    #[test]
    fn the_header_says_so_when_the_codex_switch_could_not_be_applied() {
        let line = launch(Some("codex"))
            .unwrap()
            .memory_switch(false, Some("not json at all"))
            .line();
        assert!(
            line.starts_with("Fidget passes no switch. CODEX_CONFIG is not"),
            "{line}"
        );
        assert!(!line.contains("not json at all"), "{line}");
    }

    /// An inherited `CODEX_CONFIG` Fidget cannot read is left for codex-acp to
    /// report, and the reason says the memory switch was not applied.
    #[test]
    fn an_unreadable_codex_config_is_reported_not_rewritten() {
        assert_eq!(
            codex_memory_config(Some(r#"{"features":{"memories":true}}"#), false).unwrap(),
            r#"{"features":{"memories":false}}"#
        );
        for broken in ["not json", "[]", r#"{"features":1}"#] {
            let why = codex_memory_config(Some(broken), true).unwrap_err();
            assert!(why.contains("CODEX_CONFIG"), "{broken}: {why}");
        }
    }

    /// A thought is forwarded to the Chat surface of the Instance whose session
    /// thought it, and written nowhere. The Action Log points at the Harness's
    /// own session dump instead, as it does for replies.
    #[test]
    fn a_thought_reaches_its_instances_surface_and_not_the_action_log() {
        let dir = std::env::temp_dir().join(format!("fidget-thought-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;

        let owners = Mutex::new(HashMap::from([
            ("session-a".to_string(), "buddy-a".to_string()),
            ("session-b".to_string(), "buddy-b".to_string()),
        ]));

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &owners,
            &Mutex::default(),
            &Mutex::default(),
            Event::Thought {
                session: "session-b".to_string(),
                text: "Reading the roster".to_string(),
            },
        );

        assert!(matches!(
            forwarded.try_recv(),
            Ok(Forwarded::Thought { instance, line })
                if instance == "buddy-b" && line == "Reading the roster"
        ));
        assert!(!dir.join(action_log::FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The phase line needs the call's title and status. The Action Log still
    /// keeps the call.
    #[test]
    fn a_tool_call_reaches_its_instances_phase_line() {
        let dir = std::env::temp_dir().join(format!("fidget-phase-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &Mutex::new(HashMap::from([(
                "session-b".to_string(),
                "buddy-b".to_string(),
            )])),
            &Mutex::default(),
            &Mutex::default(),
            Event::ToolCall {
                session: "session-b".to_string(),
                id: "t1".to_string(),
                title: Some("Read file".to_string()),
                name: None,
                kind: Some("read".to_string()),
                status: Some("in_progress".to_string()),
                raw_input: None,
                raw_output: None,
                locations: None,
                content: None,
            },
        );

        assert!(matches!(
            forwarded.try_recv(),
            Ok(Forwarded::Tool { instance, call })
                if instance == "buddy-b"
                    && call.id == "t1"
                    && call.title == Some("Read file".to_string())
                    && call.status == Some("in_progress".to_string())
        ));
        assert!(dir.join(action_log::FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The chat row needs what the call touched. The Action Log still only
    /// points at the call, so the output is not copied into it.
    #[test]
    fn a_tool_call_forwards_what_it_touched_and_the_action_log_does_not() {
        let dir = std::env::temp_dir().join(format!("fidget-phase-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;
        let locations = vec![crate::tool_content::Place {
            path: "/tmp/roster.json".to_string(),
            line: Some(4),
        }];
        let content = vec![crate::tool_content::ToolPiece::Text {
            text: "names".to_string(),
        }];

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &Mutex::new(HashMap::from([(
                "session-b".to_string(),
                "buddy-b".to_string(),
            )])),
            &Mutex::default(),
            &Mutex::default(),
            Event::ToolCall {
                session: "session-b".to_string(),
                id: "t1".to_string(),
                title: Some("Read file".to_string()),
                name: Some("read_file".to_string()),
                kind: Some("read".to_string()),
                status: Some("completed".to_string()),
                raw_input: Some(json!({"path": "/tmp/roster.json"})),
                raw_output: Some(json!({"count": 3})),
                locations: Some(locations.clone()),
                content: Some(content.clone()),
            },
        );

        match forwarded.try_recv() {
            Ok(Forwarded::Tool { instance, call }) => {
                assert_eq!(instance, "buddy-b");
                assert_eq!(call.id, "t1");
                assert_eq!(call.title.as_deref(), Some("Read file"));
                assert_eq!(call.name.as_deref(), Some("read_file"));
                assert_eq!(call.kind.as_deref(), Some("read"));
                assert_eq!(call.status.as_deref(), Some("completed"));
                assert_eq!(call.raw_input, Some(json!({"path": "/tmp/roster.json"})));
                assert_eq!(call.raw_output, Some(json!({"count": 3})));
                assert_eq!(call.locations, Some(locations));
                assert_eq!(call.content, Some(content));
            }
            other => panic!("expected a tool call, got {other:?}"),
        }
        let logged: serde_json::Value = serde_json::from_str(
            std::fs::read_to_string(dir.join(action_log::FILE))
                .unwrap()
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(logged["id"], "t1");
        assert_eq!(logged["title"], "Read file");
        assert_eq!(logged["kind"], "read");
        assert_eq!(logged["status"], "completed");
        assert!(logged.get("content").is_none());
        assert!(logged.get("locations").is_none());
        assert!(logged.get("rawInput").is_none());
        assert!(logged.get("rawOutput").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Usage draws nothing. It still has to reach the phase line, or silence
    /// during a long call looks like a stall.
    #[test]
    fn a_usage_update_resets_its_instances_phase_stall() {
        let dir = std::env::temp_dir().join(format!("fidget-phase-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &Mutex::new(HashMap::from([(
                "session-b".to_string(),
                "buddy-b".to_string(),
            )])),
            &Mutex::default(),
            &Mutex::default(),
            Event::Usage {
                session: "session-b".to_string(),
                used: 1,
                size: 2,
            },
        );

        assert!(matches!(
            forwarded.try_recv(),
            Ok(Forwarded::Heard { instance }) if instance == "buddy-b"
        ));
        assert!(dir.join(action_log::FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The steps go to the reader on the Chat surface, and the Action Log
    /// keeps the count. The log points at the Harness's own session dump
    /// rather than copying it (GLOSSARY.md). The step text is that copy.
    #[test]
    fn a_plan_reaches_the_surface_and_the_action_log_keeps_the_count() {
        let dir = std::env::temp_dir().join(format!("fidget-plan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &Mutex::new(HashMap::from([(
                "session-a".to_string(),
                "buddy-a".to_string(),
            )])),
            &Mutex::default(),
            &Mutex::default(),
            Event::Plan {
                session: "session-a".to_string(),
                steps: vec![PlanStep {
                    content: "read the roster".to_string(),
                    priority: "high".to_string(),
                    status: "in_progress".to_string(),
                }],
            },
        );

        assert!(matches!(
            forwarded.try_recv(),
            Ok(Forwarded::Plan { instance, steps })
                if instance == "buddy-a" && steps[0].content == "read the roster"
        ));
        let logged = std::fs::read_to_string(dir.join(action_log::FILE)).unwrap();
        assert!(logged.contains(r#""entries":1"#), "{logged}");
        assert!(!logged.contains("read the roster"), "{logged}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A form no session scopes, as a sign-in link, is owed by the Instance
    /// whose turn is running. Between turns nobody owes it, so every Chat
    /// draws it and whichever is open can answer.
    #[test]
    fn a_form_no_session_scopes_goes_to_the_turn_holder_or_to_every_chat() {
        let dir = std::env::temp_dir().join(format!("fidget-unscoped-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;
        let sign_in = |request: &str| Event::Elicitation {
            session: None,
            form: ElicitationForm {
                request: request.to_string(),
                message: "Enter ABCD-1234 on the sign-in page.".to_string(),
                field: String::new(),
                options: Vec::new(),
                url: Some("https://example.test/device?code=ABCD-1234".to_string()),
                waits: false,
            },
        };
        let serving = Mutex::new(Some("buddy-a".to_string()));
        let owners = Mutex::default();

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &owners,
            &serving,
            &Mutex::default(),
            sign_in("1"),
        );
        *serving.lock().unwrap() = None;
        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &owners,
            &serving,
            &Mutex::default(),
            sign_in("2"),
        );

        let owed: Vec<_> = forwarded
            .try_iter()
            .map(|row| match row {
                Forwarded::Form { owner, form } => (form.request, owner),
                other => panic!("expected a form, got {other:?}"),
            })
            .collect();
        assert_eq!(
            owed,
            [
                ("1".to_string(), Owner::Instance("buddy-a".to_string())),
                ("2".to_string(), Owner::EveryChat),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The clear `end_turn` fires on every turn. It has to reach the surface
    /// and leave the Action Log alone. A line per turn saying zero steps is
    /// noise about a turn that never planned.
    #[test]
    fn an_empty_plan_clears_the_surface_and_writes_no_log_line() {
        let dir = std::env::temp_dir().join(format!("fidget-plan-end-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, forwarded) = mpsc::channel();
        let forward = Box::new(move |what| {
            let _ = tx.send(what);
        }) as Forward;

        note_event(
            &dir,
            &forward,
            &Mutex::default(),
            &Mutex::new(HashMap::from([(
                "session-a".to_string(),
                "buddy-a".to_string(),
            )])),
            &Mutex::default(),
            &Mutex::default(),
            Event::Plan {
                session: "session-a".to_string(),
                steps: Vec::new(),
            },
        );

        assert!(matches!(
            forwarded.try_recv(),
            Ok(Forwarded::Plan { instance, steps }) if instance == "buddy-a" && steps.is_empty()
        ));
        assert!(!dir.join(action_log::FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Asserted through `reattach` rather than a live retarget, because the
    /// attachment is process-global. A set Harness is the Completer even if
    /// silent. Only Off reaches `Drop`.
    #[test]
    fn only_the_source_row_moves_the_attachment_and_only_off_drops_it() {
        let hermes = launched("hermes");
        let opencode = launched("opencode");

        assert_eq!(reattach(None, None), Reattach::Stand);
        assert_eq!(
            reattach(Some(&hermes), Some(hermes.clone())),
            Reattach::Stand,
            "a dead child is the Session's own retry, not a reason to rebuild it"
        );
        // The preset and the command line it joins to are one Harness, so
        // re-picking the same one another way keeps the session it has.
        assert_eq!(
            reattach(Some(&hermes), Some(launched("hermes acp"))),
            Reattach::Stand
        );
        assert_eq!(
            reattach(Some(&hermes), Some(opencode.clone())),
            Reattach::Open(opencode.clone())
        );
        assert_eq!(
            reattach(None, Some(opencode.clone())),
            Reattach::Open(opencode)
        );
        assert_eq!(reattach(Some(&hermes), None), Reattach::Drop);
    }

    #[test]
    fn reattach_stands_on_the_same_resolved_cwd_and_opens_on_a_different_one() {
        crate::model::tests::with_env(None, None, None, || {
            let hermes = launched("hermes");
            let data = fidget_core::paths::data_dir();
            let data_row = data.to_string_lossy().into_owned();
            let same_data = Target::from_settings(Some("hermes"), &data_row).unwrap();
            assert_eq!(
                reattach(Some(&hermes), Some(same_data)),
                Reattach::Stand,
                "empty and an explicit data_dir resolve equal"
            );

            let home = fidget_core::paths::home_dir().expect("the test user has a home");
            let home_row = home.to_string_lossy().into_owned();
            let named_home = Target::from_settings(Some("hermes"), &home_row).unwrap();
            assert!(
                matches!(reattach(Some(&hermes), Some(named_home)), Reattach::Open(_)),
                "explicit home is a different project from empty"
            );

            let other_dir = std::env::temp_dir();
            let other = Target {
                launch: hermes.launch.clone(),
                cwd: AttachCwd::resolve(&other_dir.to_string_lossy()),
            };
            assert!(
                matches!(
                    reattach(Some(&hermes), Some(other.clone())),
                    Reattach::Open(_)
                ),
                "same Launch plus a different cwd must rebuild"
            );
            assert_eq!(reattach(Some(&other), Some(other.clone())), Reattach::Stand);
        });
    }

    #[test]
    fn pi_project_sync_uses_the_resolved_directory_and_leaves_other_harnesses_alone() {
        let (calls, _rx) = mpsc::channel();
        assert!(crate::mcp_http::serve(calls).is_some());
        crate::model::tests::with_env(None, None, None, || {
            let dir = std::env::temp_dir().join(format!("fidget-pi-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(".mcp.json");
            let original = r#"{"mcpServers":{"other":{"command":"echo"}}}"#;
            std::fs::write(&path, original).unwrap();
            std::env::set_var(CWD, &dir);

            sync_pi_project_mcp(Some("hermes"), "ignored-relative-row").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

            sync_pi_project_mcp(Some("pi"), "ignored-relative-row").unwrap();
            let config: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(
                config,
                json!({"mcpServers": {
                    "other": {"command": "echo"},
                    "fidget": {
                        "url": "${FIDGET_MCP_URL}",
                        "auth": "bearer",
                        "bearerTokenEnv": "FIDGET_MCP_TOKEN",
                        "lifecycle": "eager"
                    }
                }})
            );
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    #[test]
    fn attach_cwd_resolve_empty_is_data_dir_absolute_kept_relative_refused() {
        crate::model::tests::with_env(None, None, None, || {
            let data = fidget_core::paths::data_dir();
            assert_eq!(AttachCwd::resolve("").unwrap().as_path(), data.as_path());
            assert_eq!(AttachCwd::resolve("   ").unwrap().as_path(), data.as_path());
            // `/tmp/...` is relative on Windows (`Path::is_absolute` wants a drive).
            let kept = std::env::temp_dir().join("kept");
            assert_eq!(
                AttachCwd::resolve(&kept.to_string_lossy())
                    .unwrap()
                    .as_path(),
                kept.as_path()
            );
            assert_eq!(
                AttachCwd::resolve("relative/project"),
                Err(CwdError::Relative(PathBuf::from("relative/project")))
            );

            let from_env = std::env::temp_dir().join("from-env");
            let from_file = std::env::temp_dir().join("from-file");
            std::env::set_var(CWD, from_env.as_os_str());
            let target =
                Target::from_settings(Some("hermes"), &from_file.to_string_lossy()).unwrap();
            assert_eq!(
                target.cwd.unwrap().as_path(),
                from_env.as_path(),
                "env outranks the file row"
            );
            std::env::remove_var(CWD);
        });
    }

    /// Why the test above builds its kept path from `temp_dir`: a rooted path
    /// with no drive, like `/tmp/kept`, is relative on Windows, so it is refused.
    #[cfg(windows)]
    #[test]
    fn attach_cwd_refuses_a_rooted_path_without_a_drive_on_windows() {
        let rooted_without_drive = "/tmp/kept";
        assert!(!Path::new(rooted_without_drive).is_absolute());
        assert_eq!(
            AttachCwd::resolve(rooted_without_drive),
            Err(CwdError::Relative(PathBuf::from(rooted_without_drive)))
        );
    }

    /// The Working directory row shows this path instead of naming the data
    /// folder in words. A placeholder that stopped resolving would put a path
    /// on screen that the attach does not use.
    #[test]
    fn working_directory_placeholder_is_the_path_a_blank_row_runs_in() {
        crate::model::tests::with_env(None, None, None, || {
            assert_eq!(
                attach_cwd_placeholder(),
                fidget_core::paths::data_dir().display().to_string()
            );

            let from_env = std::env::temp_dir().join("from-env");
            std::env::set_var(CWD, from_env.as_os_str());
            let owned = attach_cwd_placeholder();
            std::env::remove_var(CWD);
            assert_eq!(
                owned,
                from_env.display().to_string(),
                "a row the environment owns shows where it actually runs"
            );
        });
    }

    #[test]
    fn session_new_cwd_is_the_attach_dir_and_durable_files_live_in_the_store() {
        let (fx, session) = Fixture::split("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            fx.count(&format!("cwd={}", fx.cwd.display())),
            1,
            "session/new cwd was not the attach dir"
        );
        assert_eq!(
            fx.count(&format!("cwd={}", fx.dir.display())),
            0,
            "session/new cwd was the store"
        );
        assert!(fx.dir.join(SESSION_FILE).is_file());
        assert!(fx.dir.join(action_log::FILE).is_file());
        assert!(!fx.cwd.join(SESSION_FILE).exists());
        assert!(!fx.cwd.join(action_log::FILE).exists());
        assert!(
            std::fs::read_dir(&fx.cwd).unwrap().next().is_none(),
            "Fidget writes nothing into the user's directory"
        );
        session.shutdown();
    }

    #[test]
    fn session_load_cwd_is_the_attach_dir_not_the_store() {
        let (fx, session) = Fixture::split("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 1);
        assert_eq!(
            fx.count(&format!("cwd={}", fx.cwd.display())),
            1,
            "session/load cwd was not the attach dir"
        );
        assert_eq!(
            fx.count(&format!("cwd={}", fx.dir.display())),
            0,
            "session/load cwd was the store"
        );
        session.shutdown();
    }

    #[test]
    fn a_relative_cwd_fails_spawn_and_does_not_create_the_path() {
        let relative = PathBuf::from(format!("fidget-rel-cwd-{}", uuid::Uuid::new_v4()));
        let data = std::env::temp_dir().join(format!("fidget-rel-data-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data).unwrap();
        let launch = Launch {
            name: "nope".into(),
            argv: vec!["/nonexistent/fidget-no-such-harness".into()],
        };
        let session = Session::new(
            launch,
            Err(CwdError::Relative(relative.clone())),
            SessionDataDir::at(data.clone()),
            silent(),
        );
        let err = session.complete(&asking("hi"), &|_| {}).unwrap_err();
        assert!(
            err.contains(&relative.display().to_string()),
            "spawn named the relative path, got {err}"
        );
        assert!(!relative.exists(), "spawn must not create a relative cwd");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_missing_cwd_fails_spawn_and_does_not_create_the_path() {
        let missing =
            std::env::temp_dir().join(format!("fidget-missing-cwd-{}", uuid::Uuid::new_v4()));
        assert!(!missing.exists());
        let data =
            std::env::temp_dir().join(format!("fidget-missing-data-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data).unwrap();
        let launch = Launch {
            name: "nope".into(),
            argv: vec!["/nonexistent/fidget-no-such-harness".into()],
        };
        let session = Session::new(
            launch,
            AttachCwd::resolve(&missing.to_string_lossy()),
            SessionDataDir::at(data.clone()),
            silent(),
        );
        let err = session.complete(&asking("hi"), &|_| {}).unwrap_err();
        assert!(
            err.contains(&missing.display().to_string()),
            "spawn named the missing path, got {err}"
        );
        assert!(!missing.exists(), "spawn must not create a missing cwd");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn spawn_creates_the_data_dir_we_own_before_checking_cwd() {
        let dir = std::env::temp_dir().join(format!("fidget-default-cwd-{}", uuid::Uuid::new_v4()));
        assert!(!dir.exists());
        let launch = Launch {
            name: "nope".into(),
            argv: vec!["/nonexistent/fidget-no-such-harness".into()],
        };
        let session = Session::new(
            launch,
            Ok(AttachCwd(dir.clone())),
            SessionDataDir::at(dir.clone()),
            silent(),
        );
        let _ = session.complete(&asking("hi"), &|_| {});
        assert!(
            dir.is_dir(),
            "empty default is a folder we own; spawn must create it"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn probe_layout_isolates_the_store_and_keeps_production_cwd() {
        crate::model::tests::with_env(None, None, None, || {
            let target = Target::from_settings(Some("hermes"), "").unwrap();
            let session =
                Session::new(target.launch, target.cwd, SessionDataDir::probe(), silent());
            assert!(
                session.data.as_path().ends_with("probe"),
                "got {}",
                session.data.as_path().display()
            );
            let data = fidget_core::paths::data_dir();
            assert_eq!(
                session.cwd.as_ref().unwrap().as_path(),
                data.as_path(),
                "probe cwd must be production resolve, not the probe folder"
            );
            assert_ne!(session.data.as_path(), data.as_path());
        });
    }

    /// Provider login stays inherited; only scoped MCP transport or approval
    /// configuration is added to child environments.
    #[test]
    fn child_command_passes_only_scoped_env_and_no_bare() {
        for name in [
            "claude",
            "codex",
            "copilot",
            "cursor-agent",
            "goose",
            "grok",
            "hermes",
            "opencode",
            "pi",
            "antigravity",
        ] {
            let launch = launch(Some(name)).unwrap();
            let endpoint_was_served = crate::mcp_http::endpoint().is_some();
            let inline_config = std::env::var("OPENCODE_CONFIG_CONTENT").ok();
            let codex_config = launch.codex_mcp_config();
            let command = launch.command(&tmp_attach(), true, None, true);
            let mut env: Vec<_> = command
                .get_envs()
                .map(|(key, _)| key.to_string_lossy().into_owned())
                .collect();
            env.sort();
            // The memory switches are pinned in memory_toggle_sets_each_harness_switch.
            env.retain(|key| {
                !matches!(
                    key.as_str(),
                    "CLAUDE_CODE_DISABLE_AUTO_MEMORY" | "GROK_MEMORY"
                )
            });
            if name == "pi" {
                let expected = vec![
                    fidget_mcp_server::TOKEN_VAR.to_string(),
                    fidget_mcp_server::URL_VAR.to_string(),
                ];
                if endpoint_was_served {
                    assert_eq!(env, expected);
                } else {
                    assert!(env.is_empty() || env == expected);
                }
            } else if name == "codex" {
                let sent = command
                    .get_envs()
                    .find(|(key, _)| *key == "CODEX_CONFIG")
                    .and_then(|(_, value)| value)
                    .and_then(|value| value.to_str())
                    .map(|value| serde_json::from_str::<Value>(value).unwrap());
                // Another test may serve the endpoint between the two reads,
                // so the command's own token says which shape it took.
                if env.iter().any(|key| key == fidget_mcp_server::TOKEN_VAR) {
                    assert_eq!(env, ["CODEX_CONFIG", fidget_mcp_server::TOKEN_VAR]);
                    let (config, _) = codex_config.or_else(|| launch.codex_mcp_config()).unwrap();
                    let config: Value = serde_json::from_str(&config).unwrap();
                    assert_eq!(sent.unwrap()["mcp_servers"], config["mcp_servers"]);
                } else {
                    assert_eq!(env, ["CODEX_CONFIG"]);
                    assert!(sent.unwrap().get("mcp_servers").is_none());
                }
            } else if name == "opencode" {
                let expected = endpoint_was_served
                    .then(|| opencode_fidget_permissions(inline_config.as_deref()))
                    .flatten();
                let expected_env: Vec<String> = if expected.is_some() {
                    vec!["OPENCODE_CONFIG_CONTENT".into()]
                } else {
                    Vec::new()
                };
                assert_eq!(env, expected_env);
                if let Some(expected) = expected {
                    assert_eq!(
                        command
                            .get_envs()
                            .next()
                            .and_then(|(_, value)| value)
                            .and_then(|value| value.to_str()),
                        Some(expected.as_str())
                    );
                }
            } else {
                assert!(env.is_empty(), "{name} sets {env:?}");
            }
            assert_eq!(command.get_current_dir(), Some(Path::new("/tmp")));
            assert!(
                !launch.argv.iter().any(|arg| arg == "--bare"),
                "{name} passes --bare"
            );
            assert!(!launch
                .argv
                .iter()
                .any(|arg| arg.contains("CLAUDE_CONFIG_DIR") || arg.contains("ANTHROPIC_API_KEY")));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_hold_ends_when_the_leaf_opens_the_fifo_or_at_the_bound() {
        let fifo = std::env::temp_dir().join(format!("fidget-hold-{}", uuid::Uuid::new_v4()));
        assert!(Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());

        let started = Instant::now();
        assert!(!hold(&fifo, Duration::from_millis(300)));
        assert!(started.elapsed() >= Duration::from_millis(300));

        let leaf = fifo.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            // What `exec 3<> fifo` does: it never blocks, with or without a reader.
            let open = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(leaf);
            thread::sleep(Duration::from_secs(5));
            drop(open);
        });
        let started = Instant::now();
        assert!(hold(&fifo, Duration::from_secs(3)));
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(200), "{took:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
        let _ = std::fs::remove_file(&fifo);
    }

    /// Production change that would fail this. The child stays in the app's
    /// process group, so Ctrl+C SIGINTs Claude's adapter and it dumps
    /// `Query closed before response received` on the way down.
    #[cfg(unix)]
    #[test]
    fn the_harness_child_is_not_in_the_app_process_group() {
        let launch = Launch {
            name: "sleep".into(),
            argv: vec!["/bin/sleep".into(), "8".into()],
        };
        let mut command =
            launch.command(&tmp_attach(), false, Some(InterruptOwned::for_test()), true);
        command.stdout(std::process::Stdio::null());
        command.stderr(std::process::Stdio::null());
        let mut child = command.spawn().expect("sleep");
        let child_pgid = pgid_of(child.id()).expect("child pgid");
        let app_pgid = pgid_of(std::process::id()).expect("app pgid");
        let _ = child.kill();
        let _ = child.wait();
        assert_ne!(
            child_pgid, app_pgid,
            "Ctrl+C in the terminal would SIGINT the Harness"
        );
    }

    /// Nothing in this binary catches Ctrl+C, so the production path has to
    /// leave the child where a terminal Ctrl+C still reaches it.
    #[cfg(unix)]
    #[test]
    fn an_unowned_interrupt_leaves_the_child_in_the_app_group() {
        let launch = Launch {
            name: "sleep".into(),
            argv: vec!["/bin/sleep".into(), "8".into()],
        };
        let mut command = launch.command(&tmp_attach(), false, None, true);
        command.stdout(std::process::Stdio::null());
        command.stderr(std::process::Stdio::null());
        let mut child = command.spawn().expect("sleep");
        let child_pgid = pgid_of(child.id()).expect("child pgid");
        let app_pgid = pgid_of(std::process::id()).expect("app pgid");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            child_pgid, app_pgid,
            "a failed ctrlc handler must not orphan a tree Ctrl+C can no longer reap"
        );
    }

    /// A refused handler reaps nothing, so a child spawned after it must stay
    /// where Ctrl+C still reaches it.
    #[cfg(unix)]
    #[test]
    fn a_failed_interrupt_install_leaves_the_child_in_the_app_group() {
        FAIL_INTERRUPT_INSTALL.store(true, Ordering::SeqCst);
        forget_interrupt();
        assert!(
            own_interrupt(|| {}).is_none(),
            "a refused handler claimed the interrupt"
        );
        let interrupt = owned_interrupt();
        assert!(
            interrupt.is_none(),
            "a refused handler left a witness Session could mint"
        );
        let launch = Launch {
            name: "sleep".into(),
            argv: vec!["/bin/sleep".into(), "8".into()],
        };
        let mut command = launch.command(&tmp_attach(), false, interrupt, true);
        command.stdout(std::process::Stdio::null());
        command.stderr(std::process::Stdio::null());
        let mut child = command.spawn().expect("sleep");
        let child_pgid = pgid_of(child.id()).expect("child pgid");
        let app_pgid = pgid_of(std::process::id()).expect("app pgid");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            child_pgid, app_pgid,
            "a failed ctrlc handler must not orphan a tree Ctrl+C can no longer reap"
        );
    }

    /// `kill_harness_tree` SIGKILLs a group without checking whose it is, so a
    /// child that never left ours takes this process with it. Asserted through
    /// the predicate. Calling it on our group would SIGKILL this test binary.
    #[cfg(unix)]
    #[test]
    fn our_own_group_is_never_killable() {
        let shared = sleep_pgid(false);
        let isolated = sleep_pgid(true);
        assert_eq!(
            Some(shared),
            pgid_of(std::process::id()),
            "the unisolated child under test has to share our group"
        );
        assert!(
            !crate::acp_wire::killable_group(shared as libc::pid_t),
            "SIGKILLing this group would take the probe, cargo test and the shell with it"
        );
        assert!(
            crate::acp_wire::killable_group(isolated as libc::pid_t),
            "an isolated child's group is the one kill_harness_tree exists to reap"
        );
    }

    /// `killpg(0)` is our group, and a negative id is not a group.
    #[cfg(unix)]
    #[test]
    fn killable_group_refuses_our_own_group() {
        let ours = unsafe { libc::getpgrp() };
        assert!(!crate::acp_wire::killable_group(ours));
        let other: libc::pid_t = if ours == 1 { 2 } else { 1 };
        assert!(crate::acp_wire::killable_group(other));
        assert!(!crate::acp_wire::killable_group(0));
        assert!(!crate::acp_wire::killable_group(-1));
    }

    /// The process group a `/bin/sleep` spawned under
    /// `apply_isolation(isolate)` landed in. The child is reaped before this
    /// returns; only its group is of interest.
    #[cfg(unix)]
    fn sleep_pgid(isolate: bool) -> i32 {
        let mut command = std::process::Command::new("/bin/sleep");
        command.arg("8");
        command.stdout(std::process::Stdio::null());
        command.stderr(std::process::Stdio::null());
        apply_isolation(&mut command, isolate);
        let mut child = command.spawn().expect("sleep");
        let pgid = pgid_of(child.id()).expect("child pgid");
        let _ = child.kill();
        let _ = child.wait();
        pgid
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_kills_the_harness_process_group() {
        let launch = Launch {
            name: "shell".into(),
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                // TERM as well as HUP: a SIGTERM kill would leave the grandchild running.
                r#"trap "" HUP TERM; sleep 30 & wait"#.into(),
            ],
        };
        let mut command =
            launch.command(&tmp_attach(), false, Some(InterruptOwned::for_test()), true);
        command.stdout(std::process::Stdio::null());
        command.stderr(std::process::Stdio::null());
        let mut child = command.spawn().expect("sh");
        let pgid = pgid_of(child.id()).expect("child pgid");
        let members = wait_for_group_members(pgid, 2);
        crate::acp_wire::kill_harness_tree(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let until = Instant::now() + Duration::from_millis(500);
        let lingering = loop {
            let still: Vec<_> = members
                .iter()
                .copied()
                .filter(|&pid| still_running(pid))
                .collect();
            if still.is_empty() || Instant::now() >= until {
                break still;
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(
            lingering.is_empty(),
            "grandchildren survived a direct kill: {lingering:?}"
        );
    }

    #[cfg(unix)]
    fn pgid_of(pid: u32) -> Option<i32> {
        let n = unsafe { libc::getpgid(pid as libc::pid_t) };
        (n >= 0).then_some(n)
    }

    #[cfg(unix)]
    fn alive(pid: u32) -> bool {
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    /// `kill(pid, 0)` is true for a zombie. SIGKILL'd grandchildren show up
    /// that way until init reaps them; they are not still running.
    #[cfg(unix)]
    fn still_running(pid: u32) -> bool {
        let output = std::process::Command::new("ps")
            .args(["-o", "state=", "-p", &pid.to_string()])
            .output()
            .ok();
        let Some(output) = output else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        matches!(
            String::from_utf8_lossy(&output.stdout)
                .chars()
                .find(|c| !c.is_whitespace()),
            Some(c) if c != 'Z'
        )
    }

    #[cfg(unix)]
    fn live_pids_in_group(pgid: i32) -> Vec<u32> {
        let output = std::process::Command::new("ps")
            .args(["-axo", "pid=,pgid="])
            .output()
            .expect("ps");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let mut cols = line.split_whitespace();
                let pid: u32 = cols.next()?.parse().ok()?;
                let group: i32 = cols.next()?.parse().ok()?;
                (group == pgid && alive(pid)).then_some(pid)
            })
            .collect()
    }

    #[cfg(unix)]
    fn wait_for_group_members(pgid: i32, n: usize) -> Vec<u32> {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let pids = live_pids_in_group(pgid);
            if pids.len() >= n {
                return pids;
            }
            if Instant::now() >= until {
                panic!("group {pgid} never grew to {n}: {pids:?}");
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn happy_path_concatenates_chunks_and_records_the_session() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let saved: SavedSession =
            serde_json::from_str(&std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap())
                .unwrap();
        assert_eq!(saved.sessions[0].session_id, "fresh-id");
        assert_eq!(saved.harness, "fake");
        assert_eq!(saved.agent.as_deref(), Some("fake-agent"));
        let inspect = session.inspect();
        assert!(inspect.mcp_http);
        assert_eq!(inspect.agent.as_deref(), Some("fake-agent"));
        assert!(std::fs::read_to_string(fx.dir.join(action_log::FILE))
            .unwrap()
            .contains("\"event\":\"turn\""));
        session.shutdown();
    }

    /// The file is a map of remembered ids, not one pointer the next character
    /// would inherit. Instance and Character together, because a retarget
    /// keeps the Instance and changes the Character Prompt.
    #[test]
    fn the_session_file_keys_the_id_by_instance_and_character() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap())
                .unwrap();
        let slots = saved["sessions"]
            .as_array()
            .expect("remembered ids are keyed, not a single session_id");
        assert_eq!(slots.len(), 1, "{saved}");
        assert_eq!(slots[0]["instance"], json!("buddy-1"));
        assert_eq!(slots[0]["character"], json!("bmo"));
        assert_eq!(slots[0]["session_id"], json!("fresh-id"));
        session.shutdown();
    }

    /// Two Character Instances never share an ACP session, even when they
    /// are the same Character, and turns that alternate between them each go
    /// back to their own. One Harness child throughout.
    #[test]
    fn two_character_instances_do_not_share_an_acp_session() {
        let (fx, session) = Fixture::new("happy");
        for instance in ["buddy-1", "buddy-2", "buddy-1", "buddy-2"] {
            assert_eq!(
                session.complete(&asking_as(instance, "bmo", "hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
        }
        session.shutdown();

        let sessions = prompt_sessions(&fx);
        assert_eq!(
            sessions,
            [
                json!("fresh-id"),
                json!("fresh-id-2"),
                json!("fresh-id"),
                json!("fresh-id-2")
            ],
            "a turn went to another Instance's session"
        );
        assert_eq!(fx.count("spawn"), 1, "a second Completer was spawned");
        let saved: SavedSession =
            serde_json::from_str(&std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap())
                .unwrap();
        assert_eq!(saved.sessions.len(), 2, "{:?}", saved.sessions);
    }

    /// One child serves every Instance, so the wire alone does not
    /// say whose turn a thought is. A thought forwarded without its Instance
    /// would draw one character's thinking in another character's Chat.
    #[test]
    fn each_thought_names_the_instance_whose_session_thought_it() {
        let (fx, session) = Fixture::new("thinking");
        assert!(session
            .complete(&asking_as("buddy-a", "rex", "hi"), &|_| {})
            .is_ok());
        assert!(session
            .complete(&asking_as("buddy-b", "rex", "hi"), &|_| {})
            .is_ok());
        session.shutdown();

        let thoughts: Vec<(String, String)> = fx
            .forwarded
            .try_iter()
            .filter_map(|forwarded| match forwarded {
                Forwarded::Thought { instance, line } => Some((instance, line)),
                _ => None,
            })
            .collect();
        let pair = |instance: &str, line: &str| (instance.to_string(), line.to_string());
        assert_eq!(
            thoughts,
            [
                pair("buddy-a", "thinking in fresh-id"),
                pair("buddy-a", ""),
                pair("buddy-b", "thinking in fresh-id-2"),
                pair("buddy-b", ""),
            ]
        );
    }

    /// The Harness Director's Dialogue reaches the bubble a chunk at a time,
    /// before the turn ends, and the Behavior name never does.
    #[test]
    fn a_harness_answer_is_spoken_as_its_chunks_land() {
        let (_fx, session) = Fixture::new("speaking");
        let director = ModelDirector::new(session, ["wave"], "buddy-1", "bmo", false);
        let heard = std::cell::RefCell::new(Vec::new());

        let woken = director.wake_request(asking("hi"), &|line| heard.borrow_mut().push(line));

        assert_eq!(heard.into_inner(), ["Good ", "Good morning"]);
        assert_eq!(
            woken.wake,
            Wake::Proposed(BehaviorProposal {
                behavior: "wave".to_string(),
                dialogue: Some("Good morning".to_string()),
                direction: None,
                source: fidget_core::engine::AnimationSource::AiRequested,
            })
        );
    }

    /// The Shell hands Directors an `AnyCompleter`, so the tools invitation
    /// has to survive that wrapper, not just the bare Session.
    #[test]
    fn a_harness_wake_is_invited_to_use_its_tools() {
        let (_fx, session) = Fixture::new("speaking");
        let completer = crate::completer::AnyCompleter::Harness(Arc::new(session));
        let director = ModelDirector::new(completer, ["wave"], "buddy-1", "bmo", false);

        let request = director.request(&crate::completer::tests::wake_context(), None);

        assert!(
            request.layers.contains("use the tools you have"),
            "the Harness opening invites tool use: {}",
            request.layers
        );
    }

    #[test]
    fn a_replacement_harness_session_hears_the_full_character_prompt() {
        crate::model::tests::with_env(None, None, None, || {
            for (replacement, blank) in [
                ("blanked-input", false),
                ("failed-load", false),
                ("dropped", false),
                ("blanked-input", true),
                ("failed-load", true),
                ("loaded", false),
                ("respawn", false),
                ("refused-fresh", false),
                ("cancelled-fresh", false),
            ] {
                let script = match replacement {
                    "respawn" => "die-third-turn",
                    "refused-fresh" => "refuse-third-turn",
                    "cancelled-fresh" => "cancel-third-turn",
                    _ => "load-dead-after-turn",
                };
                let (fx, session) = Fixture::new(script);
                let session = Arc::new(session.with_backoff(Duration::ZERO));
                let director = ModelDirector::new(
                    crate::completer::AnyCompleter::Harness(Arc::clone(&session)),
                    ["wave", "nap"],
                    "buddy-1",
                    "bmo",
                    blank,
                );
                let context = Context {
                    personality: "A penguin with a terminal card.".into(),
                    instance_prompt: "Call me Pip.".into(),
                    happened: Happened::Chat("Keep my latest question.".into()),
                    ..Context::quiet()
                };
                let settings_path = crate::settings::settings_path(session.data.as_path());
                crate::settings::Settings {
                    director_model: "some-model".into(),
                    ..crate::settings::Settings::default()
                }
                .save(&settings_path)
                .unwrap();
                director.wake(&context);
                director.wake(&context);
                match replacement {
                    "blanked-input" => {
                        crate::settings::Settings::default()
                            .save(&settings_path)
                            .unwrap();
                        session.inputs_applied();
                    }
                    "failed-load" | "loaded" => {
                        session.drop_conversation("buddy-1");
                        let id = if replacement == "failed-load" {
                            "saved-ok"
                        } else {
                            "saved-live"
                        };
                        std::fs::write(fx.dir.join(SESSION_FILE), serde_json::to_string(&json!({
                            "harness": "fake", "sessions": [{"instance": "buddy-1", "character": "bmo", "session_id": id, "blank": blank}]
                        })).unwrap()).unwrap();
                    }
                    "respawn" => {
                        assert_eq!(director.wake(&context), Wake::Failed);
                    }
                    _ => session.drop_conversation("buddy-1"),
                }
                let mut request = director.request(&context, None);
                request.prompt.push_str("\nextra chat context");
                let woken = director.wake_request(request.clone(), &|_| {});
                if matches!(replacement, "refused-fresh" | "cancelled-fresh") {
                    assert_eq!(woken.wake, Wake::Failed);
                    director.wake_request(request, &|_| {});
                }
                director.wake(&context);
                session.shutdown();
                let recorded = std::fs::read_to_string(&fx.count).unwrap();
                let prompts: Vec<String> = recorded
                    .lines()
                    .filter_map(|line| {
                        let params: Value =
                            serde_json::from_str(line.strip_prefix("prompt-json=")?).unwrap();
                        Some(
                            params
                                .pointer("/prompt/0/text")
                                .unwrap()
                                .as_str()
                                .unwrap()
                                .to_string(),
                        )
                    })
                    .collect();
                assert!(
                    !prompts[1].contains("A penguin"),
                    "established turns stay short"
                );
                let restored = &prompts[prompts.len() - 2];
                for layer in ["Keep my latest question.", "extra chat context"] {
                    assert!(
                        restored.contains(layer),
                        "{replacement} lost {layer}: {restored}"
                    );
                }
                for layer in [
                    "A penguin with a terminal card.",
                    "wave, nap",
                    "Reply with behavior:",
                ] {
                    assert_eq!(
                        restored.contains(layer),
                        !blank && replacement != "loaded",
                        "{replacement}, blank={blank}, {layer}: {restored}"
                    );
                }
                assert_eq!(
                    restored.contains("Call me Pip."),
                    replacement != "loaded",
                    "{restored}"
                );
                assert_eq!(restored.matches("Your instance_id is buddy-1.").count(), 1);
                assert!(
                    !prompts.last().unwrap().contains("A penguin"),
                    "the next turn stays short"
                );
            }
        });
    }

    /// An Instance Prompt change cannot retrofit the opening turn,
    /// so the next wake must be `session/new`, not a turn on the old id.
    #[test]
    fn dropping_a_conversation_opens_a_new_acp_session() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.drop_conversation("buddy-1");
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert_ne!(
            prompts[0]["session_id"], prompts[1]["session_id"],
            "the new Character Prompt continued the old ACP session: {prompts:?}"
        );
        assert_eq!(fx.count("new"), 2, "session/new was not asked again");
        let saved: SavedSession =
            serde_json::from_str(&std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap())
                .unwrap();
        assert_eq!(saved.sessions.len(), 1, "{:?}", saved.sessions);
        assert_eq!(saved.sessions[0].session_id, "fresh-id-2");
    }

    /// The Instance Prompt is in every lane, so dropping the Instance must
    /// forget Blank AI as well as the shaped conversation.
    #[test]
    fn dropping_an_instance_forgets_every_lane() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let blank = WakeRequest {
            blank: true,
            ..asking("hi")
        };
        assert_eq!(session.complete(&blank, &|_| {}), Ok(Reply::whole("Hello")));
        session.drop_conversation("buddy-1");
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(session.complete(&blank, &|_| {}), Ok(Reply::whole("Hello")));
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 4, "{prompts:?}");
        assert_ne!(
            prompts[0]["session_id"], prompts[2]["session_id"],
            "the shaped lane continued: {prompts:?}"
        );
        assert_ne!(
            prompts[1]["session_id"], prompts[3]["session_id"],
            "the blank lane continued: {prompts:?}"
        );
        assert_eq!(fx.count("new"), 4);
    }

    /// A restart must not `session/load` the id that save just tore down.
    #[test]
    fn dropping_a_conversation_forgets_the_saved_id() {
        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"},{"instance":"buddy-2","character":"bmo","session_id":"id-b"}]}"#,
        )
        .unwrap();
        session.drop_conversation("buddy-1");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 0, "the dropped id was loaded back");
        assert_eq!(fx.count("new"), 1);
        assert_eq!(
            session.complete(&asking_as("buddy-2", "bmo", "again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 1, "the other Instance was dropped too");
        session.shutdown();
    }

    /// A saved slot is not a session this Harness can resume. It never
    /// advertised `loadSession`, so the open is `session/new`.
    #[test]
    fn a_harness_without_load_session_opens_new_despite_a_saved_slot() {
        let (fx, session) = Fixture::new("happy");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let loads = fx.count("load");
        let news = fx.count("new");
        assert_eq!(
            loads, 0,
            "session/load count {loads}, session/new count {news}"
        );
        assert!(
            news >= 1,
            "session/load count {loads}, session/new count {news}"
        );
    }

    /// Bytes that do not parse are not a session to resume. The open is
    /// `session/new`, and the save that follows names the id that open minted.
    #[test]
    fn a_corrupt_session_file_opens_new_and_the_save_names_that_id() {
        let (fx, session) = Fixture::new("load");
        std::fs::write(fx.dir.join(SESSION_FILE), b"not json").unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let loads = fx.count("load");
        let news = fx.count("new");
        assert_eq!(
            loads, 0,
            "session/load count {loads}, session/new count {news}"
        );
        assert!(
            news >= 1,
            "session/load count {loads}, session/new count {news}"
        );
        let prompts = fx.events("prompt");
        let opened = prompts[0]["session_id"]
            .as_str()
            .expect("the prompt names the session that opened");
        let saved: SavedSession = serde_json::from_str(
            &std::fs::read_to_string(fx.dir.join(SESSION_FILE)).expect("the save wrote a file"),
        )
        .expect("the save replaced the corrupt file with JSON");
        assert_eq!(
            saved.sessions.len(),
            1,
            "the save should name only the opened session: {:?}",
            saved.sessions
        );
        assert_eq!(saved.sessions[0].session_id, opened);
    }

    /// Start a new session drops every live Instance, so every lane has to
    /// open with `session/new`. A restart between the two would load a
    /// torn-down id back, which is the box this is for.
    #[test]
    fn a_new_session_for_every_instance_loads_no_old_id() {
        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"old-a"},{"instance":"buddy-2","character":"bmo","session_id":"old-b"}]}"#,
        )
        .unwrap();
        for instance in ["buddy-1", "buddy-2"] {
            session.drop_conversation(instance);
        }
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-2", "bmo", "hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        assert_eq!(fx.count("load"), 0, "a dropped id was loaded back");
        assert_eq!(fx.count("new"), 2, "each Instance opens its own session");
        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        for prompt in &prompts {
            assert_ne!(prompt["session_id"], json!("old-a"), "{prompts:?}");
            assert_ne!(prompt["session_id"], json!("old-b"), "{prompts:?}");
        }
        let saved: SavedSession =
            serde_json::from_str(&std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap())
                .unwrap();
        assert!(
            saved
                .sessions
                .iter()
                .all(|slot| slot.session_id != "old-a" && slot.session_id != "old-b"),
            "{:?}",
            saved.sessions
        );
    }

    /// Dropping one Instance's conversation must not mint a new session for
    /// another Instance that still holds its opening turn.
    #[test]
    fn dropping_one_instance_leaves_the_other_conversation() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "a"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-2", "bmo", "b"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.drop_conversation("buddy-1");
        assert_eq!(
            session.complete(&asking_as("buddy-2", "bmo", "c"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 3, "{prompts:?}");
        assert_eq!(
            prompts[1]["session_id"], prompts[2]["session_id"],
            "Instance B was reopened when Instance A saved: {prompts:?}"
        );
    }

    /// Blank-AI mode is a different conversation. One session serving both
    /// would answer a blank prompt out of a Character it was told to forget,
    /// and the mode would measure a prompt it claims not to have sent.
    #[test]
    fn a_blank_wake_does_not_continue_the_shaped_session() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let blank = WakeRequest {
            blank: true,
            ..asking_as("buddy-1", "bmo", "hi")
        };
        assert_eq!(session.complete(&blank, &|_| {}), Ok(Reply::whole("Hello")));
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert_ne!(
            prompts[0]["session_id"], prompts[1]["session_id"],
            "the blank wake continued the Character's session: {prompts:?}"
        );
        // Remembered apart too, so a restart resumes each mode where it was
        // rather than loading one into the other.
        let saved: SavedSession =
            serde_json::from_str(&std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap())
                .unwrap();
        assert_eq!(saved.sessions.len(), 2, "{:?}", saved.sessions);
        assert!(
            saved.sessions.iter().any(|slot| slot.blank),
            "the blank session is marked as one: {:?}",
            saved.sessions
        );
    }

    /// Switching away and back resumes the first Instance's session. The
    /// second Instance's id is still remembered.
    #[test]
    fn switching_back_resumes_the_first_instance_session() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "a"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-2", "bmo", "b"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "c"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 3, "{prompts:?}");
        assert_eq!(prompts[0]["session_id"], prompts[2]["session_id"]);
        assert_ne!(prompts[0]["session_id"], prompts[1]["session_id"]);
        assert_eq!(
            fx.count("new"),
            2,
            "A was minted again: {}",
            fx.count("new")
        );
        assert_eq!(fx.count("spawn"), 1);
    }

    /// A Character switch is a different identity. Switching back loads the
    /// previous Character's session rather than leaving the new Character
    /// holding the old transcript.
    #[test]
    fn a_character_switch_does_not_keep_the_previous_transcript() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "a"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-1", "timber-wolf", "b"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "c"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 3, "{prompts:?}");
        assert_ne!(
            prompts[0]["session_id"], prompts[1]["session_id"],
            "Timber Wolf continued BMO's session"
        );
        assert_eq!(prompts[0]["session_id"], prompts[2]["session_id"]);
        assert_eq!(fx.count("new"), 2);
    }

    #[test]
    fn a_restart_loads_each_instance_session_from_the_file() {
        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"id-a"},{"instance":"buddy-2","character":"bmo","session_id":"id-b"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking_as("buddy-1", "bmo", "again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            session.complete(&asking_as("buddy-2", "bmo", "again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();
        let prompts = fx.events("prompt");
        assert_eq!(prompts[0]["session_id"], json!("id-a"));
        assert_eq!(prompts[1]["session_id"], json!("id-b"));
        assert_eq!(fx.count("load"), 2);
        assert_eq!(fx.count("new"), 0, "restart minted instead of loading");
    }

    /// The old single pointer cannot be attributed, so it is not applied
    /// to every character.
    #[test]
    fn an_unattributed_legacy_id_is_not_applied_to_an_instance() {
        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"session_id":"saved-ok","harness":"fake"}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 0, "the leftover id was applied");
        assert_eq!(fx.count("new"), 1);
        session.shutdown();
    }

    /// Ctrl+C shuts the Harness down, then `RunEvent::Exit` does it again.
    /// The second call must not wait out another reap.
    #[test]
    fn a_second_shutdown_does_not_reap_again() {
        let (_fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();
        let again = Instant::now();
        session.shutdown();
        assert!(
            again.elapsed() < Duration::from_millis(500),
            "the second shutdown waited {:?} — that is another reap",
            again.elapsed()
        );
    }

    #[test]
    fn shutdown_before_a_child_exists_is_repeatable() {
        let (_fx, session) = Fixture::new("happy");
        session.shutdown();
        session.shutdown();
    }

    /// Off may race `spawn_preflight`. A spawn that lands after `shutdown`
    /// must not store a live child the HTTP Completer then cannot see.
    #[test]
    fn shutdown_refuses_a_later_turn() {
        let (_fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Err("harness detached".to_string())
        );
    }

    /// `session_id` names the conversation, not the wake. Which Instance woke,
    /// and whether the user asked for it, come through the `WakeRequest`.
    #[test]
    fn the_prompt_event_names_the_instance_and_the_wake_kind() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let proactive = WakeRequest {
            reactive: false,
            ..asking("nobody asked")
        };
        assert_eq!(
            session.complete(&proactive, &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let prompts = fx.events("prompt");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert_eq!(prompts[0]["instance"], json!("buddy-1"));
        assert_eq!(prompts[0]["wake"], json!("reactive"));
        assert_eq!(prompts[0]["chars"], json!(2));
        assert_eq!(prompts[1]["wake"], json!("proactive"));
        assert_eq!(prompts[1]["session_id"], json!("fresh-id"));
    }

    /// The log otherwise says a prompt went out and never what came of it.
    /// Taking what the Harness proposed would need the trace flag.
    #[test]
    fn the_parsed_event_says_what_the_reply_became() {
        let spoke = |line: &str| {
            Wake::Proposed(BehaviorProposal {
                behavior: String::new(),
                dialogue: Some(line.to_string()),
                direction: None,
                source: fidget_core::engine::AnimationSource::AiRequested,
            })
        };

        let named = parsed_fields(
            "buddy-1",
            &Wake::Proposed(BehaviorProposal {
                behavior: "prowl".to_string(),
                dialogue: Some("mine now".to_string()),
                direction: None,
                source: fidget_core::engine::AnimationSource::AiRequested,
            }),
            true,
            None,
            None,
            None,
        );
        assert_eq!(named["instance"], json!("buddy-1"));
        assert_eq!(named["wake"], json!("reactive"));
        assert_eq!(named["result"], json!("proposal"));
        assert_eq!(named["behavior"], json!("prowl"));

        // An empty name is the Engine's "talk and speak". The model chose to
        // talk rather than name a Behavior.
        let talked = parsed_fields("buddy-1", &spoke("hello?"), false, None, None, None);
        assert_eq!(talked["wake"], json!("proactive"));
        assert_eq!(talked["result"], json!("dialogue"));
        assert_eq!(talked["behavior"], json!(null));

        // The same shape as dialogue on the wire, and a different thing. The
        // name it named is what makes it readable as a miss.
        let missed = parsed_fields(
            "buddy-1",
            &spoke("prowll"),
            true,
            Some("prowll"),
            None,
            None,
        );
        assert_eq!(missed["result"], json!("near_miss"));
        assert_eq!(missed["behavior"], json!("prowll"));

        let failed = parsed_fields("buddy-1", &Wake::Failed, true, None, None, None);
        assert_eq!(failed["result"], json!("failed"));
        assert_eq!(failed["behavior"], json!(null));
        assert_eq!(failed["withdrawn_for"], json!(null));

        // The Harness answered, and what it answered was an error. That is
        // not the same outcome as a reply nothing could be parsed out of.
        let errored = parsed_fields(
            "buddy-1",
            &Wake::Failed,
            true,
            None,
            Some("harness: API Error: 400 does not support this model"),
            None,
        );
        assert_eq!(errored["result"], json!("error"));
        assert_eq!(
            errored["error"],
            json!("harness: API Error: 400 does not support this model")
        );

        // Our own cancel reaches this as an error, and the withdrawal is what
        // the line has to say.
        let withdrawn = parsed_fields(
            "buddy-1",
            &Wake::Failed,
            true,
            None,
            Some("harness stopped: cancelled"),
            Some("buddy-2"),
        );
        assert_eq!(withdrawn["result"], json!("withdrawn"));
        assert_eq!(withdrawn["withdrawn_for"], json!("buddy-2"));
        assert_eq!(withdrawn["error"], json!(null));
    }

    #[test]
    fn a_refusal_is_an_err() {
        let (fx, session) = Fixture::new("refusal");
        let reply = session.complete(&asking("hi"), &|_| {});
        assert!(
            reply.as_ref().is_err_and(|why| why.contains("refusal")),
            "{reply:?}"
        );
        // Only a loaded id is reopened. This session came from `session/new`,
        // so the refusal is the Harness's answer to the prompt.
        assert_eq!(fx.count("new"), 1);
        assert_eq!(fx.count("prompt"), 1);
        // The words the turn came back with outlive it, because every reader
        // downstream otherwise has only "no proposal" to say about a Harness
        // that is answering.
        assert!(
            session
                .inspect()
                .last_error
                .is_some_and(|why| why.contains("refusal")),
            "{:?}",
            session.inspect().last_error
        );
        session.shutdown();
    }

    fn write_completer_model(dir: &std::path::Path, model: &str) {
        let settings = crate::settings::Settings {
            director_model: model.to_string(),
            ..crate::settings::Settings::default()
        };
        settings
            .save(&crate::settings::settings_path(dir))
            .expect("settings");
    }

    /// The effort as Apply leaves it in the settings file a Harness reads.
    fn write_effort(dir: &std::path::Path, effort: &str) {
        let path = crate::settings::settings_path(dir);
        let mut settings = crate::settings::Settings::load(&path);
        settings.director_reasoning_effort = effort.to_string();
        settings.save(&path).expect("settings");
    }

    fn config_lines(fx: &Fixture) -> Vec<String> {
        std::fs::read_to_string(&fx.count)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("config="))
            .map(str::to_string)
            .collect()
    }

    /// Blank effort sends no `session/set_config_option`. low, medium, and
    /// high are the value on `thought_level`, not on `model_config`.
    #[test]
    fn blank_effort_is_omitted_and_each_level_uses_thought_level() {
        let (fx, session) = Fixture::new("completer-effort");
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
        });
        assert_eq!(fx.count("new"), 1);
        assert_eq!(fx.count("prompt"), 1);
        assert!(config_lines(&fx).is_empty(), "{:?}", config_lines(&fx));
        session.shutdown();

        for level in ["low", "medium", "high"] {
            let (fx, session) = Fixture::new("completer-effort");
            crate::model::tests::with_env(None, None, None, || {
                write_effort(&fx.dir, level);
                assert_eq!(
                    session.complete(&asking("hi"), &|_| {}),
                    Ok(Reply::whole("Hello"))
                );
                crate::dev_flags::seed(&crate::settings::Settings::default());
            });
            assert_eq!(config_lines(&fx), vec![format!("config=reasoning={level}")]);
            session.shutdown();
        }
    }

    /// No `thought_level` falls through to `model_config`, and not to `model`.
    #[test]
    fn effort_uses_model_config_when_thought_level_is_absent() {
        let (fx, session) = Fixture::new("completer-effort-mc");
        crate::model::tests::with_env(None, None, None, || {
            write_effort(&fx.dir, "medium");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
        assert_eq!(config_lines(&fx), vec!["config=knob=medium".to_string()]);
        session.shutdown();
    }

    #[test]
    fn a_loaded_session_is_asked_for_the_same_effort() {
        let (fx, session) = Fixture::new("load-completer-effort");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        crate::model::tests::with_env(None, None, None, || {
            write_effort(&fx.dir, "low");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("new"), 0);
        assert_eq!(config_lines(&fx), vec!["config=reasoning=low".to_string()]);
        session.shutdown();
    }

    #[test]
    fn a_rejected_effort_shows_on_the_turn_and_attach_is_not_stuck() {
        let (fx, session) = Fixture::new("completer-effort-reject");
        crate::model::tests::with_env(None, None, None, || {
            write_effort(&fx.dir, "high");
            let first = session.complete(&asking("hi"), &|_| {});
            assert!(
                first
                    .as_ref()
                    .is_err_and(|why| why.contains("not a level this agent takes")),
                "{first:?}"
            );
            let inspect = session.inspect();
            assert!(
                inspect
                    .turn_failure
                    .as_deref()
                    .is_some_and(|why| why.contains("not a level this agent takes")),
                "{:?}",
                inspect.turn_failure
            );
            assert_eq!(fx.count("prompt"), 0, "the rejection is not a prompt");
            assert_eq!(config_lines(&fx), vec!["config=reasoning=high".to_string()]);
            assert!(inspect.alive, "the child is still attached");
            let second = session.complete(&asking("again"), &|_| {});
            assert!(second.is_err(), "a second wake returns: {second:?}");
            assert!(session.inspect().alive);
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
        session.shutdown();
    }

    /// `some-model` is set on the model option. Blank leaves the model unset.
    #[test]
    fn a_named_model_is_sent_and_a_blank_one_is_not() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-model");
            write_completer_model(&fx.dir, "some-model");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert_eq!(fx.count("new"), 1);
            assert_eq!(config_lines(&fx), vec!["config=llm=some-model".to_string()]);
            session.shutdown();

            let (fx, session) = Fixture::new("completer-model");
            write_completer_model(&fx.dir, "   ");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert!(config_lines(&fx).is_empty(), "{:?}", config_lines(&fx));
            session.shutdown();

            let (fx, session) = Fixture::new("load-completer-model");
            std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
            write_completer_model(&fx.dir, "some-model");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert_eq!(fx.count("load"), 1);
            assert_eq!(fx.count("new"), 0);
            assert_eq!(config_lines(&fx), vec!["config=llm=some-model".to_string()]);
            session.shutdown();
        });
    }

    #[test]
    fn a_named_model_is_not_sent_when_no_model_option_is_advertised() {
        let (fx, session) = Fixture::new("completer-thought");
        write_completer_model(&fx.dir, "some-model");
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
        });
        assert_eq!(fx.count("prompt"), 1);
        assert!(config_lines(&fx).is_empty(), "{:?}", config_lines(&fx));
        session.shutdown();
    }

    /// Blank Codex Model with a foreign current id forwards a sticky Chat notice.
    #[test]
    fn a_foreign_codex_model_forwards_a_chat_notice_that_survives_the_first_turn() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, mut session) = Fixture::new("completer-foreign-model");
            session.launch.name = "codex".into();
            write_completer_model(&fx.dir, "");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            let notice =
                std::iter::from_fn(|| fx.forwarded.try_recv().ok()).find_map(|fwd| match fwd {
                    Forwarded::Notice { instance, text } => Some((instance, text)),
                    _ => None,
                });
            let (instance, text) = notice.expect("Codex foreign model must forward Notice");
            assert_eq!(instance, "buddy-1");
            assert!(text.contains("`gpt-6-sol`"), "{text}");
            assert!(text.contains("~/.codex/config.toml"), "{text}");
            // Turns overwrite last_error; the notice must not live there.
            assert_eq!(session.inspect().last_error, None);
            assert_eq!(
                session.complete(&asking("again"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert!(
                std::iter::from_fn(|| fx.forwarded.try_recv().ok())
                    .all(|fwd| !matches!(fwd, Forwarded::Notice { .. })),
                "notice is once per open, not every turn"
            );
            session.shutdown();
        });
    }

    #[test]
    fn a_foreign_model_on_another_harness_is_not_worded_as_codex() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, mut session) = Fixture::new("completer-foreign-model");
            session.launch.name = "claude".into();
            write_completer_model(&fx.dir, "");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert!(
                std::iter::from_fn(|| fx.forwarded.try_recv().ok())
                    .all(|fwd| !matches!(fwd, Forwarded::Notice { .. })),
                "non-Codex must not get the Codex ~/.codex notice"
            );
            session.shutdown();
        });
    }

    #[test]
    fn a_rejected_model_is_the_last_error_and_a_later_value_attaches() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-model");
            write_completer_model(&fx.dir, "nope");
            let reply = session.complete(&asking("hi"), &|_| {});
            assert!(
                reply
                    .as_ref()
                    .is_err_and(|why| why.contains("unknown model")),
                "{reply:?}"
            );
            assert_eq!(
                session.inspect().turn_failure.as_deref(),
                session.inspect().last_error.as_deref()
            );
            assert!(session.inspect().alive);
            assert_eq!(fx.count("prompt"), 0);
            assert_eq!(fx.count("close"), 1);

            write_completer_model(&fx.dir, "some-model");
            assert_eq!(
                session.complete(&asking("again"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert_eq!(fx.count("config=llm=some-model"), 1);
            assert_eq!(session.inspect().last_error, None);
            assert_eq!(session.inspect().turn_failure, None);
            session.shutdown();
        });
    }

    /// Apply in `SettingsSession::apply`'s order: fold and seed, save the file a
    /// Harness reads at open, then tell the attached Harness.
    fn applied(fx: &Fixture, session: &Session, completer: crate::settings::CompleterPatch) {
        let path = crate::settings::settings_path(&fx.dir);
        let mut settings = crate::settings::Settings::load(&path);
        crate::settings::apply_with_store(
            &mut settings,
            &crate::secrets::MemoryStore::new(),
            crate::settings::SettingsPatch {
                completer,
                ..crate::settings::SettingsPatch::default()
            },
        )
        .expect("apply");
        settings.save(&path).expect("settings");
        session.inputs_applied();
    }

    fn model_patch(model: &str) -> crate::settings::CompleterPatch {
        crate::settings::CompleterPatch {
            director_model: Some(model.to_string()),
            ..crate::settings::CompleterPatch::default()
        }
    }

    fn effort_patch(effort: &str) -> crate::settings::CompleterPatch {
        crate::settings::CompleterPatch {
            director_reasoning_effort: Some(effort.to_string()),
            ..crate::settings::CompleterPatch::default()
        }
    }

    fn prompt_sessions(fx: &Fixture) -> Vec<Value> {
        fx.events("prompt")
            .into_iter()
            .map(|prompt| prompt["session_id"].clone())
            .collect()
    }

    /// Three wakes on one Instance with an Apply before the second and the
    /// third. The prompts' session ids, in order.
    fn sessions_across_applies(
        fx: &Fixture,
        session: &Session,
        same: crate::settings::CompleterPatch,
        changed: crate::settings::CompleterPatch,
    ) -> Vec<Value> {
        for (apply, prompt) in [
            (None, "hi"),
            (Some(same), "same"),
            (Some(changed), "changed"),
        ] {
            if let Some(patch) = apply {
                applied(fx, session, patch);
            }
            assert_eq!(
                session.complete(&asking(prompt), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
        }
        prompt_sessions(fx)
    }

    /// The open conversation takes an applied model through
    /// `session/set_config_option` and keeps its id. The same model sets nothing.
    #[test]
    fn an_applied_model_is_set_on_the_open_conversation() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("load-completer-model");
            write_completer_model(&fx.dir, "default-model");
            let ids = sessions_across_applies(
                &fx,
                &session,
                model_patch("default-model"),
                model_patch("some-model"),
            );
            session.shutdown();

            assert_eq!(
                config_lines(&fx),
                vec![
                    "config=llm=default-model".to_string(),
                    "config=llm=some-model".to_string(),
                ]
            );
            assert_eq!(ids, vec![ids[0].clone(); 3], "the conversation changed");
            assert_eq!((fx.count("new"), fx.count("load")), (1, 0));
        });
    }

    #[test]
    fn an_applied_effort_is_set_on_the_open_conversation() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("load-completer-effort");
            applied(&fx, &session, effort_patch("low"));
            let ids =
                sessions_across_applies(&fx, &session, effort_patch("low"), effort_patch("high"));
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());

            assert_eq!(
                config_lines(&fx),
                vec![
                    "config=reasoning=low".to_string(),
                    "config=reasoning=high".to_string(),
                ]
            );
            assert_eq!(ids, vec![ids[0].clone(); 3], "the conversation changed");
            assert_eq!((fx.count("new"), fx.count("load")), (1, 0));
        });
    }

    /// `session/set_config_option` sets a value and cannot unset one, so a
    /// blanked effort opens a new conversation that never had it.
    #[test]
    fn a_blanked_effort_opens_a_new_conversation_without_it() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("load-completer-effort");
            applied(&fx, &session, effort_patch("high"));
            let ids =
                sessions_across_applies(&fx, &session, effort_patch("high"), effort_patch(""));
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());

            assert_eq!(config_lines(&fx), vec!["config=reasoning=high".to_string()]);
            assert_eq!(
                ids[0], ids[1],
                "an unchanged effort reopened the conversation"
            );
            assert_ne!(
                ids[1], ids[2],
                "the blanked effort stayed on the old conversation"
            );
            assert_eq!((fx.count("new"), fx.count("load")), (2, 0));
        });
    }

    /// Apply of a new effort cancels the turn still running on the old one, so
    /// its unanswered ask does not hold the next wake, which goes on in the
    /// same conversation at the new effort. An unchanged Apply does nothing.
    #[test]
    fn an_applied_effort_cancels_the_running_turn_and_the_next_wake_keeps_the_conversation() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("permission");
            let session = Arc::new(session);
            applied(&fx, &session, effort_patch("low"));
            let first = {
                let session = Arc::clone(&session);
                thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
            };
            let ask = fx.ask();

            applied(&fx, &session, effort_patch("low"));
            thread::sleep(Duration::from_millis(300));
            assert_eq!(
                fx.count("cancel"),
                0,
                "an unchanged Apply cancelled the turn"
            );
            assert!(!first.is_finished(), "an unchanged Apply ended the turn");

            applied(&fx, &session, effort_patch("high"));
            assert_eq!(fx.settled(), (ask.request, None));
            let displaced = first.join().unwrap().unwrap_err();
            assert!(displaced.contains("cancelled"), "{displaced}");

            let next = {
                let session = Arc::clone(&session);
                thread::spawn(move || session.complete(&proactive("tick"), &|_| {}))
            };
            let again = fx.ask();
            session.answer_permission(&again.request, "allow");
            assert_eq!(next.join().unwrap(), Ok(Reply::whole("ok:allow")));
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());

            assert_eq!(
                config_lines(&fx),
                vec![
                    "config=reasoning=low".to_string(),
                    "config=reasoning=high".to_string(),
                ]
            );
            let ids = prompt_sessions(&fx);
            assert_eq!(ids.len(), 2, "{ids:?}");
            assert_eq!(ids[0], ids[1], "the next wake left the conversation");
            assert_eq!(fx.count("new"), 1);
        });
    }

    /// Model is applied before effort, against the options the model call returns.
    #[test]
    fn model_is_applied_before_effort_on_the_refreshed_option() {
        let (fx, session) = Fixture::new("completer-both");
        write_completer_model(&fx.dir, "some-model");
        crate::model::tests::with_env(None, None, None, || {
            write_effort(&fx.dir, "high");
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
        assert_eq!(
            config_lines(&fx),
            vec![
                "config=llm=some-model".to_string(),
                "config=after-model=high".to_string(),
            ]
        );
        session.shutdown();
    }

    #[test]
    fn garbage_between_messages_is_skipped() {
        let (_fx, session) = Fixture::new("garbage");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();
    }

    #[test]
    fn initialize_payload_advertises_form_and_url_elicitation() {
        let (fx, session) = Fixture::new("hello");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let params = fx.initialize_params();
        assert_eq!(
            params["clientCapabilities"]["elicitation"],
            json!({"form": {}, "url": {}})
        );
        session.shutdown();
    }

    #[test]
    fn elicitation_round_trip_records_the_chosen_option() {
        let (fx, session) = Fixture::new("elicitation");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let form = fx.form();
        assert_eq!(form.message, "How should I approach this refactoring?");
        assert_eq!(form.field, "strategy");
        assert_eq!(form.options.len(), 3);
        session.answer_elicitation(&form.request, ElicitationAnswer::Accept("balanced".into()));
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:balanced")));
        assert!(fx.wait_for("elicit:accept", 1));
        assert!(fx.wait_for("elicit-value:balanced", 1));
        assert_eq!(fx.settled(), (form.request, Some("balanced".to_string())));
        session.shutdown();
    }

    #[test]
    fn elicitation_round_trip_records_a_decline() {
        let (fx, session) = Fixture::new("elicitation");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let form = fx.form();
        session.answer_elicitation(&form.request, ElicitationAnswer::Decline);
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:declined")));
        assert!(fx.wait_for("elicit:decline", 1));
        assert_eq!(fx.settled(), (form.request, Some("decline".to_string())));
        session.shutdown();
    }

    #[test]
    fn claude_sessions_start_with_fidget_mcp_approved() {
        let (calls, _rx) = mpsc::channel();
        assert!(crate::mcp_http::serve(calls).is_some());

        let (fx, mut session) = Fixture::new("hello");
        session.launch.name = "claude".into();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("fidget-approval"), 1);
        session.shutdown();

        let (fx, mut session) = Fixture::new("load-replay");
        session.launch.name = "claude".into();
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"claude","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("fidget-approval"), 1);
        session.shutdown();

        let (fx, session) = Fixture::new("hello");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("fidget-approval"), 0);
        session.shutdown();

        let (fx, mut session) = Fixture::new("permission");
        session.launch.name = "claude".into();
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("run shell"), &|_| {}))
        };
        let ask = fx.ask();
        assert_eq!(ask.title.as_deref(), Some("rm -rf /"));
        session.answer_permission(&ask.request, "reject");
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:reject")));
        assert_eq!(fx.count("fidget-approval"), 1);
        session.shutdown();
    }

    #[test]
    fn permission_request_reaches_the_hook_and_the_answer_completes_the_turn() {
        let (fx, session) = Fixture::new("permission");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let ask = fx.ask();
        assert_eq!(ask.title.as_deref(), Some("rm -rf /"));
        assert_eq!(ask.kind.as_deref(), Some("execute"));
        // What the tool call says about itself has to survive the trip, or
        // the surface is left asking the user to approve a kind.
        assert_eq!(ask.content, ["Delete everything?"]);
        assert_eq!(ask.input, Some(json!({"command": "rm -rf /"})));
        assert_eq!(ask.locations, ["/"]);
        assert_eq!(ask.options.len(), 2);
        session.answer_permission(&ask.request, "allow");
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:allow")));
        assert!(fx.wait_for("perm:selected", 1));
        // Every other open window has to retire the row this one answered,
        // and draw the option that actually won rather than its own click.
        assert_eq!(fx.settled(), (ask.request, Some("allow".to_string())));
        session.shutdown();
    }

    /// A Harness that works past its turn, like a cron fire. Its tool call
    /// reaches the Action Log, its thought the Thinking row, its text Chat, and
    /// its ask Chat, where it is answered.
    #[test]
    fn work_between_turns_reaches_the_user_and_its_ask_is_answered() {
        let (fx, session) = Fixture::new("between-turn");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let mut thoughts = Vec::new();
        let mut said = Vec::new();
        let ask = loop {
            match fx.forwarded.recv_timeout(Duration::from_secs(5)) {
                Ok(Forwarded::Ask { ask, .. }) => break ask,
                Ok(Forwarded::Thought { instance, line }) => thoughts.push((instance, line)),
                Ok(Forwarded::InboundWake(wake)) => said.push((wake.instance, wake.dialogue)),
                Ok(_) => {}
                Err(_) => panic!("the between-turn ask never reached Chat"),
            }
        };
        assert_eq!(ask.title.as_deref(), Some("Remind the user"));
        assert!(
            thoughts.contains(&("buddy-1".to_string(), "between turns".to_string())),
            "{thoughts:?}"
        );
        assert!(
            said.contains(&(
                "buddy-1".to_string(),
                "Your reminder: time to stretch!".to_string()
            )),
            "between-turn agent text never reached the user: {said:?}"
        );
        let titles: Vec<Value> = fx
            .events("tool_call")
            .iter()
            .map(|line| line["title"].clone())
            .collect();
        assert_eq!(titles, [json!("cron fired")]);
        session.answer_permission(&ask.request, "allow");
        assert!(
            fx.wait_for("perm:selected", 1),
            "the answer never reached the Harness"
        );
        assert_eq!(fx.settled(), (ask.request, Some("allow".to_string())));
        session.shutdown();
    }

    /// An ask held from between turns is answered while Fidget's next turn
    /// runs, so the answer has to reach the Harness from inside that turn.
    #[test]
    fn a_held_ask_is_answered_during_a_later_turn() {
        let (fx, session) = Fixture::new("between-turn-held");
        let session = Arc::new(session.with_timeout(Duration::from_secs(2)));
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let ask = fx.ask();
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("again"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 2), "the second turn never went out");
        session.answer_permission(&ask.request, "allow");
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:allow")));
        let settled = fx
            .forwarded
            .try_iter()
            .find_map(|forwarded| match forwarded {
                Forwarded::Settled { request, option } => Some((request, option)),
                _ => None,
            });
        assert_eq!(settled, Some((ask.request, Some("allow".to_string()))));
        session.shutdown();
    }

    /// A closed session's thought from between turns has ended, so its
    /// Thinking row closes with it. Dialogue accumulated between turns is
    /// emitted as an inbound wake before the close.
    #[test]
    fn closing_a_session_ends_its_thought_from_between_turns() {
        let (fx, session) = Fixture::new("between-turn");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        // The ask is the last thing the Harness sends between turns, so once
        // it is forwarded the dialogue before it has been collected. The thought
        // is not enough: the dialogue follows it on the wire.
        let mut buffered = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut asked = false;
        while !asked && std::time::Instant::now() < deadline {
            if let Ok(forwarded) = fx.forwarded.recv_timeout(Duration::from_millis(100)) {
                asked = matches!(forwarded, Forwarded::Ask { .. });
                buffered.push(forwarded);
            }
        }
        assert!(asked, "the between-turn ask never arrived before timeout");
        let wire = session.current_wire().expect("attached");
        assert_eq!(wire.close("fresh-id"), Ok(()));
        let mut dialogue_seen = false;
        let mut thought_ended = false;
        // Check buffered events first, then drain any remaining.
        for forwarded in buffered.into_iter().chain(fx.forwarded.try_iter()) {
            match forwarded {
                Forwarded::InboundWake(wake) if wake.instance == "buddy-1" => {
                    assert_eq!(wake.dialogue, "Your reminder: time to stretch!");
                    dialogue_seen = true;
                }
                Forwarded::Thought { instance, line }
                    if instance == "buddy-1" && line.is_empty() =>
                {
                    thought_ended = true;
                }
                _ => {}
            }
        }
        assert!(dialogue_seen, "between-turn dialogue was dropped on close");
        assert!(thought_ended, "the Thinking row stayed open after close");
        session.shutdown();
    }

    /// Prompting again while a between-turn ask is unanswered still emits the
    /// accumulated dialogue as an inbound wake, not drops it.
    #[test]
    fn prompting_before_between_turn_ask_flushes_dialogue() {
        let (fx, session) = Fixture::new("between-turn");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        // The ask follows the dialogue on the wire, so once it is forwarded the
        // dialogue is collected. The wake may come before it or after the next
        // prompt, so count it from both sides.
        let mut wakes = Vec::new();
        let mut asked = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !asked && std::time::Instant::now() < deadline {
            match fx.forwarded.recv_timeout(Duration::from_millis(100)) {
                Ok(Forwarded::Ask { .. }) => asked = true,
                Ok(Forwarded::InboundWake(wake)) => wakes.push(wake),
                _ => {}
            }
        }
        assert!(asked, "the between-turn ask never arrived before timeout");
        let worker = thread::spawn(move || session.complete(&asking("again"), &|_| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while wakes.is_empty() && std::time::Instant::now() < deadline {
            if let Ok(Forwarded::InboundWake(wake)) =
                fx.forwarded.recv_timeout(Duration::from_millis(100))
            {
                wakes.push(wake);
            }
        }
        let dialogue: Vec<_> = wakes
            .iter()
            .filter(|wake| wake.instance == "buddy-1")
            .map(|wake| wake.dialogue.as_str())
            .collect();
        assert_eq!(
            dialogue,
            ["Your reminder: time to stretch!"],
            "between-turn dialogue was dropped when prompting again"
        );
        drop(worker);
    }

    /// Instance B's session is open and has never had a turn. While Instance
    /// A's turn runs, B's session speaks and asks. Returns the ask once it
    /// reached Chat, every inbound wake forwarded before it, and A's turn.
    fn crosstalk() -> Crosstalk {
        let (fx, session) = Fixture::new("crosstalk");
        let session = Arc::new(session);
        let b = SessionKey {
            instance: "buddy-b".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        let (_, opened) = session.attach(Some(&b)).expect("B's session opens");
        assert_eq!(opened, "fresh-id");
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking_as("buddy-a", "bmo", "hi"), &|_| {}))
        };
        let mut wakes = Vec::new();
        let ask = loop {
            match fx.forwarded.recv_timeout(Duration::from_secs(5)) {
                Ok(Forwarded::Ask { ask, .. }) => break ask,
                Ok(Forwarded::InboundWake(wake)) => wakes.push((wake.instance, wake.dialogue)),
                Ok(_) => {}
                Err(_) => panic!("B's ask never reached Chat"),
            }
        };
        Crosstalk {
            fx,
            session,
            ask,
            wakes,
            worker,
        }
    }

    struct Crosstalk {
        fx: Fixture,
        session: Arc<Session>,
        ask: PermissionAsk,
        /// Instance and dialogue of each inbound wake before the ask.
        wakes: Vec<(String, String)>,
        worker: thread::JoinHandle<Result<Reply, String>>,
    }

    /// An ask on B's session while A is mid-turn is owed by B. A's wake is
    /// not held for it, and B's is until the user answers.
    #[test]
    fn an_ask_on_another_session_mid_turn_is_owed_by_that_sessions_instance() {
        let Crosstalk {
            fx,
            session,
            ask,
            worker,
            wakes: _,
        } = crosstalk();
        assert_eq!(ask.title.as_deref(), Some("Remind the other user"));
        assert!(session.awaiting_user("buddy-b"), "B's ask is not B's");
        assert!(
            !session.awaiting_user("buddy-a"),
            "B's ask was counted against A's turn"
        );
        // A's turn already ended with B's ask still open.
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("Hello")));
        assert!(
            session.awaiting_user("buddy-b"),
            "ending A's turn cancelled B"
        );
        session.answer_permission(&ask.request, "allow");
        assert!(
            fx.wait_for("perm:selected", 1),
            "B's later answer was cancelled"
        );
        assert!(!session.awaiting_user("buddy-b"), "the answer left B owing");
        session.shutdown();
    }

    /// B's dialogue during A's turn is not A's reply. It reaches B's Chat as
    /// work between turns.
    #[test]
    fn another_sessions_update_mid_turn_is_not_folded_into_the_turn() {
        // Bound so the Fixture's directory outlives the turn.
        let Crosstalk {
            fx: _fx,
            session,
            ask,
            wakes,
            worker,
        } = crosstalk();
        assert_eq!(
            wakes,
            [("buddy-b".to_string(), "Not yours".to_string())],
            "B's dialogue did not reach B"
        );
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("Hello")));
        session.answer_permission(&ask.request, "allow");
        session.shutdown();
    }

    /// Two Chats are open, A's and B's. While A's turn runs, B's session
    /// plans, asks and sends a form. A's Chat draws none of those rows, and
    /// B's Chat draws none of A's plan.
    #[test]
    fn a_second_chat_shows_none_of_the_first_chats_ask_form_or_plan_rows() {
        let (fx, session) = Fixture::new("crosstalk-rows");
        let b = SessionKey {
            instance: "buddy-b".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        let (_, opened) = session.attach(Some(&b)).expect("B's session opens");
        assert_eq!(opened, "fresh-id");
        assert_eq!(
            session.complete(&asking_as("buddy-a", "bmo", "hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let rows: Vec<_> = fx
            .forwarded
            .try_iter()
            .filter_map(|row| chat_rows(&row))
            .collect();
        assert_eq!(
            rows,
            [
                ("plan: B's step".to_string(), vec!["chat-buddy-b"]),
                (
                    "ask: Remind the other user".to_string(),
                    vec!["chat-buddy-b"]
                ),
                (
                    "form: Authenticate with MCP server linear".to_string(),
                    vec!["chat-buddy-b"]
                ),
                ("plan: A's step".to_string(), vec!["chat-buddy-a"]),
                ("plan: ".to_string(), vec!["chat-buddy-a"]),
            ]
        );
        session.shutdown();
    }

    /// Each ask, form and plan row, and the Chats out of A's and B's that
    /// `main.rs` draws it in.
    fn chat_rows(row: &Forwarded) -> Option<(String, Vec<&'static str>)> {
        let (row, owner) = match row {
            Forwarded::Ask { owner, ask } => (
                format!("ask: {}", ask.title.as_deref().unwrap_or("")),
                owner.clone(),
            ),
            Forwarded::Form { owner, form } => (format!("form: {}", form.message), owner.clone()),
            Forwarded::Plan { instance, steps } => (
                format!(
                    "plan: {}",
                    steps.first().map_or("", |step| step.content.as_str())
                ),
                Owner::Instance(instance.clone()),
            ),
            _ => return None,
        };
        let chats = ["chat-buddy-a", "chat-buddy-b"]
            .into_iter()
            .filter(|label| crate::draws_in(&owner, label))
            .collect();
        Some((row, chats))
    }

    /// An ask queued on the new session before `session/new` answers is owed
    /// by that session's Instance once `attach` returns.
    #[test]
    fn an_ask_during_open_is_owed_once_attach_returns() {
        let (fx, session) = Fixture::new("ask-on-open");
        let b = SessionKey {
            instance: "buddy-b".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        let (_, opened) = session.attach(Some(&b)).expect("B's session opens");
        assert_eq!(opened, "fresh-id");
        let ask = fx.ask();
        assert_eq!(ask.title.as_deref(), Some("Remind on open"));
        assert!(
            session.awaiting_user("buddy-b"),
            "ask during open was not B's once attach returned"
        );
        assert!(
            !session.awaiting_user("buddy-a"),
            "ask during open was counted against a turn nobody held"
        );
        session.answer_permission(&ask.request, "allow");
        assert!(fx.wait_for("perm:selected", 1));
        assert!(!session.awaiting_user("buddy-b"));
        session.shutdown();
    }

    /// `session/load` replays the conversation as updates before it answers,
    /// and a load that fails after replaying falls back to `session/new`.
    /// Both are history, not a Harness working between turns.
    #[test]
    fn a_loaded_sessions_replay_is_not_work_between_turns() {
        for saved in ["saved-ok", "stale"] {
            let (fx, session) = Fixture::new("load-replay");
            std::fs::write(
                fx.dir.join(SESSION_FILE),
                format!(
                    r#"{{"harness":"fake","sessions":[{{"instance":"buddy-1","character":"bmo","session_id":"{saved}"}}]}}"#
                ),
            )
            .unwrap();
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert_eq!(fx.count("load"), 1);
            assert_eq!(fx.events("tool_call"), Vec::<Value>::new(), "{saved}");
            session.shutdown();
        }
    }

    /// A loaded session's replay reaches its Instance's Chat whole and in
    /// order, once: prompts, thinking, replies, tool calls, and the plan. A
    /// respawn's replay is already held, not a wake, a live plan, or thinking.
    #[test]
    fn a_loaded_sessions_replay_is_restored_once_and_wakes_nobody() {
        let (fx, session) = Fixture::new("load-history");
        let session = session.with_backoff(Duration::ZERO);
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err("harness exited".to_string())
        );
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 2);
        let mut restored = Vec::new();
        for forwarded in fx.forwarded.try_iter() {
            match forwarded {
                Forwarded::Restored(Restored { instance, history }) => {
                    restored.push((instance, history))
                }
                Forwarded::InboundWake(wake) => {
                    panic!("replay woke {}: {}", wake.instance, wake.dialogue)
                }
                Forwarded::Plan { steps, .. } if !steps.is_empty() => {
                    panic!("replay drew a live plan: {steps:?}")
                }
                Forwarded::Thought { line, .. } if !line.is_empty() => {
                    panic!("replay drew live thinking: {line}")
                }
                _ => {}
            }
        }
        let text = |text: &str| text.to_string();
        assert_eq!(
            restored,
            vec![(
                text("buddy-1"),
                vec![
                    Replayed::Prompt {
                        text: text("the first wake's prompt")
                    },
                    Replayed::Thought {
                        text: text("Weighing it")
                    },
                    Replayed::Reply {
                        text: text("wave\nHello from before")
                    },
                    Replayed::ToolCall {
                        id: text("replayed"),
                        title: text("replayed"),
                        name: None,
                        kind: Some(text("other")),
                        status: Some(text("failed")),
                        raw_input: None,
                        raw_output: None,
                        locations: vec![],
                        content: vec![crate::tool_content::ToolPiece::Text {
                            text: text("no such file")
                        }],
                    },
                    Replayed::Plan {
                        steps: vec![PlanStep {
                            content: text("Read the roster"),
                            priority: text("medium"),
                            status: text("completed"),
                        }]
                    },
                    Replayed::Prompt {
                        text: text("the second wake's prompt")
                    },
                    Replayed::Thought { text: text("hmm") },
                    Replayed::Reply {
                        text: text("nod | Still here\n\nDone.\n\nStretch break!")
                    },
                ]
            )]
        );
        assert_eq!(fx.events("tool_call"), Vec::<Value>::new());
        session.shutdown();
    }

    /// A turn that hands over only a link and a picture is not an empty
    /// turn: the link is the reply and the picture is the thought.
    #[test]
    fn a_resource_only_turn_reaches_the_reply_and_the_thinking_row() {
        let (fx, session) = Fixture::new("resource-only");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("[spec](https://example.com/spec.md)\n\n"))
        );
        session.shutdown();
        let thoughts: Vec<String> = fx
            .forwarded
            .try_iter()
            .filter_map(|forwarded| match forwarded {
                Forwarded::Thought { line, .. } if !line.is_empty() => Some(line),
                _ => None,
            })
            .collect();
        assert_eq!(thoughts, ["[image image/png]\n\n"]);
    }

    #[test]
    fn a_resource_only_replay_is_restored_as_rows() {
        let (fx, session) = Fixture::new("load-resources");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        let _ = session.complete(&asking("hi"), &|_| {});
        assert_eq!(fx.count("load"), 1);
        let restored: Vec<Vec<Replayed>> = fx
            .forwarded
            .try_iter()
            .filter_map(|forwarded| match forwarded {
                Forwarded::Restored(Restored { history, .. }) => Some(history),
                _ => None,
            })
            .collect();
        let text = |text: &str| text.to_string();
        assert_eq!(
            restored,
            vec![vec![
                Replayed::Prompt {
                    text: text("[spec](https://example.com/spec.md)")
                },
                Replayed::Thought {
                    text: text("[image image/png]")
                },
                Replayed::Reply {
                    text: text("[spec](https://example.com/spec.md)")
                },
            ]]
        );
        session.shutdown();
    }

    /// A replayed tool call keeps what it carried: a diff as its path and line
    /// counts, a terminal as its id, a mark for non-text content, text as
    /// sent, and every location. A `tool_call_update` replaces the locations.
    #[test]
    fn a_replayed_tool_call_keeps_its_content_and_locations() {
        let (fx, session) = Fixture::new("load-tools");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        let _ = session.complete(&asking("hi"), &|_| {});
        let restored: Vec<Value> = fx
            .forwarded
            .try_iter()
            .filter_map(|forwarded| match forwarded {
                Forwarded::Restored(Restored { history, .. }) => {
                    Some(serde_json::to_value(history).unwrap())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            restored,
            vec![json!([
                {"type": "tool_call", "id": "t-edit", "title": "Edit main.rs",
                 "kind": "edit", "status": "completed",
                 "locations": [{"path": "/Users/oded/src/main.rs", "line": 12}],
                 "content": [
                    {"type": "diff", "path": "/Users/oded/src/main.rs", "added": 3, "removed": 1, "approximate": false},
                    {"type": "text", "text": "wrote 2 hunks"},
                 ]},
                {"type": "tool_call", "id": "t-run", "title": "cargo test",
                 "kind": "execute", "status": "completed",
                 "locations": [],
                 "content": [
                    {"type": "terminal", "label": "Terminal term-7"},
                    {"type": "text", "text": "running 3 tests"},
                 ]},
                {"type": "tool_call", "id": "t-media", "title": "Fetch page",
                 "kind": "fetch", "status": "completed",
                 "locations": [{"path": "/tmp/page.html", "line": null}],
                 "content": [
                    {"type": "mark", "markdown": "[spec](https://example.com/spec.md)"},
                    {"type": "mark", "markdown": "[image image/png]"},
                    {"type": "mark", "markdown": "[link passwd file:///etc/passwd]"},
                 ]},
                {"type": "tool_call", "id": "t-clear", "title": "Cleared",
                 "kind": "read", "status": "in_progress",
                 "locations": [{"path": "/a", "line": null}], "content": []},
                {"type": "tool_call", "id": "t-swap", "title": "Swapped",
                 "kind": "read", "status": "in_progress",
                 "locations": [{"path": "/new", "line": 5}], "content": []},
                {"type": "tool_call", "id": "t-late", "title": "Late call",
                 "kind": null, "status": null,
                 "locations": [{"path": "/etc/hosts", "line": 3}],
                 "content": [{"type": "text", "text": "no start"}]},
            ])]
        );
        session.shutdown();
    }

    /// A load that fails after replaying falls back to `session/new`. The new
    /// session never said what that replay holds, so Chat is not handed it.
    #[test]
    fn a_failed_loads_replay_is_not_restored() {
        let (fx, session) = Fixture::new("load-history");
        let session = session.with_backoff(Duration::ZERO);
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"stale"}]}"#,
        )
        .unwrap();
        let _ = session.complete(&asking("hi"), &|_| {});
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("new"), 1);
        let restored = fx
            .forwarded
            .try_iter()
            .filter(|forwarded| matches!(forwarded, Forwarded::Restored(_)))
            .count();
        assert_eq!(restored, 0);
        session.shutdown();
    }

    /// The budget guards a Harness that went quiet, not a user who is busy.
    /// Three budgets pass before the click and the turn still ends on the
    /// answer, the ask retired by that answer and not by a cancel.
    #[test]
    fn a_slow_answer_to_an_ask_is_not_a_timeout() {
        let (fx, session) = Fixture::new("permission");
        let session = Arc::new(session.with_timeout(Duration::from_millis(300)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let ask = fx.ask();
        thread::sleep(Duration::from_millis(900));
        session.answer_permission(&ask.request, "allow");
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:allow")));
        assert_eq!(fx.count("cancel"), 0);
        assert_eq!(fx.settled(), (ask.request, Some("allow".to_string())));
        session.shutdown();
    }

    #[test]
    fn a_slow_answer_to_a_form_is_not_a_timeout() {
        let (fx, session) = Fixture::new("elicitation");
        let session = Arc::new(session.with_timeout(Duration::from_millis(300)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let form = fx.form();
        thread::sleep(Duration::from_millis(900));
        session.answer_elicitation(&form.request, ElicitationAnswer::Accept("balanced".into()));
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:balanced")));
        assert_eq!(fx.count("cancel"), 0);
        assert_eq!(fx.settled(), (form.request, Some("balanced".to_string())));
        session.shutdown();
    }

    /// The answer starts the budget over. The Harness works for most of one
    /// budget before it asks and for as long again after the answer. A fresh
    /// budget covers that; a paused clock resumed would run out.
    #[test]
    fn an_answer_starts_a_fresh_turn_budget() {
        let (fx, session) = Fixture::new("permission-after-work");
        let session = Arc::new(session.with_timeout(ASK_WORK * 5 / 3));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let ask = fx.ask();
        session.answer_permission(&ask.request, "allow");
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("ok:allow")));
        assert_eq!(fx.count("cancel"), 0);
        assert_eq!(fx.settled(), (ask.request, Some("allow".to_string())));
        session.shutdown();
    }

    /// The guard is still there once the user has answered. A Harness that
    /// takes the answer and then goes quiet is cancelled on the fresh budget.
    #[test]
    fn a_stall_after_the_answer_still_times_out() {
        let (fx, session) = Fixture::new("permission-stall");
        let session = Arc::new(session.with_timeout(Duration::from_millis(500)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let ask = fx.ask();
        session.answer_permission(&ask.request, "allow");
        assert_eq!(fx.settled(), (ask.request, Some("allow".to_string())));
        let reply = worker.join().unwrap();
        assert!(
            reply.as_ref().is_err_and(|why| why.contains("cancelled")),
            "{reply:?}"
        );
        assert!(fx.wait_for("cancel", 1));
        assert_eq!(
            fx.count("perm:cancelled"),
            0,
            "the answer was taken, not cancelled"
        );
        session.shutdown();
    }

    /// A row nobody answered is retired all the same when the turn is taken
    /// from under it, with no option. Reached through a newer wake now that a
    /// wait on the user is not a timeout.
    #[test]
    fn a_newer_wake_retires_the_ask_nobody_answered() {
        let (fx, session) = Fixture::new("permission");
        let session = Arc::new(session);
        let first = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let ask = fx.ask();
        let second = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("again"), &|_| {}))
        };
        assert_eq!(fx.settled(), (ask.request, None));
        assert!(fx.wait_for("perm:cancelled", 1));
        let displaced = first.join().unwrap().unwrap_err();
        assert!(displaced.contains("cancelled"), "{displaced}");
        let again = fx.ask();
        session.answer_permission(&again.request, "allow");
        assert_eq!(second.join().unwrap(), Ok(Reply::whole("ok:allow")));
        assert_eq!(fx.settled(), (again.request, Some("allow".to_string())));
        session.shutdown();
    }

    /// The Instance every slot test wakes. One character is enough: the rule
    /// under test is per-Instance.
    const WOKEN: &str = "buddy-1";

    /// A session Director over this Harness, as the frame loop builds one.
    fn harness_director(
        session: &Arc<Session>,
    ) -> Arc<fidget_core::director::ModelDirector<crate::completer::AnyCompleter>> {
        Arc::new(fidget_core::director::ModelDirector::new(
            crate::completer::AnyCompleter::Harness(Arc::clone(session)),
            ["stroll", "nap"],
            WOKEN,
            "bmo",
            false,
        ))
    }

    fn woken(happened: Happened) -> Context {
        Context {
            happened,
            ..crate::completer::tests::wake_context()
        }
    }

    /// Poll the slot the way the frame loop does, until an answer lands.
    fn polled(slots: &mut crate::completer::Slots) -> Option<crate::completer::Answered> {
        let id = WOKEN.to_string();
        for _ in 0..300 {
            if let Some(crate::completer::Arrived::Answered(answered)) = slots.take(&id) {
                return Some(*answered);
            }
            thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// The line the Shell would remember, or `None` for a wake that failed.
    fn said(answered: &crate::completer::Answered) -> Option<&str> {
        match &answered.wake {
            Wake::Proposed(parsed) => parsed.dialogue.as_deref(),
            Wake::Failed => None,
        }
    }

    /// `Session::supersede` refuses to give a reactive turn up for an ambient
    /// tick, so the Harness answers the chat turn. The slot must keep its claim
    /// on that answer, or the reply the user waits on reaches nobody.
    #[test]
    fn an_ambient_tick_does_not_take_a_chat_turn_the_harness_keeps() {
        let (fx, session) = Fixture::new("working");
        let session = Arc::new(session);
        let id = WOKEN.to_string();
        let mut slots = crate::completer::Slots::new();
        slots.wake(
            &id,
            harness_director(&session),
            woken(Happened::Chat("hi".into())),
        );
        assert!(fx.wait_for("prompt", 1));
        slots.wake(&id, harness_director(&session), woken(Happened::Proactive));

        let answered = polled(&mut slots).expect("the chat turn's answer");
        assert!(
            matches!(answered.context.happened, Happened::Chat(_)),
            "the answer belongs to the typed line, not {:?}",
            answered.context.happened
        );
        assert_eq!(said(&answered), Some("Hello"));
        assert_eq!(fx.count("cancel"), 0);
        assert_eq!(fx.count("prompt"), 1, "the ambient tick was dropped");
        session.shutdown();
    }

    /// The character has a question out to the user, and every wake is dropped
    /// until the user answers it. Newest-wins is about the world moving past a
    /// moment; the user mid-answer is not that.
    #[test]
    fn no_wake_takes_a_turn_blocked_on_the_users_answer() {
        use Happened::*;
        let every = [
            Poke,
            Throw,
            Summon,
            Grab,
            Perch,
            Chat("and another thing".into()),
            Proactive,
            PossessionStart,
            PossessionEnd,
        ];
        // No wildcard, so a new variant does not compile until it is listed above.
        for happened in &every {
            match happened {
                Poke | Throw | Summon | Grab | Perch | Chat(_) | Proactive | PossessionStart
                | PossessionEnd => {}
            }
        }
        for happened in every {
            let (fx, session) = Fixture::new("permission");
            let session = Arc::new(session);
            let id = WOKEN.to_string();
            let mut slots = crate::completer::Slots::new();
            slots.wake(&id, harness_director(&session), woken(Chat("hi".into())));
            let ask = fx.ask();
            assert_eq!(
                slots.wake(&id, harness_director(&session), woken(happened.clone())),
                crate::completer::Woke::AwaitingUser,
                "{happened:?} took the turn the user is answering"
            );
            thread::sleep(Duration::from_millis(300));
            assert_eq!(
                fx.count("perm:cancelled"),
                0,
                "{happened:?} took the ask from under the user"
            );

            session.answer_permission(&ask.request, "allow");
            let answered = polled(&mut slots).expect("the chat turn's answer");
            assert_eq!(
                answered.context.happened,
                Chat("hi".into()),
                "{happened:?} replaced the typed line"
            );
            assert_eq!(said(&answered), Some("ok:allow"));
            assert_eq!(fx.count("cancel"), 0, "{happened:?} cancelled the turn");
            assert_eq!(fx.count("prompt"), 1, "{happened:?} was sent, not dropped");
            session.shutdown();
        }
    }

    /// A Poke is a touch of the sprite, so a turn that is only thinking still
    /// gives way to it. Opening Chat does not. Newest-wins stands for a touch.
    #[test]
    fn a_poke_still_takes_a_chat_turn_that_is_only_thinking() {
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session);
        let id = WOKEN.to_string();
        let mut slots = crate::completer::Slots::new();
        slots.wake(
            &id,
            harness_director(&session),
            woken(Happened::Chat("hi".into())),
        );
        assert!(fx.wait_for("prompt", 1));
        slots.wake(&id, harness_director(&session), woken(Happened::Poke));

        let answered = polled(&mut slots).expect("the Poke's own answer");
        assert_eq!(answered.context.happened, Happened::Poke);
        assert_eq!(said(&answered), Some("Hello"));
        assert!(fx.wait_for("cancel", 1));
        session.shutdown();
    }

    /// Opening Chat is not a touch of the sprite. A reply already generating
    /// is the one the user is about to read, so the Summon is dropped and
    /// the turn on the wire is not cancelled.
    #[test]
    fn a_summon_does_not_take_a_chat_turn_that_is_only_thinking() {
        let (fx, session) = Fixture::new("working");
        let session = Arc::new(session);
        let id = WOKEN.to_string();
        let mut slots = crate::completer::Slots::new();
        slots.wake(
            &id,
            harness_director(&session),
            woken(Happened::Chat("hi".into())),
        );
        assert!(fx.wait_for("prompt", 1));
        assert_eq!(
            slots.wake(&id, harness_director(&session), woken(Happened::Summon),),
            crate::completer::Woke::Dropped,
            "opening Chat cancelled the reply already on its way"
        );

        let answered = polled(&mut slots).expect("the chat turn's answer");
        assert!(
            matches!(answered.context.happened, Happened::Chat(_)),
            "the answer belongs to the typed line, not {:?}",
            answered.context.happened
        );
        assert_eq!(said(&answered), Some("Hello"));
        assert_eq!(fx.count("cancel"), 0);
        assert_eq!(fx.count("prompt"), 1, "the Summon was dropped, not queued");
        session.shutdown();
    }

    /// The guard with nothing asked: silence on the wire is a stall.
    #[test]
    fn a_slow_turn_is_cancelled_and_the_next_one_works() {
        let (fx, session) = Fixture::new("slow");
        let session = session.with_timeout(Duration::from_millis(500));
        let reply = session.complete(&asking("hi"), &|_| {});
        assert!(
            reply.as_ref().is_err_and(|why| why.contains("cancelled")),
            "{reply:?}"
        );
        assert!(fx.wait_for("cancel", 1));
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("spawn"), 1, "cancel is not a respawn");
        session.shutdown();
    }

    #[test]
    fn a_child_that_exits_mid_turn_is_respawned_on_the_next_wake() {
        let (fx, session) = Fixture::new("exit");
        // The wait a death buys is the next test's subject; this one is about
        // the respawn that has to happen once the wait is over.
        let session = session.with_backoff(Duration::ZERO);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err("harness exited".to_string())
        );
        assert!(!session.inspect().alive);
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("spawn"), 2);
        assert!(session.inspect().alive);
        session.shutdown();
    }

    /// One count is shared by every way a wake goes unserved that leaves a
    /// child which might come back, so a Harness that dies is not respawned
    /// on the very next wake.
    #[test]
    fn a_death_under_a_turn_buys_the_same_wait_a_failed_spawn_does() {
        let (fx, session) = Fixture::new("die");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err("harness exited".to_string())
        );
        let next = session.complete(&asking("again"), &|_| {}).unwrap_err();
        assert!(next.contains("retrying in"), "{next}");
        assert_eq!(fx.count("spawn"), 1, "the dying child was spawned again");
        session.shutdown();
    }

    /// The death that reaches nobody. `initialize` is answered and the child
    /// exits before `session/new`, so the loss surfaces in `open_session`.
    /// Charged all the same, or this Harness is respawned on every wake forever.
    #[test]
    fn a_death_before_the_session_opens_buys_the_same_wait() {
        let (fx, session) = Fixture::new("die-opening");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err("harness exited".to_string())
        );
        assert_eq!(fx.count("new"), 1);
        let next = session.complete(&asking("again"), &|_| {}).unwrap_err();
        assert!(next.contains("retrying in"), "{next}");
        assert_eq!(fx.count("spawn"), 1, "the dying child was spawned again");
        session.shutdown();
    }

    /// The other half of one counter. A turn the child answered clears a death
    /// from earlier, whether the answer was a reply, a stop reason, or a
    /// timeout we gave up on.
    #[test]
    fn a_turn_the_child_answered_clears_an_earlier_death() {
        let (_fx, session) = Fixture::new("exit");
        let session = session.with_backoff(Duration::ZERO);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err("harness exited".to_string())
        );
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let state = session.state.lock().unwrap();
        assert_eq!(state.spawn_failures, 0, "the death is still counted");
        assert!(
            state.spawn_wait_until.is_none(),
            "the served turn left a wait behind"
        );
        drop(state);
        session.shutdown();
    }

    #[test]
    fn auth_required_names_the_login_and_the_retry_gate_holds() {
        let (fx, session) = Fixture::new("auth");
        let reply = session.complete(&asking("hi"), &|_| {});
        assert_eq!(reply, Err(not_authenticated("fake --login")));
        assert_eq!(session.inspect().login.as_deref(), Some("fake --login"));
        // Inside the gate. Fails fast, no second session/new on the wire.
        assert!(session.complete(&asking("hi"), &|_| {}).is_err());
        assert_eq!(fx.count("new"), 1);
        session.shutdown();

        let (fx, session) = Fixture::new("auth");
        let session = session.with_auth_retry(Duration::ZERO);
        assert!(session.complete(&asking("hi"), &|_| {}).is_err());
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("new"), 2);
        assert_eq!(session.inspect().login, None);
        session.shutdown();
    }

    /// The Chat button's path: `authenticate`, then a fresh
    /// `session/new`. Ok from `authenticate` is not signed-in, so the landing
    /// clears only when that session opens, and stays up when it is refused.
    #[test]
    fn a_sign_in_clears_the_landing_only_when_the_next_session_opens() {
        let (fx, session) = Fixture::new("auth-sign-in");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_authenticated("fake --login"))
        );
        assert_eq!(session.sign_in("fake", "buddy-1", "bmo", false), Ok(()));
        assert_eq!(fx.count("authenticate"), 1);
        assert_eq!(fx.count("new"), 2);
        assert_eq!(session.inspect().login, None);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let (fx, session) = Fixture::new("auth-sign-in-noop");
        assert!(session.complete(&asking("hi"), &|_| {}).is_err());
        assert_eq!(
            session.sign_in("fake", "buddy-1", "bmo", false),
            Err(not_authenticated("fake --login"))
        );
        assert_eq!(fx.count("authenticate"), 1);
        assert_eq!(fx.count("new"), 2);
        assert_eq!(session.inspect().login.as_deref(), Some("fake --login"));
        session.shutdown();
    }

    /// A Harness that refused `session/new` is alive, so a pick of the same
    /// preset asks it for a session again rather than standing. The answer is
    /// proof of a terminal login, or the refusal again.
    #[test]
    fn repicking_an_unauthenticated_harness_rechecks_the_sign_in() {
        let key = SessionKey {
            instance: "buddy-1".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        let (fx, session) = Fixture::new("auth");
        let session = Arc::new(session);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_authenticated("fake --login"))
        );
        assert!(session.inspect().alive);
        fx.attach_settled();
        assert_eq!(
            session.repick(None),
            Err("unknown instance".to_string()),
            "a pick with no session slot to open said nothing"
        );
        assert_eq!(session.repick(Some(key.clone())), Ok(()));
        fx.attach_settled();
        assert_eq!(fx.count("new"), 2, "the pick asked for no session");
        assert_eq!(fx.count("spawn"), 1, "the pick restarted the child");
        assert_eq!(
            fx.count("authenticate"),
            0,
            "a pick is not a sign-in button"
        );
        assert_eq!(session.inspect().login, None);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.shutdown();

        let (fx, session) = Fixture::new("auth-sign-in-noop");
        let session = Arc::new(session);
        assert!(session.complete(&asking("hi"), &|_| {}).is_err());
        assert_eq!(
            session.repick(Some(key)),
            Err(not_authenticated("fake --login"))
        );
        assert_eq!(fx.count("new"), 2);
        assert_eq!(session.inspect().login.as_deref(), Some("fake --login"));
        session.shutdown();
    }

    /// A Harness that signs in through a link hands it over mid-`authenticate`,
    /// before any session exists. Chat gets the link and the code in it, and
    /// the user's Open or Decline is what `authenticate` waits on.
    #[test]
    fn a_sign_in_link_reaches_chat_and_the_answer_finishes_authenticate() {
        for (answer, option, action, signed_in) in [
            (
                ElicitationAnswer::Accept("open".into()),
                "open",
                "accept",
                true,
            ),
            (ElicitationAnswer::Decline, "decline", "decline", false),
        ] {
            let (fx, session) = Fixture::new("auth-sign-in-link");
            let session = Arc::new(session);
            assert!(session.complete(&asking("hi"), &|_| {}).is_err());
            fx.attach_settled();
            let worker = {
                let session = Arc::clone(&session);
                thread::spawn(move || session.sign_in("fake", "buddy-1", "bmo", false))
            };
            let form = fx.form();
            assert_eq!(
                form.url.as_deref(),
                Some("https://example.test/device?code=ABCD-1234")
            );
            assert!(!form.waits, "a sign-in Fidget started opens Chat");
            assert_eq!(form.message, "Enter ABCD-1234 on the sign-in page.");
            assert!(form.options.is_empty());
            session.answer_elicitation(&form.request, answer);
            assert_eq!(fx.settled(), (form.request, Some(option.to_string())));
            assert_eq!(worker.join().unwrap().is_ok(), signed_in, "{action}");
            assert!(fx.wait_for(&format!("elicit-url:{action}"), 1));
            assert_eq!(fx.count("new"), 1 + usize::from(signed_in), "{action}");
            session.shutdown();
        }
    }

    /// An MCP server's link after `session/new` is not one Fidget asked for,
    /// so it waits in Chat. It lands between turns or in the first one, and
    /// either way outlives that turn, so the next Chat to open can answer it.
    #[test]
    fn a_link_nobody_asked_for_waits_past_the_turn_and_can_still_be_answered() {
        for script in ["mcp-link", "mcp-link-turn"] {
            let (fx, session) = Fixture::new(script);
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            let mut form = None;
            while let Ok(forwarded) = fx.forwarded.recv_timeout(Duration::from_millis(500)) {
                match forwarded {
                    Forwarded::Form { form: link, .. } => form = Some(link),
                    Forwarded::Settled { request, .. } => panic!("{script}: {request} was retired"),
                    _ => {}
                }
            }
            let form = form.expect("the link was never forwarded");
            assert_eq!(form.url.as_deref(), Some("https://example.test/oauth"));
            assert!(form.waits, "{script}");
            session.answer_elicitation(&form.request, ElicitationAnswer::Decline);
            assert!(fx.wait_for("elicit-mcp:decline", 1), "{script}");
            assert_eq!(fx.settled(), (form.request, Some("decline".to_string())));
            session.shutdown();
        }
    }

    /// A link from a tool call blocks its turn, so it does not wait: Chat opens
    /// for it as for a permission ask, and the answer finishes the turn.
    #[test]
    fn a_tool_call_link_does_not_wait_and_its_answer_finishes_the_turn() {
        let (fx, session) = Fixture::new("mcp-link-tool");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let form = fx.form();
        assert_eq!(form.url.as_deref(), Some("https://example.test/oauth"));
        assert!(!form.waits);
        session.answer_elicitation(&form.request, ElicitationAnswer::Decline);
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("Hello")));
        assert!(fx.wait_for("elicit-mcp:decline", 1));
        assert_eq!(fx.settled(), (form.request, Some("decline".to_string())));
        session.shutdown();
    }

    /// `elicitation/complete` for a held link retires its row as an answer
    /// would, with no option, and answers the request with `cancel`. One for
    /// an id no form holds is ignored.
    #[test]
    fn a_completed_link_retires_its_row_and_answers_cancel() {
        let (fx, session) = Fixture::new("mcp-link-complete");
        let key = SessionKey {
            instance: "buddy-1".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        assert!(session.attach(Some(&key)).is_ok());
        let form = fx.form();
        assert_eq!(form.url.as_deref(), Some("https://example.test/oauth"));
        assert_eq!(fx.settled(), (form.request, None));
        let stray =
            std::iter::from_fn(|| fx.forwarded.recv_timeout(Duration::from_millis(300)).ok())
                .find(|forwarded| !matches!(forwarded, Forwarded::AttachSettled));
        assert!(
            stray.is_none(),
            "the unknown id retired something: {stray:?}"
        );
        assert!(fx.wait_for("elicit-mcp:cancel", 1));
        assert_eq!(fx.count("elicit-mcp:cancel"), 1);
        for action in ["accept", "decline"] {
            assert_eq!(fx.count(&format!("elicit-mcp:{action}")), 0, "{action}");
        }
        session.shutdown();
    }

    /// A link held between turns, completed while a turn runs, is retired by
    /// that turn and answered with `cancel`. An unknown id mid-turn is ignored.
    #[test]
    fn a_link_completed_mid_turn_retires_the_row_held_between_turns() {
        let (fx, session) = Fixture::new("mcp-link-complete-turn");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let mut form = None;
        let mut settled = None;
        while let Ok(forwarded) = fx.forwarded.recv_timeout(Duration::from_millis(500)) {
            match forwarded {
                Forwarded::Form { form: link, .. } => form = Some(link),
                Forwarded::Settled { request, option } => settled = Some((request, option)),
                _ => {}
            }
        }
        let form = form.expect("the link was never forwarded");
        assert_eq!(settled, Some((form.request, None)));
        assert!(fx.wait_for("elicit-mcp:cancel", 1));
        assert_eq!(fx.count("elicit-mcp:cancel"), 1);
        for action in ["accept", "decline"] {
            assert_eq!(fx.count(&format!("elicit-mcp:{action}")), 0, "{action}");
        }
        session.shutdown();
    }

    /// A sign-in that finishes retires only the rows it asked for. A plain
    /// form the Harness sent between turns stays answerable after it.
    #[test]
    fn a_plain_form_held_between_turns_survives_a_finished_sign_in() {
        let (fx, session) = Fixture::new("form-held");
        let key = SessionKey {
            instance: "buddy-1".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        assert!(session.attach(Some(&key)).is_ok());
        let form = fx.form();
        assert!(form.url.is_none(), "a plain form, not a link");
        let wire = session.current_wire().expect("attached");
        assert_eq!(wire.authenticate("fake"), Ok(()));
        session.answer_elicitation(&form.request, ElicitationAnswer::Accept("balanced".into()));
        assert!(
            fx.wait_for("elicit:accept", 1),
            "the held form did not take its answer, cancels sent: {}",
            fx.count("elicit:cancel")
        );
        assert_eq!(
            fx.count("elicit:cancel"),
            0,
            "the sign-in cancelled the form"
        );
        session.shutdown();
    }

    /// A session-scoped form held between turns is the session's. The next
    /// prompted turn's end leaves it, so the user can still answer.
    #[test]
    fn a_session_form_held_between_turns_survives_the_next_turn() {
        let (fx, session) = Fixture::new("form-held");
        let key = SessionKey {
            instance: "buddy-1".to_string(),
            character: "bmo".to_string(),
            blank: false,
        };
        assert!(session.attach(Some(&key)).is_ok());
        let form = fx.form();
        assert!(form.url.is_none(), "a plain form, not a link");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        session.answer_elicitation(&form.request, ElicitationAnswer::Accept("balanced".into()));
        assert!(
            fx.wait_for("elicit:accept", 1),
            "the held form did not take its answer, cancels sent: {}",
            fx.count("elicit:cancel")
        );
        assert_eq!(
            fx.count("elicit:cancel"),
            0,
            "the turn's end cancelled the form"
        );
        session.shutdown();
    }

    /// The attach path's translation, on the turn path. The session
    /// stays open: the token died, not the child, and the next answer is the
    /// proof the user signed in somewhere else.
    #[test]
    fn an_auth_refusal_on_the_turn_names_the_login_and_the_next_answer_clears_it() {
        for script in ["auth-turn", "auth-turn-32000"] {
            let (fx, session) = Fixture::new(script);
            assert_eq!(
                session.complete(&asking("hi"), &|_| {}),
                Err(not_authenticated("fake --login")),
                "{script}"
            );
            assert_eq!(session.inspect().login.as_deref(), Some("fake --login"));
            fx.attach_settled();
            assert_eq!(
                session.complete(&asking("again"), &|_| {}),
                Ok(Reply::whole("Hello"))
            );
            assert_eq!(session.inspect().login, None);
            fx.attach_settled();
            assert_eq!(fx.count("new"), 1, "{script}: the session was kept");
            session.shutdown();
        }
    }

    const BALANCE_EXHAUSTED: &str = "Internal error: API error (status 402 Payment Required): Grok Build usage balance exhausted";

    /// A Harness that fails the turn says why in `data`. Dropping it left
    /// Chat with "Internal error" and nothing to act on.
    #[test]
    fn a_failed_turn_carries_the_reason_the_harness_put_in_data() {
        let (_fx, session) = Fixture::new("balance-exhausted");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(BALANCE_EXHAUSTED.to_string())
        );
        assert_eq!(
            session.inspect().turn_failure.as_deref(),
            Some(BALANCE_EXHAUSTED)
        );
        session.shutdown();
    }

    #[test]
    fn a_saved_session_is_loaded_and_a_stale_one_falls_back_to_new() {
        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("new"), 0);
        assert_eq!(session.inspect().session_id.as_deref(), Some("saved-ok"));
        session.shutdown();

        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"stale"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("new"), 1);
        let saved = std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap();
        assert!(saved.contains("fresh-id"), "{saved}");
        session.shutdown();

        // Another Harness's session is not ours to load.
        let (fx, session) = Fixture::new("load");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"other","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 0);
        session.shutdown();
    }

    /// `hermes` answers a `session/load` it cannot honour with an empty
    /// success result, so the id is dead and only a turn says so. One reopen,
    /// and the retry lands on a session the Harness actually has.
    #[test]
    fn a_load_that_did_not_restore_reopens_once_and_the_retry_lands() {
        let (fx, session) = Fixture::new("load-dead");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("new"), 1, "the dead id was kept");
        assert_eq!(fx.count("prompt"), 2);
        assert_eq!(fx.count("spawn"), 1, "a reopen is not a respawn");
        assert_eq!(session.inspect().session_id.as_deref(), Some("fresh-id"));
        // And the next launch cannot read the dead id back out of the file.
        let saved = std::fs::read_to_string(fx.dir.join(SESSION_FILE)).unwrap();
        assert!(saved.contains("fresh-id"), "{saved}");
        session.shutdown();
    }

    /// The reopen is one attempt, not a ladder. A Harness that refuses the
    /// fresh session too has answered.
    #[test]
    fn a_reopened_session_that_refuses_again_is_a_refusal() {
        let (fx, session) = Fixture::new("load-refusal");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        let reply = session.complete(&asking("hi"), &|_| {});
        assert!(
            reply.as_ref().is_err_and(|why| why.contains("refusal")),
            "{reply:?}"
        );
        assert_eq!(fx.count("new"), 1);
        assert_eq!(fx.count("prompt"), 2, "the reopen was tried more than once");
        session.shutdown();
    }

    /// `cancelled` is a stop reason, not evidence the load failed. Reopening
    /// would re-send a prompt carrying the Instance Prompt a save just
    /// replaced. A cancel says nothing about the id.
    #[test]
    fn a_cancelled_turn_is_not_reopened_as_a_failed_load() {
        let (fx, session) = Fixture::new("load-slow");
        std::fs::write(
            fx.dir.join(SESSION_FILE),
            r#"{"harness":"fake","sessions":[{"instance":"buddy-1","character":"bmo","session_id":"saved-ok"}]}"#,
        )
        .unwrap();
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the first turn never went out");
        // The cancel arrives the way a save's does, through the path a newer
        // wake already takes. The loser writes its own line before the winner
        // gets the lock, so what it did with the cancel is settled here.
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let withdrawn = worker.join().unwrap().unwrap_err();
        assert!(withdrawn.contains("cancelled"), "{withdrawn}");
        assert_eq!(fx.count("load"), 1);
        assert_eq!(fx.count("new"), 0, "the cancelled turn threw the id away");
        assert_eq!(fx.count("prompt"), 2, "the cancelled turn was re-prompted");
        session.shutdown();
    }

    /// A binary that `PATH` has not got is not charged the respawn ladder. The
    /// next wake asks again. The ladder itself is untouched, which the three
    /// `backoff` reads below still hold.
    #[test]
    fn a_missing_binary_says_so_instead_of_backing_off() {
        const NOPE: &str = "/nonexistent/fidget-no-such-harness";
        let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
        let launch = Launch {
            name: "nope".into(),
            argv: vec![NOPE.into()],
        };
        std::fs::create_dir_all(&dir).unwrap();
        let session = isolated_session(launch, dir.clone(), silent());
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_installed(NOPE)),
            "the wake was answered with an errno"
        );
        assert!(
            session.state.lock().unwrap().spawn_wait_until.is_none(),
            "a binary that is not there was charged a respawn wait"
        );
        // No wait means the next wake asks again rather than being refused, so
        // installing the CLI is picked up without a relaunch.
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_installed(NOPE)),
            "the second wake was refused by a backoff"
        );
        let inspect = session.inspect();
        assert_eq!(inspect.missing.as_deref(), Some(NOPE));
        assert!(!inspect.alive);
        assert_eq!(session.backoff(1), BACKOFF_FIRST);
        assert_eq!(session.backoff(2), Duration::from_secs(10));
        assert_eq!(session.backoff(40), BACKOFF_CAP);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Chat's first ReloadChat races preflight. The forwarded settle is how
    /// a missing launcher reaches an already-open surface.
    #[test]
    fn spawn_preflight_forwards_when_the_launcher_is_missing() {
        const NOPE: &str = "/nonexistent/fidget-no-such-harness";
        let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
        let (tx, rx) = mpsc::channel();
        let launch = Launch {
            name: "nope".into(),
            argv: vec![NOPE.into()],
        };
        let session = Arc::new(Session::new(
            launch,
            Ok(AttachCwd(dir.clone())),
            SessionDataDir::at(dir.clone()),
            Arc::new(Box::new(move |forwarded| {
                let _ = tx.send(forwarded);
            }) as Forward),
        ));
        session.spawn_preflight();
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Forwarded::AttachSettled) => {}
            other => panic!("expected AttachSettled, got {other:?}"),
        }
        let inspect = session.inspect();
        assert_eq!(inspect.missing.as_deref(), Some(NOPE));
        assert!(!inspect.alive);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A launcher that is on `PATH` and dies before `initialize` is not
    /// missing, so only `failed` can tell Chat and Settings why nothing runs.
    #[test]
    fn spawn_preflight_names_a_launcher_that_dies_at_startup() {
        let (fx, session) = Fixture::new("abort-at-start");
        let session = Arc::new(session);
        session.spawn_preflight();
        match fx.forwarded.recv_timeout(Duration::from_secs(5)) {
            Ok(Forwarded::AttachSettled) => {}
            other => panic!("expected AttachSettled, got {other:?}"),
        }
        let inspect = session.inspect();
        assert!(!inspect.alive && !inspect.initializing && inspect.missing.is_none());
        let failed = inspect.failed.expect("the landing has no reason to show");
        assert_eq!(failed.command, Some(session.launch.line()));
        // Linux appends " (core dumped)" when the runner keeps cores.
        #[cfg(unix)]
        {
            let reason = failed
                .reason
                .strip_suffix(" (core dumped)")
                .unwrap_or(&failed.reason);
            assert_eq!(reason, "exited before initialize, signal: 6 (SIGABRT)");
        }
        // Its stderr, and libtest's own stdout from before the fixture ran.
        assert!(
            failed.output.contains(
                "dyld[0]: Library not loaded: /opt/homebrew/opt/llhttp/lib/libllhttp.9.3.dylib"
            ),
            "stderr not captured: {:?}",
            failed.output
        );
        assert!(
            failed.output.contains("running 1 test"),
            "stdout before initialize not captured: {:?}",
            failed.output
        );
        session.shutdown();
        let _ = std::fs::remove_dir_all(&fx.dir);
    }

    /// Picking the same Harness again after fixing what killed it attaches
    /// now, not after the backoff the dead launch earned.
    #[test]
    fn a_repick_after_a_startup_death_attaches_at_once() {
        let (fx, session) = Fixture::new("abort-first");
        let session = Arc::new(session);
        session.spawn_preflight();
        fx.attach_settled();
        assert!(session.inspect().failed.is_some());
        assert_eq!(session.repick(None), Ok(()));
        fx.attach_settled();
        let inspect = session.inspect();
        assert!(inspect.alive, "the re-pick stood behind the backoff");
        assert_eq!(inspect.failed, None);
        session.shutdown();
        let _ = std::fs::remove_dir_all(&fx.dir);
    }

    /// A Chat surface asks for its opening once, before the first wake has
    /// opened a session, and draws `no session yet`. The session wake opens
    /// has to reach the open window, or the header keeps saying so.
    #[test]
    fn a_session_the_first_wake_opens_reaches_an_open_chat_surface() {
        let (fx, session) = Fixture::new("happy");
        let session = Arc::new(session);
        session.spawn_preflight();
        fx.attach_settled();
        assert_eq!(session.inspect().session_id, None);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        fx.attach_settled();
        assert_eq!(session.inspect().session_id.as_deref(), Some("fresh-id"));
        session.shutdown();
        let _ = std::fs::remove_dir_all(&fx.dir);
    }

    #[test]
    fn a_repick_of_a_live_harness_stands() {
        let (fx, session) = Fixture::new("plain");
        let session = Arc::new(session);
        session.spawn_preflight();
        fx.attach_settled();
        assert_eq!(session.repick(None), Ok(()));
        assert!(session.inspect().alive);
        assert_eq!(fx.count("spawn"), 1, "the re-pick restarted a live Harness");
        session.shutdown();
        let _ = std::fs::remove_dir_all(&fx.dir);
    }

    fn surface_tick(session: &Arc<Session>) -> (Duration, Vec<SignIn>) {
        use fidget_core::character::{
            Character, CursorReaction, GravityScale, DEFAULT_IDLE_GESTURE_EVERY_S,
            DEFAULT_MODEL_BASE, DEFAULT_MODEL_POWER, DEFAULT_SLEEP_AFTER_S, DEFAULT_SLEEP_FOR_S,
        };
        use fidget_core::engine::{Point, WorldSnapshot};
        use fidget_core::roster::Roster;

        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                SIGN_IN_SESSION.with(|slot| *slot.borrow_mut() = None);
            }
        }
        let started = Instant::now();
        let inspect = session.inspect();
        let mut roster = Roster::new();
        let character = Character {
            name: "bmo".to_string(),
            personality: String::new(),
            animations: std::collections::BTreeMap::new(),
            behaviors: std::collections::BTreeMap::new(),
            art: std::collections::BTreeMap::new(),
            smooth: false,
            scale: 1,
            model_base: DEFAULT_MODEL_BASE,
            model_power: DEFAULT_MODEL_POWER,
            near_reaction: CursorReaction::default(),
            rush_reaction: CursorReaction::default(),
            gravity_scale: GravityScale::DEFAULT,
            idle_gesture_every_s: DEFAULT_IDLE_GESTURE_EVERY_S,
            sleep_after_s: DEFAULT_SLEEP_AFTER_S,
            sleep_for_s: DEFAULT_SLEEP_FOR_S,
            source: None,
        };
        let id = roster.spawn(&character, "bmo".to_string(), Point { x: 10.0, y: 20.0 });
        let frame = roster.get_mut(&id).expect("spawned").tick(&WorldSnapshot {
            elapsed_ms: 16,
            ..WorldSnapshot::default()
        });
        assert!(!frame.animation.is_empty());
        // Chat reads sign-in off this session. Set before the opening is built,
        // which asks for the buttons itself.
        SIGN_IN_SESSION.with(|slot| *slot.borrow_mut() = Some(Arc::clone(session)));
        let _clear = Clear;
        let opening = crate::chat_opening_layers(
            roster.get(&id).expect("still there"),
            &crate::model::DirectorInspect {
                enabled: true,
                configured: true,
                proactive_wakes: true,
                wake_secs: 60,
                last_payload: None,
                harness: Some(inspect),
                model: String::new(),
                host: String::new(),
            },
            "",
            std::iter::empty::<&str>(),
            "minimal",
            crate::settings::ChatAppearance::System,
        );
        assert_eq!(opening.character, "bmo");
        let actions = sign_in_actions();
        assert_eq!(opening.sign_in.len(), actions.len());
        session.drop_conversation("surface");
        (started.elapsed(), actions)
    }

    #[test]
    fn a_slow_initialize_leaves_chat_and_the_character_responsive() {
        let (fx, session) = Fixture::new("stall-initialize");
        let session = Arc::new(session);
        session.spawn_preflight();
        assert!(
            fx.wait_for("spawn", 1),
            "the child never started, so the stall was not in flight"
        );
        let (elapsed, _) = surface_tick(&session);
        assert!(
            elapsed < Duration::from_millis(500),
            "chat and the character waited {elapsed:?} on initialize"
        );
        assert!(
            session.inspect().initializing,
            "the handshake finished before the surface tick"
        );
        session.shutdown();
        let _ = fx.forwarded.recv_timeout(Duration::from_secs(5));
    }

    /// A turn budget shorter than the handshake stands in for a cold `npx`
    /// start. 18 s is the slowest cold start measured, codex's.
    #[test]
    fn an_initialize_slower_than_the_turn_budget_still_attaches() {
        let (fx, session) = Fixture::new("stall-initialize");
        let session = Arc::new(session.with_timeout(Duration::from_secs(1)));
        assert!(
            session.attach_timeout() > Duration::from_secs(18),
            "a cold codex start would time out"
        );
        session.spawn_preflight();
        assert!(matches!(
            fx.forwarded.recv_timeout(Duration::from_secs(10)),
            Ok(Forwarded::AttachSettled)
        ));
        let inspect = session.inspect();
        assert_eq!(
            (inspect.alive, inspect.initializing, inspect.failed),
            (true, false, None)
        );
        session.shutdown();
    }

    #[test]
    fn signing_in_leaves_chat_and_the_character_responsive() {
        let (fx, session) = Fixture::new("stall-sign-in");
        let session = Arc::new(session);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_authenticated("fake --login"))
        );
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.sign_in("fake", "buddy-1", "bmo", false))
        };
        assert!(
            fx.wait_for("open-stall", 1),
            "sign-in never reached session/new"
        );
        let (elapsed, actions) = surface_tick(&session);
        assert!(
            elapsed < Duration::from_millis(500),
            "chat and the character waited {elapsed:?} on sign-in"
        );
        assert!(
            !actions.is_empty(),
            "chat lost the sign-in button while login was in flight"
        );
        assert_eq!(worker.join().unwrap(), Ok(()));
        assert_eq!(session.inspect().login, None);
        session.shutdown();
    }

    #[test]
    fn authenticate_leaves_chat_and_the_character_responsive() {
        let (fx, session) = Fixture::new("stall-authenticate");
        let session = Arc::new(session);
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_authenticated("fake --login"))
        );
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.sign_in("fake", "buddy-1", "bmo", false))
        };
        assert!(
            fx.wait_for("auth-stall", 1),
            "sign-in never reached authenticate"
        );
        let (elapsed, actions) = surface_tick(&session);
        assert!(
            elapsed < Duration::from_millis(500),
            "chat and the character waited {elapsed:?} on authenticate"
        );
        assert!(
            !actions.is_empty(),
            "chat lost the sign-in button while authenticate was in flight"
        );
        assert_eq!(worker.join().unwrap(), Ok(()));
        assert_eq!(session.inspect().login, None);
        session.shutdown();
    }

    #[test]
    fn a_sign_in_does_not_block_another_instances_attach() {
        let (fx, session) = Fixture::new("stall-authenticate");
        let session = Arc::new(session.with_auth_retry(Duration::ZERO));
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Err(not_authenticated("fake --login"))
        );
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.sign_in("fake", "buddy-1", "bmo", false))
        };
        assert!(
            fx.wait_for("auth-stall", 1),
            "sign-in never reached authenticate"
        );
        let started = Instant::now();
        let peer = session.complete(&asking_as("buddy-2", "bmo", "hi"), &|_| {});
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "another instance waited {elapsed:?} on sign-in"
        );
        assert_eq!(peer, Ok(Reply::whole("Hello")));
        assert_eq!(worker.join().unwrap(), Ok(()));
        session.shutdown();
    }

    #[test]
    fn a_drop_during_session_open_is_not_put_back() {
        let (mut fx, session) = Fixture::new("stall-open");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("open-stall", 1), "the open never stalled");
        let started = Instant::now();
        session.drop_conversation("buddy-1");
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "the character tick waited {elapsed:?} on session/new"
        );
        fx.release_open_stall();
        let first = worker.join().unwrap();
        assert!(
            first.is_err(),
            "the open that was dropped still counted: {first:?}"
        );
        assert_eq!(session.inspect().session_id, None);
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("new"), 2, "the dropped id was reused");
        assert_eq!(
            fx.count("close"),
            1,
            "the dropped session stayed open on the agent"
        );
        session.shutdown();
    }

    #[test]
    fn initializing_gates_chat_until_spawn_completes() {
        const NOPE: &str = "/nonexistent/fidget-no-such-harness";
        let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
        let (tx, rx) = mpsc::channel();
        let launch = Launch {
            name: "nope".into(),
            argv: vec![NOPE.into()],
        };
        let session = Arc::new(Session::new(
            launch,
            Ok(AttachCwd(dir.clone())),
            SessionDataDir::at(dir.clone()),
            Arc::new(Box::new(move |forwarded| {
                let _ = tx.send(forwarded);
            }) as Forward),
        ));

        assert!(!session.inspect().initializing, "initializing starts false");

        session.spawn_preflight();

        assert!(
            session.inspect().initializing,
            "initializing is true during spawn"
        );

        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Forwarded::AttachSettled) => {}
            other => panic!("expected AttachSettled, got {other:?}"),
        }

        let inspect = session.inspect();
        assert!(
            !inspect.initializing,
            "initializing is false after spawn fails"
        );
        assert!(!inspect.alive, "alive is false after spawn fails");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn initializing_clears_on_spawn_failed_not_just_missing() {
        let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
        let (tx, rx) = mpsc::channel();
        let launch = Launch {
            name: "fails".into(),
            argv: vec!["any".into()],
        };
        let session = Arc::new(Session::new(
            launch,
            Err(CwdError::Relative(PathBuf::from("relative/path"))),
            SessionDataDir::at(dir.clone()),
            Arc::new(Box::new(move |forwarded| {
                let _ = tx.send(forwarded);
            }) as Forward),
        ));

        assert!(!session.inspect().initializing);

        session.spawn_preflight();

        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Forwarded::AttachSettled) => {}
            other => panic!("expected AttachSettled, got {other:?}"),
        }

        assert!(!session.inspect().initializing);
        assert!(!session.inspect().alive);

        let _ = std::fs::remove_dir_all(dir);
    }

    /// `missing` has to be cleared by a spawn that fails, not only by one
    /// that works. Otherwise Settings tells the user to install what they
    /// just installed and never names the real failure.
    #[test]
    fn a_spawn_that_fails_for_another_reason_stops_saying_not_installed() {
        let (fx, session) = Fixture::new("die-initializing");
        session.note_missing();
        let reply = session.complete(&asking("hi"), &|_| {});
        assert!(
            reply.as_ref().is_err_and(|why| why.contains("initialize")),
            "{reply:?}"
        );
        let inspect = session.inspect();
        assert_eq!(inspect.missing, None, "the row still says not installed");
        assert!(!inspect.alive);
        // The child did start, so the ladder is still the right answer for it.
        assert!(session.state.lock().unwrap().spawn_wait_until.is_some());
        session.shutdown();
        let _ = std::fs::remove_dir_all(&fx.dir);
    }

    /// `codex` attaches through `npx` and logs in through `codex`, so `argv[0]`
    /// being present says nothing about the vendor CLI. What is named is the
    /// file that was looked for, never the preset.
    #[test]
    fn a_missing_launcher_is_not_a_missing_vendor_cli() {
        let launch = launch(Some("codex")).unwrap();
        assert_eq!(launch.argv[0], "npx", "the codex preset stopped using npx");
        let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
        let session = isolated_session(launch, dir, silent());
        assert_eq!(session.note_missing(), not_installed("npx"));
        assert_eq!(session.inspect().missing.as_deref(), Some("npx"));
    }

    /// Documents the missing-binary contract: `missing` = `argv[0]` for every
    /// preset: npx adapters report `npx`, first-party CLIs report their name
    /// (copilot, cursor-agent, goose, grok, hermes, opencode).
    #[test]
    fn each_preset_reports_its_argv_0_as_missing() {
        let cases = [
            ("claude", "npx"),
            ("codex", "npx"),
            ("pi", "npx"),
            ("copilot", "copilot"),
            ("cursor-agent", "cursor-agent"),
            ("goose", "goose"),
            ("grok", "grok"),
            ("hermes", "hermes"),
            ("opencode", "opencode"),
        ];
        for (preset, expected_argv0) in cases {
            let launch = launch(Some(preset)).unwrap();
            assert_eq!(
                launch.argv[0], expected_argv0,
                "preset {preset} should have argv[0]={expected_argv0}"
            );
        }
    }

    #[test]
    fn missing_binary_messages_include_install_urls() {
        let cases = [
            ("npx", "nodejs.org"),
            ("hermes", "hermes-agent.nousresearch.com"),
            ("goose", "goose-docs.ai/docs/getting-started/installation"),
            ("copilot", "docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli"),
            ("cursor-agent", "cursor.com"),
            ("grok", "x.ai"),
            ("opencode", "opencode.ai"),
            ("agy_acp_server.par", "antigravity.google/docs/ide/extensions"),
            ("agy_acp_server.exe", "antigravity.google/docs/ide/extensions"),
        ];
        for (command, url_part) in cases {
            let message = not_installed(command);
            assert!(
                message.contains(url_part),
                "missing {command} should mention {url_part}, got: {message}"
            );
        }
    }

    /// An `npx` preset that dies at startup points at Node.js, not the preset.
    #[test]
    fn an_npx_launcher_that_exits_says_to_check_node() {
        assert_eq!(
            exited(&launch(Some("codex")).unwrap(), None, String::new()).sentence(),
            "`npx -y @agentclientprotocol/codex-acp@latest` exited before initialize. \
             `npx` runs on Node.js: run `node --version` in a terminal to check that it starts."
        );
        assert_eq!(
            exited(&launch(Some("hermes")).unwrap(), None, String::new()).sentence(),
            "`hermes acp` exited before initialize."
        );
    }

    /// Newest-wins, at the Harness seam. The Poke that arrives under a turn
    /// takes it rather than being refused.
    #[test]
    fn a_newer_wake_cancels_the_turn_in_flight_and_takes_it() {
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        // The first prompt is on the wire, so the turn lock is held and the
        // wake below is the one that has to displace it.
        assert!(fx.wait_for("prompt", 1), "the first turn never went out");
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(
            fx.count("cancel"),
            1,
            "the displaced turn was not cancelled"
        );
        assert_eq!(fx.count("prompt"), 2, "the second prompt never went out");
        // A withdrawal, not a failure. Cancelled by name in the log, no
        // `refused` line, and no respawn backoff charged.
        let displaced = worker.join().unwrap().unwrap_err();
        assert!(displaced.contains("cancelled"), "{displaced}");
        assert!(
            fx.events("refused").is_empty(),
            "{:?}",
            fx.events("refused")
        );
        assert_eq!(session.state.lock().unwrap().spawn_failures, 0);
        let turns = fx.events("turn");
        assert_eq!(turns[0]["stop"], json!("cancelled"), "{turns:?}");
        session.shutdown();
    }

    /// A cancel the Harness drops is not a death: the newer wake is refused and
    /// the child kept. Silence after the cancel is one, retired without a
    /// backoff charge, and the next wake reloads the conversation.
    #[test]
    fn a_silent_cancelled_turn_retires_the_child_uncharged() {
        let (fx, session) = Fixture::new("load-deaf");
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the first turn never went out");
        assert_eq!(
            session.complete(&asking("again"), &|_| {}),
            Err("harness busy".to_string())
        );
        assert_eq!(fx.count("spawn"), 1, "a dropped cancel retired the child");
        assert_eq!(worker.join().unwrap(), Err(LOST.to_string()));
        assert_eq!(session.state.lock().unwrap().spawn_failures, 0);
        assert_eq!(
            session.complete(&asking("later"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        assert_eq!(fx.count("spawn"), 2);
        assert_eq!(fx.count("new"), 1, "the conversation was not kept");
        assert_eq!(fx.count("load"), 1);
        session.shutdown();
    }

    /// Frames after a dropped cancel are work, so the child is kept.
    #[test]
    fn a_cancelled_turn_that_keeps_talking_keeps_the_child() {
        let (fx, session) = Fixture::new("deaf-busy");
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the first turn never went out");
        let _ = session.complete(&asking("again"), &|_| {});
        assert!(
            worker.join().unwrap().is_ok(),
            "the working child was retired"
        );
        assert_eq!(fx.count("spawn"), 1);
        session.shutdown();
    }

    /// `Empty` means `complete` has not returned. A queued signal means the
    /// caller has already finished.
    fn assert_caller_still_pending(returned: &mpsc::Receiver<()>) {
        assert!(
            matches!(returned.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "the caller returned before shutdown was accepted"
        );
    }

    /// Switching the AI source commits on the UI thread, so `retarget` must
    /// not wait on the child it is dropping. That is cheap only because
    /// `Msg::Shutdown` ends the turn in flight instead of being swallowed by it.
    #[test]
    fn retarget_does_not_wait_out_a_turn_in_flight() {
        let _hold = attachment_test_hold();
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        // The prompt is on the wire and unanswered. `shutdown` posts into a
        // `turn`, not into `serve`.
        assert!(fx.wait_for("prompt", 1), "the turn never went out");
        {
            let mut slot = attachment();
            slot.forward = Some(silent());
            slot.session = Some(Arc::clone(&session));
        }
        let start = Instant::now();
        // Off is `None`, which `reattach` reads as `Drop`. The session goes and
        // nothing replaces it.
        retarget(None, false);
        let waited = start.elapsed();
        // The session is process-global; leave the slot as the other tests
        // expect to find it.
        {
            let mut slot = attachment();
            slot.session = None;
            slot.forward = None;
        }
        // Retarget returns on the UI thread. The reap is the switch thread.
        // Under half a second means this call did not wait for that reap.
        assert!(
            waited < Duration::from_millis(500),
            "retarget waited {waited:?} on the dropped session"
        );
        assert!(attached().is_none(), "the Off pick did not take");
        // Only a shutdown loss clears `inspect.alive` before the caller
        // returns. A budget timeout is a different error, and the return
        // does not mean the child has been reaped.
        let err = worker
            .join()
            .unwrap()
            .expect_err("the turn outlived the kill");
        assert!(
            err == LOST,
            "the turn did not end as a shutdown loss: {err}"
        );
        assert!(
            !session.inspect().alive,
            "the dropped session still reads live"
        );
    }

    #[test]
    fn shutdown_drops_alive_before_the_in_flight_caller_returns() {
        for iteration in 0..10 {
            let _hold = attachment_test_hold();
            let (entered_tx, entered_rx) = mpsc::channel();
            let (returned_tx, returned_rx) = mpsc::channel();
            let (fx, session) = Fixture::new("slow");
            let session = Arc::new(session);
            let worker = {
                let session = Arc::clone(&session);
                thread::spawn(move || {
                    crate::acp_wire::arm_shutdown_park(entered_tx);
                    let result = session.complete(&asking("hi"), &|_| {});
                    let _ = returned_tx.send(());
                    result
                })
            };
            assert!(
                fx.wait_for("prompt", 1),
                "iteration {iteration}: the turn never went out"
            );
            {
                let mut slot = attachment();
                slot.forward = Some(silent());
                slot.session = Some(Arc::clone(&session));
            }
            let start = Instant::now();
            retarget(None, false);
            assert!(
                start.elapsed() < Duration::from_millis(500),
                "iteration {iteration}: retarget waited {:?} on the dropped session",
                start.elapsed()
            );
            let release = entered_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| {
                    panic!("iteration {iteration}: shutdown never reached the wire")
                });
            assert_caller_still_pending(&returned_rx);
            assert!(
                !session.inspect().alive,
                "iteration {iteration}: the dropped session still reads live"
            );
            let _ = release.send(());
            assert_eq!(
                worker
                    .join()
                    .unwrap()
                    .expect_err("the turn outlived the kill"),
                LOST,
                "iteration {iteration}: the turn did not end as a shutdown loss"
            );
            assert!(
                !session.inspect().alive,
                "iteration {iteration}: the dropped session still reads live"
            );
        }
    }

    #[test]
    fn a_budget_return_after_shutdown_does_not_read_live() {
        let _hold = attachment_test_hold();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (returned_tx, returned_rx) = mpsc::channel();
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(1)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || {
                crate::acp_wire::arm_shutdown_park(entered_tx);
                let result = session.complete(&asking("hi"), &|_| {});
                let _ = returned_tx.send(());
                result
            })
        };
        assert!(fx.wait_for("prompt", 1), "the turn never went out");
        {
            let mut slot = attachment();
            slot.forward = Some(silent());
            slot.session = Some(Arc::clone(&session));
        }
        let start = Instant::now();
        retarget(None, false);
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "retarget waited {:?} on the dropped session",
            start.elapsed()
        );
        let release = entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("shutdown never reached the wire");
        assert_caller_still_pending(&returned_rx);
        let err = worker.join().unwrap().unwrap_err();
        assert!(
            err.contains("exceeded"),
            "the turn was not released on its budget: {err}"
        );
        assert!(
            !session.inspect().alive,
            "the dropped session still reads live"
        );
        let _ = release.send(());
    }

    /// Starting the budget before the slot is ours lets the caller finish
    /// while another holder still has it. The same pending check the other
    /// tests use then rejects that caller. Release and join still run.
    #[test]
    #[should_panic(expected = "the caller returned before shutdown was accepted")]
    fn a_budget_caller_that_starts_before_the_hold_is_already_done() {
        let blocker = attachment_test_hold();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (returned_tx, returned_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(1)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || {
                crate::acp_wire::arm_shutdown_park(entered_tx);
                let result = session.complete(&asking("hi"), &|_| {});
                let _ = returned_tx.send(());
                let _ = finished_tx.send(());
                result
            })
        };
        assert!(fx.wait_for("prompt", 1), "the turn never went out");
        finished_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the budget caller never returned");
        drop(blocker);
        let _hold = attachment_test_hold();
        {
            let mut slot = attachment();
            slot.forward = Some(silent());
            slot.session = Some(Arc::clone(&session));
        }
        retarget(None, false);
        let release = entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("shutdown never reached the wire");
        let _ = worker.join();
        let _ = release.send(());
        assert_caller_still_pending(&returned_rx);
    }

    #[test]
    #[should_panic(expected = "hold the attachment slot")]
    fn a_test_retarget_without_the_slot_hold_is_refused() {
        retarget(None, false);
    }

    #[test]
    fn two_retargets_each_shut_down_their_own_session() {
        for iteration in 0..4 {
            let run = |name: &'static str| {
                thread::spawn(move || {
                    let _hold = attachment_test_hold();
                    let (entered_tx, entered_rx) = mpsc::channel();
                    let (returned_tx, returned_rx) = mpsc::channel();
                    let (fx, session) = Fixture::new("slow");
                    let session = Arc::new(session);
                    let worker = {
                        let session = Arc::clone(&session);
                        thread::spawn(move || {
                            crate::acp_wire::arm_shutdown_park(entered_tx);
                            let result = session.complete(&asking("hi"), &|_| {});
                            let _ = returned_tx.send(());
                            result
                        })
                    };
                    assert!(
                        fx.wait_for("prompt", 1),
                        "{name} {iteration}: the turn never went out"
                    );
                    {
                        let mut slot = attachment();
                        slot.forward = Some(silent());
                        slot.session = Some(Arc::clone(&session));
                    }
                    retarget(None, false);
                    let release = entered_rx
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap_or_else(|_| {
                            panic!("{name} {iteration}: shutdown missed this session")
                        });
                    assert_caller_still_pending(&returned_rx);
                    let _ = release.send(());
                    let err = worker
                        .join()
                        .unwrap()
                        .expect_err("the turn outlived the kill");
                    assert_eq!(err, LOST, "{name} {iteration}: {err}");
                    assert!(
                        !session.inspect().alive,
                        "{name} {iteration}: the dropped session still reads live"
                    );
                })
            };
            let left = run("left");
            let right = run("right");
            left.join().unwrap();
            right.join().unwrap();
        }
    }

    /// The stalled open has to stay unanswered until the session is dropped.
    /// A stall that ends on its own lets `session/new` succeed before a slow
    /// runner's cancel lands.
    #[test]
    fn a_stalled_open_does_not_finish_on_its_own() {
        let (fx, session) = Fixture::new("stall-open");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("open-stall", 1), "the open never stalled");
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = done_tx.send(worker.join());
        });
        let still_open = done_rx.recv_timeout(SURFACE_STALL + Duration::from_secs(1));
        assert!(
            still_open.is_err(),
            "the open finished without a cancel: {still_open:?}"
        );
        session.shutdown();
        let ended = done_rx.recv_timeout(Duration::from_secs(2));
        assert!(
            matches!(ended, Ok(Ok(Err(_)))),
            "dropping the session did not end the open: {ended:?}"
        );
    }

    /// A prompt waiting behind another Instance's `session/new` that is
    /// cancelled stops as a cancelled turn, unsent, and the next one works.
    #[test]
    fn a_prompt_cancelled_behind_an_open_is_never_sent_and_the_next_one_works() {
        let (mut fx, session) = Fixture::new("stall-second-open");
        assert!(
            session.complete(&asking("hi"), &|_| {}).is_ok(),
            "first turn"
        );
        let wire = session.current_wire().expect("attached");
        let opener = {
            let wire = Arc::clone(&wire);
            let cwd = fx.cwd.clone();
            thread::spawn(move || {
                wire.open(None, &cwd, None, false, Duration::from_secs(10), "", None)
                    .map(|opened| opened.id)
            })
        };
        assert!(
            fx.wait_for("open-stall", 1),
            "the second open never stalled"
        );
        let turn = wire.prompt("fresh-id", "second", Duration::from_millis(300), &|_| {});
        assert_eq!(turn, Err(TurnError::Timeout));
        fx.release_open_stall();
        let opened = opener.join().unwrap().expect("the second open failed");
        let next = wire.prompt(&opened, "third", Duration::from_secs(10), &|_| {});
        let (prompts, cancels) = (fx.count("prompt"), fx.count("cancel"));
        session.shutdown();
        assert_eq!(
            next,
            Ok(Reply::whole("Hello".to_string())),
            "the next prompt"
        );
        assert_eq!(prompts, 2, "the cancelled prompt reached the agent");
        assert_eq!(cancels, 0, "a cancel went out for a turn never sent");
    }

    /// A Wire on the fake running `script`, outside any Session.
    fn fake_wire(fx: &Fixture, script: &str, on_event: crate::acp_wire::OnEvent) -> Arc<Wire> {
        let mut command = Command::new(fake_agent_wrapper());
        command
            .arg(format!("script={script}"))
            .arg(format!("count={}", fx.count.display()))
            .current_dir(&fx.cwd);
        if let Some(release) = &fx.release {
            command.arg(format!("release={}", release.local_addr().unwrap()));
        }
        Arc::new(Wire::spawn(command, Duration::from_secs(10), on_event).unwrap())
    }

    fn open_fake(wire: &Wire, cwd: &Path) -> Result<crate::acp_wire::Opened, OpenError> {
        wire.open(None, cwd, None, false, Duration::from_secs(10), "", None)
    }

    /// Forms and settles from a fake Wire, each on its own channel.
    #[allow(clippy::type_complexity)]
    fn form_events() -> (
        crate::acp_wire::OnEvent,
        mpsc::Receiver<ElicitationForm>,
        mpsc::Receiver<String>,
    ) {
        let (forms_tx, forms) = mpsc::channel();
        let (settled_tx, settled) = mpsc::channel();
        let forms_tx = Mutex::new(forms_tx);
        let settled_tx = Mutex::new(settled_tx);
        let on_event: crate::acp_wire::OnEvent = Box::new(move |event| match event {
            Event::Elicitation { form, .. } => {
                let _ = forms_tx.lock().unwrap().send(form);
            }
            Event::PermissionSettled { request, .. } => {
                let _ = settled_tx.lock().unwrap().send(request);
            }
            _ => {}
        });
        (on_event, forms, settled)
    }

    /// A sign-in link that lands in a turn is the sign-in's, so the turn's
    /// end leaves it and its answer finishes `authenticate`.
    #[test]
    fn a_sign_in_link_in_a_turn_outlives_the_turn() {
        let (fx, _session) = Fixture::new("sign-in-link-turn");
        let (on_event, forms, _settled) = form_events();
        let wire = fake_wire(&fx, "sign-in-link-turn", on_event);
        let opened = open_fake(&wire, &fx.cwd).expect("the open");
        let signer = {
            let wire = Arc::clone(&wire);
            thread::spawn(move || wire.authenticate("fake"))
        };
        assert!(fx.wait_for("authenticate", 1), "sign-in never started");
        assert!(wire
            .prompt(&opened.id, "hi", Duration::from_secs(10), &|_| {})
            .is_ok());
        let form = forms
            .recv_timeout(Duration::from_secs(5))
            .expect("the sign-in link");
        wire.answer_elicitation(&form.request, ElicitationAnswer::Accept("open".into()));
        assert_eq!(signer.join().unwrap(), Ok(()));
        assert_eq!(
            fx.count("elicit-url:cancel"),
            0,
            "the turn's end took the link"
        );
        wire.shutdown();
    }

    /// An Authenticate behind an open is not yet a sign-in, so a link the
    /// open's drain holds is the session's and outlives the sign-in.
    #[test]
    fn a_link_held_before_a_queued_sign_in_starts_outlives_it() {
        let (mut fx, _session) = Fixture::new("ask-then-link-open");
        let (asked_tx, asked) = mpsc::channel();
        let (forms_tx, forms) = mpsc::channel();
        let (settled_tx, settled) = mpsc::channel();
        let senders = Mutex::new((asked_tx, forms_tx, settled_tx));
        let on_event: crate::acp_wire::OnEvent = Box::new(move |event| {
            let senders = senders.lock().unwrap();
            match event {
                Event::Permission { ask, .. } => drop(senders.0.send(ask.request)),
                Event::Elicitation { form, .. } => drop(senders.1.send(form)),
                Event::PermissionSettled { request, .. } => drop(senders.2.send(request)),
                _ => {}
            }
        });
        let wire = fake_wire(&fx, "ask-then-link-open", on_event);
        assert!(open_fake(&wire, &fx.cwd).is_ok(), "the first open");
        let ask = asked
            .recv_timeout(Duration::from_secs(5))
            .expect("the first open's ask");
        let opener = {
            let (wire, cwd) = (Arc::clone(&wire), fx.cwd.clone());
            thread::spawn(move || open_fake(&wire, &cwd).map(|opened| opened.id))
        };
        assert!(
            fx.wait_for("open-stall", 1),
            "the second open never stalled"
        );
        let signed = wire.start_authenticate("fake").expect("sent");
        // One sender, so the wire has taken the Authenticate once this settles.
        wire.answer(&ask, "allow");
        assert_eq!(settled.recv_timeout(Duration::from_secs(5)), Ok(ask));
        fx.release_open_stall();
        assert_eq!(opener.join().unwrap(), Ok("fresh-id-2".to_string()));
        assert_eq!(signed.recv_timeout(Duration::from_secs(5)), Ok(Ok(())));
        let form = forms
            .recv_timeout(Duration::from_secs(5))
            .expect("the open's link");
        assert!(form.waits, "the open's link went to the sign-in");
        wire.answer_elicitation(&form.request, ElicitationAnswer::Accept("open".into()));
        assert!(
            fx.wait_for("elicit-url:accept", 1),
            "the link did not take its answer, cancels sent: {}",
            fx.count("elicit-url:cancel")
        );
        wire.shutdown();
    }

    /// A session's form during a sign-in is the session's, so the sign-in's
    /// finish leaves it.
    #[test]
    fn a_session_form_during_a_sign_in_outlives_it() {
        let (fx, _session) = Fixture::new("sign-in-session-form");
        let (on_event, forms, _settled) = form_events();
        let wire = fake_wire(&fx, "sign-in-session-form", on_event);
        assert!(open_fake(&wire, &fx.cwd).is_ok(), "the open");
        assert_eq!(wire.authenticate("fake"), Ok(()));
        let form = forms
            .recv_timeout(Duration::from_secs(5))
            .expect("the session's form");
        wire.answer_elicitation(&form.request, ElicitationAnswer::Accept("balanced".into()));
        assert!(
            fx.wait_for("elicit:accept", 1),
            "the form did not take its answer, cancels sent: {}",
            fx.count("elicit:cancel")
        );
        wire.shutdown();
    }

    /// A sign-in that ends during an open retires its link, even one still
    /// queued behind the open.
    #[test]
    fn a_sign_in_that_ends_during_an_open_retires_its_link() {
        let (mut fx, _session) = Fixture::new("sign-in-link-open");
        let (on_event, forms, settled) = form_events();
        let wire = fake_wire(&fx, "sign-in-link-open", on_event);
        let signer = {
            let wire = Arc::clone(&wire);
            thread::spawn(move || wire.authenticate("fake"))
        };
        assert!(fx.wait_for("authenticate", 1), "sign-in never started");
        let opener = {
            let (wire, cwd) = (Arc::clone(&wire), fx.cwd.clone());
            thread::spawn(move || open_fake(&wire, &cwd).map(|opened| opened.id))
        };
        assert!(fx.wait_for("open-stall", 1), "the open never stalled");
        fx.release_open_stall();
        assert_eq!(opener.join().unwrap(), Ok("fresh-id".to_string()));
        assert_eq!(signer.join().unwrap(), Ok(()));
        let form = forms
            .recv_timeout(Duration::from_secs(5))
            .expect("the sign-in link");
        assert!(
            fx.wait_for("elicit-url:cancel", 1),
            "the link outlived its sign-in"
        );
        assert_eq!(
            settled.recv_timeout(Duration::from_secs(5)),
            Ok(form.request)
        );
        wire.shutdown();
    }

    /// A Shutdown waiting when the wire comes free ends an open whose
    /// `session/new` answer is already written, so the opener hears `Lost`.
    /// `on_event` holds the wire, settling an ask, while both line up.
    #[test]
    fn a_shutdown_beats_a_ready_session_new_answer() {
        let (mut fx, _session) = Fixture::new("stall-second-open-ask");
        let (asked_tx, asked) = mpsc::channel();
        let (busy_tx, busy) = mpsc::channel();
        let (gate_tx, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let on_event: crate::acp_wire::OnEvent = Box::new(move |event| match event {
            Event::Permission { ask, .. } => {
                let _ = asked_tx.send(ask.request);
            }
            // Holds the wire thread until the gate's sender is dropped.
            Event::PermissionSettled { .. } => {
                let _ = busy_tx.send(());
                let _ = gate.lock().unwrap().recv();
            }
            _ => {}
        });
        let wire = fake_wire(&fx, "stall-second-open-ask", on_event);
        assert!(open_fake(&wire, &fx.cwd).is_ok(), "the first open");
        let request = asked
            .recv_timeout(Duration::from_secs(5))
            .expect("the first open's ask");
        let opener = {
            let wire = Arc::clone(&wire);
            let cwd = fx.cwd.clone();
            thread::spawn(move || open_fake(&wire, &cwd))
        };
        assert!(
            fx.wait_for("open-stall", 1),
            "the second open never stalled"
        );
        wire.answer(&request, "allow");
        busy.recv_timeout(Duration::from_secs(5))
            .expect("the wire never settled the ask");
        fx.release_open_stall();
        assert!(
            fx.wait_for("answered-new", 2),
            "the second open was never answered"
        );
        wire.shutdown();
        drop(gate_tx);
        let opened = opener.join().unwrap().map(|opened| opened.id);
        assert_eq!(opened, Err(OpenError::Lost));
    }

    /// Switching source returns on the UI thread. The open stays unanswered
    /// until shutdown cancels it, so the switch does not wait the stall out
    /// and the wake does not come back succeeded.
    #[test]
    fn retarget_does_not_wait_out_a_session_open() {
        let _hold = attachment_test_hold();
        let (fx, session) = Fixture::new("stall-open");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("open-stall", 1), "the open never stalled");
        {
            let mut slot = attachment();
            slot.forward = Some(silent());
            slot.session = Some(Arc::clone(&session));
        }
        let start = Instant::now();
        retarget(None, false);
        let waited = start.elapsed();
        {
            let mut slot = attachment();
            slot.session = None;
            slot.forward = None;
        }
        assert!(
            waited < Duration::from_millis(500),
            "retarget waited {waited:?} on the session being opened"
        );
        assert!(attached().is_none(), "the Off pick did not take");
        assert!(
            worker.join().unwrap().is_err(),
            "the open finished on the harness retarget dropped"
        );
    }

    #[test]
    fn a_failed_switch_thread_still_reaps_the_old_child() {
        let _hold = attachment_test_hold();
        let (fx, session) = Fixture::new("stall-open");
        let session = Arc::new(session);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("open-stall", 1), "the open never stalled");
        {
            let mut slot = attachment();
            slot.forward = Some(silent());
            slot.session = Some(Arc::clone(&session));
        }
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                FAIL_SWITCH_SPAWN.store(false, Ordering::SeqCst);
            }
        }
        let _clear = Clear;
        FAIL_SWITCH_SPAWN.store(true, Ordering::SeqCst);
        retarget(None, false);
        {
            let mut slot = attachment();
            slot.session = None;
            slot.forward = None;
        }
        assert!(
            !session.wanted.load(Ordering::SeqCst),
            "the old child was dropped without shutdown"
        );
        assert!(session.current_wire().is_none());
        assert!(
            worker.join().unwrap().is_err(),
            "the open survived the inline reap"
        );
    }

    #[test]
    fn saving_a_session_does_not_hold_chat_state() {
        let (_fx, session) = Fixture::new("plain");
        let session = Arc::new(session);
        SESSION_SAVE_STALL.store(true, Ordering::SeqCst);
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        let until = Instant::now() + Duration::from_secs(5);
        while !SESSION_SAVE_STALLING.load(Ordering::SeqCst) {
            assert!(Instant::now() < until, "the session save never stalled");
            thread::sleep(Duration::from_millis(10));
        }
        let started = Instant::now();
        let _state = session.state.lock().expect("state");
        let elapsed = started.elapsed();
        drop(_state);
        assert!(
            elapsed < Duration::from_millis(500),
            "chat state waited {elapsed:?} on the session file"
        );
        assert_eq!(worker.join().unwrap(), Ok(Reply::whole("Hello")));
        session.shutdown();
    }

    /// One child serves every Instance, so character B's wake takes
    /// character A's turn without A's own slot ever having been superseded.
    /// Nothing raised A's abandon flag, so A took a wake that read as broken.
    #[test]
    fn a_turn_taken_for_another_instance_is_recorded_as_withdrawn() {
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the first turn never went out");
        let poke = WakeRequest {
            instance: "buddy-2".to_string(),
            ..asking("again")
        };
        assert_eq!(session.complete(&poke, &|_| {}), Ok(Reply::whole("Hello")));
        assert!(worker.join().unwrap().is_err(), "the turn was not taken");

        // The loser's own line, written while it still held the lock, so it
        // comes before the winner's.
        let turns = fx.events("turn");
        assert_eq!(turns[0]["stop"], json!("cancelled"), "{turns:?}");
        assert_eq!(turns[0]["withdrawn_for"], json!("buddy-2"), "{turns:?}");

        // And what `note_parsed` writes for the wake that lost the session.
        // Called here rather than through the Shell's entry point, which reads
        // the process-global attached session.
        let withdrawn = session.claim_withdrawn_wake("buddy-1");
        let parsed = parsed_fields(
            "buddy-1",
            &Wake::Failed,
            true,
            None,
            None,
            withdrawn.as_deref(),
        );
        assert_eq!(parsed["result"], json!("withdrawn"), "{parsed}");
        assert_eq!(parsed["withdrawn_for"], json!("buddy-2"), "{parsed}");
        // One wake, one withdrawal. The next wake this Instance takes is its
        // own however that one ends.
        assert_eq!(session.claim_withdrawn_wake("buddy-1"), None);
        session.shutdown();
    }

    /// Saving an Instance Prompt cancels the reply in flight as well as
    /// tearing the conversation down. Dropping the conversation
    /// alone leaves the old ACP session generating on a replaced transcript.
    #[test]
    fn saving_an_instance_prompt_cancels_that_instances_turn() {
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the turn never went out");
        session.drop_conversation("buddy-1");
        assert!(
            fx.wait_for("cancel", 1),
            "the saved-over turn was not cancelled"
        );
        let stopped = worker.join().unwrap().unwrap_err();
        assert!(stopped.contains("cancelled"), "{stopped}");
        // A withdrawal, not a fault. The turn line says who the turn was given
        // up for, and the Chat surface is told nothing broke.
        let turns = fx.events("turn");
        assert_eq!(turns[0]["stop"], json!("cancelled"), "{turns:?}");
        assert_eq!(turns[0]["withdrawn_for"], json!("buddy-1"), "{turns:?}");
        assert_eq!(session.inspect().last_error, None);
        assert_eq!(
            session.claim_withdrawn_wake("buddy-1").as_deref(),
            Some("buddy-1")
        );
        session.shutdown();
    }

    /// One child serves every Instance, so a save that cancelled
    /// whatever held the turn would stop character B mid-reply because character A
    /// edited a prompt B has nothing to do with.
    #[test]
    fn saving_one_instances_prompt_leaves_another_instances_turn_alone() {
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(10)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the turn never went out");
        session.drop_conversation("buddy-2");
        // Long enough for a cancel to have reached the child and been
        // recorded. The one below is recorded well inside this wait.
        thread::sleep(Duration::from_millis(250));
        assert_eq!(
            fx.count("cancel"),
            0,
            "another Instance's turn was cancelled"
        );
        assert!(!worker.is_finished(), "another Instance's turn was ended");
        // And the same save for the Instance that does hold the turn ends it,
        // so the assertions above are about who saved rather than about a
        // cancel that never works.
        session.drop_conversation("buddy-1");
        assert!(
            fx.wait_for("cancel", 1),
            "the owning Instance's turn survived"
        );
        assert!(
            worker.join().unwrap().is_err(),
            "the turn was not cancelled"
        );
        session.shutdown();
    }

    /// The withdrawal a later supersede must not erase. The `parsed` line is
    /// written on the Shell side, frames after the turn ended, so a third
    /// wake may already have taken the session from a fourth.
    #[test]
    fn a_later_supersede_does_not_erase_an_unclaimed_withdrawal() {
        let dir = std::env::temp_dir().join(format!("fidget-harness-{}", uuid::Uuid::new_v4()));
        let launch = Launch {
            name: "nope".into(),
            argv: vec!["/nonexistent/fidget-no-such-harness".into()],
        };
        std::fs::create_dir_all(&dir).unwrap();
        let session = isolated_session(launch, dir.clone(), silent());

        session.note_withdrawal(Some("buddy-2".to_string()));
        assert_eq!(
            session
                .claim_withdrawn_turn("buddy-1", CANCELLED)
                .as_deref(),
            Some("buddy-2")
        );

        // buddy-3 takes it from someone else, and the handover it does not win
        // clears the pending slot. Neither is buddy-1's.
        session.note_withdrawal(Some("buddy-3".to_string()));
        session.note_withdrawal(None);

        let withdrawn = session.claim_withdrawn_wake("buddy-1");
        assert_eq!(withdrawn.as_deref(), Some("buddy-2"));
        let parsed = parsed_fields(
            "buddy-1",
            &Wake::Failed,
            true,
            None,
            None,
            withdrawn.as_deref(),
        );
        assert_eq!(parsed["result"], json!("withdrawn"), "{parsed}");
        assert_eq!(
            session.claim_withdrawn_wake("buddy-1"),
            None,
            "claimed twice"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The one wake that waits instead. A proactive wake cancelling the Poke
    /// it arrived behind would be worse than the refusal.
    #[test]
    fn a_proactive_wake_never_cancels_a_reactive_turn() {
        let (fx, session) = Fixture::new("slow");
        let session = Arc::new(session.with_timeout(Duration::from_secs(3)));
        let worker = {
            let session = Arc::clone(&session);
            thread::spawn(move || session.complete(&asking("hi"), &|_| {}))
        };
        assert!(fx.wait_for("prompt", 1), "the first turn never went out");
        assert_eq!(
            session.complete(&proactive("again"), &|_| {}),
            Err("harness busy".to_string())
        );
        // Read before the reactive turn's own timeout cancel, which is the
        // only other thing that would put a `cancel` on this wire.
        assert_eq!(fx.count("cancel"), 0, "the Poke was cancelled for a tick");
        // Stop the fake child before joining. The assertion above proves the
        // refusal while the reactive turn is live; waiting for its timeout
        // would add the full three-second budget to this unit test.
        session.shutdown();
        let _ = worker.join();

        // The refused wake sent no prompt, so without a line of its own the
        // `parsed` line the Shell writes for it would read against the prompt
        // the wake before it logged.
        let refused = fx.events("refused");
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert_eq!(refused[0]["instance"], json!("buddy-1"));
        assert_eq!(refused[0]["wake"], json!("proactive"));
        assert_eq!(refused[0]["why"], json!("harness busy"));
        assert_eq!(fx.events("prompt").len(), 1, "the refused wake sent none");
    }

    /// The probe's two exit codes are its two phases. 1 is a turn that did
    /// not finish, whatever the reply text turns out to be, and 2 is never
    /// having asked.
    #[test]
    fn the_probe_exits_zero_on_a_turn_one_on_a_refusal_and_two_on_no_attach() {
        let (_fx, session) = Fixture::new("happy");
        assert_eq!(probe(&session, None), 0);
        session.shutdown();

        let (_fx, session) = Fixture::new("refusal");
        assert_eq!(probe(&session, None), 1);
        session.shutdown();

        let (_fx, session) = Fixture::new("auth");
        assert_eq!(probe(&session, None), 2);
        session.shutdown();

        let dir = std::env::temp_dir().join(format!("fidget-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let launch = Launch {
            name: "nope".into(),
            argv: vec!["/nonexistent/fidget-no-such-harness".into()],
        };
        assert_eq!(
            probe(&isolated_session(launch, dir.clone(), silent()), None),
            2
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `Some(false)` is what `FIDGET_PROBE_MEMORY=0` resolves to. `None` is an
    /// unset variable, or a value no switch could read. Both run with memory
    /// on, and `run_probe` prints a warning for the second.
    #[test]
    fn the_probe_attaches_with_harness_memory_off() {
        let (_fx, session) = Fixture::new("happy");

        probe_settings(session.data.as_path(), None);
        assert_eq!(
            session.memory_line(),
            "setting on, Fidget passes no switch. Fidget has none for this setting on this Harness"
        );

        probe_settings(session.data.as_path(), Some(false));
        assert_eq!(
            session.memory_line(),
            "setting off, Fidget passes no switch. Fidget has none for this setting on this Harness"
        );
        // The file written above still says off, so the turn runs that path.
        assert_eq!(probe(&session, None), 0);
        session.shutdown();
    }

    /// The Apply step writes the settings file again, and the memory the probe
    /// wrote has to survive that write. A respawn after it would otherwise run
    /// with memory on while the header says off.
    #[test]
    fn the_probes_apply_step_keeps_harness_memory_off() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (_fx, session) = Fixture::new("completer-effort");
            probe_settings(session.data.as_path(), Some(false));
            let then = ProbeThen::parse("effort=high").unwrap();
            assert_eq!(probe(&session, Some(&then)), 0);
            assert_eq!(
                session.memory_line(),
                "setting off, Fidget passes no switch. Fidget has none for this setting on this Harness"
            );
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// The probe's Apply step sets what `FIDGET_PROBE_THEN_CONFIGURE` names on
    /// the conversation its first turn opened, and the second turn is asked there.
    #[test]
    fn the_probe_sets_an_applied_effort_on_its_open_conversation() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-effort");
            let then = ProbeThen::parse("effort=high").unwrap();
            assert_eq!(probe(&session, Some(&then)), 0);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());

            assert_eq!(config_lines(&fx), vec!["config=reasoning=high".to_string()]);
            let ids = prompt_sessions(&fx);
            assert_eq!(ids, vec![json!("fresh-id"), json!("fresh-id")]);
            assert_eq!(fx.count("new"), 1);
        });
    }

    #[test]
    fn the_probe_sets_an_applied_model_on_its_open_conversation() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-model");
            let then = ProbeThen::parse("model=some-model").unwrap();
            assert_eq!(probe(&session, Some(&then)), 0);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());

            assert_eq!(config_lines(&fx), vec!["config=llm=some-model".to_string()]);
            let ids = prompt_sessions(&fx);
            assert_eq!(ids, vec![json!("fresh-id"), json!("fresh-id")]);
            assert_eq!(fx.count("new"), 1);
        });
    }

    /// Open on `script`, Apply `then` as Settings would, and attach again:
    /// what that second attach did on the wire.
    fn apply_on(script: &str, then: &str) -> (Fixture, crate::acp_wire::Applied) {
        use crate::acp_wire::Applied;
        let (fx, session) = Fixture::new(script);
        let mut applied = Applied::default();
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let then = ProbeThen::parse(then).unwrap();
            let (_, first) = session.attach(Some(&probe_key())).unwrap();
            crate::settings::Settings {
                director_model: then.model,
                director_reasoning_effort: then.effort,
                ..crate::settings::Settings::default()
            }
            .save(&crate::settings::settings_path(session.data.as_path()))
            .unwrap();
            session.inputs_applied();
            let (_, now) = session.attach(Some(&probe_key())).unwrap();
            assert_eq!(first, now, "the conversation was kept");
            crate::dev_flags::seed(&crate::settings::Settings::default());
            applied = session.take_applied();
        });
        session.shutdown();
        (fx, applied)
    }

    fn outcomes_of(
        outcomes: &[(crate::acp_wire::Field, crate::acp_wire::Outcome)],
    ) -> crate::acp_wire::Applied {
        crate::acp_wire::Applied {
            outcomes: outcomes.to_vec(),
        }
    }

    /// A set counts once the answer lists the option at the value asked for.
    /// The model goes first, then the effort.
    #[test]
    fn a_live_set_reports_each_value_the_harness_confirmed() {
        use crate::acp_wire::{Field::*, Outcome::*};
        let (fx, got) = apply_on("completer-effort", "effort=high");
        assert_eq!(got, outcomes_of(&[(Effort, Confirmed)]));
        assert_eq!(config_lines(&fx), vec!["config=reasoning=high".to_string()]);

        let (fx, got) = apply_on("completer-model", "model=some-model");
        assert_eq!(got, outcomes_of(&[(Model, Confirmed)]));
        assert_eq!(config_lines(&fx), vec!["config=llm=some-model".to_string()]);

        let (_fx, got) = apply_on("completer-both-plain", "model=some-model effort=high");
        assert_eq!(got, outcomes_of(&[(Model, Confirmed), (Effort, Confirmed)]));
    }

    /// An answer that lists the option at its old value is not a change. The
    /// set was sent, and nothing says it took.
    #[test]
    fn an_answer_that_keeps_the_old_value_is_not_reported_as_set() {
        use crate::acp_wire::{Field::*, Outcome::*};
        let (fx, got) = apply_on("completer-effort-stale", "effort=high");
        assert_eq!(got, outcomes_of(&[(Effort, Unconfirmed)]));
        assert_eq!(config_lines(&fx), vec!["config=reasoning=high".to_string()]);
    }

    /// A Harness that lists no option is sent no set, and none is reported.
    /// Model and effort are skipped. The conversation keeps its id and the
    /// Harness keeps its defaults.
    #[test]
    fn a_harness_that_lists_no_option_is_sent_no_set_and_reports_none() {
        use crate::acp_wire::{Field::*, Outcome::*};
        let (fx, got) = apply_on("happy", "effort=high");
        assert_eq!(got, outcomes_of(&[(Effort, Unadvertised)]));
        assert!(config_lines(&fx).is_empty(), "{:?}", config_lines(&fx));

        let (fx, got) = apply_on("happy", "model=some-model effort=high");
        assert_eq!(
            got,
            outcomes_of(&[(Model, Unadvertised), (Effort, Unadvertised)])
        );
        assert!(config_lines(&fx).is_empty(), "{:?}", config_lines(&fx));

        // One option listed and one not: only the listed one is set.
        let (_fx, got) = apply_on("completer-effort", "model=some-model effort=high");
        assert_eq!(
            got,
            outcomes_of(&[(Model, Unadvertised), (Effort, Confirmed)])
        );
    }

    /// The conversation is open, Settings changes the effort, and the Harness refuses
    /// the next set. The wake fails with the Harness's words, the child stays
    /// attached, and `opened_on` is unchanged, so the next wake tries again.
    #[test]
    fn a_refused_live_set_fails_the_wake_and_leaves_the_open_conversation_as_it_was() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-effort-refuse-live");
            let (_, first) = session.attach(Some(&probe_key())).unwrap();
            let opened_on = |session: &Session| {
                session
                    .state
                    .lock()
                    .unwrap()
                    .sessions
                    .get(&probe_key())
                    .map(|opened| {
                        (
                            opened.id.clone(),
                            opened.opened_on.model.clone(),
                            opened.opened_on.effort.clone(),
                        )
                    })
            };
            let before = opened_on(&session);
            assert_eq!(
                before.as_ref().map(|(id, _, _)| id.as_str()),
                Some(first.as_str())
            );
            write_effort(&fx.dir, "high");
            session.inputs_applied();

            let why = session.attach(Some(&probe_key())).err().expect("refused");
            assert!(why.contains("not a level this agent takes"), "{why}");
            assert!(session.inspect().alive, "the child is still attached");
            assert_eq!(opened_on(&session), before, "opened_on moved");
            assert_eq!(config_lines(&fx), vec!["config=reasoning=high".to_string()]);
            assert_eq!(fx.count("new"), 1, "a refusal is not a new conversation");
            assert!(session.take_applied().outcomes.is_empty());

            // The next wake asks again, and is refused again.
            let again = session.attach(Some(&probe_key())).err().expect("refused");
            assert!(again.contains("not a level this agent takes"), "{again}");
            assert_eq!(config_lines(&fx).len(), 2);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    fn failures(fx: &Fixture) -> Vec<ConfigFailure> {
        fx.forwarded
            .try_iter()
            .filter_map(|forwarded| match forwarded {
                Forwarded::NotApplied(failures) => Some(failures),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn failure(
        field: crate::acp_wire::Field,
        why: NotApplied,
        tried: &str,
        restored: &str,
    ) -> ConfigFailure {
        ConfigFailure {
            field,
            why,
            tried: tried.to_string(),
            restored: restored.to_string(),
        }
    }

    fn opened_on(session: &Session) -> Option<(String, String, Option<String>)> {
        session
            .state
            .lock()
            .unwrap()
            .sessions
            .get(&probe_key())
            .map(|opened| {
                (
                    opened.id.clone(),
                    opened.opened_on.model.clone(),
                    opened.opened_on.effort.clone(),
                )
            })
    }

    /// Open on the blank defaults, then change a value the way Apply does.
    fn open_then_change(script: &str, set: impl Fn(&std::path::Path)) -> (Fixture, Session) {
        let (fx, session) = Fixture::new(script);
        session.attach(Some(&probe_key())).unwrap();
        set(&fx.dir);
        session.inputs_applied();
        (fx, session)
    }

    #[test]
    fn a_notice_says_what_did_not_apply_and_what_fidget_put_back() {
        use crate::acp_wire::Field::*;
        let said =
            |field, why, tried: &str, restored: &str| failure(field, why, tried, restored).notice();
        assert_eq!(
            said(Effort, NotApplied::Refused("not a level this agent takes".into()), "turbo", "low"),
            "Reasoning effort did not apply. You asked for \"turbo\". The Harness refused it: not a level this agent takes. Fidget put back \"low\"."
        );
        assert_eq!(
            said(Model, NotApplied::Refused("unknown model".into()), "gpt-5", ""),
            "Model did not apply. You asked for \"gpt-5\". The Harness refused it: unknown model. Fidget put back the Harness default."
        );
        assert_eq!(
            said(Model, NotApplied::Unconfirmed, "gpt-5", "some-model"),
            "Model did not apply. You asked for \"gpt-5\". The Harness answered, but its model still reads the old value. Fidget put back \"some-model\"."
        );
        assert_eq!(
            said(Effort, NotApplied::Unadvertised, "high", ""),
            "Reasoning effort did not apply. You asked for \"high\". This Harness doesn't offer a reasoning effort setting, so Fidget can't change it. Fidget put back the Harness default."
        );
        assert_eq!(
            said(Model, NotApplied::Unadvertised, "gpt-5", "x"),
            "Model did not apply. You asked for \"gpt-5\". This Harness doesn't offer a model setting, so Fidget can't change it. Fidget put back \"x\"."
        );
        // The page test draws these two sentences.
        let pinned: std::collections::BTreeMap<String, String> = serde_json::from_str(
            include_str!("../../tests/fixtures/settings-not-applied-notices.json"),
        )
        .unwrap();
        assert_eq!(
            said(
                Model,
                NotApplied::Refused("unknown model".into()),
                "gpt-5",
                "gpt-4o-mini"
            ),
            pinned["model_refused"]
        );
        assert_eq!(
            said(Effort, NotApplied::Unadvertised, "high", ""),
            pinned["effort_unadvertised"]
        );
        assert_eq!(
            said(Model, NotApplied::Unconfirmed, "", "x"),
            "Model did not apply. You asked for the Harness default. The Harness answered, but its model still reads the old value. Fidget put back \"x\"."
        );
    }

    /// A refused set reaches Settings as a failure for that field with the Harness's
    /// words, and `opened_on` stays where it was.
    #[test]
    fn a_refused_live_set_is_reported_for_its_field_and_the_notice_stays_one_line() {
        use crate::acp_wire::Field::*;
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = open_then_change("completer-effort-refuse-live", |dir| {
                write_effort(dir, "high")
            });
            let before = opened_on(&session);
            let why = session.attach(Some(&probe_key())).err().expect("refused");
            assert!(why.contains("not a level this agent takes"), "{why}");
            let want = failure(
                Effort,
                NotApplied::Refused("not a level this agent takes".into()),
                "high",
                "",
            );
            assert_eq!(failures(&fx), vec![want.clone()]);
            assert_eq!(
                session.inspect().not_applied,
                vec![NotAppliedNotice {
                    field: "effort",
                    text: want.notice()
                }]
            );
            assert_eq!(opened_on(&session), before, "opened_on moved");

            // Refused again: still one notice for the field.
            session.attach(Some(&probe_key())).err().expect("refused");
            assert_eq!(session.inspect().not_applied.len(), 1);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// An answer that keeps the old value is a failure too, and `opened_on` does not
    /// advance.
    #[test]
    fn an_unconfirmed_set_is_reported_and_does_not_advance_opened_on() {
        use crate::acp_wire::Field::*;
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) =
                open_then_change("completer-effort-stale", |dir| write_effort(dir, "high"));
            let before = opened_on(&session);
            session
                .attach(Some(&probe_key()))
                .expect("the wake goes on");
            assert_eq!(
                failures(&fx),
                vec![failure(Effort, NotApplied::Unconfirmed, "high", "")]
            );
            assert_eq!(opened_on(&session), before, "opened_on moved");
            assert_eq!(session.inspect().not_applied.len(), 1);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// A Harness with no such option cannot change the value, so Settings reports it
    /// instead of showing the value as applied.
    #[test]
    fn a_value_the_harness_has_no_option_for_is_reported_and_not_recorded() {
        use crate::acp_wire::Field::*;
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = open_then_change("happy", |dir| write_effort(dir, "high"));
            let before = opened_on(&session);
            session
                .attach(Some(&probe_key()))
                .expect("the wake goes on");
            assert_eq!(
                failures(&fx),
                vec![failure(Effort, NotApplied::Unadvertised, "high", "")]
            );
            assert_eq!(opened_on(&session), before, "opened_on moved");
            assert!(config_lines(&fx).is_empty());
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// Once Settings restores the saved value, the next wake sends no set.
    #[test]
    fn once_settings_is_put_back_the_next_wake_sends_no_set() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = open_then_change("completer-effort-refuse-live", |dir| {
                write_effort(dir, "high")
            });
            session.attach(Some(&probe_key())).err().expect("refused");
            let path = crate::settings::settings_path(session.data.as_path());
            let live = Arc::new(Mutex::new(crate::settings::Settings::load(&path)));
            crate::settings::restore_failed(&live, &path, &failures(&fx)).unwrap();

            session.inputs_applied();
            session.attach(Some(&probe_key())).expect("nothing to set");
            assert_eq!(config_lines(&fx).len(), 1, "a second set was sent");
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// Changing the field again clears its notice.
    #[test]
    fn changing_the_field_again_clears_its_notice() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (_fx, session) = open_then_change("happy", |dir| write_effort(dir, "high"));
            session
                .attach(Some(&probe_key()))
                .expect("the wake goes on");
            assert_eq!(session.inspect().not_applied.len(), 1);
            write_effort(session.data.as_path(), "low");
            session.inputs_applied();
            assert!(session.inspect().not_applied.is_empty());
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// The first wake after Apply opens the conversation, and the Harness can refuse
    /// there too. No earlier value worked, so Settings restores the Harness default.
    #[test]
    fn a_value_refused_at_open_is_reported_and_goes_back_to_the_default() {
        use crate::acp_wire::Field::*;
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-model");
            write_completer_model(&fx.dir, "nope");
            session.attach(Some(&probe_key())).err().expect("refused");
            assert_eq!(
                failures(&fx),
                vec![failure(
                    Model,
                    NotApplied::Refused("unknown model".into()),
                    "nope",
                    ""
                )]
            );
            session.shutdown();

            let (fx, session) = Fixture::new("completer-effort-reject");
            write_effort(&fx.dir, "high");
            session.attach(Some(&probe_key())).err().expect("refused");
            assert_eq!(
                failures(&fx),
                vec![failure(
                    Effort,
                    NotApplied::Refused("not a level this agent takes".into()),
                    "high",
                    ""
                )]
            );
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    /// A refused model is restored to the one that last worked, not to blank.
    #[test]
    fn a_refused_model_goes_back_to_the_one_that_worked() {
        use crate::acp_wire::Field::*;
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-model");
            write_completer_model(&fx.dir, "some-model");
            session.attach(Some(&probe_key())).unwrap();
            write_completer_model(&fx.dir, "nope");
            session.inputs_applied();
            session.attach(Some(&probe_key())).err().expect("refused");
            assert_eq!(
                failures(&fx),
                vec![failure(
                    Model,
                    NotApplied::Refused("unknown model".into()),
                    "nope",
                    "some-model"
                )]
            );
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
        });
    }

    #[test]
    fn the_probe_fails_when_the_harness_lists_no_option_to_set() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("happy");
            let then = ProbeThen::parse("effort=high").unwrap();
            assert_eq!(probe(&session, Some(&then)), 1);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
            assert!(config_lines(&fx).is_empty());
            assert_eq!(fx.count("new"), 1);
            assert_eq!(fx.count("prompt"), 2);
        });
    }

    #[test]
    fn the_probe_fails_when_the_answer_does_not_show_the_new_value() {
        crate::model::tests::with_env(None, None, None, || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-effort-stale");
            let then = ProbeThen::parse("effort=high").unwrap();
            assert_eq!(probe(&session, Some(&then)), 1);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
            // The probe has no Settings to restore the value and `opened_on` did not move,
            // so the second turn asks again.
            assert_eq!(
                config_lines(&fx),
                vec!["config=reasoning=high".to_string(); 2]
            );
        });
    }

    /// An exported `FIDGET_DIRECTOR_MODEL` wins over the Apply, so the Apply
    /// changes nothing and no set goes out. The probe was asked to prove a
    /// set, so it does not pass.
    #[test]
    fn the_probe_fails_when_an_exported_override_leaves_nothing_to_send() {
        crate::model::tests::with_env(None, None, Some("some-model"), || {
            crate::dev_flags::seed(&crate::settings::Settings::default());
            let (fx, session) = Fixture::new("completer-model");
            let then = ProbeThen::parse("model=some-model").unwrap();
            assert_eq!(probe(&session, Some(&then)), 1);
            session.shutdown();
            crate::dev_flags::seed(&crate::settings::Settings::default());
            // The one set is the open's own, from the exported value.
            assert_eq!(config_lines(&fx), vec!["config=llm=some-model".to_string()]);
            assert_eq!(fx.count("new"), 1);
        });
    }

    #[test]
    fn the_apply_block_says_what_reached_the_wire() {
        use crate::acp_wire::{Field::*, Outcome::*};
        let verdict =
            |now: &str, outcomes: &[(crate::acp_wire::Field, crate::acp_wire::Outcome)]| {
                session_verdict("fresh-id", now, &outcomes_of(outcomes))
            };
        assert_eq!(
            verdict("fresh-id", &[(Effort, Confirmed)]),
            "fresh-id (kept, values set on it)"
        );
        assert_eq!(
            verdict("fresh-id", &[(Model, Confirmed), (Effort, Confirmed)]),
            "fresh-id (kept, values set on it)"
        );
        assert_eq!(
            verdict("fresh-id", &[]),
            "fresh-id (kept, NO SET SENT: nothing changed on this conversation)"
        );
        assert_eq!(
            verdict("fresh-id", &[(Effort, Unadvertised)]),
            "fresh-id (kept, NOT SET: the Harness advertises no effort option)"
        );
        assert_eq!(
            verdict("fresh-id", &[(Model, Unadvertised), (Effort, Unadvertised)]),
            "fresh-id (kept, NOT SET: the Harness advertises no model or effort option)"
        );
        assert_eq!(
            verdict("fresh-id", &[(Effort, Unconfirmed)]),
            "fresh-id (kept, NOT CONFIRMED: effort was answered without the new value)"
        );
        assert_eq!(
            verdict("fresh-id", &[(Model, Unadvertised), (Effort, Confirmed)]),
            "fresh-id (kept, effort set; NOT SET: the Harness advertises no model option)"
        );
        assert_eq!(
            verdict("fresh-id-2", &[(Effort, Confirmed)]),
            "fresh-id-2 (NEW, the conversation was not kept)"
        );
    }

    fn then(model: &str, effort: &str) -> ProbeThen {
        ProbeThen {
            model: model.to_string(),
            effort: effort.to_string(),
        }
    }

    #[test]
    fn the_probe_configuration_names_a_model_an_effort_or_both_in_any_order() {
        assert_eq!(ProbeThen::parse("model=gpt-5"), Ok(then("gpt-5", "")));
        assert_eq!(ProbeThen::parse("effort=high"), Ok(then("", "high")));
        assert_eq!(
            ProbeThen::parse("model=gpt-5 effort=high"),
            Ok(then("gpt-5", "high"))
        );
        assert_eq!(
            ProbeThen::parse("effort=high model=gpt-5"),
            Ok(then("gpt-5", "high"))
        );
        assert_eq!(
            ProbeThen::parse("  model=gpt-5   effort=high  "),
            Ok(then("gpt-5", "high"))
        );
    }

    #[test]
    fn the_probe_configuration_refuses_what_it_cannot_read() {
        assert_eq!(
            ProbeThen::parse("models=gpt-5"),
            Err("unknown key `models`, expected model or effort".to_string())
        );
        assert_eq!(
            ProbeThen::parse("effort=high gpt-5"),
            Err("`gpt-5` has no `=`, expected model=<id> or effort=<level>".to_string())
        );
        assert_eq!(
            ProbeThen::parse("effort=low effort=high"),
            Err("`effort` is given twice".to_string())
        );
        assert_eq!(
            ProbeThen::parse("model=a model=a"),
            Err("`model` is given twice".to_string())
        );
        assert_eq!(
            ProbeThen::parse("model="),
            Err("`model=` has no value".to_string())
        );
        assert_eq!(
            ProbeThen::parse("effort=high model="),
            Err("`model=` has no value".to_string())
        );
        assert_eq!(
            ProbeThen::parse(""),
            Err("expected model=<id> and/or effort=<level>".to_string())
        );
    }

    #[test]
    fn a_bad_probe_configuration_is_exit_two_and_never_asks() {
        std::env::set_var("FIDGET_PROBE_THEN_CONFIGURE", "effort=");
        let parsed = ProbeThen::from_env();
        std::env::remove_var("FIDGET_PROBE_THEN_CONFIGURE");
        assert_eq!(parsed, Err("`effort=` has no value".to_string()));
        assert_eq!(ProbeThen::from_env(), Ok(None));
    }

    /// The probe hands a Harness that advertised `mcpCapabilities.http` the
    /// same loopback URL the app would. Without a listener of its own,
    /// `choose_mcp` fell through to a stdio shim with nothing to dial.
    #[test]
    fn the_probe_serves_the_loopback_endpoint_before_it_attaches() {
        let (fx, session) = Fixture::new("happy");
        assert_eq!(probe(&session, None), 0);
        session.shutdown();
        assert_eq!(
            fx.count("mcp=http"),
            1,
            "the fake advertised http and got the shim"
        );
        assert!(crate::mcp_http::endpoint().is_some());
    }

    /// `shutdown` kills and waits; a zero-length wait can only succeed if
    /// that wait already finished.
    #[test]
    fn the_probe_waits_for_the_child_to_be_reaped() {
        let (_fx, session) = Fixture::new("happy");
        assert_eq!(
            session.complete(&asking("hi"), &|_| {}),
            Ok(Reply::whole("Hello"))
        );
        let wire = session.current_wire().expect("attached");
        session.shutdown();
        assert!(
            wire.wait_for_exit(Duration::ZERO),
            "the wire thread outlived the reap"
        );
    }

    /// A button is an agent method with a real id. A terminal method's id, args,
    /// and env are a credential path and never ride along on the offer.
    #[test]
    fn sign_in_buttons_keep_agent_ids_and_drop_terminal_secrets() {
        use agent_client_protocol::v1::schema::{AuthMethod, AuthMethodAgent, AuthMethodTerminal};
        use std::collections::HashMap;

        let mut env = HashMap::new();
        env.insert("TOKEN".to_string(), "super-secret".to_string());
        let terminal = AuthMethod::Terminal(
            AuthMethodTerminal::new("term", "Outside")
                .args(vec!["--not-stored".to_string()])
                .env(env),
        );
        let agent = AuthMethod::Agent(AuthMethodAgent::new("chatgpt", "ChatGPT"));
        let offers = vec![
            crate::acp_wire::auth_offer(&agent),
            crate::acp_wire::auth_offer(&terminal),
        ];
        let actions = crate::acp_wire::sign_in_button(true, &offers);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].id.as_str(), "chatgpt");
        assert_eq!(actions[0].label, "ChatGPT");
        let debug = format!("{offers:?}");
        assert!(!debug.contains("--not-stored"), "{debug}");
        assert!(!debug.contains("super-secret"), "{debug}");
        // `Terminal` is the variant name, so the id `term` is what remains.
        assert!(!debug.replace("Terminal", "").contains("term"), "{debug}");

        assert!(crate::acp_wire::sign_in_button(false, &offers).is_empty());
        assert!(crate::acp_wire::sign_in_button(true, &[]).is_empty());
        assert_eq!(
            login_command("claude", &Handshake::default()),
            "claude /login"
        );

        let pi = Handshake {
            auth_methods: vec![crate::acp_wire::auth_offer(&terminal)],
            ..Default::default()
        };
        assert_eq!(
            login_command("pi", &pi),
            "npx -y pi-acp@latest --terminal-login"
        );
        assert!(crate::acp_wire::sign_in_button(true, &pi.auth_methods).is_empty());

        let blank = AuthMethod::Agent(AuthMethodAgent::new(" ", "ChatGPT"));
        assert!(
            crate::acp_wire::sign_in_button(true, &[crate::acp_wire::auth_offer(&blank)])
                .is_empty()
        );

        let two = [
            crate::acp_wire::auth_offer(&AuthMethod::Agent(AuthMethodAgent::new(
                "chatgpt", "ChatGPT",
            ))),
            crate::acp_wire::auth_offer(&AuthMethod::Agent(AuthMethodAgent::new(
                "apikey", "API Key",
            ))),
        ];
        let actions = crate::acp_wire::sign_in_button(true, &two);
        assert_eq!(
            actions
                .iter()
                .map(|action| (action.id.as_str(), action.label.as_str()))
                .collect::<Vec<_>>(),
            vec![("chatgpt", "ChatGPT"), ("apikey", "API Key")]
        );

        let codex = [
            crate::acp_wire::auth_offer(&AuthMethod::Agent(AuthMethodAgent::new(
                "api-key", "API Key",
            ))),
            crate::acp_wire::auth_offer(&AuthMethod::Agent(AuthMethodAgent::new(
                "chat-gpt", "ChatGPT",
            ))),
        ];
        let actions = crate::acp_wire::sign_in_button(true, &codex);
        assert_eq!(
            actions
                .iter()
                .map(|action| (action.id.as_str(), action.label.as_str()))
                .collect::<Vec<_>>(),
            vec![("chat-gpt", "ChatGPT")]
        );
        assert_eq!(
            login_command(
                "codex",
                &Handshake {
                    auth_methods: codex.to_vec(),
                    ..Default::default()
                }
            ),
            "codex login"
        );

        // What agy_acp_server 1.2.1 advertised. The two Google logins open the
        // browser from `authenticate`; the key and cloud methods need what
        // this app never sends.
        let antigravity = [
            ("oauth-personal", "Log in with Google"),
            ("oauth-business", "Log in with Gemini Enterprise"),
            ("gemini-api-key", "Gemini API key"),
            ("agent-platform", "Gemini Enterprise Agent Platform"),
        ]
        .map(|(id, name)| {
            crate::acp_wire::auth_offer(&AuthMethod::Agent(AuthMethodAgent::new(id, name)))
        });
        let actions = crate::acp_wire::sign_in_button(true, &antigravity);
        assert_eq!(
            actions
                .iter()
                .map(|action| (action.id.as_str(), action.label.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("oauth-personal", "Log in with Google"),
                ("oauth-business", "Log in with Gemini Enterprise"),
            ]
        );
    }

    #[test]
    fn login_command_takes_the_table_for_a_named_harness_and_the_handshake_for_a_custom_one() {
        let hint = |description: Option<&str>| Handshake {
            auth_methods: vec![crate::acp_wire::AuthOffer::Unrecognized {
                name: "ChatGPT".into(),
                description: description.map(str::to_string),
            }],
            ..Default::default()
        };
        assert_eq!(
            login_command("codex", &hint(Some("Sign in with ChatGPT"))),
            "codex login"
        );
        assert_eq!(
            login_command("x", &hint(Some("run x login"))),
            "run x login"
        );
        assert_eq!(login_command("x", &hint(None)), "ChatGPT");
        assert_eq!(
            login_command("x", &Handshake::default()),
            "x (run it once in a terminal and sign in)"
        );
    }

    /// Chat's Connect button answers with this line instead of spawning the
    /// login itself, and it answers at the moment of the pick, before any
    /// handshake. A named row without one would leave that answer a shrug.
    #[test]
    fn every_named_harness_documents_a_login_for_the_users_own_terminal() {
        for name in [
            "claude",
            "codex",
            "copilot",
            "cursor-agent",
            "goose",
            "grok",
            "hermes",
            "opencode",
            "pi",
            "antigravity",
        ] {
            assert!(launch(Some(name)).is_some(), "{name} is not a named row");
            let hint = login_hint(name);
            assert!(
                !hint.contains("run it once"),
                "{name} falls through to the unnamed hint: {hint}"
            );
            assert_eq!(hint, login_command(name, &Handshake::default()));
        }
    }

    /// `scripts/scenarios/ci/question-bubble.macos.sh` fixture. The first turn asks for
    /// permission and the Harness waits on the answer, putting the Instance in
    /// the awaiting-user state. The mark proves the ask is sent.
    #[test]
    fn scenario_asking_fixture_asks_for_permission() {
        let (fx, session) = Fixture::new("scenario-asking");
        let session = Arc::new(session);
        let id = WOKEN.to_string();
        let mut slots = crate::completer::Slots::new();
        slots.wake(
            &id,
            harness_director(&session),
            woken(Happened::Chat("hi".into())),
        );
        let ask = fx.ask();
        assert_eq!(
            fx.count("asked"),
            1,
            "scenario-asking recorded the ask mark"
        );
        assert_eq!(ask.title.as_deref(), Some("May I proceed?"));
        session.answer_permission(&ask.request, "allow");
        let answered = polled(&mut slots).expect("the first turn's answer");
        assert_eq!(said(&answered), Some("fidget\nYou answered the question."));
        assert_eq!(fx.count("replied"), 1);
        session.shutdown();
    }

    fn mcp_tmp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fidget-mcp-launch-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::write(path, []).unwrap();
    }

    fn sidecar(dir: &Path) -> PathBuf {
        dir.join(if cfg!(windows) {
            "fidget-mcp.exe"
        } else {
            "fidget-mcp"
        })
    }

    #[test]
    fn mcp_launch_prefers_an_env_file_over_a_sibling() {
        let dir = mcp_tmp("env-wins");
        let env_bin = dir.join("from-env");
        let current_exe = dir.join("fidget");
        touch(&env_bin);
        touch(&sidecar(&dir));
        touch(&current_exe);

        let launch = mcp_launch(Some(env_bin.as_path()), &current_exe).expect("env file wins");
        assert_eq!(launch.path, env_bin);
        assert!(launch.args.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_launch_falls_through_to_a_sibling_when_env_is_missing() {
        let dir = mcp_tmp("sibling");
        let current_exe = dir.join("fidget");
        let sibling = sidecar(&dir);
        touch(&sibling);
        touch(&current_exe);

        let launch = mcp_launch(None, &current_exe).expect("sibling");
        assert_eq!(launch.path, sibling);
        assert!(launch.args.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_launch_runs_the_app_binary_as_stdio_when_nothing_is_beside_it() {
        let dir = mcp_tmp("stdio");
        let current_exe = dir.join("fidget");
        touch(&current_exe);

        let launch = mcp_launch(None, &current_exe).expect("app binary");
        assert_eq!(launch.path, current_exe);
        assert_eq!(launch.args, ["--mcp-stdio"]);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_launch_returns_none_when_the_exe_is_not_the_app() {
        let dir = mcp_tmp("test-bin");
        let current_exe = dir.join("harness-unit-tests");
        touch(&current_exe);

        assert!(mcp_launch(None, &current_exe).is_none());

        let _ = std::fs::remove_dir_all(dir);
    }

    /// The MCP transport branch: the loopback server for a Harness whose ACP
    /// `initialize` advertised `mcpCapabilities.http`, and never for one that
    /// did not. A future Hermes with that bit would get the HTTP server.
    #[test]
    fn the_loopback_server_goes_only_to_a_harness_that_advertised_http_mcp() {
        let (calls, _held) = mpsc::channel();
        let endpoint = crate::mcp_http::serve(calls).expect("loopback binds");

        let http = Handshake {
            mcp_http: true,
            ..Handshake::default()
        };
        match mcp_server(&http) {
            Some(McpChoice::Http { url, authorization }) => {
                assert_eq!(url, endpoint.url);
                assert!(authorization.expose_to_code().starts_with("Bearer "));
            }
            other => panic!(
                "expected the loopback server, got {:?}",
                other.map(|c| c.label())
            ),
        }

        let stdio_only = Handshake::default();
        assert!(
            !matches!(mcp_server(&stdio_only), Some(McpChoice::Http { .. })),
            "a Harness whose initialize advertises no mcpCapabilities.http is never handed a URL"
        );
    }

    /// The stdio server is a shim that dials the app, so the choice has to
    /// carry the endpoint the shim reads, in the environment, never in the
    /// line the Action Log takes.
    #[test]
    fn the_stdio_server_is_handed_the_endpoint_in_its_environment() {
        let (calls, _held) = mpsc::channel();
        let endpoint = crate::mcp_http::serve(calls).expect("loopback binds");

        let sidecar = McpLaunch {
            path: PathBuf::from("/opt/fidget-mcp"),
            args: Vec::new(),
            env: Vec::new(),
        };
        let Some(McpChoice::Stdio(launch)) = choose_mcp(
            &Handshake::default(),
            Some(endpoint.clone()),
            Some(sidecar.clone()),
        ) else {
            panic!("no stdio server to hand over");
        };
        let value = |name: &str| {
            launch
                .env
                .iter()
                .find(|(var, _)| var == name)
                .map(|(_, value)| value.expose_to_code().to_string())
                .unwrap_or_else(|| panic!("{name} is not in the environment"))
        };
        assert_eq!(value(fidget_mcp_server::URL_VAR), endpoint.url);
        assert_eq!(
            format!("Bearer {}", value(fidget_mcp_server::TOKEN_VAR)),
            endpoint.authorization().expose_to_code()
        );
        assert!(
            !launch.line().contains(&value(fidget_mcp_server::TOKEN_VAR)),
            "the token reached the line the Action Log takes"
        );

        // No app serving loopback is a shim that fails visibly, not one
        // dialling an endpoint it invented.
        let Some(McpChoice::Stdio(unreachable)) =
            choose_mcp(&Handshake::default(), None, Some(sidecar))
        else {
            panic!("no stdio server to hand over");
        };
        assert!(unreachable.env.is_empty());
    }

    /// The preset and a custom line both spell the binary's name; `hermes`
    /// takes its servers from `session/new` and needs no file.
    #[test]
    fn only_a_cursor_agent_launch_takes_the_cursor_config() {
        assert!(takes_cursor_config(&launch(Some("cursor-agent")).unwrap()));
        assert!(takes_cursor_config(
            &launch(Some("cursor-agent acp --model gpt")).unwrap()
        ));
        assert!(!takes_cursor_config(&launch(Some("hermes")).unwrap()));
    }

    #[test]
    fn probe_missing_launcher() {
        let launch = Launch {
            name: "nope".into(),
            argv: vec!["/nonexistent/fidget-no-such-harness".into()],
        };
        match probe_launcher(&launch) {
            ProbeOutcome::NotFound => {}
            other => panic!("expected NotFound, got {other:?}"),
        }
    }

    #[test]
    fn probe_launcher_exits_nonzero() {
        let launch = Launch {
            name: "false".into(),
            argv: vec!["false".into()],
        };
        match probe_launcher(&launch) {
            ProbeOutcome::Unhealthy(failure) => {
                assert_eq!(failure.command.as_deref(), Some("false --version"));
                assert!(failure.reason.starts_with("exited with"), "{failure:?}");
            }
            other => panic!("expected Unhealthy, got {other:?}"),
        }
    }

    #[test]
    fn probe_healthy_launcher() {
        let launch = Launch {
            name: "echo".into(),
            argv: vec!["echo".into()],
        };
        match probe_launcher(&launch) {
            ProbeOutcome::Healthy => {}
            other => panic!("expected Healthy, got {other:?}"),
        }
    }

    #[test]
    fn npx_presets_probe_npx() {
        for preset in ["claude", "codex", "pi"] {
            let launch = launch(Some(preset)).unwrap();
            assert_eq!(launch.version_flag(), "--version");
            assert_eq!(launch.argv[0], "npx", "preset {preset} should probe npx");
        }
    }

    #[test]
    fn first_party_clis_probe_themselves() {
        for preset in [
            "copilot",
            "cursor-agent",
            "grok",
            "goose",
            "hermes",
            "opencode",
        ] {
            let launch = launch(Some(preset)).unwrap();
            assert_eq!(launch.version_flag(), "--version");
            assert_eq!(
                launch.argv[0], preset,
                "preset {preset} should probe its own binary"
            );
        }
    }

    #[test]
    fn antigravity_probes_with_help() {
        let launch = launch(Some("antigravity")).unwrap();
        assert_eq!(launch.version_flag(), "--help");
    }

    #[test]
    fn probe_timeout() {
        let dir = std::env::temp_dir().join(format!("fidget-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        #[cfg(unix)]
        let script = {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join("slow-launcher.sh");
            std::fs::write(&path, "#!/bin/sh\nsleep 2\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };

        #[cfg(windows)]
        let script = {
            let path = dir.join("slow-launcher.bat");
            // Not `timeout`: CI's PATH finds GNU coreutils' first, and Windows'
            // own exits at once when stdin is redirected, as the probe's is.
            std::fs::write(&path, "@echo off\nping -n 3 127.0.0.1 >nul\n").unwrap();
            path
        };

        let launch = Launch {
            name: "timeout-fixture".into(),
            argv: vec![script.to_string_lossy().to_string()],
        };
        match probe_launcher_within(&launch, Duration::from_millis(100)) {
            ProbeOutcome::Unhealthy(failure) => {
                assert_eq!(failure.reason, "timed out after 0.1s");
            }
            other => panic!("expected Unhealthy from timeout, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_timed_out_probe_kills_the_launcher_and_what_it_started() {
        let dir = std::env::temp_dir().join(format!("fidget-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("survived");

        // A grandchild writes the marker after a pause. It can only write it
        // if the timeout left it running.
        #[cfg(unix)]
        let script = {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join("hung-launcher.sh");
            let body = format!(
                "#!/bin/sh\n(sleep 2; touch '{}') &\nwait\n",
                marker.display()
            );
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };

        #[cfg(windows)]
        let script = {
            let path = dir.join("hung-launcher.bat");
            let body = format!(
                "@echo off\r\ncmd /c \"ping -n 3 127.0.0.1 >nul & echo x > \"{}\"\"\r\n",
                marker.display()
            );
            std::fs::write(&path, body).unwrap();
            path
        };

        let launch = Launch {
            name: "hung-fixture".into(),
            argv: vec![script.to_string_lossy().to_string()],
        };
        assert!(matches!(
            probe_launcher_within(&launch, Duration::from_millis(300)),
            ProbeOutcome::Unhealthy(_)
        ));
        thread::sleep(Duration::from_secs(4));
        assert!(
            !marker.exists(),
            "the launcher's child outlived the probe's timeout"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_no_output() {
        let dir = std::env::temp_dir().join(format!("fidget-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        #[cfg(unix)]
        let script = {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join("no-output.sh");
            std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };

        #[cfg(windows)]
        let script = {
            let path = dir.join("no-output.bat");
            std::fs::write(&path, "@echo off\nexit /b 0\n").unwrap();
            path
        };

        let launch = Launch {
            name: "no-output".into(),
            argv: vec![script.to_string_lossy().to_string()],
        };
        // Its own new script queues at the same first-exec gate, so the budget
        // is generous. A timeout here is not what this test asserts.
        match probe_launcher_within(&launch, Duration::from_secs(30)) {
            ProbeOutcome::Unhealthy(failure) => {
                assert_eq!(failure.reason, "produced no output");
                assert_eq!(failure.output, "");
            }
            other => panic!("expected Unhealthy from no output, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A wake after a refused probe must not start the adapter. That spawn is
    /// the hang the probe is there to stop.
    #[test]
    fn an_unhealthy_probe_does_not_let_a_wake_spawn_the_adapter() {
        let dir = std::env::temp_dir().join(format!("fidget-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("spawned");
        #[cfg(unix)]
        let script = {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join("hang.sh");
            std::fs::write(
                &path,
                format!("#!/bin/sh\ntouch \"{}\"\nexit 0\n", marker.display()),
            )
            .unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        #[cfg(windows)]
        let script = {
            let path = dir.join("hang.bat");
            std::fs::write(
                &path,
                format!(
                    "@echo off\ntype nul > \"{}\"\nexit /b 0\n",
                    marker.display()
                ),
            )
            .unwrap();
            path
        };
        let session = Session::new(
            Launch {
                name: "claude".into(),
                argv: vec![script.to_string_lossy().to_string()],
            },
            Ok(AttachCwd(dir.clone())),
            SessionDataDir::at(dir.clone()),
            silent(),
        );
        let failure = LaunchFailure {
            command: Some("npx --version".to_string()),
            reason: "timed out after 3.0s".to_string(),
            output: String::new(),
            node_check: None,
        };
        session.update_inspect(|inspect| inspect.unhealthy = Some(failure));
        let err = session.complete(&asking("hi"), &|_| {}).unwrap_err();
        assert_eq!(err, "`npx --version` timed out after 3.0s.");
        assert!(
            !marker.exists(),
            "the wake spawned the adapter after preflight refused it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `Command` looks for `npx.exe`. npm installs `npx.cmd`, so the launcher
    /// has to name that file or every Windows run is `NotFound`.
    #[cfg(windows)]
    #[test]
    fn a_cmd_stand_in_is_the_program_when_path_is_only_the_fixture() {
        let dir = std::env::temp_dir().join(format!("fidget-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("npx.cmd"), "@echo off\r\n").unwrap();
        std::fs::write(dir.join("npx.exe"), "").unwrap();
        assert_eq!(
            windows_program("npx", Some(&dir)).as_deref(),
            Some(dir.join("npx.exe").as_os_str())
        );
        std::fs::remove_file(dir.join("npx.exe")).unwrap();
        assert_eq!(
            windows_program("npx", Some(&dir)).as_deref(),
            Some(dir.join("npx.cmd").as_os_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Some installs ship only `npx.bat`. The launcher has to name that file
    /// or the Windows run is `NotFound`.
    #[cfg(windows)]
    #[test]
    fn a_bat_stand_in_is_the_program_when_the_fixture_has_only_that_file() {
        let dir = std::env::temp_dir().join(format!("fidget-bat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("npx.bat"), "@echo off\r\n").unwrap();
        assert_eq!(
            windows_program("npx", Some(&dir)).as_deref(),
            Some(dir.join("npx.bat").as_os_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
