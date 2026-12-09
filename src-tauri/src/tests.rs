//! Fixtures the topic tests share, and tests of the crate root's own items.
#[cfg(not(target_os = "macos"))]
mod anchor_window;
mod chat;
mod instances;
mod menu_action;
mod overlay_window;
mod settings_window;

use super::*;
use crate::chat::select_harness;
use crate::settings_window::{settings_event, SettingsEventPayload, SettingsEventResponse};
use fidget_core::character::{
    Character, CursorReaction, GravityScale, PackageBytes, CHARACTER_MANIFEST_FILE,
    DEFAULT_IDLE_GESTURE_EVERY_S, DEFAULT_MODEL_BASE, DEFAULT_MODEL_POWER, DEFAULT_SLEEP_AFTER_S,
    DEFAULT_SLEEP_FOR_S, REQUIRED_ANIMATIONS,
};
use fidget_core::engine::AnimationSource;
use std::path::Path;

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
