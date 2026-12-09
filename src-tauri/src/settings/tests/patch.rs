//! What a Settings draft turns into: patches, staged keys and frozen rows.
use super::*;
use crate::settings::patch::*;
use crate::settings::session::{
    chat_surface_reloads, completer_retargets, harness_retargets, language_requires_new_session,
};

/// The window toggles one field at a time, and the mute has to land
/// without a restart, so the patch is the whole path.
#[test]
fn a_patch_can_mute_and_unmute() {
    let mut settings = Settings::default();
    settings.apply(SettingsPatch {
        sound: Some(false),
        ..SettingsPatch::default()
    });
    assert!(!settings.sound);
    settings.apply(SettingsPatch {
        sound: Some(true),
        ..SettingsPatch::default()
    });
    assert!(settings.sound);
}

/// A patch that would clear every flag leaves the flags alone. Other fields
/// in it still apply, and a hand-edited all-false file still loads.
#[test]
fn a_patch_cannot_clear_the_last_caffeinate_flag() {
    let mut settings = Settings {
        caffeinate_display: false,
        caffeinate_idle: false,
        caffeinate_disk: false,
        ..Settings::default()
    };
    settings.apply(SettingsPatch {
        caffeinate_system: Some(false),
        sound: Some(false),
        ..SettingsPatch::default()
    });
    assert!(settings.caffeinate_system);
    assert!(!settings.sound);

    settings.apply(SettingsPatch {
        caffeinate_display: Some(true),
        caffeinate_system: Some(false),
        ..SettingsPatch::default()
    });
    assert!(settings.caffeinate_display);
    assert!(!settings.caffeinate_system);

    let path = temp_path();
    fs::write(
        &path,
        r#"{"caffeinate_display":false,"caffeinate_idle":false,"caffeinate_disk":false,"caffeinate_system":false}"#,
    )
    .expect("write");
    let loaded = Settings::load(&path);
    assert!(
        !loaded.caffeinate_display
            && !loaded.caffeinate_idle
            && !loaded.caffeinate_disk
            && !loaded.caffeinate_system
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn apply_ignores_the_api_key_patch_on_the_file() {
    let mut settings = Settings::default();
    settings.apply(SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some("https://api.x.ai".to_string()),
            director_model: Some("grok-4.6".to_string()),
            director_api_key: Some("sk-should-not-land".to_string()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    });
    assert_eq!(settings.director_base_url, "https://api.x.ai");
    assert_eq!(settings.director_model, "grok-4.6");
    let path = temp_path();
    settings.save(&path).expect("save");
    let text = fs::read_to_string(&path).expect("read");
    assert!(!text.contains("sk-should-not-land"), "{text}");
    let _ = fs::remove_file(&path);
}

#[test]
fn settings_patch_debug_omits_the_raw_key() {
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_api_key: Some("sk-super-secret-key".into()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    let dump = format!("{patch:?}");
    assert!(
        !dump.contains("sk-super-secret-key"),
        "Debug must not echo the key: {dump}"
    );
    assert!(
        dump.contains(&model::key_fingerprint("sk-super-secret-key")),
        "Debug should name the fingerprint: {dump}"
    );
}

/// A frozen field shows what the variable imposes, so its text differs from
/// the file and must not read as dirty. Tested through the description both
/// windows build from.
#[test]
fn a_frozen_row_never_applies_even_when_its_text_differs() {
    model::tests::with_env(None, Some("https://env.example"), None, || {
        let view = director_view(false);
        let description = form::describe();
        assert!(
            description.frozen(form::DIRECTOR_BASE_URL_ID),
            "precondition: the variable owns the URL row"
        );
        let draft = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_base_url": "https://typed.example", "director_model": "grok-4.6" }),
        );
        let patch = draft
            .patch(&view)
            .expect("the model row is still the user's");
        assert!(patch.completer.director_base_url.is_none());
        assert_eq!(patch.completer.director_model.as_deref(), Some("grok-4.6"));
    });
}

/// Cancel builds no patch at all — it is `refresh()`. What this pins is
/// the state it leaves behind: a blank field is untouched, not a delete.
#[test]
fn a_cancelled_key_never_reaches_a_patch() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        let typed = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_api_key": "sk-typed-then-cancelled" }), // pragma: allowlist secret
        );
        assert!(
            typed.patch(&view).is_some(),
            "precondition: a typed key is dirty"
        );
        // What Cancel leaves behind: the blank field a redraw writes.
        let after_cancel =
            AiDraft::drawn(&description, serde_json::json!({ "director_api_key": "" }));
        assert!(
            after_cancel.patch(&view).is_none(),
            "a key never typed is not a delete"
        );
    });
}

#[test]
fn a_staged_clear_deletes_the_stored_key() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        let patch = AiDraft::drawn(&description, serde_json::json!({ "clear_key": true }))
            .patch(&view)
            .expect("a staged clear is dirty");
        assert_eq!(patch.completer.director_api_key.as_deref(), Some(""));
    });
}

/// Nothing to clear is nothing to apply: the buttons would otherwise
/// offer a delete of a key that is not there.
#[test]
fn a_staged_clear_on_an_unset_key_is_not_a_change() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(false);
        assert!(!view.clear_key_enabled(), "precondition: no key is stored");
        let description = form::describe();
        let draft = AiDraft::drawn(&description, serde_json::json!({ "clear_key": true }));
        assert!(draft.patch(&view).is_none());
    });
}

/// Clear key blanks the field, so text in it afterwards is the later
/// intent.
#[test]
fn a_typed_key_beats_a_staged_clear() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        let patch = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_api_key": "sk-typed-after-clear", "clear_key": true }), // pragma: allowlist secret
        )
        .patch(&view)
        .expect("a typed key is dirty");
        assert_eq!(
            patch.completer.director_api_key.as_deref(),
            Some("sk-typed-after-clear")
        );
    });
}

/// A redraw asks per field, not per tab. Freezing the whole tab on a
/// typed key would hold stale endpoint text on screen, and Apply would
/// write it back.
#[test]
fn a_typed_key_stages_the_key_alone() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        let patch = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_api_key": "sk-typed" }), // pragma: allowlist secret
        )
        .patch(&view);
        let mut key = SettingsPatch::default();
        key.completer.director_api_key = Some("sk-typed".into());
        assert_eq!(patch, Some(key));
    });
}

/// A typed edit reads as staged, so the redraw that follows an app
/// switch or any `SettingsOp` leaves it where the user left it.
#[test]
fn a_typed_endpoint_edit_survives_a_redraw() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        let draft = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_base_url": "https://api.x.ai" }),
        );
        let mut url = SettingsPatch::default();
        url.completer.director_base_url = Some("https://api.x.ai".into());
        assert_eq!(draft.patch(&view), Some(url));
    });
}

#[test]
fn a_clean_tab_has_nothing_to_apply() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        let draft = AiDraft::live(&description);
        assert!(
            draft.patch(&view).is_none(),
            "a clean tab is what disables both buttons"
        );
    });
}

/// A source pick is the same batch as the endpoint. Apply is the
/// one patch, and Cancel is a draft that matches live state again.
#[test]
fn a_picked_source_is_one_apply_patch() {
    crate::model::tests::with_harness(None, || {
        let view = director_view(false);
        let description = form::describe();
        let draft = AiDraft::drawn(
            &description,
            serde_json::json!({ "harness": "Harness · opencode" }),
        );
        let patch = draft.patch(&view).expect("a pick is dirty");
        assert_eq!(patch.completer.harness.as_deref(), Some("opencode"));
        assert!(patch.completer.director_base_url.is_none());
        assert!(
            completer_retargets(&endpoint_settings(), &patch),
            "Apply has to retarget once, not the pick"
        );
        let cancelled = AiDraft::live(&description);
        assert!(cancelled.patch(&view).is_none());
        assert!(!completer_retargets(
            &endpoint_settings(),
            &SettingsPatch::default()
        ));
    });
}

/// The variable owns the source pick, so Apply must not write a title the
/// launch would throw away.
#[test]
fn a_frozen_source_never_applies() {
    crate::model::tests::with_harness(Some("claude"), || {
        let view = director_view(false);
        let description = form::describe();
        assert!(
            description.frozen(form::HARNESS_ID),
            "precondition: the variable owns the source row"
        );
        let draft = AiDraft::drawn(
            &description,
            serde_json::json!({ "harness": "Harness · opencode", "harness_command": "typed acp" }),
        );
        assert!(draft.patch(&view).is_none());
    });
}

/// A new window's fields are empty, so a staging-aware redraw would stage
/// the whole tab and Apply would wipe the endpoint. Construction draws with
/// the reset instead.
#[test]
fn empty_fields_read_back_as_an_edit_that_wipes_the_endpoint() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(true);
        let description = form::describe();
        // The fields as a freshly built window holds them, a line before
        // its first redraw.
        let unfilled = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_base_url": "", "director_model": "" }),
        );
        let mut wipe = SettingsPatch::default();
        wipe.completer.director_base_url = Some(String::new());
        wipe.completer.director_model = Some(String::new());
        assert_eq!(
            unfilled.patch(&view),
            Some(wipe),
            "empty text differs from live state, so Apply is armed over the wipe"
        );
    });
}

#[test]
fn a_key_patch_always_retargets() {
    let settings = endpoint_settings();
    let set = SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some(settings.director_base_url.clone()),
            director_model: Some(settings.director_model.clone()),
            director_api_key: Some("sk-new".into()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(completer_retargets(&settings, &set));
    let clear = SettingsPatch {
        completer: CompleterPatch {
            director_api_key: Some(String::new()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(completer_retargets(&settings, &clear));
}

/// A Development row is worth nothing unless the patch it writes
/// reaches the file `dev_flags::seed` reads. The path is trimmed for the
/// same reason the Harness command line is — a pasted line carries space.
#[test]
fn the_harness_knobs_round_trip_through_a_patch() {
    let mut patch = SettingsPatch::default();
    assert!(patch.set_text(TextField::HarnessTurnTimeoutSecs, "90"));
    assert!(patch.set_text(TextField::HarnessAuthRetrySecs, "5"));
    assert!(patch.set_text(TextField::McpBin, "  /tmp/fidget-mcp  "));
    assert!(patch.set_text(TextField::HarnessCwd, "  /tmp/project  "));

    let mut settings = Settings::default();
    settings.apply(patch);
    assert_eq!(settings.harness_turn_timeout_secs, "90");
    assert_eq!(settings.harness_auth_retry_secs, "5");
    assert_eq!(settings.mcp_bin, "/tmp/fidget-mcp");
    assert_eq!(settings.harness_cwd, "/tmp/project");
}

/// The switch is only worth a checkbox if the read sites see it move
/// without a relaunch, which means the patch has to reach `dev_flags`.
#[test]
fn a_patched_switch_moves_the_live_flag() {
    model::tests::with_env(None, None, None, || {
        let mut settings = Settings::default();
        let store = MemoryStore::new();

        apply_with_store(
            &mut settings,
            &store,
            SettingsPatch {
                trace_director: Some(true),
                ..SettingsPatch::default()
            },
        )
        .unwrap();
        assert!(settings.trace_director, "the file holds it");
        assert!(model::tracing(), "and the read site loads it");

        apply_with_store(
            &mut settings,
            &store,
            SettingsPatch {
                trace_director: Some(false),
                ..SettingsPatch::default()
            },
        )
        .unwrap();
        assert!(!model::tracing());

        // Each switch is its own static, so one of them moving proves
        // nothing about the next one being wired to anything.
        apply_with_store(
            &mut settings,
            &store,
            SettingsPatch {
                trace_engine: Some(true),
                ..SettingsPatch::default()
            },
        )
        .unwrap();
        assert!(settings.trace_engine, "the file holds it");
        assert!(
            dev_flags::TRACE_ENGINE.is_on(),
            "and the frame loop loads it"
        );

        apply_with_store(
            &mut settings,
            &store,
            SettingsPatch {
                trace_engine: Some(false),
                ..SettingsPatch::default()
            },
        )
        .unwrap();
        assert!(!dev_flags::TRACE_ENGINE.is_on());
    });
}

/// Production change that would fail this: a Director-off patch that does
/// not tell an already-open Chat surface. Payload is `chat_opening_from`
/// with inspect after `apply_switch`.
#[test]
fn a_director_off_patch_tells_an_open_chat_surface_it_is_disabled() {
    let settings = Settings::default();
    assert!(settings.director_enabled);
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_enabled: Some(false),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(
        chat_surface_reloads(&settings, &patch),
        "an already-open surface must hear the new opening"
    );
}

/// Production change that would fail this: Director on again that does
/// not tell an already-open Chat surface.
#[test]
fn a_director_on_patch_readies_the_composer_when_configured() {
    let settings = Settings {
        director_enabled: false,
        ..Settings::default()
    };
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_enabled: Some(true),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(chat_surface_reloads(&settings, &patch));
}

/// Start a new session is a session boundary and nothing else: a patch that
/// moved a row is the very thing the button exists to avoid.
#[test]
fn a_new_session_patch_changes_no_setting() {
    let settings = Settings::default();
    let patch = SettingsPatch {
        new_session: true,
        ..SettingsPatch::default()
    };
    let mut applied = settings.clone();
    applied.apply(patch.clone());
    assert_eq!(applied, settings, "a session boundary is not a file field");
    assert!(
        !completer_retargets(&settings, &patch),
        "the Completer, the model, and the key stay what they are"
    );
    assert!(
        !harness_retargets(&settings, &patch),
        "the attached Harness child is not restarted"
    );
}

/// The new session must reach an already-open Chat surface the way
/// a Completer-source change does, or the window keeps a transcript the
/// thing about to answer has never read.
#[test]
fn a_new_session_patch_tells_an_open_chat_surface() {
    let patch = SettingsPatch {
        new_session: true,
        ..SettingsPatch::default()
    };
    assert!(chat_surface_reloads(&Settings::default(), &patch));
}

#[test]
fn a_language_patch_reopens_only_when_the_resolved_language_changes() {
    let language_patch = SettingsPatch {
        language: Some("es".into()),
        ..SettingsPatch::default()
    };
    let language_patched = language_patch.language.is_some();
    assert!(language_requires_new_session(
        language_patched,
        None,
        Some("Spanish")
    ));
    assert!(language_requires_new_session(
        language_patched,
        Some("French"),
        None
    ));
    assert!(!language_requires_new_session(
        language_patched,
        Some("Spanish"),
        Some("Spanish")
    ));

    let untouched = SettingsPatch::default();
    assert!(!language_requires_new_session(
        untouched.language.is_some(),
        None,
        Some("Spanish")
    ));
}

#[test]
fn a_sound_patch_does_not_reload_chat() {
    let patch = SettingsPatch {
        sound: Some(false),
        ..SettingsPatch::default()
    };
    assert!(!chat_surface_reloads(&Settings::default(), &patch));
}

/// Completer source still reloads Chat even when Off also Retargets,
/// so the surface hears `configured` after the handle is dropped.
#[test]
fn a_harness_source_patch_tells_an_open_chat_surface_the_inspect_mode() {
    let settings = Settings {
        harness: "hermes".into(),
        ..Settings::default()
    };
    let mut patch = SettingsPatch::default();
    patch.set_text(TextField::Harness, form::HARNESS_OFF);
    assert!(
        chat_surface_reloads(&settings, &patch),
        "an already-open surface must hear the opening"
    );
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
