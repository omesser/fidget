//! The Settings window: opening it, its snapshot and events, and what an
//! apply does to the running app.

use super::chat::chat_ui_now;
use super::menu_action::bind_hide_hotkey;
use super::settings::SettingsSession;
use super::{glass, harness, names_hint, platform, settings, QuickMessageAside, SettingsState};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

/// The Settings window's handle on the running app. `SettingsSession::apply`
/// is the one path that persists a setting and acts on it; any other writer
/// takes this rather than the file.
pub(super) fn settings_session(app: &tauri::AppHandle, state: &SettingsState) -> SettingsSession {
    SettingsSession {
        settings: Arc::clone(&state.settings),
        path: state.path.clone(),
        rules: Arc::clone(&state.rules),
        inspect: Arc::clone(&state.inspect),
        instances: Arc::clone(&state.instances),
        installed: state.installed.clone(),
        ops: state.ops.clone(),
        app: app.clone(),
        on_rebind: bind_hide_hotkey,
        secrets: Arc::clone(&state.secrets),
        key_cache: Mutex::new(None),
        attached: state.attached,
    }
}

/// The Settings form and the values in force, together: a row is only
/// renderable with both. Committed fixtures pin the shape; the values are
/// this machine's and pin nothing.
#[derive(serde::Serialize)]
pub(super) struct SettingsSnapshot {
    pub(super) form: settings::form::FormDescription,
    /// Keyed by form row id, which is what `src/settings.js` indexes.
    pub(super) view: std::collections::BTreeMap<String, settings::RowValue>,
    /// One shot, cleared by this read. Absent when nothing asked to point.
    pub(super) reveal: Option<settings::form::RevealTarget>,
    /// `std::env::consts::OS`, as `ChatOpening` sends it, so Settings tints
    /// Glass the way Chat does.
    pub(super) platform: &'static str,
}

#[tauri::command]
pub fn settings_snapshot(app: tauri::AppHandle) -> Result<SettingsSnapshot, String> {
    let state = app
        .try_state::<SettingsState>()
        .ok_or("settings: asked for before the shell was ready")?;
    let session = settings_session(&app, &state);
    let view = session.view();
    // The one caller that fills the API key row's placeholder and the Character
    // popups' choices. `current()` leaves both empty; the view holds the package
    // list and the key status cached to keep become-key off Keychain.
    let cwd = view
        .variable_texts
        .get(settings::form::HARNESS_CWD_ID)
        .map(String::as_str)
        .unwrap_or("");
    let live = settings::form::Live {
        pi_mcp_dir: harness::project_dir_label(cwd),
        api_key_placeholder: view.api_key_placeholder(),
        installed: view.installed.clone(),
        caffeinate_display: view.caffeinate_display,
        caffeinate_idle: view.caffeinate_idle,
        caffeinate_disk: view.caffeinate_disk,
        caffeinate_system: view.caffeinate_system,
        ..settings::form::Live::current()
    };
    let reveal = state.reveal.take();
    Ok(SettingsSnapshot {
        form: settings::form::describe_with(&live),
        view: view.row_values(),
        reveal,
        platform: std::env::consts::OS,
    })
}

/// A gesture from the webview Settings page.
#[derive(serde::Deserialize, Debug)]
#[serde(untagged)]
pub(super) enum SettingsEventPayload {
    SetBool {
        set_bool: String,
        value: bool,
    },
    SetText {
        set_text: String,
        value: String,
    },
    Press {
        press: String,
        #[serde(default)]
        draft: Option<settings::DraftRows>,
        /// New reads the name and Character beside it from here.
        #[serde(default)]
        fields: std::collections::HashMap<String, String>,
    },
    Pick {
        pick: String,
        value: String,
        fills: Option<PickFills>,
    },
    Dismiss {
        dismiss: String,
        value: String,
    },
}

#[derive(serde::Deserialize, Debug)]
pub(super) struct PickFills {
    pub(super) row: String,
}

#[cfg(test)]
mod settings_event_tests {
    use super::*;
    use crate::model;

    #[test]
    fn set_bool_deserializes_from_js() {
        let json = r#"{"set_bool": "director", "value": true}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("set_bool payload should deserialize");
        match payload {
            SettingsEventPayload::SetBool { set_bool, value } => {
                assert_eq!(set_bool, "director");
                assert!(value);
            }
            _ => panic!("expected SetBool variant"),
        }
    }

    #[test]
    fn set_text_deserializes_from_js() {
        let json = r#"{"set_text": "director_base_url", "value": "https://api.x.ai"}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("set_text payload should deserialize");
        match payload {
            SettingsEventPayload::SetText { set_text, value } => {
                assert_eq!(set_text, "director_base_url");
                assert_eq!(value, "https://api.x.ai");
            }
            _ => panic!("expected SetText variant"),
        }
    }

    #[test]
    fn press_deserializes_from_js() {
        let json = r#"{"press": "apply"}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("press payload should deserialize");
        match payload {
            SettingsEventPayload::Press { press, draft, .. } => {
                assert_eq!(press, "apply");
                assert!(draft.is_none());
            }
            _ => panic!("expected Press variant"),
        }
    }

    #[test]
    fn press_with_draft_deserializes_from_js() {
        let json = r#"{"press":"director_apply","draft":{"harness":"Harness · opencode"}}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("press with draft should deserialize");
        match payload {
            SettingsEventPayload::Press { press, draft, .. } => {
                assert_eq!(press, "director_apply");
                assert_eq!(
                    draft.expect("draft").values.get("harness"),
                    Some(&settings::RowValue::Text("Harness · opencode".into()))
                );
            }
            _ => panic!("expected Press variant"),
        }
    }

    #[test]
    fn press_with_fields_deserializes_from_js() {
        let json = r#"{"press":"spawn","fields":{"new_name":"Nim","new_character":"ghost"}}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("press with fields should deserialize");
        match payload {
            SettingsEventPayload::Press { press, fields, .. } => {
                assert_eq!(press, "spawn");
                assert_eq!(fields.get("new_name").map(String::as_str), Some("Nim"));
                assert_eq!(
                    fields.get("new_character").map(String::as_str),
                    Some("ghost")
                );
            }
            _ => panic!("expected Press variant"),
        }
    }

    #[test]
    fn dismiss_deserializes_from_js() {
        let json = r#"{"dismiss": "instances", "value": "bmo-1"}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("dismiss payload should deserialize");
        match payload {
            SettingsEventPayload::Dismiss { dismiss, value } => {
                assert_eq!(dismiss, "instances");
                assert_eq!(value, "bmo-1");
            }
            _ => panic!("expected Dismiss variant"),
        }
    }

    #[test]
    fn pick_without_fills_deserializes() {
        let json = r#"{"pick": "character", "value": "bmo"}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("pick payload should deserialize");
        match payload {
            SettingsEventPayload::Pick { pick, value, fills } => {
                assert_eq!(pick, "character");
                assert_eq!(value, "bmo");
                assert!(fills.is_none());
            }
            _ => panic!("expected Pick variant"),
        }
    }

    #[test]
    fn pick_with_fills_deserializes() {
        let json = r#"{"pick": "director_base_url_pick", "value": "OpenAI (https://api.openai.com)", "fills": {"row": "director_base_url"}}"#;
        let payload: SettingsEventPayload =
            serde_json::from_str(json).expect("pick with fills should deserialize");
        match payload {
            SettingsEventPayload::Pick {
                pick,
                value,
                fills: Some(fills),
            } => {
                assert_eq!(pick, "director_base_url_pick");
                assert_eq!(value, "OpenAI (https://api.openai.com)");
                assert_eq!(fills.row, "director_base_url");
            }
            _ => panic!("expected Pick variant with fills"),
        }
    }

    #[derive(Default)]
    struct Recorded {
        ran: std::cell::RefCell<Vec<String>>,
        fails: bool,
    }

    impl Recorded {
        fn note(&self, what: &str) -> Result<(), String> {
            self.ran.borrow_mut().push(what.to_string());
            if self.fails {
                return Err("the opener said no".to_string());
            }
            Ok(())
        }

        fn ran(&self) -> Vec<String> {
            self.ran.borrow().clone()
        }
    }

    impl Operations for Recorded {
        fn open_action_log(&self) -> Result<(), String> {
            self.note("open_action_log")
        }

        fn spawn(&self, character: String, name: String) {
            let _ = self.note(&format!("spawn {character} as {name}"));
        }

        fn dismiss(&self, id: String) {
            let _ = self.note(&format!("dismiss {id}"));
        }
    }

    fn one_instance() -> settings::SettingsView {
        settings::SettingsView::from_parts(
            &settings::Settings::default(),
            None,
            Vec::new(),
            vec![settings::InstanceRow {
                id: "bmo-1".to_string(),
                name: "BMO".to_string(),
                character: "bmo".to_string(),
                prompt: String::new(),
            }],
            (false, String::new(), String::new()),
            None,
        )
    }

    fn no_fields() -> std::collections::HashMap<String, String> {
        std::collections::HashMap::new()
    }

    #[test]
    fn opening_the_action_log_runs_here_and_does_not_cross_to_the_page() {
        use settings::form::RowOperation;

        let session = Recorded::default();
        assert_eq!(
            run_operation(&session, &RowOperation::OpenActionLog, &no_fields()),
            Ok(SettingsEventResponse::Nothing)
        );
        assert_eq!(session.ran(), ["open_action_log"]);
    }

    /// `AiDraft` carries neither the name nor the Character, so they
    /// ride the Composite's own fields.
    #[test]
    fn new_spawns_under_the_name_and_character_the_page_shows() {
        use settings::form::RowOperation;

        let session = Recorded::default();
        let fields = std::collections::HashMap::from([
            (settings::form::NEW_NAME_ID.to_string(), "Nim".to_string()),
            (
                settings::form::NEW_CHARACTER_ID.to_string(),
                "ghost".to_string(),
            ),
        ]);
        assert_eq!(
            run_operation(&session, &RowOperation::Spawn, &fields),
            Ok(SettingsEventResponse::Nothing)
        );
        assert_eq!(session.ran(), ["spawn ghost as Nim"]);
    }

    #[test]
    fn dismiss_reaches_the_roster_and_a_stale_press_does_not() {
        let session = Recorded::default();
        let view = one_instance();

        assert_eq!(
            dismiss_press(&session, &view, "instances", "bmo-1"),
            SettingsEventResponse::Nothing
        );
        assert_eq!(session.ran(), ["dismiss bmo-1"]);

        // A character the roster let go while the list was on screen.
        assert_eq!(
            dismiss_press(&session, &view, "instances", "ghost-1"),
            SettingsEventResponse::Nothing
        );
        assert_eq!(session.ran(), ["dismiss bmo-1"]);
    }

    /// The clipboard is the page's, because WebKit gives `writeText` the
    /// click's own turn and this command has already spent it.
    #[test]
    fn the_clipboard_operations_still_cross_to_the_page() {
        use settings::form::RowOperation;

        let session = Recorded::default();
        assert_eq!(
            run_operation(&session, &RowOperation::CopyByoSnippet, &no_fields()),
            Ok(SettingsEventResponse::Run {
                operation: RowOperation::CopyByoSnippet,
            })
        );
        assert!(session.ran().is_empty());
    }

    /// A failed open is the user's to see, not a press that did nothing.
    #[test]
    fn a_refused_open_answers_with_the_reason() {
        use settings::form::RowOperation;

        let session = Recorded {
            fails: true,
            ..Recorded::default()
        };
        assert_eq!(
            run_operation(&session, &RowOperation::OpenActionLog, &no_fields()),
            Err("the opener said no".to_string())
        );
    }

    #[test]
    fn response_nothing_serializes() {
        let response = SettingsEventResponse::Nothing;
        let json = serde_json::to_string(&response).expect("should serialize");
        assert_eq!(json, r#"{"action":"nothing"}"#);
    }

    #[test]
    fn response_refresh_serializes() {
        let response = SettingsEventResponse::Refresh;
        let json = serde_json::to_string(&response).expect("should serialize");
        assert_eq!(json, r#"{"action":"refresh"}"#);
    }

    #[test]
    fn response_fill_serializes() {
        let response = SettingsEventResponse::Fill {
            id: "director_base_url".to_string(),
            value: "https://api.openai.com".to_string(),
        };
        let json = serde_json::to_string(&response).expect("should serialize");
        assert!(json.contains(r#""action":"fill""#));
        assert!(json.contains(r#""id":"director_base_url""#));
        assert!(json.contains(r#""value":"https://api.openai.com""#));
    }

    #[test]
    fn byo_preview_serializes_for_the_page() {
        let response = SettingsEventResponse::PreviewByo {
            snippet: "hermes mcp add fidget".into(),
            steps: "Run the command.".into(),
            token: "secret-token".into(),
        };
        let json = serde_json::to_value(response).expect("should serialize");
        assert_eq!(json["action"], "preview_byo");
        assert_eq!(json["snippet"], "hermes mcp add fidget");
        assert_eq!(json["steps"], "Run the command.");
        assert_eq!(json["token"], "secret-token");
    }

    #[test]
    fn response_run_uses_stable_wire_format() {
        use settings::form::RowOperation;
        let response = SettingsEventResponse::Run {
            operation: RowOperation::Spawn,
        };
        let json = serde_json::to_string(&response).expect("should serialize");
        assert_eq!(json, r#"{"action":"run","operation":"spawn"}"#);

        let response = SettingsEventResponse::Run {
            operation: RowOperation::NewSession,
        };
        let json = serde_json::to_string(&response).expect("should serialize");
        assert_eq!(json, r#"{"action":"run","operation":"new_session"}"#);
    }

    /// What Apply writes for a payload the page sent, against the view its
    /// fixtures were drawn from. That view has a key stored.
    fn applied(payload: serde_json::Value) -> Vec<settings::SettingsPatch> {
        let Ok(SettingsEventPayload::Press { press, draft, .. }) = serde_json::from_value(payload)
        else {
            panic!("the payload is a press");
        };
        let mut applied = Vec::new();
        model::tests::with_env(None, None, None, || {
            let view = settings::form::tests::fixture_view(false);
            let description = settings::form::describe();
            let staged = settings::AiDraft {
                rows: draft.unwrap_or_default(),
                description: &description,
            };
            let outcome = settings::controller::handle(
                &settings::controller::Event::Press { id: press },
                &staged,
                &view,
            );
            let response = respond(
                outcome,
                |patch| {
                    applied.push(patch);
                    Ok(())
                },
                |_| panic!("Apply and Cancel run no operation"),
            );
            assert_eq!(response, Ok(SettingsEventResponse::Reset));
        });
        applied
    }

    /// tests/settings-batched-draft.test.js asserts the page's Apply button
    /// sends exactly this after Clear key, so it is the real wire.
    fn apply_after_clear_key() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../tests/fixtures/settings-apply-clear-key.json"
        ))
        .expect("the fixture has to be JSON")
    }

    #[test]
    fn apply_after_clear_key_deletes_the_stored_key() {
        let mut delete = settings::SettingsPatch::default();
        delete.completer.director_api_key = Some(String::new());
        assert_eq!(applied(apply_after_clear_key()), vec![delete]);
    }

    #[test]
    fn a_key_typed_after_clear_key_replaces_the_stored_one() {
        let mut payload = apply_after_clear_key();
        payload["draft"]["director_api_key"] = "sk-new".into(); // pragma: allowlist secret
        let mut replace = settings::SettingsPatch::default();
        replace.completer.director_api_key = Some("sk-new".into());
        assert_eq!(applied(payload), vec![replace]);
    }

    /// tests/settings-batched-draft.test.js asserts the page sends exactly this
    /// when Reasoning effort's picker lands on high. A bare row string matches no
    /// payload variant, and the page fails every pick.
    #[test]
    fn a_reasoning_effort_pick_saves_the_level_and_fills_the_field() {
        let payload = serde_json::from_str(include_str!(
            "../../tests/fixtures/settings-pick-reasoning-effort.json"
        ))
        .expect("the page's pick has to deserialize");
        let SettingsEventPayload::Pick {
            pick,
            value,
            fills: Some(fills),
        } = payload
        else {
            panic!("the payload is a shortcut pick");
        };
        let mut applied = Vec::new();
        let mut response = None;
        model::tests::with_env(None, None, None, || {
            let view = settings::form::tests::fixture_view(false);
            let description = settings::form::describe();
            let outcome = settings::controller::handle(
                &shortcut_event(pick, value, &fills, &view),
                &settings::AiDraft::live(&description),
                &view,
            );
            response = Some(respond(
                outcome,
                |patch| {
                    applied.push(patch);
                    Ok(())
                },
                |_| panic!("a pick runs no operation"),
            ));
        });
        let mut high = settings::SettingsPatch::default();
        high.completer.director_reasoning_effort = Some("high".into());
        assert_eq!(applied, vec![high]);
        assert_eq!(
            response,
            Some(Ok(SettingsEventResponse::Fill {
                id: "director_reasoning_effort".into(),
                value: "high".into(),
            }))
        );
    }

    #[test]
    fn cancel_after_clear_key_writes_nothing() {
        let cancel = serde_json::json!({ "press": "director_cancel", "fields": {} });
        assert_eq!(applied(cancel), Vec::new());
    }

    /// The page redraws each tab switch from its cached snapshot, so a write it is
    /// not told about comes back undone. `Apply` is the only outcome that writes
    /// without naming a redraw, so this test exists for it.
    #[test]
    fn a_plain_apply_writes_and_answers_refresh() {
        use settings::controller::Outcome;
        let mut applied = Vec::new();
        let mut patch = settings::SettingsPatch::default();
        patch.set_bool(settings::BoolField::DoNotDisturb, true);
        let response = respond(
            Outcome::Apply(patch.clone()),
            |p| {
                applied.push(p);
                Ok(())
            },
            |_| panic!("Apply runs no operation"),
        );
        assert_eq!(response, Ok(SettingsEventResponse::Refresh));
        assert_eq!(applied, vec![patch]);
    }

    #[test]
    fn every_other_outcome_keeps_its_answer() {
        use settings::controller::Outcome;
        use settings::form::RowOperation;
        let mut applied = 0;
        let mut respond_counting = |outcome| {
            respond(
                outcome,
                |_| {
                    applied += 1;
                    Ok(())
                },
                |op| Ok(SettingsEventResponse::Run { operation: op }),
            )
        };
        let patch = settings::SettingsPatch::default();
        assert_eq!(
            respond_counting(Outcome::Nothing),
            Ok(SettingsEventResponse::Nothing)
        );
        assert_eq!(
            respond_counting(Outcome::Reset),
            Ok(SettingsEventResponse::Reset)
        );
        assert_eq!(
            respond_counting(Outcome::ClearKey),
            Ok(SettingsEventResponse::ClearKey)
        );
        assert_eq!(
            respond_counting(Outcome::Commit(Some(patch.clone()))),
            Ok(SettingsEventResponse::Reset)
        );
        assert_eq!(
            respond_counting(Outcome::Commit(None)),
            Ok(SettingsEventResponse::Reset)
        );
        assert_eq!(
            respond_counting(Outcome::Fill {
                id: "director_base_url",
                value: "https://api.anthropic.com",
                patch: None
            }),
            Ok(SettingsEventResponse::Fill {
                id: "director_base_url".to_string(),
                value: "https://api.anthropic.com".to_string(),
            })
        );
        assert_eq!(
            respond_counting(Outcome::Run(RowOperation::Spawn)),
            Ok(SettingsEventResponse::Run {
                operation: RowOperation::Spawn,
            })
        );
        assert_eq!(applied, 1, "only Commit(Some) wrote");
    }

    #[test]
    fn a_failed_write_is_the_answer_not_a_refresh() {
        use settings::controller::Outcome;
        let response = respond(
            Outcome::Apply(settings::SettingsPatch::default()),
            |_| Err("the store said no".to_string()),
            |_| unreachable!(),
        );
        assert_eq!(response, Err("the store said no".to_string()));
    }
}

/// What the webview must do about a gesture.
#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum SettingsEventResponse {
    Nothing,
    Refresh,
    Fill {
        id: String,
        value: String,
    },
    PreviewByo {
        snippet: String,
        steps: String,
        token: String,
    },
    ClearKey,
    Reset,
    Run {
        operation: settings::form::RowOperation,
    },
}

#[tauri::command]
pub async fn settings_event(
    app: tauri::AppHandle,
    payload: SettingsEventPayload,
) -> Result<SettingsEventResponse, String> {
    // Sync commands run on the main thread. A settings save or a keychain
    // prompt there freezes Chat and the character the way a wire wait did.
    tauri::async_runtime::spawn_blocking(move || settings_event_blocking(app, payload))
        .await
        .map_err(|why| format!("settings: {why}"))?
}

fn settings_event_blocking(
    app: tauri::AppHandle,
    payload: SettingsEventPayload,
) -> Result<SettingsEventResponse, String> {
    use settings::controller;

    let state = app
        .try_state::<SettingsState>()
        .ok_or("settings: asked for before the shell was ready")?;
    let session = settings_session(&app, &state);
    let view = session.view();
    let description = settings::form::describe();

    let mut pressed: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let (event, draft) = match payload {
        SettingsEventPayload::SetBool { set_bool, value } => (
            controller::Event::SetBool {
                id: set_bool,
                value,
            },
            settings::AiDraft::live(&description),
        ),
        SettingsEventPayload::SetText { set_text, value } => (
            controller::Event::SetText {
                id: set_text,
                value,
            },
            settings::AiDraft::live(&description),
        ),
        SettingsEventPayload::Press {
            press,
            draft: wire,
            fields,
        } => {
            pressed = fields;
            let draft = settings::AiDraft {
                rows: wire.unwrap_or_default(),
                description: &description,
            };
            (controller::Event::Press { id: press }, draft)
        }
        SettingsEventPayload::Pick {
            pick,
            value,
            fills: None,
        } if pick == settings::form::BYO_HARNESS_ID => {
            let byo = settings::byo_rows(&value);
            return Ok(SettingsEventResponse::PreviewByo {
                snippet: byo.snippet,
                steps: byo.steps,
                token: byo.paste_token.unwrap_or_default(),
            });
        }
        SettingsEventPayload::Pick {
            pick,
            value,
            fills: None,
        } => (
            controller::Event::Pick { id: pick, value },
            settings::AiDraft::live(&description),
        ),
        SettingsEventPayload::Pick {
            pick,
            value,
            fills: Some(fills),
        } => (
            shortcut_event(pick, value, &fills, &view),
            settings::AiDraft::live(&description),
        ),
        SettingsEventPayload::Dismiss { dismiss, value } => {
            return Ok(dismiss_press(&session, &view, &dismiss, &value));
        }
    };

    let outcome = controller::handle(&event, &draft, &view);
    respond(
        outcome,
        |patch| session.apply(patch).map_err(|e| e.to_string()),
        |op| run_operation(&session, &op, &pressed),
    )
}

/// A pick from the list inside a row that fills that row's field. `current` is
/// what the field holds now, so a pick of the value already there writes nothing.
fn shortcut_event(
    pick: String,
    value: String,
    fills: &PickFills,
    view: &settings::SettingsView,
) -> settings::controller::Event {
    let current = view
        .variable_texts
        .get(&fills.row)
        .map(|s| s.as_str())
        .or_else(|| {
            if fills.row == settings::form::DIRECTOR_BASE_URL_ID {
                Some(view.director_base_url.as_str())
            } else {
                None
            }
        })
        .unwrap_or_default()
        .to_string();
    settings::controller::Event::Shortcut {
        id: pick,
        value,
        current,
    }
}

/// The wire answer for each `Outcome`, with the live-session parts handed in so
/// a test can pin the mapping. `Apply` answers `Refresh` because the page
/// redraws each tab switch from its snapshot, and `Nothing` would undo a write.
pub(super) fn respond(
    outcome: settings::controller::Outcome,
    mut apply: impl FnMut(settings::SettingsPatch) -> Result<(), String>,
    run: impl FnOnce(settings::form::RowOperation) -> Result<SettingsEventResponse, String>,
) -> Result<SettingsEventResponse, String> {
    use settings::controller::Outcome;
    match outcome {
        Outcome::Nothing => Ok(SettingsEventResponse::Nothing),
        Outcome::Apply(patch) => {
            apply(patch)?;
            Ok(SettingsEventResponse::Refresh)
        }
        Outcome::Commit(patch) => {
            if let Some(patch) = patch {
                apply(patch)?;
            }
            Ok(SettingsEventResponse::Reset)
        }
        Outcome::Reset => Ok(SettingsEventResponse::Reset),
        Outcome::ClearKey => Ok(SettingsEventResponse::ClearKey),
        Outcome::Fill { id, value, patch } => {
            if let Some(patch) = patch {
                apply(patch)?;
            }
            Ok(SettingsEventResponse::Fill {
                id: id.to_string(),
                value: value.to_string(),
            })
        }
        Outcome::Run(op) => run(op),
    }
}

/// What a button press performs, so `run_operation` can be tested.
/// `SettingsSession` is the real one and needs a live `AppHandle`. Without this
/// seam a test cannot see a press that reaches no method at all.
pub(super) trait Operations {
    fn open_action_log(&self) -> Result<(), String>;
    fn spawn(&self, character: String, name: String);
    fn dismiss(&self, id: String);
}

impl Operations for settings::SettingsSession {
    fn open_action_log(&self) -> Result<(), String> {
        settings::SettingsSession::open_action_log(self)
    }

    fn spawn(&self, character: String, name: String) {
        settings::SettingsSession::spawn(self, character, name);
    }

    fn dismiss(&self, id: String) {
        settings::SettingsSession::dismiss(self, id);
    }
}

/// Dismiss the Instance a list press names. Not a `RowOperation`: the press
/// names a list row, and only the roster knows whether that Instance is still
/// there. A stale press from the page's snapshot does nothing.
fn dismiss_press(
    session: &dyn Operations,
    view: &settings::SettingsView,
    row: &str,
    id: &str,
) -> SettingsEventResponse {
    if row == settings::form::INSTANCES_ID && view.instance(id).is_some() {
        session.dismiss(id.to_string());
    }
    SettingsEventResponse::Nothing
}

/// Run the operations Rust keeps, and hand the page only what it owns. The two
/// clipboard writes cross because WebKit gives `writeText` only the click's own
/// turn. The page has no case for a `SettingsSession` method handed to it.
fn run_operation(
    session: &dyn Operations,
    op: &settings::form::RowOperation,
    fields: &std::collections::HashMap<String, String>,
) -> Result<SettingsEventResponse, String> {
    use settings::form::RowOperation;
    let field = |id: &str| fields.get(id).cloned().unwrap_or_default();
    match op {
        RowOperation::OpenActionLog => session
            .open_action_log()
            .map(|()| SettingsEventResponse::Nothing),
        // Nothing to redraw yet: the frame loop owns the roster and pushes
        // `settings-refresh` on the tick that spawns the Instance.
        RowOperation::Spawn => {
            session.spawn(
                field(settings::form::NEW_CHARACTER_ID),
                field(settings::form::NEW_NAME_ID),
            );
            Ok(SettingsEventResponse::Nothing)
        }
        _ => Ok(SettingsEventResponse::Run {
            operation: op.clone(),
        }),
    }
}

/// What one open does with the shared Settings window.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SettingsOpen {
    Create,
    Show,
    Focus,
    FocusAndReload,
    Rebuild,
}

/// Side effects of one open, in order. `dispatch_settings` runs this list
/// and nothing else, so a second open cannot grow a focus call unnoticed.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SettingsEffect {
    Build,
    Unminimize,
    Focus,
    Raise,
    Reload,
    /// Drop the window. Tauri keeps the label until `Destroyed`, so this
    /// list does not also build. Building before that fails.
    Destroy,
}

pub(super) fn settings_effects(plan: SettingsOpen) -> &'static [SettingsEffect] {
    match plan {
        SettingsOpen::Create => &[SettingsEffect::Build, SettingsEffect::Raise],
        // Raise delivers WM_SETFOCUS. Wry's subclass then MoveFocus and hangs.
        SettingsOpen::Show => &[],
        SettingsOpen::Focus => &[
            SettingsEffect::Unminimize,
            SettingsEffect::Focus,
            SettingsEffect::Raise,
        ],
        SettingsOpen::FocusAndReload => &[
            SettingsEffect::Unminimize,
            SettingsEffect::Focus,
            SettingsEffect::Raise,
            SettingsEffect::Reload,
        ],
        // Focus here would MoveFocus a window that is still loading.
        SettingsOpen::Rebuild => &[SettingsEffect::Destroy],
    }
}

/// What to run once `Destroyed` has freed the label. A window the user
/// closed is not built again.
pub(super) fn settings_rebuild_effects(rebuild_pending: bool) -> &'static [SettingsEffect] {
    if rebuild_pending {
        settings_effects(SettingsOpen::Create)
    } else {
        &[]
    }
}

/// `reload` is the Chat path. `document_ready` is navigation finished.
/// `load_stalled` is that load past the deadline. `rebuild_pending` means
/// destroy has started and this open waits for the label to free.
pub(super) fn settings_open(
    exists: bool,
    reload: bool,
    document_ready: bool,
    load_stalled: bool,
    rebuild_pending: bool,
) -> SettingsOpen {
    if rebuild_pending {
        // The label stays registered until Destroyed. Building here fails.
        return SettingsOpen::Show;
    }
    if !exists {
        return SettingsOpen::Create;
    }
    if !document_ready && load_stalled {
        return SettingsOpen::Rebuild;
    }
    if !document_ready {
        return SettingsOpen::Show;
    }
    if reload {
        SettingsOpen::FocusAndReload
    } else {
        SettingsOpen::Focus
    }
}

/// Past this, the next open drops a Settings document that never finished.
/// Inside it, the open stays a no-op so MoveFocus cannot hang WebView2.
pub(super) const SETTINGS_LOAD_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) fn settings_load_expired(loading_for: Option<Duration>) -> bool {
    loading_for.is_some_and(|elapsed| elapsed >= SETTINGS_LOAD_TIMEOUT)
}

fn settings_loading_for(app: &tauri::AppHandle) -> Option<Duration> {
    let state = app.try_state::<SettingsState>()?;
    let since = state.loading_since.lock().ok()?;
    since.map(|started| started.elapsed())
}

fn settings_rebuild_pending(app: &tauri::AppHandle) -> bool {
    app.try_state::<SettingsState>()
        .is_some_and(|state| state.rebuild_after_destroy.load(Ordering::Acquire))
}

fn arm_settings_rebuild(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<SettingsState>() {
        state.rebuild_after_destroy.store(true, Ordering::Release);
    }
}

fn take_settings_rebuild(app: &tauri::AppHandle) -> bool {
    app.try_state::<SettingsState>()
        .is_some_and(|state| state.rebuild_after_destroy.swap(false, Ordering::AcqRel))
}

fn settings_document_ready(app: &tauri::AppHandle) -> bool {
    let Some(state) = app.try_state::<SettingsState>() else {
        return false;
    };
    let built = state.settings_built.load(Ordering::Acquire);
    built != 0 && built == state.settings_loaded.load(Ordering::Acquire)
}

/// Start a Settings document. The page-load handler passes this generation
/// back, so a completion from an older window cannot mark the new one ready.
fn begin_settings_document(app: &tauri::AppHandle) -> u64 {
    let Some(state) = app.try_state::<SettingsState>() else {
        return 0;
    };
    if let Ok(mut since) = state.loading_since.lock() {
        *since = Some(Instant::now());
    }
    state.settings_built.fetch_add(1, Ordering::AcqRel) + 1
}

fn finish_settings_document(app: &tauri::AppHandle, generation: u64) {
    let Some(state) = app.try_state::<SettingsState>() else {
        return;
    };
    if state.settings_built.load(Ordering::Acquire) == generation {
        state.settings_loaded.store(generation, Ordering::Release);
        if let Ok(mut since) = state.loading_since.lock() {
            *since = None;
        }
    }
}

/// Open or raise Settings aimed at one row. A loaded window reloads from the
/// next snapshot. One still loading has no listener, so the snapshot carries
/// the aim.
pub(super) fn open_settings_at(app: &tauri::AppHandle, reveal: settings::form::Reveal) {
    if let Some(state) = app.try_state::<SettingsState>() {
        state.reveal.aim(reveal);
    }
    // Off the pump: `names_hint_act` is async, so this queues the build.
    dispatch_settings(app.clone(), true);
}

/// The notice's two buttons. `async` is load-bearing on Windows: a sync
/// command runs on WebView2's pump thread, and building Settings there
/// leaves the window blank.
#[tauri::command]
pub async fn names_hint_act(
    action: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, SettingsState>,
) -> Result<names_hint::HintPush, String> {
    let press = names_hint::Press::parse(&action)
        .ok_or_else(|| format!("unknown notice action: {action}"))?;
    let acted = names_hint::live()
        .acted(press, &state.settings, &state.path)
        .map_err(|why| why.to_string())?;
    if let names_hint::Then::Reveal(reveal) = acted.then {
        open_settings_at(&app, reveal);
    }
    Ok(acted.push)
}

/// Open Settings from a webview. `async` is load-bearing on Windows: a sync
/// command runs on WebView2's pump thread and building Settings there leaves
/// the window blank. Tray and the menu call `present_settings` instead.
#[tauri::command]
pub async fn show_settings(app: tauri::AppHandle) {
    present_settings(app);
}

/// Open Settings on the AI source picker. Chat's first-run landing offers it to
/// a user who wants a source other than the branded Harnesses. `async` for the
/// reason `show_settings` is.
#[tauri::command]
pub async fn show_ai_source(app: tauri::AppHandle) {
    open_settings_at(&app, settings::form::Reveal::AiSource);
}

/// Raise Settings, or build it. Main-thread callers run the build inline;
/// a webview command is async, so this queues off WebView2's pump.
pub(super) fn present_settings(app: tauri::AppHandle) {
    dispatch_settings(app, false);
}

/// `reload` asks the open page to pick up a new aim. A window this call
/// creates is not reloaded: the emit would run before navigation finishes.
fn dispatch_settings(app: tauri::AppHandle, reload: bool) {
    if app.try_state::<SettingsState>().is_none() {
        eprintln!("settings: opened before the shell was ready");
        return;
    }
    if let Some(slot) = app.try_state::<QuickMessageAside>() {
        slot.note("settings");
    }

    // Same clone-then-post as `open_chat`: the closure takes the handle,
    // `run_on_main_thread` still borrows `app`.
    let handle = app.clone();
    if let Err(why) = app.run_on_main_thread(move || {
        let existing = handle.get_webview_window("settings");
        let ready = settings_document_ready(&handle);
        let plan = settings_open(
            existing.is_some(),
            reload,
            ready,
            settings_load_expired(settings_loading_for(&handle)),
            settings_rebuild_pending(&handle),
        );
        apply_settings_effects(&handle, existing, settings_effects(plan));
    }) {
        eprintln!("settings webview: {why}");
    }
}

/// The Harness did not take a model or effort Settings applied. Restore the saved
/// value before the wake that found it returns, so the next wake does not retry it
/// and a restart does not bring it back. Then tell an open Settings window to redraw.
pub(super) fn restore_not_applied(app: &tauri::AppHandle, failures: &[harness::ConfigFailure]) {
    let Some(state) = app.try_state::<SettingsState>() else {
        return;
    };
    if let Err(why) = settings::restore_failed(&state.settings, &state.path, failures) {
        eprintln!("settings: could not put back a value the Harness refused: {why}");
    }
    let window = app.clone();
    let _ = app.run_on_main_thread(move || platform::refresh_settings(&window));
}

fn apply_settings_effects(
    handle: &tauri::AppHandle,
    mut window: Option<tauri::WebviewWindow>,
    effects: &[SettingsEffect],
) {
    for effect in effects {
        match effect {
            SettingsEffect::Build => {
                let generation = begin_settings_document(handle);
                match build_settings(handle, generation) {
                    Ok(built) => window = Some(built),
                    Err(why) => {
                        eprintln!("settings webview: {why}");
                        return;
                    }
                }
            }
            SettingsEffect::Unminimize => {
                if let Some(window) = &window {
                    let _ = window.unminimize();
                }
            }
            SettingsEffect::Focus => {
                if let Some(window) = &window {
                    let _ = window.set_focus();
                }
            }
            SettingsEffect::Raise => {
                if let Some(window) = &window {
                    if let Err(why) = platform::raise_above_overlay(window) {
                        eprintln!("settings webview raise: {why}");
                    }
                }
            }
            SettingsEffect::Reload => platform::refresh_settings(handle),
            SettingsEffect::Destroy => {
                let Some(open) = window.take() else {
                    return;
                };
                arm_settings_rebuild(handle);
                let app = handle.clone();
                open.on_window_event(move |event| {
                    if !matches!(event, tauri::WindowEvent::Destroyed) {
                        return;
                    }
                    let next = settings_rebuild_effects(take_settings_rebuild(&app));
                    if next.is_empty() {
                        return;
                    }
                    apply_settings_effects(&app, None, next);
                });
                // Controller::Close before the HWND, same order as quit.
                if let Err(why) = tauri::Webview::close(open.as_ref()) {
                    eprintln!("settings webview close: {why}");
                    let _ = take_settings_rebuild(handle);
                    return;
                }
                if let Err(why) = open.destroy() {
                    eprintln!("settings webview destroy: {why}");
                    let _ = take_settings_rebuild(handle);
                }
            }
        }
    }
}

pub(super) fn persist_settings(
    settings: &std::sync::Mutex<settings::Settings>,
    path: &std::path::Path,
) {
    if let Err(why) = settings::flush_settings(settings, path) {
        eprintln!("settings: {why}");
    }
}

/// Build the Settings webview window. `generation` is the document this
/// build started; the load handler records it when navigation finishes.
fn build_settings(
    app: &tauri::AppHandle,
    generation: u64,
) -> Result<tauri::WebviewWindow, tauri::Error> {
    let _spawned_ctrl_c = platform::SpawnedCtrlC::hold();
    let handle = app.clone();
    WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
        .title("Settings")
        .inner_size(600.0, 520.0)
        .min_inner_size(480.0, 400.0)
        // Settings wears the Chat UI, whose rules assume Chat's see-through window.
        .transparent(platform::see_through_draws())
        .focused(true)
        .on_page_load(move |_window, payload| {
            if payload.event() != tauri::webview::PageLoadEvent::Finished {
                return;
            }
            // about:blank finishes first. It is not the Settings document.
            if payload.url().as_str().starts_with("about:") {
                return;
            }
            finish_settings_document(&handle, generation);
        })
        .build()
        .inspect(|window| glass::wear(window, &chat_ui_now(app.try_state().as_deref())))
}
