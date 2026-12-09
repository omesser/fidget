//! The chat opening, asks and forms, links, and lines that reach Chat.
use super::*;
use crate::draw_response;
use crate::tests::*;
use crate::Placed;
use crate::SpritePlacement;
use crate::CARRY_WINDOW;
use fidget_core::engine::Cue;
use fidget_core::engine::Dialogue;
use fidget_core::overlay::SpriteRect;
use std::time::Duration;

/// Production change that would fail this: `chat_ready` dropping a kept
/// turn's error, so Chat shows the typed line waiting forever.
#[test]
fn a_replayed_failed_turn_reaches_chat_with_its_error() {
    let mut log = session_log::Log::new();
    log.log_reply(
        "buddy-1",
        None,
        None,
        session_log::Failed {
            error: Some("usage".into()),
            failure: Some("Grok Build usage balance exhausted".into()),
        },
        UNIX_EPOCH,
    );
    let reply = replayed_reply(log.replay("buddy-1").remove(0));
    assert_eq!(reply.said, None);
    assert!(!reply.you);
    assert_eq!(reply.error.as_deref(), Some("usage"));
    assert_eq!(
        reply.failure.as_deref(),
        Some("Grok Build usage balance exhausted")
    );
}

/// `open_link` takes a URL from agent text. Anything but `http`, `https`
/// and `mailto` is refused whatever its case, padding or control bytes.
#[test]
fn open_link_refuses_every_scheme_but_the_three_it_opens() {
    for url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,x",
        "vbscript:msgbox(1)",
        "JaVaScRiPt:alert(1)",
        " javascript:alert(1)",
        " file:///etc/passwd",
        "java\tscript:alert(1)",
        "java\nscript:alert(1)",
        "file:\n///etc/passwd",
        "\u{1}javascript:alert(1)",
    ] {
        assert!(open_link(url.to_string()).is_err(), "{url:?} opened");
    }
}

#[test]
fn open_link_accepts_https_and_mailto_as_their_parsed_form() {
    assert_eq!(
        platform::openable("https://example.com/a b"),
        Ok("https://example.com/a%20b".to_string())
    );
    assert_eq!(
        platform::openable("mailto:oded@example.com"),
        Ok("mailto:oded@example.com".to_string())
    );
    assert_eq!(
        platform::openable("HTTPS://Example.com"),
        Ok("https://example.com/".to_string())
    );
}

/// Chat floats over the bubble while it has focus and drops to a normal
/// level when it loses it. Minimizing also takes focus, so it drops too.
#[test]
fn chat_floats_only_while_focused() {
    let chats = MinimizedChats::default();
    let focused = |on| tauri::WindowEvent::Focused(on);
    assert_eq!(chats.note("chat-a", &focused(true), || false), Some(true));
    assert_eq!(chats.note("chat-a", &focused(false), || false), Some(false));
    assert_eq!(chats.note("chat-a", &focused(false), || true), Some(false));
    let resized = tauri::WindowEvent::Resized(tauri::PhysicalSize::new(420, 560));
    assert_eq!(
        chats.note("chat-a", &resized, || false),
        None,
        "a resize leaves the level"
    );
}

/// Each owner's Chat opens once for its rows, however many arrive. B's
/// row while A's is still pending opens B's Chat, because A's Chat does
/// not draw it, and A's Chat opens again once its own rows settle.
#[test]
fn each_owners_chat_opens_once_while_its_asks_and_forms_are_pending() {
    let (a, b) = owners();
    let mut pending = Pending::default();
    assert!(pending.hold_ask(&a, &ask("1"), true, false));
    assert!(
        pending.hold_ask(&b, &ask("2"), true, false),
        "B's ask during A's opened no Chat"
    );
    assert!(
        !pending.hold_ask(&a, &ask("3"), true, false),
        "A's second ask opened A's Chat again"
    );
    assert!(
        !pending.hold_form(&b, &link("4", false), true, false),
        "B's form opened B's Chat again"
    );
    pending.settle("1");
    pending.settle("3");
    assert!(
        pending.hold_form(&a, &link("5", false), true, false),
        "A's Chat stayed opened after its last row settled"
    );
    assert!(
        !pending.hold_ask(&b, &ask("6"), true, false),
        "settling A's rows reopened B's"
    );
}

#[test]
fn a_closed_chat_holds_an_attach_notice_until_ready() {
    let mut pending = Pending::default();
    pending.hold_notice("buddy-a", "first".into());
    pending.hold_notice("buddy-a", "replaced".into());
    pending.hold_notice("buddy-b", "other".into());
    assert_eq!(
        pending.take_notices("buddy-a"),
        vec!["replaced".to_string()]
    );
    assert!(pending.take_notices("buddy-a").is_empty());
    assert_eq!(pending.take_notices("buddy-b"), vec!["other".to_string()]);
}

#[test]
fn an_open_chat_still_holds_an_attach_notice_for_ready_replay() {
    let mut pending = Pending::default();
    assert_eq!(
        route_attach_notice(&mut pending, "buddy-a", "late".into(), true),
        Some("late".to_string())
    );
    assert_eq!(
        pending.take_notices("buddy-a"),
        vec!["late".to_string()],
        "a window that is not listening yet still needs the held note"
    );
}

/// A Chat that opens after the rows arrived replays only its own Instance's
/// ask and form, plus a sign-in link no Instance owns.
#[test]
fn a_chat_that_opens_later_replays_only_its_own_asks_and_forms() {
    let (a, _) = owners();
    let mut pending = Pending::default();
    pending.asks.push((a.clone(), ask("1")));
    pending.hold_form(&a, &link("2", false), false, false);
    pending.hold_form(&Owner::EveryChat, &link("3", false), false, false);
    let replay = |label: &str| {
        let (asks, forms) = pending.drawn_in(label);
        (
            asks.map(|ask| ask.request.clone()).collect::<Vec<_>>(),
            forms.map(|form| form.request.clone()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(replay("chat-buddy-b"), (vec![], vec!["3".to_string()]));
    assert_eq!(
        replay("chat-buddy-a"),
        (
            vec!["1".to_string()],
            vec!["2".to_string(), "3".to_string()]
        )
    );
}

/// A link nobody asked for opens nothing, and the next Chat's replay still
/// draws it from `forms`. A sign-in or tool-call link opens Chat once. Do Not
/// Disturb holds it for replay, as it holds a permission ask.
#[test]
fn an_unsolicited_link_waits_for_the_next_chat_and_a_sign_in_link_opens_it() {
    let mut pending = Pending::default();
    assert!(!pending.hold_form(&Owner::EveryChat, &link("7", true), true, false));
    assert!(pending.opened.is_empty());
    assert_eq!(pending.forms.len(), 1);
    assert_eq!(pending.forms[0].1.request, "7");

    assert!(pending.hold_form(&Owner::EveryChat, &link("8", false), true, false));
    assert!(!pending.hold_form(&Owner::EveryChat, &link("9", false), true, false));
    assert_eq!(pending.forms.len(), 3);

    let mut quiet = Pending::default();
    assert!(!quiet.hold_form(&Owner::EveryChat, &link("10", false), true, true));
    assert!(quiet.opened.is_empty());
    assert_eq!(quiet.forms.len(), 1);
    assert!(!quiet.hold_form(&Owner::EveryChat, &link("11", false), false, false));
}

/// Production change that would fail this: an opening whose enabled bit
/// still matches the pre-toggle inspect.
#[test]
fn chat_opening_from_inspect_carries_configured_and_enabled() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let inspect = model::DirectorInspect {
        enabled: false,
        ..stub_inspect()
    };

    let opening = chat_opening_from(instance, &inspect, "");
    assert_eq!(opening.name, "Pip");
    assert_eq!(opening.character, "nim");
    assert!(opening.configured);
    assert!(!opening.enabled);
    assert!(opening.harness.is_none());
}

/// Production change that would fail this: an opening that says a Harness
/// is there without carrying whether it is up, which is the difference
/// between the header naming a mind and naming a hope.
#[test]
fn chat_opening_carries_the_harness_facts_the_header_names() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let inspect = model::DirectorInspect {
        harness: Some(crate::harness::HarnessInspect {
            name: "hermes".to_string(),
            session_id: Some("sess-7".to_string()),
            alive: false,
            ..Default::default()
        }),
        ..stub_inspect()
    };

    let harness = chat_opening_from(instance, &inspect, "")
        .harness
        .expect("the opening carries the attachment");
    assert_eq!(harness.name, "hermes");
    assert_eq!(harness.session.as_deref(), Some("sess-7"));
    assert!(!harness.alive, "a handle that never answered is not alive");
    assert_eq!(harness.login, None);
    assert_eq!(harness.missing, None);
}

/// Settings already names a missing launcher. Chat has to carry
/// the same fact or the header can only say `not running`.
#[test]
fn chat_opening_carries_a_missing_launcher() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let inspect = model::DirectorInspect {
        harness: Some(crate::harness::HarnessInspect {
            name: "codex".to_string(),
            missing: Some("npx".to_string()),
            alive: false,
            ..Default::default()
        }),
        ..stub_inspect()
    };

    let harness = chat_opening_from(instance, &inspect, "")
        .harness
        .expect("the opening carries the attachment");
    assert_eq!(harness.name, "codex");
    assert_eq!(harness.missing.as_deref(), Some("npx"));
    assert_eq!(harness.install.as_deref(), Some("https://nodejs.org/"));
    assert!(!harness.alive);
}

/// A launcher that died at startup reaches Chat with its reason, or the
/// landing can only say the Harness has not come up.
#[test]
fn chat_opening_carries_why_the_launcher_died() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let why = crate::harness::LaunchFailure {
        command: Some("npx -y @agentclientprotocol/codex-acp@latest".to_string()),
        reason: "exited before initialize, signal: 6 (SIGABRT)".to_string(),
        output: "dyld[0]: Library not loaded".to_string(),
        node_check: Some("node --version".to_string()),
    };
    let inspect = model::DirectorInspect {
        harness: Some(crate::harness::HarnessInspect {
            name: "codex".to_string(),
            failed: Some(why.clone()),
            ..Default::default()
        }),
        ..stub_inspect()
    };

    let harness = chat_opening_from(instance, &inspect, "")
        .harness
        .expect("the opening carries the attachment");
    assert_eq!(harness.failed, Some(why));
}

/// A launcher that failed preflight reaches Chat with the sentence, or the
/// landing can only say the Harness has not come up.
#[test]
fn chat_opening_carries_why_the_launcher_is_unhealthy() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let inspect = model::DirectorInspect {
        harness: Some(crate::harness::HarnessInspect {
            name: "claude".to_string(),
            unhealthy: Some(crate::harness::LaunchFailure {
                command: Some("npx --version".to_string()),
                reason: "exited with exit status: 1".to_string(),
                output: "npm ERR! code ENOENT".to_string(),
                node_check: Some("node --version".to_string()),
            }),
            ..Default::default()
        }),
        ..stub_inspect()
    };

    let opening = serde_json::to_value(chat_opening_from(instance, &inspect, "")).unwrap();
    assert_eq!(
        opening["harness"]["unhealthy"],
        serde_json::json!({
            "command": "npx --version",
            "reason": "exited with exit status: 1",
            "output": "npm ERR! code ENOENT",
            "node_check": "node --version",
        })
    );
}

/// The landing payload while login is still required. The fragment is the
/// button list, not a value recomputed while asserting.
#[test]
fn a_login_opening_carries_agent_sign_in_and_omits_it_otherwise() {
    use agent_client_protocol::v1::schema::{AuthMethod, AuthMethodAgent, AuthMethodTerminal};
    use std::collections::HashMap;

    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let inspect = model::DirectorInspect {
        harness: Some(crate::harness::HarnessInspect {
            name: "codex".to_string(),
            login: Some("codex login".to_string()),
            alive: true,
            ..Default::default()
        }),
        ..stub_inspect()
    };
    let mut env = HashMap::new();
    env.insert("TOKEN".to_string(), "super-secret".to_string());
    let offered = vec![
        AuthMethod::Agent(AuthMethodAgent::new("chatgpt", "ChatGPT")),
        AuthMethod::Terminal(
            AuthMethodTerminal::new("term", "Outside")
                .args(vec!["--not-stored".to_string()])
                .env(env),
        ),
    ];
    let json_of = |methods: Vec<AuthMethod>| {
        let mut found = String::new();
        crate::harness::with_sign_in_gate(Some("codex login"), methods, || {
            found = serde_json::to_string(&chat_opening_from(instance, &inspect, ""))
                .expect("opening serializes");
        });
        found
    };
    let json = json_of(offered);
    assert!(
        json.contains(r#""sign_in":[{"id":"chatgpt","label":"ChatGPT"}]"#),
        "{json}"
    );
    assert!(json.contains(r#""login":"codex login""#), "{json}");
    assert!(!json.contains("super-secret"), "{json}");
    assert!(!json.contains("--not-stored"), "{json}");

    let terminal_only = json_of(vec![AuthMethod::Terminal(AuthMethodTerminal::new(
        "term", "Outside",
    ))]);
    assert!(
        terminal_only.contains(r#""login":"codex login""#),
        "{terminal_only}"
    );
    assert!(!terminal_only.contains("\"sign_in\""), "{terminal_only}");

    let empty = json_of(vec![]);
    assert!(empty.contains(r#""login":"codex login""#), "{empty}");
    assert!(!empty.contains("\"sign_in\""), "{empty}");
}

/// The HTTP half, and the rule that guards it. A credential is never
/// drawn, and a base URL is where one hides in plain sight.
#[test]
fn chat_opening_names_the_endpoint_without_its_userinfo() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
    let instance = roster.get(&id).expect("still there");
    let inspect = model::DirectorInspect {
        host: model::host_of("https://user:sk-secret@api.openai.com/v1"),
        ..stub_inspect()
    };

    let opening = chat_opening_from(instance, &inspect, "");
    assert_eq!(opening.model, "gpt-4o-mini");
    assert_eq!(opening.host, "api.openai.com");
}

/// ADR-0012: the Prompt tab draws the two authored layers, so the opening
/// has to carry both, the Character's frozen and this Instance's own,
/// and the bound the box has to stay inside. Sending the assembled Prompt would fail this.
#[test]
fn chat_opening_carries_both_authored_layers_and_the_bound() {
    let mut roster = Roster::new();
    let character = stub_character("nim");
    let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });

    let fresh = chat_opening_layers(
        roster.get(&id).expect("spawned"),
        &stub_inspect(),
        "Nim is patient.",
        ["wave"],
        "minimal",
        ChatAppearance::System,
    );
    assert_eq!(fresh.personality, "Nim is patient.");
    assert_eq!(fresh.instance_prompt, "", "empty by default");
    assert_eq!(fresh.prompt_limit, roster::INSTANCE_PROMPT_LIMIT);
    assert!(
        fresh
            .instructions
            .contains("You may propose one of these behaviors: wave"),
        "app-level instructions are the same string the opening turn sends: {}",
        fresh.instructions
    );

    assert!(roster.set_prompt(&id, "Answer in haiku.".to_string()));
    let written = chat_opening_from(
        roster.get(&id).expect("spawned"),
        &stub_inspect(),
        "Nim is patient.",
    );
    assert_eq!(written.instance_prompt, "Answer in haiku.");
    assert_eq!(
        written.personality, "Nim is patient.",
        "the author's layer stays the package's, frozen"
    );
}

/// Blank AI empties the built-in Personality Prompt on the opening
/// the tab draws. The Instance Prompt stays, so a control run can still
/// iterate one.
#[test]
fn chat_opening_empties_personality_under_blank_ai() {
    crate::model::tests::with_env(None, None, None, || {
        let mut roster = Roster::new();
        let character = stub_character("nim");
        let id = roster.spawn(&character, "Pip".to_string(), Point { x: 10.0, y: 20.0 });
        assert!(roster.set_prompt(&id, "Answer in haiku.".to_string()));

        let off = chat_opening_layers(
            roster.get(&id).expect("spawned"),
            &stub_inspect(),
            "Nim is patient.",
            ["wave"],
            "minimal",
            ChatAppearance::System,
        );
        assert_eq!(off.personality, "Nim is patient.");
        assert_eq!(off.instance_prompt, "Answer in haiku.");
        assert!(
            off.instructions.contains("always in character"),
            "shaped openings still carry the app-level layer: {}",
            off.instructions
        );

        crate::dev_flags::seed(&settings::Settings {
            director_blank: true,
            ..settings::Settings::default()
        });
        let on = chat_opening_layers(
            roster.get(&id).expect("spawned"),
            &stub_inspect(),
            "Nim is patient.",
            ["wave"],
            "minimal",
            ChatAppearance::System,
        );
        assert_eq!(on.personality, "", "the built-in layer was emptied");
        assert_eq!(
            on.instructions, "",
            "app-level instructions were emptied with it"
        );
        assert_eq!(
            on.instance_prompt, "Answer in haiku.",
            "the Instance Prompt is still the one the user wrote"
        );
    });
}

/// Losing a line that is waiting in `happened` would answer a question
/// the user never asked and drop the one they are waiting on.
#[test]
fn a_waiting_typed_line_survives_everything_else_that_happens() {
    let mut happened = Happened::Chat("what are you standing on?".to_string());
    note_happened(&mut happened, Happened::Poke);
    note_happened(&mut happened, Happened::Perch);

    assert_eq!(
        happened,
        Happened::Chat("what are you standing on?".to_string())
    );
}

#[test]
fn with_nothing_waiting_the_latest_moment_wins() {
    let mut happened = Happened::Proactive;
    note_happened(&mut happened, Happened::Poke);
    note_happened(&mut happened, Happened::Throw);

    assert_eq!(happened, Happened::Throw);
}

/// A Summon on the right display opens Chat there, beside the sprite.
#[test]
fn chat_opens_on_the_display_the_sprite_stands_on() {
    let displays = [
        Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        },
        Rect {
            x: 1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        },
    ];
    let feet = Point {
        x: 2500.0,
        y: 1000.0,
    };
    assert_eq!(
        chat_origin(feet, &displays, CHAT_SIZE),
        Some((2596.0, 440.0))
    );
}

/// Near the right edge Chat flips to the sprite's left; no display, no answer.
#[test]
fn chat_stays_inside_the_sprites_display() {
    let display = Rect {
        x: 1920.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let feet = Point {
        x: 3800.0,
        y: 100.0,
    };
    assert_eq!(
        chat_origin(feet, &[display], CHAT_SIZE),
        Some((3800.0 - 96.0 - 420.0, 0.0))
    );
    assert_eq!(chat_origin(feet, &[], CHAT_SIZE), None);
}

/// The bar's push rides on status equality, so a source-only change is
/// one push, and its key is the stable spelling the renderer maps.
#[test]
fn the_status_names_the_animation_source_by_a_stable_key() {
    let mut frame =
        fidget_core::engine::Engine::new(Point { x: 0.0, y: 0.0 }).tick(&Default::default());
    let keys = [
        (AnimationSource::IdleLoop, "idle_loop"),
        (AnimationSource::Engine, "engine"),
        (AnimationSource::LocalDirector, "local_director"),
        (AnimationSource::AiRequested, "ai_requested"),
        (AnimationSource::AiMcp, "ai_mcp"),
        (AnimationSource::UserInvoked, "user_invoked"),
        (AnimationSource::AiFeedback, "ai_feedback"),
        (AnimationSource::Onboarding, "onboarding"),
    ];
    let mut seen = Vec::new();
    for (source, key) in keys {
        frame.animation_source = source;
        // A variant or a Left Strip draws another name than the one asked.
        let status = chat_status(&frame, "fall-left", None, false);
        let pushed = serde_json::to_value(ChatStatusPush {
            status: &status,
            wake_ms: None,
        })
        .expect("a status serializes");
        assert_eq!(pushed["source"], key, "{source:?}");
        assert!(
            !seen.contains(&status),
            "{source:?} must differ from every other source's status"
        );
        seen.push(status);
    }
    frame.animation_source = AnimationSource::Engine;
    assert!(
        chat_status(&frame, "fall", None, false) == chat_status(&frame, "fall", None, false),
        "an unchanged status is no new push"
    );
}

/// The carried line keeps the source it was said with. The same words
/// from another producer are a new pulse, since nothing deduplicates text.
#[test]
fn a_carried_line_replays_with_the_source_it_was_said_with() {
    let t0 = Instant::now();
    let at = |secs| t0 + Duration::from_secs(secs);
    let toured = Dialogue {
        text: "hi".to_string(),
        source: AnimationSource::Onboarding,
    };
    let mut spoken = None;
    draw_response(&mut spoken, Some(&said("hi")), Some(0), true, t0);
    assert_eq!(
        draw_response(&mut spoken, Some(&toured), Some(0), true, at(1)),
        Some(toured.clone()),
        "the same text again is a new pulse, and replaces the source"
    );
    assert_eq!(
        draw_response(&mut spoken, None, Some(1), true, at(2)),
        Some(toured.clone()),
        "the new owner hears the stored line with its stored source"
    );

    let mut spoken = None;
    draw_response(&mut spoken, Some(&toured), Some(0), false, t0);
    assert_eq!(
        draw_response(&mut spoken, None, Some(0), true, at(1)),
        Some(toured),
        "an unheard line keeps its source until the page listens"
    );
    let late = t0 + CARRY_WINDOW + Duration::from_secs(1);
    assert_eq!(draw_response(&mut spoken, None, Some(1), true, late), None);
}

/// A line said on one display and carried across the seam is said
/// again to the new owner, once, while it could still be showing — and
/// never to the owner that already heard it.
#[test]
fn a_line_crosses_the_seam_with_the_sprite_once_and_only_while_fresh() {
    let t0 = Instant::now();
    let mut spoken = None;

    assert_eq!(
        draw_response(
            &mut spoken,
            Some(&said("Yare yare daze.")),
            Some(0),
            true,
            t0
        )
        .map(|line| line.text)
        .as_deref(),
        Some("Yare yare daze."),
        "the pulse itself goes to the owner of the tick"
    );
    assert_eq!(
        draw_response(
            &mut spoken,
            None,
            Some(0),
            true,
            t0 + Duration::from_secs(1)
        ),
        None,
        "the same owner is not told twice"
    );
    assert_eq!(
        draw_response(
            &mut spoken,
            None,
            Some(1),
            true,
            t0 + Duration::from_secs(2)
        )
        .map(|line| line.text)
        .as_deref(),
        Some("Yare yare daze."),
        "mid-reading, the new owner is told the line"
    );
    assert_eq!(
        draw_response(
            &mut spoken,
            None,
            Some(1),
            true,
            t0 + Duration::from_secs(3)
        ),
        None,
        "and then not again while it stays there"
    );
    assert_eq!(
        draw_response(
            &mut spoken,
            None,
            Some(0),
            true,
            t0 + CARRY_WINDOW + Duration::from_secs(1)
        ),
        None,
        "a line older than any reading window is not resurrected by a crossing"
    );

    let mut spoken = None;
    draw_response(&mut spoken, Some(&said("first")), Some(0), true, t0);
    assert_eq!(
        draw_response(
            &mut spoken,
            Some(&said("second")),
            Some(0),
            true,
            t0 + Duration::from_secs(1)
        )
        .map(|line| line.text)
        .as_deref(),
        Some("second"),
        "a new line replaces the remembered one"
    );
    assert_eq!(
        draw_response(
            &mut spoken,
            None,
            Some(1),
            true,
            t0 + Duration::from_secs(2)
        )
        .map(|line| line.text)
        .as_deref(),
        Some("second"),
        "and it is the new line that crosses"
    );
}

/// Production change that would fail this: a reply line pulsed to an
/// overlay page that isn't listening yet and never pulsed again (#2037).
#[test]
fn a_reply_said_before_the_page_listens_is_shown_once_it_listens() {
    let t0 = Instant::now();
    let at = |secs| t0 + Duration::from_secs(secs);
    let mut spoken = None;
    assert_eq!(
        draw_response(&mut spoken, Some(&said("hi")), Some(0), false, t0),
        None
    );
    assert_eq!(
        draw_response(&mut spoken, None, Some(0), false, at(1)),
        None
    );
    assert_eq!(
        draw_response(&mut spoken, None, Some(0), true, at(2))
            .map(|line| line.text)
            .as_deref(),
        Some("hi")
    );
    assert_eq!(draw_response(&mut spoken, None, Some(0), true, at(3)), None);

    let mut spoken = None;
    draw_response(&mut spoken, Some(&said("hi")), Some(0), false, t0);
    let late = t0 + CARRY_WINDOW + Duration::from_secs(1);
    assert_eq!(
        draw_response(&mut spoken, None, Some(0), true, late),
        None,
        "a page that listens after the line would have expired never shows it"
    );
}

#[test]
fn dialogue_reaches_bubble_under_dnd() {
    let t0 = Instant::now();
    let mut spoken = None;

    let dialogue = draw_response(&mut spoken, Some(&said("hello there")), Some(0), true, t0);

    assert_eq!(
        dialogue.map(|line| line.text).as_deref(),
        Some("hello there"),
        "under DND, dialogue still reaches draw_response and the bubble"
    );
}

/// Every overlay is told about every Instance, and only the
/// one that owns the bubble is told the line, the indicator and the cue.
#[test]
fn only_the_bubble_owner_is_told_the_line_the_indicator_and_the_cue() {
    let left = Rect {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let right = Rect { x: 1920.0, ..left };
    let placed = Placed {
        id: "one".to_string(),
        character: "bmo".to_string(),
        sprite: SpriteRect {
            x: 2000,
            y: 400,
            scale: 2,
        },
        width: 128,
        height: 128,
        animation: "idle".to_string(),
        frame_index: 0,
        mirror: 1,
        dialogue: Some("Yare yare daze.".to_string()),
        thinking: true,
        asking: true,
        hovered: true,
        menu_open: true,
        cue: Some(Cue::Drop),
        contact: Some(fidget_core::engine::RippleContact {
            point: fidget_core::engine::Point {
                x: 2064.0,
                y: 528.0,
            },
            normal: fidget_core::engine::Point { x: 0.0, y: -1.0 },
        }),
        owner: Some(1),
        qm: None,
        possessed: true,
        paused: false,
        charge: None,
        digits: vec!["nod-off".to_string(), "wave".to_string()],
        mask: fidget_core::overlay::AlphaMask::from_png(PATCHY, 128)
            .expect("the 2x2 fixture decodes"),
    };

    let owner = SpritePlacement::new(&placed, right, 1);
    assert_eq!(
        owner.digits,
        ["nod-off".to_string(), "wave".to_string()],
        "the card numbers the list the shell mapped"
    );
    assert_eq!(owner.dialogue.as_deref(), Some("Yare yare daze."));
    assert!(owner.thinking);
    assert!(owner.asking);
    assert!(owner.bubble);
    assert_eq!(owner.cue, Some("drop"));
    assert_eq!(
        (owner.ripple_x, owner.ripple_y, owner.ripple_normal),
        (
            Some(144),
            Some(528),
            Some(fidget_core::engine::Point { x: 0.0, y: -1.0 })
        ),
        "the ripple under the feet, in the owner's coordinates"
    );

    let elsewhere = SpritePlacement::new(&placed, left, 0);
    assert!(
        elsewhere.digits.is_empty(),
        "one card, on the display that owns the bubble"
    );
    assert_eq!(elsewhere.dialogue, None, "no line to latch off the owner");
    assert!(!elsewhere.thinking, "no indicator to arm off the owner");
    assert!(
        !elsewhere.asking,
        "one pointer to Chat, not one per display"
    );
    assert!(!elsewhere.bubble);
    assert_eq!(elsewhere.cue, None, "or the cue sounds once per display");
    assert_eq!(
        (
            elsewhere.ripple_x,
            elsewhere.ripple_y,
            elsewhere.ripple_normal
        ),
        (None, None, None),
        "and its ripple is drawn once"
    );
    assert!(
        owner.hovered,
        "the overlay that draws the pill hears the cursor"
    );
    assert!(
        !elsewhere.hovered,
        "or a second display opens its own pill and takes the keyboard"
    );
    assert!(owner.menu_open, "the pill's overlay knows the menu is open");
    assert!(!elsewhere.menu_open, "like the hover it suspends");

    assert_eq!(
        (elsewhere.animation, elsewhere.frame_index, elsewhere.mirror),
        (owner.animation, owner.frame_index, owner.mirror),
        "both draw the same art"
    );
    assert_eq!(
        (owner.x, elsewhere.x),
        (80, 2000),
        "each in its own overlay's coordinates, so the halves meet on the seam"
    );
}

/// A typed draft is never lost on a crossing: it rides with the Instance,
/// and only the overlay that owns the bubble is told it, like the line.
#[test]
fn only_the_bubble_owner_is_told_the_draft() {
    let left = Rect {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let right = Rect { x: 1920.0, ..left };
    let draft = fidget_core::quick_message::QmDraft {
        text: "half a thought".to_string(),
        focused: true,
    };
    let placed = Placed {
        id: "one".to_string(),
        character: "bmo".to_string(),
        sprite: SpriteRect {
            x: 2000,
            y: 400,
            scale: 2,
        },
        width: 128,
        height: 128,
        animation: "idle".to_string(),
        frame_index: 0,
        mirror: 1,
        dialogue: None,
        thinking: false,
        asking: false,
        hovered: false,
        menu_open: false,
        cue: None,
        contact: None,
        owner: Some(1),
        qm: Some(draft.clone()),
        possessed: false,
        paused: false,
        charge: None,
        digits: Vec::new(),
        mask: fidget_core::overlay::AlphaMask::from_png(PATCHY, 128)
            .expect("the 2x2 fixture decodes"),
    };

    assert_eq!(SpritePlacement::new(&placed, right, 1).qm, Some(&draft));
    assert_eq!(
        SpritePlacement::new(&placed, left, 0).qm,
        None,
        "one pill, on the display that owns the bubble"
    );
}

/// Asserted on the serialized payload, because the webview reads the wire
/// shape and not the struct. Production change that would fail this:
/// sending a bare flag again, so the surface cannot name the cause.
#[test]
fn a_preempted_typed_question_carries_the_wake_that_took_its_slot() {
    let poked = serde_json::to_value(cancelled_caret(true, &Happened::Poke).unwrap())
        .expect("a ChatReply should serialize");
    assert_eq!(poked["superseded_by"], "poked");
    assert!(poked["said"].is_null(), "a cancelled caret said nothing");

    let asked_again = serde_json::to_value(
        cancelled_caret(true, &Happened::Chat("and another thing".to_string())).unwrap(),
    )
    .expect("a ChatReply should serialize");
    assert_eq!(asked_again["superseded_by"], "spoken to");
}

/// The half a careless fix breaks. A poke or a proactive wake opened no
/// question on the Chat surface, so a notice there answers nobody.
#[test]
fn an_ambient_turn_superseded_by_another_wake_tells_chat_nothing() {
    assert!(cancelled_caret(false, &Happened::Proactive).is_none());
    assert!(cancelled_caret(false, &Happened::Poke).is_none());
}

fn link(request: &str, waits: bool) -> harness::ElicitationForm {
    harness::ElicitationForm {
        request: request.to_string(),
        message: "Authenticate with MCP server linear".to_string(),
        field: String::new(),
        options: Vec::new(),
        url: Some("https://example.test/oauth".to_string()),
        waits,
    }
}

fn owners() -> (Owner, Owner) {
    (
        Owner::Instance("buddy-a".to_string()),
        Owner::Instance("buddy-b".to_string()),
    )
}

fn ask(request: &str) -> harness::PermissionAsk {
    harness::PermissionAsk {
        request: request.to_string(),
        title: None,
        kind: None,
        content: Vec::new(),
        marks: Vec::new(),
        input: None,
        locations: Vec::new(),
        options: Vec::new(),
    }
}

fn said(text: &str) -> Dialogue {
    Dialogue {
        text: text.to_string(),
        source: AnimationSource::AiRequested,
    }
}

fn row(id: &str, character: &str) -> InstanceRow {
    InstanceRow {
        id: id.into(),
        name: id.into(),
        character: character.into(),
        prompt: String::new(),
    }
}

fn names() -> BTreeMap<String, Vec<String>> {
    BTreeMap::from([
        (
            "cat".to_string(),
            vec!["nod".to_string(), "wave".to_string()],
        ),
        ("mute".to_string(), Vec::new()),
    ])
}

/// Sync commands run on the main thread. This one must stay async so a
/// keychain prompt cannot freeze Chat and the character.
fn select_harness_returns_a_future(
    harness: String,
    instance: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, SettingsState>,
) {
    let fut = select_harness(harness, instance, app, state);
    fn assert_send<T: Send>(_: &T) {}
    assert_send(&fut);
    let _: &dyn std::future::Future<Output = Result<String, String>> = &fut;
}

#[test]
fn a_listed_instance_declares_its_characters_behaviors() {
    let rows = [row("a", "mute"), row("b", "cat")];
    assert_eq!(declared_behaviors(&rows, &names(), "b"), ["nod", "wave"]);
}

#[test]
fn an_unlisted_instance_declares_no_behaviors() {
    let rows = [row("a", "cat")];
    assert_eq!(declared_behaviors(&rows, &names(), "a"), ["nod", "wave"]);
    assert!(declared_behaviors(&rows, &names(), "zzz").is_empty());
}

#[test]
fn a_character_without_behaviors_declares_none() {
    let rows = [row("a", "mute"), row("b", "unknown"), row("c", "cat")];
    assert_eq!(declared_behaviors(&rows, &names(), "c"), ["nod", "wave"]);
    assert!(declared_behaviors(&rows, &names(), "a").is_empty());
    assert!(declared_behaviors(&rows, &names(), "b").is_empty());
}

#[test]
fn the_harness_selection_command_leaves_the_main_thread() {
    let _ = select_harness_returns_a_future as fn(_, _, _, _);
}

mod chat_opening_fanout_tests {
    use super::fan_out_chat_opening;

    fn deliver(open: &[&str]) -> Vec<(String, &'static str)> {
        let mut got = Vec::new();
        fan_out_chat_opening(
            "chat-bmo",
            |label| open.contains(&label),
            |label, event| got.push((label.to_string(), event)),
        );
        got
    }

    #[test]
    fn every_open_overlay_receives_chat_opening() {
        assert_eq!(
            deliver(&["overlay-0", "overlay-1"]),
            vec![
                ("chat-bmo".to_string(), "chat-opening"),
                ("overlay-0".to_string(), "chat-opening"),
                ("overlay-1".to_string(), "chat-opening"),
            ]
        );
    }

    #[test]
    fn a_missing_overlay_stops_the_scan() {
        assert_eq!(
            deliver(&["overlay-1"]),
            vec![("chat-bmo".to_string(), "chat-opening")]
        );
    }
}
