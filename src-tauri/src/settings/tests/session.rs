//! Applying a patch: retargets, the key store, reloads and the frame lock.
use super::*;
use crate::settings::session::*;

#[test]
fn applying_appearance_sends_the_op_once() {
    let settings = Settings::default();
    let mut patch = SettingsPatch::default();
    patch.set_text(TextField::ChatAppearance, "Light");
    match chat_appearance_op(settings.chat_appearance, &patch) {
        Some(SettingsOp::ChatAppearanceChanged { chat_appearance }) => {
            assert_eq!(chat_appearance, ChatAppearance::Light);
        }
        other => panic!("expected ChatAppearanceChanged, got {other:?}"),
    }
    let mut next = settings.clone();
    next.apply(patch.clone());
    assert_eq!(next.chat_appearance, ChatAppearance::Light);
    assert!(
        chat_appearance_op(next.chat_appearance, &patch).is_none(),
        "the same value must not send again"
    );
}

/// Proactive model calls are their own switch. Turning them off must not turn the
/// Director off, or Poke would go silent with idle life.
#[test]
fn proactive_wakes_can_be_off_while_the_director_stays_on() {
    let mut settings = Settings::default();
    let mut patch = SettingsPatch::default();
    patch.set_bool(BoolField::ProactiveWakes, false);
    settings.apply(patch);

    assert!(!settings.proactive_wakes);
    assert!(settings.director_enabled);
}

/// A hotkey hide that does not write `hidden` comes back on restart, and a
/// later settings patch of something else would overwrite HideRules with
/// the stale flag. The menu already persists; the hotkey must too.
#[test]
fn hiding_from_the_hotkey_is_what_the_next_launch_reads() {
    let mut rules = HideRules::default();
    let mut settings = Settings::default();
    assert!(!settings.hidden);

    toggle_away(&mut rules, &mut settings);
    assert!(rules.is_away());
    assert!(
        settings.hidden,
        "hotkey hide must set the same flag the menu writes"
    );

    let path = temp_path();
    settings.save(&path).expect("save");
    let loaded = Settings::load(&path);
    let mut restarted = HideRules::default();
    restarted.set_away(loaded.hidden);
    assert!(restarted.is_away());
    let _ = fs::remove_file(&path);
}

/// The field the Input Monitoring checkbox writes, which seeds
/// `consent::wanted`. Off ships: `DESIGN.md` decision 9 does not let a
/// first run ask.
#[test]
#[cfg(target_os = "macos")]
fn unchecking_input_monitoring_clears_store_intent() {
    let mut settings = Settings::default();
    assert!(!settings.wants_consent(CapabilityId::InputMonitoring));

    settings.apply(SettingsPatch {
        use_input_monitoring: Some(true),
        ..SettingsPatch::default()
    });
    assert!(settings.use_input_monitoring);
    assert!(settings.wants_consent(CapabilityId::InputMonitoring));

    settings.apply(SettingsPatch {
        use_input_monitoring: Some(false),
        ..SettingsPatch::default()
    });
    assert!(
        !settings.wants_consent(CapabilityId::InputMonitoring),
        "unchecking has to stop the tap even though macOS keeps the grant"
    );
}

#[test]
fn write_director_key_sets_the_store_and_not_the_file() {
    let store = MemoryStore::new();
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_api_key: Some("sk-from-settings".to_string()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    write_director_key(&store, &patch).unwrap();
    assert_eq!(
        store.get(DIRECTOR_API_KEY).unwrap().as_deref(),
        Some("sk-from-settings")
    );
}

#[test]
fn write_director_key_clears_on_empty() {
    let store = MemoryStore::new();
    store.set(DIRECTOR_API_KEY, "sk-from-settings").unwrap();
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_api_key: Some(String::new()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    write_director_key(&store, &patch).unwrap();
    assert_eq!(store.get(DIRECTOR_API_KEY).unwrap(), None);
}

#[test]
fn write_director_key_fails_loudly_when_store_set_fails() {
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_api_key: Some("sk-new-key".into()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    let result = write_director_key(&FailingStore, &patch);
    assert!(
        result.is_err(),
        "a store set error must fail loudly, not succeed silently"
    );
}

#[test]
fn write_director_key_none_leaves_the_store() {
    let store = MemoryStore::new();
    store.set(DIRECTOR_API_KEY, "sk-from-settings").unwrap();
    write_director_key(&store, &SettingsPatch::default()).unwrap();
    assert_eq!(
        store.get(DIRECTOR_API_KEY).unwrap().as_deref(),
        Some("sk-from-settings")
    );
}

#[test]
fn a_store_get_error_is_not_an_unset_remote_key() {
    let settings = Settings {
        director_base_url: "https://api.openai.com".into(),
        director_model: "gpt-4o-mini".into(),
        ..Settings::default()
    };
    // A key exported in the developer's shell would resolve this remote
    // as configured and take the precondition with it.
    model::tests::with_env(None, None, None, || {
        assert!(
            director_settings(&settings, &FailingStore, crate::harness::test_attached()).is_err(),
            "a store error must not resolve as no key"
        );
        let unset = model::resolve(&settings.director_base_url, &settings.director_model, None);
        assert!(
            !model::config_from(&unset, crate::harness::test_attached()).configured,
            "precondition: unset remote is Static"
        );
    });
}

/// The bug: a Harness launch prompted for a key it can never send. The
/// Harness is the Completer for every Instance (ADR-0008), so the HTTP
/// settings are not consulted and the dialog buys the user nothing.
#[test]
fn a_harness_launch_never_reads_the_store() {
    let store = CountingStore::with_key("sk-saved-key");
    let settings = endpoint_settings();
    model::tests::with_env(None, None, None, || {
        let director = resolve_director(&settings, &store, true).expect("resolve");
        assert_eq!(store.reads(), 0, "an attached Harness needs no stored key");
        assert!(director.api_key.is_empty());
    });
}

/// The other half: with the HTTP Completer in force the key is read at
/// startup, where the user is starting the app, and `configured` is a
/// settled fact — so Toggle Director has something to turn on.
#[test]
fn an_http_launch_reads_once_and_toggle_director_still_works() {
    let store = CountingStore::with_key("sk-saved-key");
    let settings = Settings {
        director_enabled: false,
        ..endpoint_settings()
    };
    model::tests::with_env(None, None, None, || {
        let director = resolve_director(&settings, &store, false).expect("resolve");
        assert_eq!(store.reads(), 1, "the HTTP Completer needs the key now");
        assert_eq!(director.api_key, "sk-saved-key");

        let mut config = model::config_from(&director, crate::harness::test_attached());
        config.apply_switch(settings.director_enabled);
        assert!(config.configured);
        assert!(!config.enabled, "precondition: the switch is off");
        config.apply_switch(true);
        assert!(config.enabled, "Toggle Director turns the model on");
        assert_eq!(store.reads(), 1, "and asks the store nothing further");
    });
}

/// A wake is not a moment a user can answer a dialog in: it lands while
/// they are working in another window, with the wake worker blocked
/// behind it. Everything a wake touches is built from the startup read.
#[test]
fn no_wake_ever_reads_the_store() {
    let store = CountingStore::with_key("sk-saved-key");
    let settings = endpoint_settings();
    model::tests::with_env(None, None, None, || {
        let director = resolve_director(&settings, &store, false).expect("resolve");
        let config = model::config_from(&director, crate::harness::test_attached());
        assert_eq!(store.reads(), 1, "precondition: startup read the key");

        // What the frame loop does to put a Completer in front of a wake,
        // and what the wake itself sends.
        let id = "fidget".to_string();
        let mut slots = completer::tests::slots_awaiting_a_wake(&id);
        let mut completer = None;
        completer::retarget_model(
            &mut slots,
            &id,
            &mut completer,
            ["stroll"],
            "cat",
            &director,
            config.configured,
        );
        let endpoint = model::endpoint_from(&director).expect("a keyed remote is a Completer");
        assert_eq!(
            endpoint.key_fingerprint(),
            model::key_fingerprint("sk-saved-key")
        );

        assert_eq!(store.reads(), 1, "no wake may reach the secret store");
    });
}

/// A store read is a Keychain prompt on macOS, and one whose answer
/// `resolve` throws away is a prompt for nothing. `FailingStore` is the
/// assertion: this can only resolve if nothing consulted the store.
#[test]
fn an_exported_key_leaves_the_store_unread() {
    let settings = endpoint_settings();
    model::tests::with_env(Some("sk-env-key"), None, None, || {
        let resolved = director_settings(&settings, &FailingStore, crate::harness::test_attached())
            .expect("the env owns the key, so the store has nothing to say");
        assert_eq!(resolved.api_key, "sk-env-key");
    });
}

/// A blank export (`$XAI_API_KEY` that expanded to nothing) is a mistake
/// the launch warning names. A stored key must not answer in its place,
/// quietly or with a prompt.
#[test]
fn a_blank_exported_key_leaves_the_store_unread_and_still_warns() {
    let settings = endpoint_settings();
    model::tests::with_env(Some("  "), None, None, || {
        let resolved = director_settings(&settings, &FailingStore, crate::harness::test_attached())
            .expect("a blank export is still the env answering");
        assert!(resolved.api_key.is_empty());
        assert!(
            resolved.key_invalid,
            "the blank export must still reach the startup warning"
        );
    });
}

#[test]
fn a_store_get_error_is_not_presented_as_unset() {
    let (set, fingerprint, error) = stored_key_status(&FailingStore);
    assert!(
        !error.is_empty(),
        "a get Err must carry the failure, not look like Unset"
    );
    assert!(!set);
    assert!(fingerprint.is_empty());
    let view = SettingsView::from_parts(
        &Settings::default(),
        None,
        Vec::new(),
        Vec::new(),
        (set, fingerprint, error),
        None,
    );
    assert_ne!(view.api_key_placeholder(), "Not set");
    assert!(view.clear_key_enabled());
    let (unset, empty, no_error) = stored_key_status(&MemoryStore::new());
    assert!(!unset);
    assert!(empty.is_empty());
    assert!(no_error.is_empty());
}

#[test]
fn a_slow_settings_save_does_not_block_the_frame_lock() {
    let _order = settings_save_tests();
    let settings = Arc::new(Mutex::new(Settings::default()));
    let path = temp_path();
    stall_the_save_of(&path);
    let (tx, rx) = mpsc::channel();
    let shared = Arc::clone(&settings);
    let file = path.clone();
    thread::spawn(move || {
        let _ = tx.send(save_after_release(&shared, &file));
    });
    let until = Instant::now() + Duration::from_secs(5);
    while !SAVE_STALLING.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the settings save never stalled");
        thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    let guard = settings.lock().expect("settings");
    let elapsed = started.elapsed();
    drop(guard);
    assert!(
        elapsed < Duration::from_millis(500),
        "the frame loop waited {:?} on the settings file",
        elapsed
    );
    assert!(rx.recv_timeout(Duration::from_secs(4)).unwrap().is_ok());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_slow_keychain_write_does_not_block_the_frame_lock() {
    let settings = Arc::new(Mutex::new(Settings::default()));
    let store = MemoryStore::new();
    let mut patch = SettingsPatch::default();
    patch.completer.director_api_key = Some("sk-from-settings".into());
    KEY_STALL.store(true, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel();
    let shared = Arc::clone(&settings);
    thread::spawn(move || {
        let _ = tx.send(write_key_off_the_settings_lock(&shared, &store, &patch));
    });
    let until = Instant::now() + Duration::from_secs(5);
    while !KEY_STALLING.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the key write never stalled");
        thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    let guard = settings.lock().expect("settings");
    let elapsed = started.elapsed();
    drop(guard);
    assert!(
        elapsed < Duration::from_millis(500),
        "the frame loop waited {:?} on the keychain write",
        elapsed
    );
    assert!(rx.recv_timeout(Duration::from_secs(4)).unwrap().is_ok());
}

#[test]
fn a_slow_retarget_keychain_read_does_not_block_the_frame_lock() {
    let settings = Arc::new(Mutex::new(endpoint_settings()));
    let snapshot = settings.lock().expect("settings").clone();
    let store = MemoryStore::new();
    RETARGET_STALL.store(true, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel();
    let shared = Arc::clone(&settings);
    thread::spawn(move || {
        let result = retarget_off_the_settings_lock(
            &shared,
            &snapshot,
            &store,
            crate::harness::test_attached(),
        )
        .map(|_| ());
        let _ = tx.send(result);
    });
    let until = Instant::now() + Duration::from_secs(5);
    while !RETARGET_STALLING.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the retarget read never stalled");
        thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    let guard = settings.lock().expect("settings");
    let elapsed = started.elapsed();
    drop(guard);
    assert!(
        elapsed < Duration::from_millis(500),
        "the frame loop waited {:?} on the retarget keychain read",
        elapsed
    );
    assert!(rx.recv_timeout(Duration::from_secs(4)).unwrap().is_ok());
}

/// One patch for the whole tab, so three edits cost one rebuild instead of
/// three.
#[test]
fn one_apply_retargets_once_for_a_new_url_and_model() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(false);
        let description = form::describe();
        let patch = AiDraft::drawn(&description, serde_json::json!({ "director_base_url": "https://api.x.ai", "director_model": "grok-4.6" }))
        .patch(&view)
        .expect("a new URL and model is dirty");
        assert_eq!(
            patch.completer.director_base_url.as_deref(),
            Some("https://api.x.ai")
        );
        assert_eq!(patch.completer.director_model.as_deref(), Some("grok-4.6"));
        assert!(
            patch.completer.director_api_key.is_none(),
            "an untouched key field is not part of the batch"
        );
        assert!(
            completer_retargets(&endpoint_settings(), &patch),
            "the one patch has to carry the one Retarget"
        );
    });
}

#[test]
fn ai_switches_and_wake_interval_commit_together() {
    model::tests::with_env(None, None, None, || {
        let view = director_view(false);
        let description = form::describe();
        let draft = AiDraft::drawn(
            &description,
            serde_json::json!({ "director": !view.director_enabled, "proactive": !view.proactive_wakes, "pi_project_mcp": !view.development_switches[form::PI_PROJECT_MCP_ID], "harness_memory": !view.harness_memory, "director_wake_secs": "240", "byo_harness": "hermes" }),
        );
        let patch = draft.patch(&view).expect("the edits are staged");
        assert_eq!(
            patch.completer.director_enabled,
            Some(!view.director_enabled)
        );
        assert_eq!(patch.completer.proactive_wakes, Some(!view.proactive_wakes));
        assert_eq!(
            patch.completer.pi_project_mcp,
            Some(!view.development_switches[form::PI_PROJECT_MCP_ID])
        );
        assert_eq!(patch.completer.harness_memory, Some(!view.harness_memory));
        assert_eq!(patch.completer.director_wake_secs.as_deref(), Some("240"));
        assert_eq!(patch.completer.byo_harness.as_deref(), Some("hermes"));
    });
}

/// Apply of a non-source Director edit must not reconnect the Harness.
/// The URL retargets the Completer. The source rows stay out of the patch,
/// so `harness::retarget` is not called for the child already running.
#[test]
fn an_endpoint_apply_does_not_retarget_an_unchanged_harness() {
    crate::model::tests::with_harness(None, || {
        let view = director_view(false);
        let description = form::describe();
        let draft = AiDraft::drawn(
            &description,
            serde_json::json!({ "director_base_url": "https://api.x.ai" }),
        );
        let patch = draft.patch(&view).expect("a typed URL is dirty");
        assert_eq!(
            patch.completer.director_base_url.as_deref(),
            Some("https://api.x.ai")
        );
        assert!(patch.completer.harness.is_none());
        assert!(patch.completer.harness_command.is_none());
        let settings = endpoint_settings();
        assert!(!harness_retargets(&settings, &patch));
        assert!(completer_retargets(&settings, &patch));
    });
}

#[test]
fn tabbing_out_of_an_unchanged_endpoint_does_not_retarget() {
    let settings = endpoint_settings();
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some(settings.director_base_url.clone()),
            director_model: Some(settings.director_model.clone()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(
        !completer_retargets(&settings, &patch),
        "presence of the same URL and model must not reset session history"
    );
}

/// The level is baked into the `Endpoint`, so without a clause here an
/// Apply changes the file and never reaches the running Director.
#[test]
fn a_changed_reasoning_effort_retargets() {
    let settings = Settings {
        director_reasoning_effort: "low".into(),
        ..endpoint_settings()
    };
    let changed = SettingsPatch {
        completer: CompleterPatch {
            director_reasoning_effort: Some("high".into()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(
        completer_retargets(&settings, &changed),
        "a new level only reaches the Director through a rebuild"
    );

    let same = SettingsPatch {
        completer: CompleterPatch {
            director_reasoning_effort: Some("low".into()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(
        !completer_retargets(&settings, &same),
        "both windows commit on blur, so the same value is not an edit"
    );
}

#[test]
fn a_changed_base_url_or_model_retargets() {
    let settings = endpoint_settings();
    let url = SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some("https://api.x.ai".into()),
            director_model: Some(settings.director_model.clone()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(completer_retargets(&settings, &url));
    let model = SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some(settings.director_base_url.clone()),
            director_model: Some("grok-4.6".into()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(completer_retargets(&settings, &model));
}

/// The mode decides the opening turn and `opened` has no way back, so a
/// toggle rebuilds the Director; otherwise the current session answers out
/// of a Character Prompt it claims not to have.
#[test]
fn toggling_blank_ai_retargets_and_leaving_it_alone_does_not() {
    let settings = endpoint_settings();
    let on = SettingsPatch {
        completer: CompleterPatch {
            director_blank: Some(true),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(completer_retargets(&settings, &on));
    let unchanged = SettingsPatch {
        completer: CompleterPatch {
            director_blank: Some(settings.director_blank),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(
        !completer_retargets(&settings, &unchanged),
        "both windows commit on blur; the same value is not a change"
    );
}

#[test]
fn retarget_payload_carries_resolved_settings() {
    // The payload is resolved, so an exported key would win over the
    // store's and this would be asserting the shell's environment.
    model::tests::with_env(None, None, None, || {
        let store = MemoryStore::new();
        store.set(DIRECTOR_API_KEY, "sk-stored-key").unwrap();
        let settings = endpoint_settings();
        match retarget_payload(&settings, &store, crate::harness::test_attached()).unwrap() {
            SettingsOp::Retarget {
                settings,
                enabled,
                configured,
                proactive_allowed,
                ..
            } => {
                assert_eq!(settings.api_key, "sk-stored-key");
                assert!(configured);
                assert!(enabled);
                assert!(proactive_allowed);
                let dump = format!("{settings:?}");
                assert!(
                    !dump.contains("sk-stored-key"),
                    "Retarget Debug must not echo the key: {dump}"
                );
            }
            other => panic!("expected Retarget, got {other:?}"),
        }
    });
}

/// Saving is when the file's switch reaches the frame loop, so it is
/// where a vetoed Director would come back on.
#[test]
fn retarget_cannot_switch_on_a_director_the_process_vetoed() {
    model::tests::with_env_switch("off", || {
        let store = MemoryStore::new();
        store.set(DIRECTOR_API_KEY, "sk-stored-key").unwrap();
        let settings = endpoint_settings();
        assert!(settings.director_enabled, "precondition: the file says on");
        match retarget_payload(&settings, &store, crate::harness::test_attached()).unwrap() {
            SettingsOp::Retarget {
                enabled,
                configured,
                ..
            } => {
                assert!(configured, "the stored key still configures it");
                assert!(!enabled, "FIDGET_DIRECTOR=off outranks the file");
            }
            other => panic!("expected Retarget, got {other:?}"),
        }
    });
}

/// The settings hop end to end, per endpoint field: the patch, the retarget
/// decision, the payload resolved off the frame thread, and the rebuild.
#[test]
fn a_committed_endpoint_field_rebuilds_the_completer_for_the_new_host() {
    let edits = [
        (
            "base URL",
            SettingsPatch {
                completer: CompleterPatch {
                    director_base_url: Some("https://api.x.ai".into()),
                    ..CompleterPatch::default()
                },
                ..SettingsPatch::default()
            },
            "https://api.x.ai/",
            "grok-4.6",
        ),
        (
            "model",
            SettingsPatch {
                completer: CompleterPatch {
                    director_model: Some("gpt-5".into()),
                    ..CompleterPatch::default()
                },
                ..SettingsPatch::default()
            },
            "https://api.openai.com/",
            "gpt-5",
        ),
        (
            "API key",
            SettingsPatch {
                completer: CompleterPatch {
                    director_api_key: Some("sk-typed-in-the-window".into()),
                    ..CompleterPatch::default()
                },
                ..SettingsPatch::default()
            },
            "https://api.openai.com/",
            "grok-4.6",
        ),
    ];

    model::tests::with_env(None, None, None, || {
        for (field, patch, host, model_name) in edits {
            let store = MemoryStore::new();
            store.set(DIRECTOR_API_KEY, "sk-stored-key").unwrap();
            let mut settings = Settings {
                director_model: "grok-4.6".into(),
                ..endpoint_settings()
            };
            assert!(
                completer_retargets(&settings, &patch),
                "{field} has to reach the running Director"
            );
            apply_with_store(&mut settings, &store, patch).unwrap();

            let SettingsOp::Retarget {
                settings: director,
                configured,
                ..
            } = retarget_payload(&settings, &store, crate::harness::test_attached()).unwrap()
            else {
                panic!("an edited endpoint must send Retarget");
            };

            // What frame_loop.rs does with the payload.
            let id = "fidget".to_string();
            let mut slots = completer::tests::slots_awaiting_a_wake(&id);
            let mut completer = None;
            completer::retarget_model(
                &mut slots,
                &id,
                &mut completer,
                ["stroll"],
                "cat",
                &director,
                configured,
            );
            assert!(completer.is_some(), "{field} needs a Completer");
            // ADR-0008: a Wake already on the wire cannot propose against
            // the target that was just replaced.
            assert!(!slots.waiting(&id), "{field} must drop the open session");

            let endpoint = model::endpoint_from(&director).expect("configured means a Completer");
            assert!(
                endpoint.url().starts_with(host),
                "{field}: the next wake has to reach {host}, not {}",
                endpoint.url()
            );
            assert_eq!(endpoint.model(), model_name, "{field}: model");
            assert_eq!(
                director.api_key,
                if field == "API key" {
                    "sk-typed-in-the-window"
                } else {
                    "sk-stored-key"
                },
                "{field}: key"
            );
        }
    });
}

/// The two limits ride the rebuild because `model::endpoint_from` bakes
/// them into the Endpoint at construction, so nothing else carries a change
/// to the Director.
#[test]
fn an_edited_limit_reaches_the_running_director() {
    let settings = Settings {
        director_timeout_secs: "20".into(),
        director_max_tokens: "80".into(),
        ..endpoint_settings()
    };

    for patch in [
        SettingsPatch {
            completer: CompleterPatch {
                director_timeout_secs: Some("45".into()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        },
        SettingsPatch {
            completer: CompleterPatch {
                director_max_tokens: Some("300".into()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        },
    ] {
        assert!(completer_retargets(&settings, &patch));
    }

    // Both windows commit every field on blur, so an unchanged value
    // arrives as `Some` and must not drop the open session.
    assert!(!completer_retargets(
        &settings,
        &SettingsPatch {
            completer: CompleterPatch {
                director_timeout_secs: Some("20".into()),
                director_max_tokens: Some("80".into()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        }
    ));
}

/// The wake interval rides the rebuild for a reason of its own: it is
/// `model::config_from` that reads it, and the frame loop re-paces every
/// Instance from the config it rebuilds there.
#[test]
fn an_edited_wake_interval_reaches_the_running_director() {
    let settings = Settings {
        director_wake_secs: "120".into(),
        ..endpoint_settings()
    };

    assert!(completer_retargets(
        &settings,
        &SettingsPatch {
            completer: CompleterPatch {
                director_wake_secs: Some("300".into()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        }
    ));
    assert!(!completer_retargets(
        &settings,
        &SettingsPatch {
            completer: CompleterPatch {
                director_wake_secs: Some("120".into()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        }
    ));
}

#[test]
fn a_store_set_error_leaves_settings_unchanged() {
    let mut settings = Settings::default();
    let err = apply_with_store(
        &mut settings,
        &FailingStore,
        SettingsPatch {
            completer: CompleterPatch {
                director_base_url: Some("https://api.x.ai".into()),
                director_api_key: Some("sk-new".into()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        },
    );
    assert!(err.is_err());
    assert!(
        settings.director_base_url.is_empty(),
        "a failed key write must not leave a URL that was never saved"
    );
}

#[test]
fn a_store_delete_error_leaves_settings_unchanged() {
    let mut settings = Settings::default();
    let err = apply_with_store(
        &mut settings,
        &FailingStore,
        SettingsPatch {
            completer: CompleterPatch {
                director_base_url: Some("https://api.x.ai".into()),
                director_api_key: Some(String::new()),
                ..CompleterPatch::default()
            },
            ..SettingsPatch::default()
        },
    );
    assert!(err.is_err());
    assert!(
        settings.director_base_url.is_empty(),
        "a failed key delete must not leave a URL that was never saved"
    );
}

/// The row is a picker over one string, and the string is the grammar
/// `FIDGET_HARNESS` already takes — so a hand-edit of the file and an
/// export mean the same thing.
#[test]
fn the_completer_source_maps_a_title_to_what_launch_reads() {
    let cases = [
        (form::HARNESS_OFF, "", None),
        ("Harness · hermes", "hermes", Some("hermes")),
        ("Harness · claude", "claude", Some("claude")),
        (form::HARNESS_CUSTOM, "custom", Some("opencode acp")),
    ];
    for (title, stored, source) in cases {
        let mut settings = Settings {
            harness_command: "opencode acp".to_string(),
            ..Settings::default()
        };
        let mut patch = SettingsPatch::default();
        assert!(patch.set_text(TextField::Harness, title));
        settings.apply(patch);

        assert_eq!(settings.harness, stored, "{title} is stored as {stored:?}");
        assert_eq!(
            settings.harness_source().as_deref(),
            source,
            "{title} names the Harness to launch"
        );
    }
}

/// A value the Harness did not take is restored in memory and in the file, and
/// nothing else changes.
#[test]
fn a_value_the_harness_did_not_take_is_put_back_in_memory_and_in_the_file() {
    use crate::acp_wire::Field::*;
    let path = temp_path();
    let saved = Settings {
        director_model: "nope".into(),
        director_reasoning_effort: "high".into(),
        character: "Buddy Bot".into(),
        ..Settings::default()
    };
    saved.save(&path).unwrap();
    let live = Arc::new(Mutex::new(saved));

    restore_failed(&live, &path, &[refused(Model, "good"), refused(Effort, "")]).unwrap();
    for read in [live.lock().unwrap().clone(), Settings::load(&path)] {
        assert_eq!(read.director_model, "good");
        assert_eq!(read.director_reasoning_effort, "");
        assert_eq!(read.character, "Buddy Bot");
    }

    // Only the failed field is restored.
    let live = Arc::new(Mutex::new(Settings {
        director_model: "new".into(),
        director_reasoning_effort: "high".into(),
        ..Settings::default()
    }));
    restore_failed(&live, &path, &[refused(Effort, "low")]).unwrap();
    let after = live.lock().unwrap().clone();
    assert_eq!(
        (
            after.director_model.as_str(),
            after.director_reasoning_effort.as_str()
        ),
        ("new", "low")
    );
    let _ = std::fs::remove_file(&path);
}

/// Fails if a new Harness waits for the next launch: `retarget` has swapped
/// the handle before the payload is built, so the Director would sit on a
/// closed Session.
#[test]
fn a_different_harness_retargets_the_running_director() {
    crate::model::tests::with_harness(None, || {
        let settings = Settings {
            harness: "hermes".into(),
            ..Settings::default()
        };
        let mut patch = SettingsPatch::default();
        patch.set_text(TextField::Harness, "Harness · opencode");
        assert!(harness_retargets(&settings, &patch));
        assert!(completer_retargets(&settings, &patch));
    });
}

#[test]
fn a_cwd_that_resolves_differently_retargets_and_empty_vs_data_dir_stands() {
    crate::model::tests::with_harness(None, || {
        let settings = Settings {
            harness: "hermes".into(),
            ..Settings::default()
        };
        let other_dir = std::env::temp_dir().join("other-project");
        let mut other = SettingsPatch::default();
        other.set_text(TextField::HarnessCwd, &other_dir.to_string_lossy());
        assert!(harness_retargets(&settings, &other));

        let mut same_empty = SettingsPatch::default();
        same_empty.set_text(TextField::HarnessCwd, "");
        assert!(
            !harness_retargets(&settings, &same_empty),
            "the raw row did not move"
        );

        let data = fidget_core::paths::data_dir();
        let mut data_patch = SettingsPatch::default();
        data_patch.set_text(TextField::HarnessCwd, &data.to_string_lossy());
        assert!(
            !harness_retargets(&settings, &data_patch),
            "empty and an explicit data_dir resolve equal"
        );

        let home = fidget_core::paths::home_dir().expect("the test user has a home");
        let mut home_patch = SettingsPatch::default();
        home_patch.set_text(TextField::HarnessCwd, &home.to_string_lossy());
        assert!(
            harness_retargets(&settings, &home_patch),
            "explicit home is a different project from empty"
        );
    });
}

/// Fails if Off leaves `attached()` in place: `completer_from` would keep
/// handing the Director a Harness the row no longer names (ADR-0008).
#[test]
fn turning_the_harness_off_retargets_to_the_http_completer() {
    crate::model::tests::with_harness(None, || {
        let settings = Settings {
            harness: "claude".into(),
            ..Settings::default()
        };
        let mut patch = SettingsPatch::default();
        patch.set_text(TextField::Harness, form::HARNESS_OFF);
        assert!(
            completer_retargets(&settings, &patch),
            "Off has to reach the running Director"
        );
    });
}

#[test]
fn an_unchanged_director_switch_does_not_reload_chat() {
    let settings = Settings::default();
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_enabled: Some(true),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(!chat_surface_reloads(&settings, &patch));
}

/// The Chat header names the model and host, so an endpoint edit reaches an
/// open window. Fails if `chat_surface_reloads` watches only the switch and
/// the source.
#[test]
fn a_new_endpoint_reloads_chat() {
    let settings = Settings::default();
    let patch = SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some("http://localhost:11434".to_string()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(chat_surface_reloads(&settings, &patch));

    let unchanged = SettingsPatch {
        completer: CompleterPatch {
            director_base_url: Some(settings.director_base_url.clone()),
            ..CompleterPatch::default()
        },
        ..SettingsPatch::default()
    };
    assert!(
        !chat_surface_reloads(&settings, &unchanged),
        "both windows commit on blur, so an untouched row is not a change"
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

fn refused(field: crate::acp_wire::Field, restored: &str) -> crate::harness::ConfigFailure {
    crate::harness::ConfigFailure {
        field,
        why: crate::harness::NotApplied::Refused("no".to_string()),
        tried: "tried".to_string(),
        restored: restored.to_string(),
    }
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
