//! The fixture Harness (`fake_acp_agent`) and the helpers the topic tests share.
use super::*;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fidget_core::director::{
    Completer, Context, Happened, ModelDirector, Reply, Wake, WakeRequest,
};
use fidget_core::engine::BehaviorProposal;
use serde_json::{json, Value};

use crate::acp_wire::{Event, Handshake, McpChoice, McpLaunch, OpenError, TurnError, Wire};
use crate::action_log;
use crate::harness::probe::{probe_key, ProbeThen};
#[cfg(unix)]
use crate::harness::process::apply_isolation;
use crate::harness::session::CANCELLED;

mod launch;
mod live_set;
mod probe;
mod process;
mod saved;
mod session;
mod sign_in;
mod stream;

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
    let Some(addr) =
        std::env::args().find_map(|arg| arg.strip_prefix("release=").map(|addr| addr.to_string()))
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
        eprintln!("dyld[0]: Library not loaded: /opt/homebrew/opt/llhttp/lib/libllhttp.9.3.dylib");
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
                    let mut options = completer_config_options(script).unwrap_or_else(|| json!([]));
                    // ACP answers with the whole list at its new value. The
                    // stale script answers Ok and keeps the old one.
                    if script != "completer-effort-stale" {
                        for option in options.as_array_mut().into_iter().flatten() {
                            if option["id"] == json!(config_id) {
                                option["currentValue"] = json!(value);
                            }
                        }
                    }
                    say(json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": options}}));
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
                if outcome == "selected" && script != "permission-stall" && script != "crosstalk" {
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
            let cwd =
                std::env::temp_dir().join(format!("fidget-harness-cwd-{}", uuid::Uuid::new_v4()));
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
                    Forwarded::Restored(_) | Forwarded::Notice { .. } | Forwarded::AttachSettled,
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
                    Forwarded::Restored(_) | Forwarded::Notice { .. } | Forwarded::AttachSettled,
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

const BALANCE_EXHAUSTED: &str =
    "Internal error: API error (status 402 Payment Required): Grok Build usage balance exhausted";

fn surface_tick(session: &Arc<Session>) -> (Duration, Vec<SignIn>) {
    use fidget_core::character::{
        Character, CursorReaction, GravityScale, DEFAULT_IDLE_GESTURE_EVERY_S, DEFAULT_MODEL_BASE,
        DEFAULT_MODEL_POWER, DEFAULT_SLEEP_AFTER_S, DEFAULT_SLEEP_FOR_S,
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

/// `Empty` means `complete` has not returned. A queued signal means the
/// caller has already finished.
fn assert_caller_still_pending(returned: &mpsc::Receiver<()>) {
    assert!(
        matches!(returned.try_recv(), Err(mpsc::TryRecvError::Empty)),
        "the caller returned before shutdown was accepted"
    );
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

fn then(model: &str, effort: &str) -> ProbeThen {
    ProbeThen {
        model: model.to_string(),
        effort: effort.to_string(),
    }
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
