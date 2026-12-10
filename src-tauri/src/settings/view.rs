//! What the Settings window shows, read off the Settings and the running
//! Harness.

use super::{caffeinate_flags, form, ChatAppearance, ModifierWords, Settings};
use crate::consent::ConsentRow;
use crate::{consent, dev_flags, model};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// One running character, as settings lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceRow {
    pub id: String,
    pub name: String,
    pub character: String,
    /// This Instance's own layer of the Character Prompt (ADR-0012). Not shown
    /// in the Settings window: these rows are also how `chat_opening` reads the
    /// roster, and the Prompt tab is where the text is read and written.
    pub prompt: String,
}

/// What the settings window shows. Built from the live file and roster so the
/// window holds no copy that could drift.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SettingsView {
    pub director_enabled: bool,
    pub proactive_wakes: bool,
    pub harness_memory: bool,
    pub do_not_disturb: bool,
    pub sound: bool,
    pub hidden: bool,
    pub hide_in_fullscreen: bool,
    pub launch_at_login: bool,
    pub hide_hotkey: String,
    pub excluded_applications: Vec<String>,
    pub character: String,
    pub last_payload: Option<String>,
    pub installed: Vec<String>,
    pub instances: Vec<InstanceRow>,
    pub director_base_url: String,
    pub director_model: String,
    /// Whether a key is stored — never the raw secret itself.
    pub api_key_set: bool,
    pub api_key_fingerprint: String,
    /// Non-empty when the last store read failed. Distinct from unset.
    pub api_key_error: String,
    /// The Completer source popup's title in force: Off, a preset name, or
    /// Custom. The exported variable outranks the file, as on the endpoint
    /// rows. The command line beside it is a `variable_texts` row.
    pub harness: String,
    /// What the attachment is doing. Not attached, attached but not signed in,
    /// or attached.
    pub harness_state: String,
    /// The registration box's Harness picker, snippet and instructions.
    /// The picker is the file's alone - no variable owns it, because nothing
    /// but this box reads it.
    pub byo_harness: String,
    pub byo_snippet: String,
    pub byo_steps: String,
    /// The raw token for Hermes interactive paste. Empty when snippet already
    /// embeds the token (Claude, Codex, Grok, OpenCode, Pi).
    pub byo_token: String,
    /// The Development switches by form row id: the exported variable's value
    /// where it owns the row, else the file's. Keyed, so a new row needs no new
    /// field or binding.
    pub development_switches: HashMap<String, bool>,
    /// Every text row a variable can own, by form row id: the exported
    /// variable's value where it owns the row, else the file's.
    pub variable_texts: HashMap<String, String>,
    /// Settings intent for each capability, separate from its OS grant.
    pub consent: Vec<ConsentRow>,
    /// Which Chat UI design is selected: minimal, terminal, or glass.
    pub chat_ui: String,
    pub chat_appearance: ChatAppearance,
    pub language: String,
    /// A model or effort the attached Harness did not take.
    pub not_applied: Vec<crate::harness::NotAppliedNotice>,
    pub caffeinate_display: bool,
    pub caffeinate_idle: bool,
    pub caffeinate_disk: bool,
    pub caffeinate_system: bool,
}

/// One row's value, in the three shapes the page draws. Untagged, so a
/// checkbox reads a bare `true` and a text row a bare string, which is what
/// `src/settings.js` indexes out of `values`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RowValue {
    Bool(bool),
    Text(String),
    /// The Instances list. Objects rather than printed lines, because Dismiss
    /// has to name an Instance by its id and a line throws the id away.
    Instances(Vec<InstanceRow>),
}

/// The Development switches, by row id, as the window must draw them. Through
/// `dev_flags`, the one place that decides what an exported variable does to a
/// switch.
fn development_switches(settings: &Settings) -> HashMap<String, bool> {
    HashMap::from([
        (
            form::TRACE_FRAMES_ID.to_string(),
            dev_flags::TRACE_FRAMES.in_force(settings.trace_frames),
        ),
        (
            form::TRACE_HITTEST_ID.to_string(),
            dev_flags::TRACE_HITTEST.in_force(settings.trace_hittest),
        ),
        (
            form::TRACE_DIRECTOR_ID.to_string(),
            dev_flags::TRACE_DIRECTOR.in_force(settings.trace_director),
        ),
        (
            form::TRACE_ENGINE_ID.to_string(),
            dev_flags::TRACE_ENGINE.in_force(settings.trace_engine),
        ),
        (
            form::DIRECTOR_BLANK_ID.to_string(),
            dev_flags::DIRECTOR_BLANK.in_force(settings.director_blank),
        ),
        (form::PI_PROJECT_MCP_ID.to_string(), settings.pi_project_mcp),
        (
            form::CAPTURABLE_ID.to_string(),
            dev_flags::CAPTURABLE.in_force(settings.capturable),
        ),
    ])
}

/// Every text row a variable can own, by row id, with the same precedence. Both
/// windows fill a row from this map by id, whichever tab the row sits on.
fn variable_texts(settings: &Settings) -> HashMap<String, String> {
    HashMap::from([
        (
            form::HARNESS_COMMAND_ID.to_string(),
            harness_in_force(settings).1,
        ),
        (
            form::DIRECTOR_TIMEOUT_SECS_ID.to_string(),
            limit_in_force::<u64>(model::TIMEOUT_SECS, &settings.director_timeout_secs),
        ),
        (
            form::DIRECTOR_MAX_TOKENS_ID.to_string(),
            limit_in_force::<u32>(model::MAX_TOKENS, &settings.director_max_tokens),
        ),
        (
            form::DIRECTOR_WAKE_SECS_ID.to_string(),
            limit_in_force::<u64>(model::WAKE_SECS, &settings.director_wake_secs),
        ),
        (
            form::HARNESS_AUTH_RETRY_SECS_ID.to_string(),
            limit_in_force::<u64>(
                crate::harness::AUTH_RETRY_SECS,
                &settings.harness_auth_retry_secs,
            ),
        ),
        (
            form::HARNESS_TURN_TIMEOUT_SECS_ID.to_string(),
            limit_in_force::<u64>(
                crate::harness::TURN_TIMEOUT_SECS,
                &settings.harness_turn_timeout_secs,
            ),
        ),
        // Not a limit either: the app cannot know which values the user's
        // host takes, so whatever was typed is shown back.
        (
            form::DIRECTOR_REASONING_EFFORT_ID.to_string(),
            model::env_or_file(model::REASONING_EFFORT, &settings.director_reasoning_effort),
        ),
        // Not a limit: any path the user typed is shown back verbatim, because
        // a path this machine has not got yet is still the one to keep.
        (
            form::MCP_BIN_ID.to_string(),
            model::env_or_file(crate::harness::MCP_BIN, &settings.mcp_bin),
        ),
        (
            form::HARNESS_CWD_ID.to_string(),
            model::env_or_file(crate::harness::CWD, &settings.harness_cwd),
        ),
        (
            form::HOVER_DELAY_MS_ID.to_string(),
            limit_in_force::<u64>(
                crate::overlay_window::HOVER_DELAY_MS_VAR,
                &settings.hover_delay_ms,
            ),
        ),
    ])
}

/// One Completer limit as the window shows it. A value `dev_flags::seed` treats
/// as unset (blank, junk, out of range, zero) shows blank, so the placeholder
/// names the default, and a blur that saves the blank loses nothing.
fn limit_in_force<T>(var: &str, file: &str) -> String
where
    T: std::str::FromStr + fmt::Display + Default + PartialEq,
{
    match model::env_or_file(var, file).trim().parse::<T>() {
        Ok(value) if value != T::default() => value.to_string(),
        _ => String::new(),
    }
}

/// The Completer source rows as drawn: the popup title in force and the command
/// line beside it. `FIDGET_HARNESS` outranks the file, as in
/// `harness::from_settings`.
fn harness_in_force(settings: &Settings) -> (String, String) {
    // `std::env::var` rather than `model::env_override`: exported-and-empty is
    // Off here, not a fall-through, and the window has to print what
    // `harness::from_settings` will act on.
    match std::env::var(crate::harness::VAR) {
        Ok(exported) => form::harness_rows(&exported, ""),
        Err(_) => form::harness_rows(&settings.harness, &settings.harness_command),
    }
}

/// What the Completer source row says about the attachment. Not signed in names
/// the login command for the user's own terminal: fidget holds no credential
/// (ADR-0018), asks for none, and runs no login.
fn harness_state(harness: Option<&crate::harness::HarnessInspect>) -> String {
    match harness {
        None => "Not attached. The HTTP endpoint below is the AI brain.".to_string(),
        Some(attached) => match &attached.login {
            Some(login) => format!(
                "{} attached but not authenticated. Run `{login}` in a terminal - \
                 Fidget never asks for it.",
                attached.name
            ),
            // Configured and not answering is not attached: `completer_from`
            // keeps the handle while the Director runs on Static (ADR-0008). A
            // missing CLI waits for an install.
            None if !attached.alive => match &attached.missing {
                Some(command) => format!(
                    "`{command}` is not installed, so {} is not running and the fidget runs on \
                     static weights. Fidget does not bundle `{command}` - install it{}, or switch AI \
                     source to Model API to use an HTTP endpoint.",
                    attached.name,
                    crate::harness::install_page(command)
                        .map(|(_, url)| format!(" from {url}"))
                        .unwrap_or_default(),
                ),
                // Apply starts the attach itself and the handshake takes a
                // second or two. "Set but not running" over that wait reads as
                // a Harness that never will be.
                None if attached.initializing => format!(
                    "{} is starting. Chat waits until it answers, and the AI runs on static \
                     weights meanwhile.",
                    attached.name
                ),
                None if attached.unhealthy.is_some() => format!(
                    "{} is unhealthy: {} The fidget runs on static weights until it is fixed.",
                    attached.name,
                    attached
                        .unhealthy
                        .as_ref()
                        .map(crate::harness::LaunchFailure::sentence)
                        .unwrap_or_default()
                ),
                None if attached.failed.is_some() => format!(
                    "{} failed to start: {} The fidget runs on static weights until it answers.",
                    attached.name,
                    attached
                        .failed
                        .as_ref()
                        .map(crate::harness::LaunchFailure::sentence)
                        .unwrap_or_default()
                ),
                None => format!(
                    "{} is set but not running, so the fidget runs on static weights until it \
                     answers. It stays the AI brain while it is set; you may switch AI source at any \
                     time. Apply takes effect at once.",
                    attached.name
                ),
            },
            None => match &attached.session_id {
                Some(id) => format!("{} attached, session {id}.", attached.name),
                None => format!("{} attached; no session opened yet.", attached.name),
            },
        },
    }
}

/// What to paste to point a user-run Harness at this app's MCP server.
pub struct ByoRegistration {
    pub snippet: String,
    pub steps: String,
    /// The raw token to paste at the Harness's own prompt. Only Hermes asks;
    /// the others carry the token inside the snippet.
    pub paste_token: Option<String>,
}

/// `token` is the raw token. Templates add `Bearer ` themselves.
fn byo_registration(harness: &str, url: &str, token: &str) -> ByoRegistration {
    match harness {
        // Remove first: Claude Code answers a re-add by keeping the old URL and
        // token and exiting 0, and both change every launch. No `-s project`:
        // it writes a checked-in `.mcp.json`, which would commit the token.
        "claude" => ByoRegistration {
            snippet: format!(
                "claude mcp remove fidget 2>/dev/null\n\
                 claude mcp add --transport http fidget \"{url}\" \
                 --header \"Authorization: Bearer {token}\""
            ),
            steps: "Run both lines in a terminal, then exit your Claude session and start a \
             new one with `claude`. The remove is not optional: re-adding a name Claude \
             Code already knows keeps the old URL and token and reports success. Add `-s \
             user` only if you want the same entry in every project. `claude mcp list` \
             says whether it connected."
                .to_string(),
            paste_token: None,
        },
        "codex" => ByoRegistration {
            snippet: format!(
                "export FIDGET_MCP_TOKEN='{token}'\n\
                 codex mcp add fidget --url '{url}' --bearer-token-env-var FIDGET_MCP_TOKEN"
            ),
            steps: format!(
                "Run both lines in a terminal where Codex will inherit the environment, then \
                 run `mcpServer/refresh` from your Codex session to pick up the change. If \
                 `mcpServer/refresh` is unavailable, exit your Codex session and open a new \
                 one. Alternatively, add or update `[mcp_servers.fidget]` in \
                 `~/.codex/config.toml` with `url = \"{url}\"` and `http_headers = {{ \
                 \"Authorization\" = \"Bearer {token}\" }}`."
            ),
            paste_token: None,
        },
        // Remove first: `copilot mcp add` refuses a name it holds, and the URL
        // and token change every launch. Whether a running session re-reads its
        // config is unmeasured, so the steps ask for a new session.
        "copilot" => ByoRegistration {
            snippet: format!(
                "copilot mcp remove fidget 2>/dev/null\n\
                 copilot mcp add --transport http fidget \"{url}\" \
                 --header \"Authorization: Bearer {token}\""
            ),
            steps: "Run both lines in a terminal, then start a new `copilot` session. The \
             remove is not optional: `copilot mcp add` refuses a name it already \
             holds. This writes `~/.copilot/mcp-config.json` (user scope). \
             `copilot mcp list` says whether it is registered."
                .to_string(),
            paste_token: None,
        },
        "cursor-agent" => ByoRegistration {
            snippet: format!(
                "{{\n\
                 \x20 \"mcpServers\": {{\n\
                 \x20   \"fidget\": {{\n\
                 \x20     \"url\": \"{url}\",\n\
                 \x20     \"headers\": {{\n\
                 \x20       \"Authorization\": \"Bearer {token}\"\n\
                 \x20     }}\n\
                 \x20   }}\n\
                 \x20 }}\n\
                 }}"
            ),
            steps: "A fragment for `.cursor/mcp.json` (project) or `~/.cursor/mcp.json`, \
             not a command. Add or update the `fidget` entry under `mcpServers`, \
             then run `cursor-agent mcp enable fidget` in a terminal and start a \
             new session. `cursor-agent mcp list` reports."
                .to_string(),
            paste_token: None,
        },
        "pi" => ByoRegistration {
            snippet: format!(
                "{{\n\
                 \x20 \"mcpServers\": {{\n\
                 \x20   \"fidget\": {{\n\
                 \x20     \"url\": \"{url}\",\n\
                 \x20     \"lifecycle\": \"eager\",\n\
                 \x20     \"headers\": {{\n\
                 \x20       \"Authorization\": \"Bearer {token}\"\n\
                 \x20     }}\n\
                 \x20   }}\n\
                 \x20 }}\n\
                 }}"
            ),
            steps: "A fragment for `.mcp.json` (project) or `~/.pi/agent/mcp.json`, not a \
             command. Add or update the `fidget` entry under `mcpServers`. Then run \
             `/reload` followed by `/mcp reconnect fidget` in your Pi session."
                .to_string(),
            paste_token: None,
        },
        "grok" => ByoRegistration {
            snippet: format!(
                "grok mcp add fidget \"{url}\" --transport http \
                 --header \"Authorization: Bearer {token}\""
            ),
            steps: "Run it in a terminal; `grok mcp add` overwrites in place, so re-running it \
             after a relaunch is enough. It defaults to user scope (`~/.grok/config.toml`). \
             Add `--scope project` only if you want project-local config (careful: shareable \
             config should not commit the token). Then in your live Grok session, run `/mcps` \
             and press `r` to reload. `grok mcp doctor fidget` reports."
                .to_string(),
            paste_token: None,
        },
        "hermes" => ByoRegistration {
            snippet: format!("hermes mcp add fidget --url '{url}' --auth header"),
            steps: format!(
                "Run it in a terminal, then paste the raw token (no `Bearer` prefix) at the \
                 interactive prompt. This stores `MCP_FIDGET_API_KEY` in `~/.hermes/.env` \
                 and adds the header `Bearer ${{MCP_FIDGET_API_KEY}}`. Then run `/reload-mcp` \
                 in your Hermes session. Alternatively, add or update `fidget:` under \
                 `mcp_servers:` in `~/.hermes/config.yaml` with `url: \"{url}\"` and `headers:` \
                 → `Authorization: \"Bearer <token>\"`; keep the indentation exactly. \
                 `hermes mcp test fidget` reports."
            ),
            paste_token: Some(token.to_string()),
        },
        // Restart, not `/reload`: OpenCode reads its config once at start, and
        // `/reload` (sst/opencode#6719) is an open feature request, not a
        // shipped command.
        "opencode" => ByoRegistration {
            snippet: format!(
                "opencode mcp add fidget --url '{url}' --header \"Authorization=Bearer {token}\""
            ),
            steps: format!(
                "Run it in a terminal, then restart your OpenCode session. OpenCode does not \
                 re-read MCP mid-session. If OpenCode tries OAuth, set `\"oauth\": false` in \
                 the config. Alternatively, merge this flat `mcp.fidget` content into \
                 `opencode.jsonc` (not nested `mcp.servers`): `{{ \"mcp\": {{ \"fidget\": \
                 {{ \"type\": \"remote\", \"url\": \"{url}\", \"oauth\": false, \"headers\": \
                 {{ \"Authorization\": \"Bearer {token}\" }} }} }} }}`. `opencode mcp list` \
                 reports."
            ),
            paste_token: None,
        },
        _ => ByoRegistration {
            snippet: format!("URL:   {url}\nToken: {token}"),
            steps: format!(
                "No generated snippet for {harness:?}. Point the Harness at that URL over \
                 Streamable HTTP and have it send `Authorization: Bearer <token>`."
            ),
            paste_token: None,
        },
    }
}

/// The registration box's Harness, resting on the first name the picker
/// offers so the box is never blank on a first visit.
fn byo_harness_in_force(settings: &Settings) -> String {
    match settings.byo_harness.trim() {
        "" => form::HARNESS_PRESETS[0].to_string(),
        picked => picked.to_string(),
    }
}

/// The registration box's rows for `harness`. The snippet is empty when the
/// loopback server did not bind this run, the only way there is nothing to show.
pub fn byo_rows(harness: &str) -> ByoRegistration {
    match crate::mcp_http::endpoint() {
        Some(endpoint) => {
            let (url, token) = endpoint.registration();
            byo_registration(harness, &url, token.expose_to_code())
        }
        None => ByoRegistration {
            snippet: String::new(),
            steps: "The loopback MCP server did not start this run, so there is nothing to \
             register. Restarting Fidget is the fix; stderr says why it failed."
                .to_string(),
            paste_token: None,
        },
    }
}

impl SettingsView {
    pub fn from_parts(
        settings: &Settings,
        last_payload: Option<String>,
        installed: Vec<String>,
        instances: Vec<InstanceRow>,
        api_key: (bool, String, String),
        harness: Option<crate::harness::HarnessInspect>,
    ) -> Self {
        let (api_key_set, api_key_fingerprint, api_key_error) = api_key;
        let byo = byo_rows(&byo_harness_in_force(settings));
        Self {
            // The value in force, as the Development rows show theirs: an
            // exported switch reads as it exported, however the file has it.
            director_enabled: model::director_in_force(settings.director_enabled),
            proactive_wakes: settings.proactive_wakes,
            harness_memory: settings.harness_memory,
            do_not_disturb: settings.do_not_disturb,
            sound: settings.sound,
            hidden: settings.hidden,
            hide_in_fullscreen: settings.hide_in_fullscreen,
            launch_at_login: settings.launch_at_login,
            hide_hotkey: settings.hide_hotkey.display(ModifierWords::current()),
            excluded_applications: settings.excluded_applications.clone(),
            character: settings.character.clone(),
            last_payload,
            installed,
            instances,
            // The resolved endpoint, not the file's: an exported variable
            // outranks the file in `model::resolve`, and a window that printed
            // the file value would name a host the Director never calls.
            director_base_url: model::env_or_file(model::BASE_URL, &settings.director_base_url),
            director_model: model::env_or_file(model::MODEL, &settings.director_model),
            api_key_set,
            api_key_fingerprint,
            api_key_error,
            harness: harness_in_force(settings).0,
            harness_state: harness_state(harness.as_ref()),
            not_applied: harness
                .as_ref()
                .map(|inspect| inspect.not_applied.clone())
                .unwrap_or_default(),
            byo_harness: byo_harness_in_force(settings),
            byo_snippet: byo.snippet,
            byo_steps: byo.steps,
            byo_token: byo.paste_token.unwrap_or_default(),
            development_switches: development_switches(settings),
            caffeinate_display: settings.caffeinate_display,
            caffeinate_idle: settings.caffeinate_idle,
            caffeinate_disk: settings.caffeinate_disk,
            caffeinate_system: settings.caffeinate_system,
            variable_texts: variable_texts(settings),
            consent: consent::rows(|id| settings.wants_consent(id)),
            chat_ui: settings.chat_ui.clone(),
            chat_appearance: settings.chat_appearance,
            language: crate::i18n::flag()
                .map(|lang| lang.code().to_string())
                .unwrap_or_else(|| settings.language.clone()),
        }
    }

    /// Every value the page draws, by the form row id it asks for. The one
    /// place row ids and file field names meet; `form.rs`'s fixture test pins
    /// the key set to `describe()`.
    pub fn row_values(&self) -> BTreeMap<String, RowValue> {
        let text = |value: &str| RowValue::Text(value.to_string());
        let popup = |id: &str| RowValue::Text(self.popup_value(id).unwrap_or_default());
        let mut values = BTreeMap::from([
            (
                form::DND_ID.to_string(),
                RowValue::Bool(self.do_not_disturb),
            ),
            (form::SOUND_ID.to_string(), RowValue::Bool(self.sound)),
            (form::HIDDEN_ID.to_string(), RowValue::Bool(self.hidden)),
            (
                form::FULLSCREEN_ID.to_string(),
                RowValue::Bool(self.hide_in_fullscreen),
            ),
            (
                form::LAUNCH_ID.to_string(),
                RowValue::Bool(self.launch_at_login),
            ),
            (form::HOTKEY_ID.to_string(), text(&self.hide_hotkey)),
            (form::CHARACTER_ID.to_string(), text(&self.character)),
            (
                form::INSTANCES_ID.to_string(),
                RowValue::Instances(self.instances.clone()),
            ),
            (form::NEW_NAME_ID.to_string(), text("")),
            // New starts on the Character in force.
            (form::NEW_CHARACTER_ID.to_string(), text(&self.character)),
            (
                form::DIRECTOR_ID.to_string(),
                RowValue::Bool(self.director_enabled),
            ),
            (
                form::PROACTIVE_ID.to_string(),
                RowValue::Bool(self.proactive_wakes),
            ),
            (
                form::HARNESS_MEMORY_ID.to_string(),
                RowValue::Bool(self.harness_memory),
            ),
            (form::HARNESS_ID.to_string(), text(&self.harness)),
            (
                form::HARNESS_STATE_ID.to_string(),
                text(&self.harness_state),
            ),
            (form::BYO_HARNESS_ID.to_string(), text(&self.byo_harness)),
            (form::BYO_SNIPPET_ID.to_string(), text(&self.byo_snippet)),
            (form::BYO_TOKEN_ID.to_string(), text(&self.byo_token)),
            (form::BYO_STEPS_ID.to_string(), text(&self.byo_steps)),
            (
                form::DIRECTOR_BASE_URL_PICK_ID.to_string(),
                popup(form::DIRECTOR_BASE_URL_PICK_ID),
            ),
            (
                form::DIRECTOR_BASE_URL_ID.to_string(),
                text(&self.director_base_url),
            ),
            (
                form::DIRECTOR_MODEL_ID.to_string(),
                text(&self.director_model),
            ),
            (
                form::HARNESS_MODEL_ID.to_string(),
                text(&self.director_model),
            ),
            (
                form::PAYLOAD_ID.to_string(),
                text(self.last_payload.as_deref().unwrap_or_default()),
            ),
            (
                form::DIRECTOR_REASONING_EFFORT_PICK_ID.to_string(),
                popup(form::DIRECTOR_REASONING_EFFORT_PICK_ID),
            ),
            (
                form::EXCLUDED_ID.to_string(),
                RowValue::Text(self.excluded_text()),
            ),
        ]);
        // These three are keyed by row id already.
        values.extend(
            self.development_switches
                .iter()
                .map(|(id, on)| (id.clone(), RowValue::Bool(*on))),
        );
        values.extend(
            self.variable_texts
                .iter()
                .map(|(id, value)| (id.clone(), RowValue::Text(value.clone()))),
        );
        values.extend(
            self.consent
                .iter()
                .map(|row| (row.row_id(), RowValue::Bool(row.wanted))),
        );
        // Only a field the Harness did not take has a notice. A row with none has no key.
        for notice in &self.not_applied {
            let rows: &[&str] = match notice.field {
                "model" => &[form::DIRECTOR_MODEL_ID, form::HARNESS_MODEL_ID],
                _ => &[form::DIRECTOR_REASONING_EFFORT_ID],
            };
            values.extend(rows.iter().map(|row| {
                (
                    format!("{row}{}", form::NOTICE_SUFFIX),
                    RowValue::Text(notice.text.clone()),
                )
            }));
        }
        values.insert(
            form::CAFFEINATE_DISPLAY_ID.to_string(),
            RowValue::Bool(self.caffeinate_display),
        );
        values.insert(
            form::CAFFEINATE_IDLE_ID.to_string(),
            RowValue::Bool(self.caffeinate_idle),
        );
        #[cfg(target_os = "macos")]
        values.insert(
            form::CAFFEINATE_DISK_ID.to_string(),
            RowValue::Bool(self.caffeinate_disk),
        );
        values.insert(
            form::CAFFEINATE_SYSTEM_ID.to_string(),
            RowValue::Bool(self.caffeinate_system),
        );
        values.insert(
            form::CAFFEINATE_COMMAND_ID.to_string(),
            text(&match caffeinate_flags(
                self.caffeinate_display,
                self.caffeinate_idle,
                self.caffeinate_disk,
                self.caffeinate_system,
            ) {
                Ok(flags) => flags.command_label(),
                Err(_) => fidget_core::caffeinate::Empty::REASON.to_string(),
            }),
        );
        values.insert(
            "chat_ui".to_string(),
            text(&form::chat_ui_title(&self.chat_ui)),
        );
        values.insert(
            "chat_appearance".to_string(),
            text(self.chat_appearance.title()),
        );
        values.insert(
            form::LANGUAGE_ID.to_string(),
            text(&form::language_title(&self.language)),
        );
        values
    }

    /// One name per line, the same text the excluded-applications field edits.
    pub fn excluded_text(&self) -> String {
        self.excluded_applications.join("\n")
    }

    /// What the key field shows when it is empty. The placeholder, not the
    /// value: a fingerprint sitting in the field would be committed as a key
    /// on the next blur.
    pub fn api_key_placeholder(&self) -> String {
        if model::env_override(model::API_KEY).is_some() {
            // The variable's key is the one `resolve` hands the Completer, so
            // the stored fingerprint would name a key nothing uses.
            "Overridden by env".to_string()
        } else if !self.api_key_error.is_empty() {
            format!("Unavailable: {}", self.api_key_error)
        } else if self.api_key_set {
            format!("Set: {}", self.api_key_fingerprint)
        } else {
            "Not set".into()
        }
    }

    /// What the popup with this id shows now, or `None` for an id the form
    /// lacks. A pick already showing is a no-op, so a restated Custom command
    /// line stays as typed.
    pub fn popup_value(&self, id: &str) -> Option<String> {
        match id {
            form::CHARACTER_ID => Some(self.character.clone()),
            form::HARNESS_ID => Some(self.harness.clone()),
            form::BYO_HARNESS_ID => Some(self.byo_harness.clone()),
            form::DIRECTOR_BASE_URL_PICK_ID => Some(form::endpoint_title(&self.director_base_url)),
            form::DIRECTOR_REASONING_EFFORT_PICK_ID => Some(form::effort_title(
                self.variable_texts
                    .get(form::DIRECTOR_REASONING_EFFORT_ID)
                    .map(String::as_str)
                    .unwrap_or_default(),
            )),
            "chat_appearance" => Some(self.chat_appearance.title().to_string()),
            form::LANGUAGE_ID => Some(form::language_title(&self.language)),
            _ => None,
        }
    }

    /// The Instance a Dismiss press names, or `None` once the roster no longer
    /// carries it: the page draws from a snapshot, and a fidget can go while
    /// that list is on screen.
    pub fn instance(&self, id: &str) -> Option<&InstanceRow> {
        self.instances.iter().find(|row| row.id == id)
    }

    /// Whether Clear key has anything to clear. A key the store would not
    /// hand over counts: an unreadable one can still be wiped.
    pub fn clear_key_enabled(&self) -> bool {
        self.api_key_set || !self.api_key_error.is_empty()
    }
}

#[cfg(test)]
mod tests;
