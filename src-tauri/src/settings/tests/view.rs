//! What the Settings window shows: rows, harness state and BYO snippets.
use super::*;
#[cfg(target_os = "macos")]
use crate::consent;

/// The Command row names the same power requests the chat note does.
#[cfg(windows)]
#[test]
fn windows_command_row_names_the_power_requests() {
    use fidget_core::caffeinate::{Flag, Flags, Note};
    assert_eq!(
        Flags::all().command_label(),
        "Power requests: DISPLAY, SYSTEM"
    );
    let idle = Flags::new([Flag::Idle]).unwrap();
    assert_eq!(idle.command_label(), "Power requests: SYSTEM");
    assert!(Note::On(idle).text().ends_with("(SYSTEM)"));
}

#[test]
fn the_settings_view_never_holds_the_raw_key() {
    let settings = Settings {
        director_base_url: "https://api.x.ai".to_string(),
        director_model: "grok-4.6".to_string(),
        ..Settings::default()
    };
    // The endpoint the view prints is the resolved one, so a var exported
    // in the developer's shell would otherwise decide these two.
    model::tests::with_env(None, None, None, || {
        let view = SettingsView::from_parts(
            &settings,
            Some("You are Nim.".to_string()),
            vec!["nim".to_string()],
            Vec::new(),
            (true, "len=12 last=key1".to_string(), String::new()),
            None,
        );
        assert_eq!(view.director_base_url, "https://api.x.ai");
        assert_eq!(view.director_model, "grok-4.6");
        assert!(view.api_key_set);
        assert_eq!(view.api_key_fingerprint, "len=12 last=key1");
        assert_eq!(view.api_key_placeholder(), "Set: len=12 last=key1");
        let dump = format!("{view:?}");
        assert!(!dump.contains("sk-"), "{dump}");
    });
}

#[test]
fn the_key_placeholder_is_not_set_when_unset() {
    model::tests::with_env(None, None, None, || {
        let view = SettingsView::from_parts(
            &Settings::default(),
            None,
            Vec::new(),
            Vec::new(),
            (false, String::new(), String::new()),
            None,
        );
        assert_eq!(view.api_key_placeholder(), "Not set");
        assert!(!view.clear_key_enabled());
    });
}

#[test]
fn the_key_placeholder_is_unavailable_when_the_store_cannot_be_read() {
    model::tests::with_env(None, None, None, || {
        let view = SettingsView::from_parts(
            &Settings::default(),
            None,
            Vec::new(),
            Vec::new(),
            (false, String::new(), "keychain locked".into()),
            None,
        );
        assert!(!view.api_key_set);
        assert_eq!(view.api_key_placeholder(), "Unavailable: keychain locked");
        assert!(
            view.clear_key_enabled(),
            "Clear stays offered so a key we could not read can still be wiped"
        );
        assert_ne!(
            view.api_key_placeholder(),
            "Not set",
            "a locked store must not look like no key"
        );
    });
}

/// The window reads this snapshot, not the file, so a field that does not
/// appear here is a field the user cannot see.
#[test]
fn the_settings_view_is_what_the_window_shows() {
    let settings = Settings {
        director_enabled: false,
        proactive_wakes: false,
        do_not_disturb: true,
        sound: false,
        hidden: true,
        hide_in_fullscreen: false,
        hide_hotkey: Hotkey {
            control: true,
            option: false,
            shift: true,
            command: false,
            key: 'H',
        },
        launch_at_login: true,
        excluded_applications: vec!["1Password".to_string(), "Keychain Access".to_string()],
        character: "nim".to_string(),
        instances: Vec::new(),
        director_base_url: String::new(),
        director_model: String::new(),
        director_timeout_secs: String::new(),
        director_max_tokens: String::new(),
        director_reasoning_effort: String::new(),
        director_wake_secs: String::new(),
        harness: String::new(),
        harness_command: String::new(),
        harness_auth_retry_secs: String::new(),
        harness_turn_timeout_secs: String::new(),
        byo_harness: String::new(),
        mcp_bin: String::new(),
        harness_cwd: String::new(),
        hover_delay_ms: String::new(),
        pi_project_mcp: true,
        harness_memory: true,
        trace_frames: false,
        trace_hittest: false,
        trace_director: false,
        trace_engine: false,
        trace_bubble: false,
        director_blank: false,
        capturable: true,
        chat_ui: "minimal".into(),
        chat_appearance: ChatAppearance::System,
        language: String::new(),
        use_accessibility: true,
        use_window_names: false,
        use_input_monitoring: false,
        caffeinate_display: true,
        caffeinate_idle: true,
        caffeinate_disk: true,
        caffeinate_system: true,
        first_run_tour_shown: false,
        names_hint_dismissed: false,
    };
    let view = SettingsView::from_parts(
        &settings,
        Some("You are Nim.".to_string()),
        vec!["bmo".to_string(), "nim".to_string()],
        vec![InstanceRow {
            id: "1".to_string(),
            name: "Nim".to_string(),
            character: "nim".to_string(),
            prompt: String::new(),
        }],
        (false, String::new(), String::new()),
        None,
    );
    assert!(!view.director_enabled);
    assert!(!view.proactive_wakes);
    assert!(view.do_not_disturb);
    assert!(!view.sound);
    assert!(view.hidden);
    assert!(!view.hide_in_fullscreen);
    assert_eq!(
        view.hide_hotkey,
        match ModifierWords::current() {
            ModifierWords::Mac => "Control-Shift-H",
            ModifierWords::Linux | ModifierWords::Windows => "Ctrl-Shift-H",
        }
    );
    assert_eq!(view.excluded_text(), "1Password\nKeychain Access");
    assert_eq!(view.character, "nim");
    assert_eq!(view.last_payload.as_deref(), Some("You are Nim."));
    assert_eq!(view.installed, ["bmo", "nim"]);
    assert_eq!(view.instances[0].name, "Nim");
    assert_eq!(view.instances[0].character, "nim");
    assert!(!view.api_key_set);
    #[cfg(target_os = "macos")]
    {
        assert_eq!(
            view.consent.iter().map(|row| row.title).collect::<Vec<_>>(),
            [
                "Accessibility",
                "Window and application names",
                "Input Monitoring"
            ]
        );
        assert!(
            view.consent[0].wanted,
            "the checkbox follows settings intent, not the OS grant"
        );
        assert!(!view.consent[1].wanted);
    }
    #[cfg(target_os = "windows")]
    {
        assert_eq!(
            view.consent.iter().map(|row| row.title).collect::<Vec<_>>(),
            ["Window and Application Names"]
        );
        assert!(
            !view.consent[0].wanted,
            "the checkbox follows settings intent, not the OS grant"
        );
    }
    #[cfg(target_os = "linux")]
    {
        assert_eq!(view.consent.len(), 1);
        assert_eq!(view.consent[0].title, "Window and application names");
        assert!(!view.consent[0].wanted);
    }
    #[cfg(target_os = "macos")]
    {
        let intro = consent::pane_intro("Cursor");
        assert!(
            intro.contains("Cursor"),
            "the pane has to name the TCC row, got {:?}",
            intro
        );
    }
}

/// The window prints the endpoint the Director will use, not the file value
/// `model::resolve` throws away.
#[test]
fn the_view_shows_the_endpoint_the_env_imposes() {
    let settings = endpoint_settings();
    model::tests::with_env(
        Some("sk-env-key"),
        Some("https://api.x.ai"),
        Some("grok-4.6"),
        || {
            let view = endpoint_view(&settings);
            assert_eq!(view.director_base_url, "https://api.x.ai");
            assert_eq!(view.director_model, "grok-4.6");
            assert_eq!(view.api_key_placeholder(), "Overridden by env");
        },
    );
    model::tests::with_env(None, None, None, || {
        let view = endpoint_view(&settings);
        assert_eq!(view.director_base_url, settings.director_base_url);
        assert_eq!(view.director_model, settings.director_model);
        assert_eq!(view.api_key_placeholder(), "Not set");
    });
}

/// Every Development control the window draws finds its value in the view.
/// A missing id renders off while the switch is on, and the first click
/// sends `Some(true)`: a no-op the user reads as a dead checkbox.
#[test]
fn every_development_row_has_a_value_in_the_view() {
    model::tests::with_env(None, None, None, || {
        let view = endpoint_view(&Settings::default());
        let description = form::describe();
        let development = description
            .tabs
            .iter()
            .find(|tab| tab.title == "Development")
            .expect("the Development tab exists");

        for row in development
            .sections
            .iter()
            .flat_map(|section| &section.rows)
        {
            match row {
                form::FormRow::Checkbox { id, .. } => {
                    assert!(
                        view.development_switches.contains_key(id),
                        "{id} has no value to draw"
                    )
                }
                form::FormRow::TextField { id, .. } => {
                    assert!(
                        view.variable_texts.contains_key(id),
                        "{id} has no value to draw"
                    )
                }
                _ => {}
            }
        }
    });
}

/// The value in force, not the file's: an exported variable freezes the
/// row, so printing the file's would draw a switch off while the trace it
/// names is running.
#[test]
fn the_view_shows_the_switch_the_env_imposes() {
    model::tests::with_env(None, None, None, || {
        let off = Settings {
            trace_frames: false,
            director_timeout_secs: "45".into(),
            ..Settings::default()
        };
        std::env::set_var(dev_flags::TRACE_FRAMES.var(), "1");
        std::env::set_var(model::TIMEOUT_SECS, "7");
        let view = endpoint_view(&off);
        assert!(
            view.development_switches[form::TRACE_FRAMES_ID],
            "the exported variable wins"
        );
        assert_eq!(view.variable_texts[form::DIRECTOR_TIMEOUT_SECS_ID], "7");

        std::env::remove_var(dev_flags::TRACE_FRAMES.var());
        std::env::remove_var(model::TIMEOUT_SECS);
        let view = endpoint_view(&off);
        assert!(
            !view.development_switches[form::TRACE_FRAMES_ID],
            "the file wins with nothing exported"
        );
        assert_eq!(view.variable_texts[form::DIRECTOR_TIMEOUT_SECS_ID], "45");
    });
}

/// A limit no read site can use reads as unset, not as a number:
/// `dev_flags::seed` calls `=abc` and `=0` unset, so `model::timeout_for`
/// stays on its default.
#[test]
fn an_unusable_limit_shows_as_blank_so_the_placeholder_names_the_default() {
    model::tests::with_env(None, None, None, || {
        let file = Settings {
            director_timeout_secs: "45".into(),
            ..Settings::default()
        };
        // Empty is no override at all, so the file's 45 stands there.
        for exported in ["abc", "0", "-1", ""] {
            std::env::set_var(model::TIMEOUT_SECS, exported);
            dev_flags::seed(&file);
            let expected = match dev_flags::director_timeout_secs() {
                Some(secs) => secs.to_string(),
                None => String::new(),
            };
            let view = endpoint_view(&file);
            assert_eq!(
                view.variable_texts[form::DIRECTOR_TIMEOUT_SECS_ID],
                expected,
                "exported {exported:?}"
            );
        }
        std::env::remove_var(model::TIMEOUT_SECS);
    });
}

/// The hover delay row saves through a patch, shows what the variable
/// imposes, and reaches the overlay without a relaunch.
#[test]
fn the_hover_delay_round_trips_and_the_view_shows_the_env() {
    model::tests::with_env(None, None, None, || {
        let mut patch = SettingsPatch::default();
        assert!(patch.set_text(TextField::HoverDelayMs, "800"));
        let mut settings = Settings::default();
        apply_with_store(&mut settings, &MemoryStore::new(), patch).unwrap();
        assert_eq!(settings.hover_delay_ms, "800");
        assert_eq!(
            crate::hover_delay_ms(),
            800,
            "the overlay's next frame carries it"
        );

        let view = endpoint_view(&settings);
        assert_eq!(view.variable_texts[form::HOVER_DELAY_MS_ID], "800");

        std::env::set_var(crate::HOVER_DELAY_MS_VAR, "300");
        let view = endpoint_view(&settings);
        std::env::remove_var(crate::HOVER_DELAY_MS_VAR);
        assert_eq!(view.variable_texts[form::HOVER_DELAY_MS_ID], "300");
        dev_flags::seed(&Settings::default());
    });
}

/// The row is the AI tab's, and the window fills it from the same
/// keyed map the Development rows use, so a missing key draws blank over
/// a value that is in force.
#[test]
fn the_view_shows_the_wake_interval_the_env_imposes() {
    model::tests::with_env(None, None, None, || {
        let file = Settings {
            director_wake_secs: "300".into(),
            ..Settings::default()
        };
        let view = endpoint_view(&file);
        assert_eq!(view.variable_texts[form::DIRECTOR_WAKE_SECS_ID], "300");

        std::env::set_var(model::WAKE_SECS, "30");
        let view = endpoint_view(&file);
        assert_eq!(view.variable_texts[form::DIRECTOR_WAKE_SECS_ID], "30");
        std::env::remove_var(model::WAKE_SECS);
    });
}

#[test]
fn the_view_shows_the_working_directory_the_env_imposes() {
    model::tests::with_env(None, None, None, || {
        let file = Settings {
            harness_cwd: "/tmp/from-the-file".into(),
            ..Settings::default()
        };
        let view = endpoint_view(&file);
        assert_eq!(
            view.variable_texts[form::HARNESS_CWD_ID],
            "/tmp/from-the-file"
        );

        std::env::set_var(crate::harness::CWD, "/tmp/from-the-env");
        let view = endpoint_view(&file);
        assert_eq!(
            view.variable_texts[form::HARNESS_CWD_ID],
            "/tmp/from-the-env"
        );
        std::env::remove_var(crate::harness::CWD);
    });
}

/// The window renders the view verbatim, so the view names the chord
/// in this machine's words.
#[test]
fn the_view_shows_the_hotkey_in_this_machines_words() {
    for hotkey in [
        DEFAULT_HIDE_HOTKEY,
        Hotkey {
            control: false,
            option: false,
            shift: true,
            command: false,
            key: '1',
        },
    ] {
        let settings = Settings {
            hide_hotkey: hotkey,
            ..Settings::default()
        };
        let view = SettingsView::from_parts(
            &settings,
            None,
            Vec::new(),
            Vec::new(),
            (false, String::new(), String::new()),
            None,
        );
        let expected = match ModifierWords::current() {
            ModifierWords::Mac => "Control-Option-Command-B",
            ModifierWords::Linux => "Ctrl-Alt-Super-B",
            ModifierWords::Windows => "Ctrl-Alt-Win-B",
        };
        assert_eq!(view.hide_hotkey, expected);
    }
}

/// A notice reaches the rows of its own field only. Both Model rows hold one
/// setting, so both show it.
#[test]
fn a_notice_reaches_the_rows_of_its_field() {
    let view = |not_applied: Vec<crate::harness::NotAppliedNotice>| {
        SettingsView::from_parts(
            &Settings::default(),
            None,
            Vec::new(),
            Vec::new(),
            (false, String::new(), String::new()),
            Some(crate::harness::HarnessInspect {
                not_applied,
                ..Default::default()
            }),
        )
        .row_values()
    };
    let text = |values: &BTreeMap<String, RowValue>, id: &str| match values.get(id) {
        Some(RowValue::Text(text)) => Some(text.clone()),
        _ => None,
    };
    let clean = view(Vec::new());
    assert!(
        clean.keys().all(|key| !key.ends_with("_notice")),
        "{clean:?}"
    );

    let values = view(vec![
        crate::harness::NotAppliedNotice {
            field: "model",
            text: "Model did not apply.".to_string(),
        },
        crate::harness::NotAppliedNotice {
            field: "effort",
            text: "Reasoning effort did not apply.".to_string(),
        },
    ]);
    for id in ["director_model_notice", "harness_model_notice"] {
        assert_eq!(
            text(&values, id).as_deref(),
            Some("Model did not apply."),
            "{id}"
        );
    }
    assert_eq!(
        text(&values, "director_reasoning_effort_notice").as_deref(),
        Some("Reasoning effort did not apply.")
    );
}

/// The login command is named for the user's own terminal and nothing
/// here runs it.
#[test]
fn the_source_row_reads_the_three_attachment_states() {
    assert!(harness_state(None).contains("Not attached"));

    let attached = crate::harness::HarnessInspect {
        name: "hermes".to_string(),
        command: "hermes acp".to_string(),
        session_id: Some("sess-7".to_string()),
        alive: true,
        ..Default::default()
    };
    let line = harness_state(Some(&attached));
    assert!(line.contains("hermes attached"), "got {line:?}");
    assert!(line.contains("sess-7"), "got {line:?}");

    let unauthenticated = crate::harness::HarnessInspect {
        name: "claude".to_string(),
        command: "npx -y @agentclientprotocol/claude-agent-acp".to_string(),
        login: Some("claude /login".to_string()),
        alive: true,
        ..Default::default()
    };
    let line = harness_state(Some(&unauthenticated));
    assert!(line.contains("not authenticated"), "got {line:?}");
    assert!(line.contains("`claude /login`"), "got {line:?}");
    assert!(
        !line.to_lowercase().contains("api key") && !line.to_lowercase().contains("password"),
        "a credential is never asked for, got {line:?}"
    );
}

/// Two rows can name one Harness: the `hermes` preset and a custom
/// `hermes acp` join to the same `Launch`. Retargeting on that would kill
/// a child and open an identical one, throwing away the session with it.
#[test]
fn a_row_that_names_the_attached_harness_another_way_does_not_retarget() {
    crate::model::tests::with_harness(None, || {
        let settings = Settings {
            harness: "hermes".into(),
            ..Settings::default()
        };
        let mut patch = SettingsPatch::default();
        patch.set_text(TextField::Harness, form::HARNESS_CUSTOM);
        patch.set_text(TextField::HarnessCommand, "hermes acp");
        assert!(harness_source_changed(&settings, &patch), "the row moved");
        assert!(
            !harness_retargets(&settings, &patch),
            "the Harness behind it did not"
        );
    });
}

/// `FIDGET_HARNESS` owns the row. Clearing the file cannot drop a
/// Harness the export is still spawning.
#[test]
fn an_exported_harness_does_not_retarget_when_the_row_says_off() {
    crate::model::tests::with_harness(Some("claude"), || {
        let settings = Settings {
            harness: "claude".into(),
            ..Settings::default()
        };
        let mut patch = SettingsPatch::default();
        patch.set_text(TextField::Harness, form::HARNESS_OFF);
        assert!(!completer_retargets(&settings, &patch));
    });
}

/// The bug that mattered most: a source row naming a Harness this machine
/// has not got leaves the handle in place, and freezing the HTTP rows on
/// that presence would leave no reachable Completer at all.
#[test]
fn a_harness_that_never_started_leaves_the_http_rows_live() {
    let configured = crate::harness::HarnessInspect {
        name: "claude".to_string(),
        command: "npx -y @agentclientprotocol/claude-agent-acp".to_string(),
        alive: false,
        ..Default::default()
    };
    let line = harness_state(Some(&configured));
    assert!(
        line.contains("not running"),
        "a handle that never answered must not read as attached, got {line:?}"
    );
    assert!(
        line.contains("static weights"),
        "the line has to name what is answering instead, got {line:?}"
    );
}

/// Apply attaches on the spot and the ACP handshake takes a second or two.
/// The line shown meanwhile must not be the one for a Harness that is never
/// coming up.
#[test]
fn a_harness_mid_handshake_says_it_is_starting() {
    let starting = crate::harness::HarnessInspect {
        name: "hermes".to_string(),
        command: "hermes acp".to_string(),
        alive: false,
        initializing: true,
        ..Default::default()
    };
    let line = harness_state(Some(&starting));
    assert!(
        line.contains("is starting"),
        "the wait has to read as a wait, got {line:?}"
    );
    assert!(
        !line.contains("not running"),
        "attach is under way, so nothing here says it is not, got {line:?}"
    );
}

/// The missing launcher outranks the wait: `initializing` is cleared by the
/// same failure that sets `missing`, and a line that raced them would tell
/// the user to wait for a CLI this machine has not got.
#[test]
fn a_missing_launcher_outranks_a_handshake_in_flight() {
    let missing = crate::harness::HarnessInspect {
        name: "hermes".to_string(),
        command: "hermes acp".to_string(),
        alive: false,
        initializing: true,
        missing: Some("hermes".to_string()),
        ..Default::default()
    };
    let line = harness_state(Some(&missing));
    assert!(line.contains("not installed"), "got {line:?}");
    assert!(!line.contains("is starting"), "got {line:?}");
}

/// A missing CLI is not a child that stopped answering. The line says so in
/// words a user can act on, not an errno, and names the binary looked for,
/// since fidget bundles no Harness (ADR-0018).
#[test]
fn a_harness_this_machine_has_not_got_names_the_command_not_an_errno() {
    let missing = crate::harness::HarnessInspect {
        name: "codex".to_string(),
        command: "npx -y @agentclientprotocol/codex-acp@latest".to_string(),
        missing: Some("npx".to_string()),
        alive: false,
        ..Default::default()
    };
    let line = harness_state(Some(&missing));
    assert!(line.contains("not installed"), "got {line:?}");
    assert!(line.contains("`npx`"), "got {line:?}");
    assert!(line.contains("does not bundle `npx`"), "got {line:?}");
    assert!(
        line.contains("install it from https://nodejs.org/,"),
        "Settings names the page Chat names, got {line:?}"
    );
    assert!(
        !line.contains("bundle a Harness"),
        "should name the command, not 'a Harness', got {line:?}"
    );
    assert!(
        !line.contains("os error") && !line.to_lowercase().contains("no such file"),
        "an errno is not a sentence, got {line:?}"
    );
    assert!(
        line.contains("switch AI source to Model API"),
        "the line has to name the AI source pick that hands control back, got {line:?}"
    );
    assert!(
        line.contains("an HTTP endpoint"),
        "the line has to name Model API as the HTTP path, got {line:?}"
    );
    assert!(
        !line.contains("HTTP endpoint below"),
        "Settings already places the HTTP rows; no 'below' deixis, got {line:?}"
    );
}

/// A launcher that ran and died says how, not only that nothing runs.
#[test]
fn a_launcher_that_died_at_startup_says_why() {
    let died = crate::harness::HarnessInspect {
        name: "codex".to_string(),
        failed: Some(crate::harness::LaunchFailure {
            command: Some("npx".to_string()),
            reason: "exited before initialize, signal: 6 (SIGABRT)".to_string(),
            output: "dyld[0]: Library not loaded".to_string(),
            node_check: None,
        }),
        ..Default::default()
    };
    assert_eq!(
        harness_state(Some(&died)),
        "codex failed to start: `npx` exited before initialize, signal: 6 (SIGABRT). The fidget \
         runs on static weights until it answers."
    );
}

#[test]
fn an_unhealthy_launcher_says_why_without_endpoint_jargon() {
    let sick = crate::harness::HarnessInspect {
        name: "codex".to_string(),
        unhealthy: Some(crate::harness::LaunchFailure {
            command: Some("npx --version".to_string()),
            reason: "timed out after 3.0s".to_string(),
            output: String::new(),
            node_check: Some("node --version".to_string()),
        }),
        ..Default::default()
    };
    assert_eq!(
        harness_state(Some(&sick)),
        "codex is unhealthy: `npx --version` timed out after 3.0s. `npx` runs on Node.js: run \
         `node --version` in a terminal to check that it starts. The fidget runs on static \
         weights until it is fixed."
    );
}

/// The handle stays authoritative while set, so the live HTTP rows are a
/// way back, not a second mind (ADR-0008). The line names Model API, never
/// a relaunch.
#[test]
fn a_dead_harness_names_model_api_as_the_way_back() {
    let dead = crate::harness::HarnessInspect {
        name: "claude".to_string(),
        command: "npx -y @agentclientprotocol/claude-agent-acp".to_string(),
        alive: false,
        ..Default::default()
    };
    let line = harness_state(Some(&dead));
    assert!(
        !line.contains("next launch"),
        "nothing waits for one any more, got {line:?}"
    );
    assert!(
        line.contains("you may switch AI source at any time"),
        "the line has to invite switching AI source without Model API jargon, got {line:?}"
    );
    assert!(
        line.contains("Apply takes effect at once"),
        "the line has to say Apply is what commits the pick, got {line:?}"
    );
    assert!(
        !line.contains("HTTP endpoint"),
        "dead-handle line should not point at HTTP rows, got {line:?}"
    );
    assert!(
        !line.contains("Model API"),
        "dead-handle line should not name Model API; the AI source row is enough, got {line:?}"
    );
    assert!(
        !line.contains("is the AI brain"),
        "the dead handle is still the AI brain; the HTTP rows are not, got {line:?}"
    );
    assert!(
        !line.contains("hands the HTTP endpoint back"),
        "no harness-internal jargon, got {line:?}"
    );
}

/// `FIDGET_HARNESS=` is the kill switch; going through `env_override` would
/// drop it and spawn the saved row instead.
#[test]
fn an_exported_empty_harness_is_off_whatever_the_row_saved() {
    let saved = Settings {
        harness: "hermes".to_string(),
        ..Settings::default()
    };
    crate::model::tests::with_harness(Some(""), || {
        assert!(
            crate::harness::from_settings(saved.harness_source().as_deref()).is_none(),
            "an exported blank is Off, not a fall-through"
        );
        let view = endpoint_view(&saved);
        assert_eq!(view.harness, form::HARNESS_OFF);
        assert!(
            form::describe().frozen(form::HARNESS_ID),
            "the variable owns the row it is silencing"
        );
    });
    crate::model::tests::with_harness(None, || {
        assert_eq!(
            crate::harness::from_settings(saved.harness_source().as_deref())
                .map(|launch| launch.name),
            Some("hermes".to_string()),
            "unexported still falls through to the row"
        );
    });
}

/// A command line sitting in the source field is drawn in the row that
/// writes the *other* field, so picking the Custom entry already on screen
/// must not leave the command empty and the source Off.
#[test]
fn picking_the_custom_entry_already_shown_keeps_the_command_line() {
    crate::model::tests::with_harness(None, || {
        // What a hand-edit of the file, or an older export, leaves behind.
        let mut settings = Settings {
            harness: "grok agent stdio".to_string(),
            ..Settings::default()
        };
        let view = endpoint_view(&settings);
        assert_eq!(view.harness, form::HARNESS_CUSTOM);
        assert_eq!(
            view.variable_texts
                .get(form::HARNESS_COMMAND_ID)
                .map(String::as_str),
            Some("grok agent stdio")
        );

        let mut patch = SettingsPatch::default();
        patch.set_text(TextField::Harness, form::HARNESS_CUSTOM);
        settings.apply(patch);

        assert_eq!(settings.harness_command, "grok agent stdio");
        assert_eq!(
            settings.harness_source().as_deref(),
            Some("grok agent stdio"),
            "the pick must not be a silent Off"
        );

        // And a renderer asks before it commits at all, so the click on
        // the entry already selected writes nothing.
        assert_eq!(
            view.popup_value(form::HARNESS_ID).as_deref(),
            Some(form::HARNESS_CUSTOM)
        );
        assert_eq!(view.popup_value(form::CHARACTER_ID), Some(String::new()));
        assert_eq!(
            view.popup_value("chat_appearance").as_deref(),
            Some("System")
        );
        assert_eq!(view.popup_value("nothing_like_it"), None);
    });
}

/// A Harness credential is not logged or fingerprinted. A flag on a
/// custom command line is somewhere a token can sit, and the key beside
/// it is already fingerprinted.
#[test]
fn a_custom_command_line_is_not_logged_verbatim() {
    let mut patch = SettingsPatch::default();
    patch.set_text(
        TextField::HarnessCommand,
        "my-agent acp --token sk-live-abcdef",
    );
    let printed = format!("{patch:?}");
    assert!(
        !printed.contains("sk-live-abcdef"),
        "a token on the command line reached the log: {printed}"
    );
    assert!(
        printed.contains("my-agent"),
        "the program name is still worth reading: {printed}"
    );
    assert_eq!(command_line_debug("my-agent acp"), "my-agent +1 arg(s)");
    assert_eq!(command_line_debug("   "), "");
}

/// Every snippet carries the URL, and Copilot removes before it adds. Codex
/// exports the raw token, and Hermes shows it for pasting.
#[test]
fn every_byo_snippet_carries_the_url_and_the_raw_token() {
    for harness in form::HARNESS_PRESETS {
        let ByoRegistration {
            snippet,
            steps,
            paste_token,
        } = byo_registration(harness, "http://127.0.0.1:5051/mcp", "beef");

        assert!(
            snippet.contains("http://127.0.0.1:5051/mcp")
                || steps.contains("http://127.0.0.1:5051/mcp"),
            "{harness} must carry the URL in snippet or steps, got snippet: {snippet:?}, steps: {steps:?}"
        );

        if harness == "copilot" {
            let remove_at = snippet.find("mcp remove fidget");
            let add_at = snippet.find("mcp add");
            assert!(
                remove_at.is_some_and(|remove_at| add_at.is_some_and(|add_at| remove_at < add_at)),
                "{harness} must run `mcp remove fidget` before the add, got {snippet:?}"
            );
        }

        match harness {
            "codex" => {
                assert!(
                    snippet.contains("FIDGET_MCP_TOKEN='beef'"),
                    "codex must export raw token in FIDGET_MCP_TOKEN, got {snippet:?}"
                );
                assert!(
                    !snippet.contains("Bearer beef"),
                    "codex snippet should not contain Bearer+token directly"
                );
            }
            "hermes" => {
                assert!(
                    snippet.contains("--auth header"),
                    "hermes snippet must have --auth header, got {snippet:?}"
                );
                assert_eq!(
                    paste_token.as_deref(),
                    Some("beef"),
                    "hermes must show raw token via paste_token, got {paste_token:?}"
                );
                assert!(
                    !snippet.contains("beef"),
                    "hermes snippet should not embed the token, got {snippet:?}"
                );
            }
            "goose" | "antigravity" => {
                // No vendor registration command is verified. The catch-all
                // still hands the URL and the raw token, and the steps name
                // the Bearer header.
                assert!(
                    snippet.contains("http://127.0.0.1:5051/mcp") && snippet.contains("beef"),
                    "{harness} falls through to the URL and token pair, got {snippet:?}"
                );
                assert!(
                    steps.contains("Bearer"),
                    "{harness} steps still name the Bearer header, got {steps:?}"
                );
            }
            _ => {
                assert!(
                    snippet.contains("Bearer beef"),
                    "{harness} must carry Bearer and the token in snippet, got {snippet:?}"
                );
                assert!(
                    !snippet.contains("Bearer Bearer"),
                    "{harness} double-prefixed the token"
                );
            }
        }

        assert!(!steps.is_empty(), "{harness} needs its instructions");
    }
}

#[test]
fn the_claude_snippet_removes_before_it_adds() {
    let snippet = byo_registration("claude", "http://127.0.0.1:5051/mcp", "beef").snippet;
    let remove = snippet
        .find("claude mcp remove")
        .expect("the remove line is what makes the snippet re-runnable");
    let add = snippet.find("claude mcp add").expect("the add line");
    assert!(remove < add, "the remove must come first, got {snippet:?}");
    assert!(
        !snippet.contains("-s project"),
        "project scope writes a checked-in .mcp.json and would commit the token"
    );
    assert!(
        !snippet.contains("-s user"),
        "omit scope to use local default, got {snippet:?}"
    );
}

/// Pi pastes into a file that may already exist, so its box holds a
/// fragment and the words beside it have to say so. It should not say it
/// "starts" or "launches" the harness.
#[test]
fn the_file_fragment_harnesses_say_they_are_fragments() {
    let harness = "pi";
    let file = ".mcp.json";
    let ByoRegistration { snippet, steps, .. } =
        byo_registration(harness, "http://127.0.0.1:5051/mcp", "beef");
    assert!(
        steps.contains(file),
        "{harness} must name the file it merges into, got {steps:?}"
    );
    assert!(
        steps.contains("fragment")
            || steps.to_lowercase().contains("merge")
            || steps.to_lowercase().contains("add or update"),
        "{harness} must say it is a fragment, got {steps:?}"
    );
    let lower_steps = steps.to_lowercase();
    let lower_snippet = snippet.to_lowercase();
    assert!(
        !lower_steps.contains("starts ")
            && !lower_steps.contains(" start ")
            && !lower_steps.starts_with("start ")
            && !lower_snippet.contains(" start ")
            && !lower_snippet.starts_with("start ")
            && !lower_steps.contains("launch"),
        "{harness} must not say it starts/launches the harness, got snippet: {snippet:?}, steps: {steps:?}"
    );
}

/// Codex reads `http_headers`; it silently ignores `headers`.
#[test]
fn codex_snippet_is_cli_with_export_and_bearer_token_env_var() {
    let snippet = byo_registration("codex", "http://127.0.0.1:5051/mcp", "beef").snippet;
    assert!(
        snippet.contains("export FIDGET_MCP_TOKEN="),
        "codex must export the token env var, got {snippet:?}"
    );
    assert!(
        snippet.contains("codex mcp add"),
        "codex must use CLI add, got {snippet:?}"
    );
    assert!(
        snippet.contains("--url"),
        "codex must use --url flag, got {snippet:?}"
    );
    assert!(
        snippet.contains("--bearer-token-env-var FIDGET_MCP_TOKEN"),
        "codex must use --bearer-token-env-var, got {snippet:?}"
    );
    assert!(
        !snippet.starts_with("[mcp_servers"),
        "codex must not start with TOML fragment, got {snippet:?}"
    );
}

/// OpenCode uses flat mcp.fidget with type: remote and oauth: false,
/// not nested mcp.servers.<name> with type: http.
#[test]
fn opencode_snippet_is_cli_with_url_and_header() {
    let snippet = byo_registration("opencode", "http://127.0.0.1:5051/mcp", "beef").snippet;
    assert!(
        snippet.contains("opencode mcp add"),
        "opencode must use CLI add, got {snippet:?}"
    );
    assert!(
        snippet.contains("--url"),
        "opencode must use --url flag, got {snippet:?}"
    );
    assert!(
        snippet.contains("--header \"Authorization=Bearer"),
        "opencode must use --header with Authorization=Bearer, got {snippet:?}"
    );
    assert!(
        !snippet.starts_with("{"),
        "opencode must not start with JSON fragment, got {snippet:?}"
    );
}

/// Hermes uses CLI with --auth header and interactive token paste.
#[test]
fn hermes_snippet_is_cli_with_auth_header() {
    let ByoRegistration { snippet, steps, .. } =
        byo_registration("hermes", "http://127.0.0.1:5051/mcp", "beef");
    assert!(
        snippet.contains("hermes mcp add"),
        "hermes must use CLI add, got {snippet:?}"
    );
    assert!(
        snippet.contains("--url"),
        "hermes must use --url flag, got {snippet:?}"
    );
    assert!(
        snippet.contains("--auth header"),
        "hermes must use --auth header, got {snippet:?}"
    );
    assert!(
        !snippet.starts_with("mcp_servers:"),
        "hermes must not start with YAML fragment, got {snippet:?}"
    );
    assert!(
        steps.contains("paste the raw token"),
        "hermes instructions must mention pasting the raw token, got {steps:?}"
    );
    assert!(
        steps.contains("no `Bearer` prefix"),
        "hermes instructions must mention no Bearer prefix, got {steps:?}"
    );
}

/// A harness name the popup cannot offer - blank, `custom`, or a
/// hand-edited file - still gets the pair, because that is all any of the
/// eight templates is made of.
#[test]
fn an_unknown_harness_still_gets_the_url_and_the_token() {
    let ByoRegistration { snippet, steps, .. } =
        byo_registration("custom", "http://127.0.0.1:5051/mcp", "beef");
    assert!(snippet.contains("http://127.0.0.1:5051/mcp"));
    assert!(snippet.contains("beef"));
    assert!(!steps.is_empty());
}

/// Hermes shows the raw token separately for interactive paste. Others
/// embed it in the snippet and return no paste token.
#[test]
fn hermes_returns_separate_token_others_do_not() {
    let token = byo_registration("hermes", "http://127.0.0.1:5051/mcp", "beef").paste_token;
    assert_eq!(
        token.as_deref(),
        Some("beef"),
        "hermes must return the raw token separately"
    );

    for harness in form::HARNESS_PRESETS
        .iter()
        .filter(|name| **name != "hermes")
    {
        let token = byo_registration(harness, "http://127.0.0.1:5051/mcp", "beef").paste_token;
        assert!(
            token.is_none(),
            "{harness} must return no paste token (embeds in snippet)"
        );
    }
}

/// OpenCode does not re-read MCP mid-session and `/reload` is not shipped,
/// so the after-steps say restart OpenCode, not run `/reload`.
#[test]
fn opencode_byo_after_steps_say_restart_not_reload() {
    let steps = byo_registration("opencode", "http://127.0.0.1:5051/mcp", "beef").steps;
    assert!(
        !steps.contains("/reload"),
        "opencode steps must not mention /reload, got {steps:?}"
    );
    assert!(
        steps.to_lowercase().contains("restart"),
        "opencode steps must tell user to restart OpenCode, got {steps:?}"
    );
}

/// Hermes and Pi reload commands must stay unchanged (regression guard).
#[test]
fn hermes_and_pi_still_have_reload_commands() {
    let hermes_steps = byo_registration("hermes", "http://127.0.0.1:5051/mcp", "beef").steps;
    assert!(
        hermes_steps.contains("/reload-mcp"),
        "hermes must still mention /reload-mcp, got {hermes_steps:?}"
    );

    let pi_steps = byo_registration("pi", "http://127.0.0.1:5051/mcp", "beef").steps;
    assert!(
        pi_steps.contains("/reload"),
        "pi must still mention /reload, got {pi_steps:?}"
    );
}

#[test]
fn pi_fragment_emits_lifecycle_eager_cursor_agent_does_not() {
    let pi_snippet = byo_registration("pi", "http://127.0.0.1:5051/mcp", "beef").snippet;
    assert!(
        pi_snippet.contains(r#""lifecycle": "eager""#),
        "pi fragment must include lifecycle eager, got {pi_snippet:?}"
    );

    let cursor_snippet =
        byo_registration("cursor-agent", "http://127.0.0.1:5051/mcp", "beef").snippet;
    assert!(
        !cursor_snippet.contains("lifecycle"),
        "cursor-agent fragment must not include lifecycle key, got {cursor_snippet:?}"
    );
}

/// The Alternatively lines are what a user pastes into a config file.
#[test]
fn codex_and_opencode_steps_fill_the_url_and_the_token() {
    let codex = byo_registration("codex", "http://127.0.0.1:5051/mcp", "beef").steps;
    assert!(
        codex.contains("url = \"http://127.0.0.1:5051/mcp\""),
        "{codex:?}"
    );
    assert!(
        codex.contains("http_headers = { \"Authorization\" = \"Bearer beef\" }"),
        "{codex:?}"
    );

    let opencode = byo_registration("opencode", "http://127.0.0.1:5051/mcp", "beef").steps;
    assert!(
        opencode.contains(
            "{ \"mcp\": { \"fidget\": { \"type\": \"remote\", \"url\": \"http://127.0.0.1:5051/mcp\", \"oauth\": false, \"headers\": { \"Authorization\": \"Bearer beef\" } } } }"
        ),
        "{opencode:?}"
    );
}

/// The Instances list is this view. After a dismiss the window must
/// redraw from a view that no longer carries the gone row.
#[test]
fn a_dismissed_instance_is_gone_from_the_settings_list() {
    let settings = Settings::default();
    let remaining = vec![InstanceRow {
        id: "trump".to_string(),
        name: "Trump".to_string(),
        character: "Trump".to_string(),
        prompt: String::new(),
    }];
    let view = SettingsView::from_parts(
        &settings,
        None,
        vec!["Trump".to_string(), "Cat".to_string()],
        remaining,
        (false, String::new(), String::new()),
        None,
    );
    assert_eq!(
        view.instances
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        ["Trump"],
        "Cat must not remain after it was dismissed"
    );
}

/// The row is frozen, so the box it draws has to be the value in force —
/// in both directions, since either can disagree with the file.
#[test]
fn an_env_owned_director_reads_as_exported_in_the_window() {
    for (exported, saved) in [("off", true), ("on", false)] {
        model::tests::with_env_switch(exported, || {
            let settings = Settings {
                director_enabled: saved,
                ..Settings::default()
            };
            let view = SettingsView::from_parts(
                &settings,
                None,
                Vec::new(),
                Vec::new(),
                (false, String::new(), String::new()),
                None,
            );

            assert_eq!(
                view.director_enabled,
                exported == "on",
                "the file said {saved}, the process said {exported}"
            );
        });
    }
}

/// The variable wins at launch, so the window prints the variable's
/// Harness and the frozen row takes no edit.
#[test]
fn an_exported_harness_is_what_the_window_shows_and_what_launches() {
    let saved = Settings {
        harness: "hermes".to_string(),
        harness_command: "grok agent stdio".to_string(),
        ..Settings::default()
    };
    crate::model::tests::with_harness(Some("opencode acp"), || {
        let view = endpoint_view(&saved);
        assert_eq!(view.harness, form::HARNESS_CUSTOM);
        assert_eq!(
            view.variable_texts
                .get(form::HARNESS_COMMAND_ID)
                .map(String::as_str),
            Some("opencode acp"),
            "the command line in force is the variable's, not the file's"
        );
        let launch = crate::harness::from_settings(saved.harness_source().as_deref())
            .expect("the variable names a Harness");
        assert_eq!(launch.argv, ["opencode", "acp"]);
        assert!(
            form::describe().frozen(form::HARNESS_ID),
            "a row the variable owns takes no edit"
        );
    });
    crate::model::tests::with_harness(None, || {
        let view = endpoint_view(&saved);
        assert_eq!(view.harness, "Harness · hermes");
        assert_eq!(
            view.variable_texts
                .get(form::HARNESS_COMMAND_ID)
                .map(String::as_str),
            Some("grok agent stdio")
        );
        let launch = crate::harness::from_settings(saved.harness_source().as_deref())
            .expect("the file names a Harness");
        assert_eq!(launch.argv, ["hermes", "acp"]);
    });
}

#[test]
fn a_missing_first_party_cli_names_that_binary_not_npx() {
    let missing = crate::harness::HarnessInspect {
        name: "cursor-agent".to_string(),
        command: "cursor-agent".to_string(),
        missing: Some("cursor-agent".to_string()),
        alive: false,
        ..Default::default()
    };
    let line = harness_state(Some(&missing));
    assert!(line.contains("not installed"), "got {line:?}");
    assert!(line.contains("`cursor-agent`"), "got {line:?}");
    assert!(
        line.contains("does not bundle `cursor-agent`"),
        "got {line:?}"
    );
    assert!(
        !line.contains("`npx`"),
        "should not mention npx, got {line:?}"
    );
    assert!(
        !line.contains("bundle a Harness"),
        "should name the command, not 'a Harness', got {line:?}"
    );
}

fn endpoint_view(settings: &Settings) -> SettingsView {
    SettingsView::from_parts(
        settings,
        None,
        Vec::new(),
        Vec::new(),
        (false, String::new(), String::new()),
        None,
    )
}
