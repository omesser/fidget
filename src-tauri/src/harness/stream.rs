//! What the session stream says, into the Action Log and on to the Chat
//! surface.

use super::attached;
use super::launch::{install_page, Launch, LaunchFailure};
use super::session::{Asker, Forward, Forwarded, InboundWake, LiveCall, Owner};
use crate::acp_wire::Event;
use crate::action_log;
use fidget_core::director::Wake;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;

/// What the session stream said, into the Action Log, and a permission
/// request on to the Chat surface. Runs on the wire thread.
pub(super) fn note_event(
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
pub(super) fn parsed_fields(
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
pub(super) fn wake_kind(reactive: bool) -> &'static str {
    if reactive {
        "reactive"
    } else {
        "proactive"
    }
}

/// A launcher that ran and was gone before `initialize`. `npx` is Node.js, and
/// a Node.js that cannot start (a broken Homebrew link) dies exactly here.
pub(super) fn exited(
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

pub(super) fn not_authenticated(command: &str) -> String {
    format!("harness not authenticated: run `{command}`")
}

/// A Harness is the user's to install and never ours to ship, so
/// the only fix is one the user makes outside the app, the same shape as
/// `not_authenticated` and for the same reason.
pub(super) fn not_installed(command: &str) -> String {
    let install_hint = install_page(command)
        .map(|(product, url)| format!(" Install {product} from {url}."))
        .unwrap_or_default();
    format!("`{command}` is not installed; Fidget does not bundle a Harness.{install_hint}")
}
