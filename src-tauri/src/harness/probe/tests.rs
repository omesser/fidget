//! `--probe-harness`: its exit codes, header lines and the settings it applies.
use super::*;
use crate::harness::tests::*;
use crate::harness::{launch, Launch};
use fidget_core::director::{Completer, Reply};
use serde_json::json;
use std::time::Duration;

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

#[test]
fn probe_layout_isolates_the_store_and_keeps_production_cwd() {
    crate::model::tests::with_env(None, None, None, || {
        let target = Target::from_settings(Some("hermes"), "").unwrap();
        let session = Session::new(target.launch, target.cwd, SessionDataDir::probe(), silent());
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

    reset_probe_settings(session.data.as_path(), true);
    assert_eq!(
        session.memory_line(),
        "setting on, Fidget passes no switch. Fidget has none for this setting on this Harness"
    );

    reset_probe_settings(session.data.as_path(), false);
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
        reset_probe_settings(session.data.as_path(), false);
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
    let verdict = |now: &str, outcomes: &[(crate::acp_wire::Field, crate::acp_wire::Outcome)]| {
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
