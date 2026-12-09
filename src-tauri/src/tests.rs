#[cfg(not(target_os = "macos"))]
mod anchor_window;
mod chat;
mod instances;
mod menu_action;
mod overlay_window;
mod settings_window;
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

use super::*;
use crate::chat::select_harness;
use crate::menu_action::{perform_quit_action, quit_actions, QuitHost};
use crate::settings_window::{settings_event, SettingsEventPayload, SettingsEventResponse};
use fidget_core::engine::AnimationSource;
use std::path::Path;

/// A settings file under a data dir this test owns, not yet written.
fn unwritten_settings(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fidget-1730-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    settings::settings_path(&dir)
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

/// Sync commands run on the main thread. These two must stay async so a
/// settings save or a keychain prompt cannot freeze Chat and the character.
fn settings_event_returns_a_future(app: tauri::AppHandle, payload: SettingsEventPayload) {
    let fut = settings_event(app, payload);
    fn assert_send<T: Send>(_: &T) {}
    assert_send(&fut);
    let _: &dyn std::future::Future<Output = Result<SettingsEventResponse, String>> = &fut;
}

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

use fidget_core::character::{
    Character, CursorReaction, GravityScale, PackageBytes, CHARACTER_MANIFEST_FILE,
    DEFAULT_IDLE_GESTURE_EVERY_S, DEFAULT_MODEL_BASE, DEFAULT_MODEL_POWER, DEFAULT_SLEEP_AFTER_S,
    DEFAULT_SLEEP_FOR_S, REQUIRED_ANIMATIONS,
};

fn stub_character(name: &str) -> Character {
    Character {
        name: name.to_string(),
        personality: String::new(),
        animations: BTreeMap::new(),
        behaviors: BTreeMap::new(),
        art: BTreeMap::new(),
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
    }
}

/// A two-display Mac.
const PRIMARY: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 1920.0,
    height: 1080.0,
};

const SECOND: Rect = Rect {
    x: 1920.0,
    y: 0.0,
    width: 1512.0,
    height: 982.0,
};

fn stub_inspect() -> model::DirectorInspect {
    model::DirectorInspect {
        enabled: true,
        configured: true,
        proactive_wakes: true,
        wake_secs: 60,
        last_payload: None,
        harness: None,
        model: "gpt-4o-mini".to_string(),
        host: "api.openai.com".to_string(),
    }
}

/// Production change that would fail this: opening Settings on WA_ACTIVE (1)
/// or WA_INACTIVE (0) in addition to WA_CLICKACTIVE (2).
#[cfg(target_os = "windows")]
mod windows_anchor_tests {
    #[test]
    fn clickactive_opens_settings() {
        const WA_CLICKACTIVE: u16 = 2;
        assert!(
            windows_activate_opens_settings(WA_CLICKACTIVE),
            "WA_CLICKACTIVE (2) should open Settings"
        );
    }

    #[test]
    fn active_does_not_open() {
        const WA_ACTIVE: u16 = 1;
        assert!(
            !windows_activate_opens_settings(WA_ACTIVE),
            "WA_ACTIVE (1) should not open Settings"
        );
    }

    #[test]
    fn inactive_does_not_open() {
        const WA_INACTIVE: u16 = 0;
        assert!(
            !windows_activate_opens_settings(WA_INACTIVE),
            "WA_INACTIVE (0) should not open Settings"
        );
    }

    fn windows_activate_opens_settings(f_active: u16) -> bool {
        crate::anchor_window::anchor_click_opens_settings(f_active)
    }
}

fn shipped_characters() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../characters")
}

/// A 2x2 RGBA frame whose top-left pixel is transparent.
const PATCHY: &[u8] = include_bytes!("../../crates/core/tests/fixtures/alpha-2x2.png");

/// A 2x2 RGBA frame with every pixel drawn, so its URL is told apart from
/// `PATCHY`'s.
const SOLID: &[u8] = include_bytes!("../../crates/core/tests/fixtures/opaque-2x2.png");

/// One Animation as these tests declare it: its name, then each frame as a
/// file name and the bytes behind it.
type Declared<'a> = (&'a str, &'a [(&'a str, &'a [u8])]);

/// A Character whose Animations are `animations`, plus one frame each for
/// every required Animation they do not name.
fn character_declaring(animations: &[Declared<'_>]) -> Character {
    let mut manifest = String::from("name = \"Blip\"\n");
    let mut files = PackageBytes::new();

    let mut declare = |name: &str, frames: &[(&str, &[u8])]| {
        let names: Vec<String> = frames.iter().map(|(file, _)| format!("{file:?}")).collect();
        manifest.push_str(&format!(
            "[animations.{name}]\nframes = [{}]\n",
            names.join(", ")
        ));
        for (file, bytes) in frames {
            files.insert((*file).to_string(), bytes.to_vec());
        }
    };

    for required in REQUIRED_ANIMATIONS {
        if !animations.iter().any(|(name, _)| *name == required) {
            declare(required, &[(&format!("{required}.png"), PATCHY)]);
        }
    }
    for (name, frames) in animations {
        declare(name, frames);
    }

    files.insert(CHARACTER_MANIFEST_FILE.to_string(), manifest.into_bytes());
    fidget_core::character::load(&files).expect("the package is valid")
}

fn url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

fn bundled_character_art() -> BTreeMap<String, CharacterArt> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../characters");
    let mut art = BTreeMap::new();
    for path in package::installed(&[root]) {
        let files = package::read(&path).expect("a bundled package reads");
        let character = fidget_core::character::load(&files).expect("a bundled package loads");
        art.insert(
            character.name.clone(),
            CharacterArt {
                art: art_urls(&character),
                smooth: character.smooth,
            },
        );
    }
    assert!(!art.is_empty(), "the repo ships Character Packages");
    art
}

fn character_json_body(response: tauri::ipc::Response) -> String {
    match tauri::ipc::IpcResponse::body(response).expect("character returns a body") {
        tauri::ipc::InvokeResponseBody::Json(json) => json,
        tauri::ipc::InvokeResponseBody::Raw(_) => {
            panic!("character must return JSON")
        }
    }
}

/// The invariant `art_urls` exists to hold: the webview indexes this list
/// by the index the frame loop computed over `Animation::frames`, so a
/// dropped or reordered URL would put a different frame on screen.
#[test]
fn an_animations_urls_stand_in_the_order_its_frames_do() {
    let character = character_declaring(&[(
        "walk",
        &[("a.png", PATCHY), ("b.png", SOLID), ("c.png", PATCHY)],
    )]);
    let art = art_urls(&character);

    assert_eq!(art["walk"], vec![url(PATCHY), url(SOLID), url(PATCHY)]);
    assert_eq!(art["walk"].len(), character.animations["walk"].frames.len());
}

/// The frame two Animations share is encoded once and named twice, at each
/// Animation's own index: a shared URL that only appeared once would shift
/// every later frame of the second Animation.
#[test]
fn a_frame_two_animations_share_stands_at_each_animations_own_index() {
    let character = character_declaring(&[
        ("idle", &[("shared.png", PATCHY), ("bob.png", SOLID)]),
        ("sit", &[("down.png", SOLID), ("shared.png", PATCHY)]),
    ]);
    let art = art_urls(&character);

    assert_eq!(art["idle"], vec![url(PATCHY), url(SOLID)]);
    assert_eq!(art["sit"], vec![url(SOLID), url(PATCHY)]);
}

fn said(text: &str) -> Dialogue {
    Dialogue {
        text: text.to_string(),
        source: AnimationSource::AiRequested,
    }
}

fn instance_row(id: &str, name: &str) -> InstanceRow {
    InstanceRow {
        id: id.to_string(),
        name: name.to_string(),
        character: "bmo".to_string(),
        prompt: String::new(),
    }
}

/// The aim waits in the slot for the next snapshot, which takes it once.
#[test]
fn the_next_snapshot_carries_the_aim_once() {
    let slot = RevealSlot::default();
    assert_eq!(slot.take(), None, "nothing asked, nothing to point at");
    slot.aim(settings::form::Reveal::AiSource);
    let target = slot.take().expect("an aim was set");
    assert_eq!(
        (target.tab.as_str(), target.row.as_str()),
        ("AI", "harness")
    );
    assert_eq!(
        slot.take(),
        None,
        "a later snapshot does not steal focus again"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recorded {
    Announce,
    ShutdownHarness,
    CloseWebview,
    ExitEventLoop,
    ExitProcess,
}

#[derive(Default)]
struct Recording(Vec<Recorded>);

impl QuitHost for Recording {
    fn announce(&mut self) {
        self.0.push(Recorded::Announce);
    }
    fn shutdown_harness(&mut self) {
        self.0.push(Recorded::ShutdownHarness);
    }
    fn close_webview(&mut self) {
        self.0.push(Recorded::CloseWebview);
    }
    fn exit_event_loop(&mut self) {
        self.0.push(Recorded::ExitEventLoop);
    }
    fn exit_process(&mut self) {
        self.0.push(Recorded::ExitProcess);
    }
}

fn recorded(orderly: bool, already: bool) -> Vec<Recorded> {
    let mut host = Recording::default();
    for action in quit_actions(orderly, already) {
        perform_quit_action(*action, &mut host);
    }
    host.0
}
