//! What the session stream forwards to the Chat surface and the Action Log.
use super::*;
use crate::acp_wire::{ElicitationForm, PlanStep};
use crate::harness::tests::*;
use fidget_core::director::{Completer, Reply, WakeRequest};
use fidget_core::engine::BehaviorProposal;
use std::sync::mpsc;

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
