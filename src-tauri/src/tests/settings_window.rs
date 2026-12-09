//! Opening, loading and reloading the Settings window.
use super::*;
use crate::settings_window::*;

#[test]
fn the_settings_command_leaves_the_main_thread() {
    let _ = settings_event_returns_a_future as fn(_, _);
}

/// Chat builds Settings, then the context menu opens it again. The menu
/// must not activate a document that has not finished loading: raise
/// delivers WM_SETFOCUS, and wry's subclass then MoveFocus and hangs.
#[test]
fn a_menu_open_after_chat_does_not_focus_settings_still_loading() {
    assert_eq!(
        settings_effects(settings_open(false, true, false, false, false)),
        &[SettingsEffect::Build, SettingsEffect::Raise],
        "Chat's first open builds the window and does not emit into it"
    );
    assert!(
        settings_effects(settings_open(true, false, false, false, false)).is_empty(),
        "the context menu must not raise or MoveFocus that window yet"
    );
    assert_eq!(
        settings_effects(settings_open(true, false, true, false, false)),
        &[
            SettingsEffect::Unminimize,
            SettingsEffect::Focus,
            SettingsEffect::Raise,
        ],
        "once the document has loaded, the menu raises and focuses it"
    );
}

/// An emit before navigation leaves the page on about:blank. The reveal
/// rides the snapshot until the document is up, then a reload aims the row.
#[test]
fn chat_reloads_settings_only_after_the_document_has_loaded() {
    assert!(
        !settings_effects(settings_open(true, true, false, false, false))
            .contains(&SettingsEffect::Reload),
        "emitting settings-refresh before navigation leaves the page blank"
    );
    assert_eq!(
        settings_effects(settings_open(true, true, true, false, false)),
        &[
            SettingsEffect::Unminimize,
            SettingsEffect::Focus,
            SettingsEffect::Raise,
            SettingsEffect::Reload,
        ],
        "an open page reloads so the reveal lands"
    );
}

/// A load that never finishes makes every later open a no-op, and the
/// window stays up until the process is killed.
#[test]
fn a_stalled_settings_load_is_not_a_permanent_no_op() {
    assert!(
        settings_effects(settings_open(true, false, false, false, false)).is_empty(),
        "inside the deadline an open still must not MoveFocus"
    );
    assert_ne!(
        settings_open(true, false, false, true, false),
        settings_open(true, false, false, false, false),
        "past the deadline the open is not the same no-op as a load still inside the deadline"
    );
    assert_eq!(
        settings_effects(settings_open(true, false, false, true, false)),
        &[SettingsEffect::Destroy],
        "past the deadline the open destroys the stuck window and does not MoveFocus it"
    );
    assert!(
        settings_effects(settings_open(false, false, false, true, true)).is_empty(),
        "an open while that destroy is in flight does not build into a label Tauri still holds"
    );
    assert_eq!(
        settings_open(true, false, true, true, false),
        SettingsOpen::Focus,
        "a document that has finished is focused, even if the clock is still set"
    );
    assert_eq!(
        settings_open(false, false, false, true, false),
        SettingsOpen::Create,
        "with no window, a stalled flag is a create and not a destroy"
    );
    assert_eq!(
        settings_rebuild_effects(true),
        &[SettingsEffect::Build, SettingsEffect::Raise],
        "when the label frees, the replacement is a new window and still not a Focus"
    );
    assert!(
        settings_rebuild_effects(false).is_empty(),
        "a window the user closed is not built again"
    );
}

#[test]
fn a_settings_load_inside_the_deadline_is_not_stalled() {
    let inside = SETTINGS_LOAD_TIMEOUT.saturating_sub(Duration::from_millis(1));
    assert!(
        !settings_load_expired(Some(inside)),
        "a load still inside the deadline is left alone"
    );
    assert!(
        settings_load_expired(Some(SETTINGS_LOAD_TIMEOUT)),
        "a load that has reached the deadline is stalled"
    );
    assert!(
        !settings_load_expired(None),
        "a missing clock is not a stall, so a healthy open is not destroyed"
    );
}

/// `show_ai_source` is the Chat button's command. Plain Settings would leave
/// the slot empty, so the snapshot has no aim. Reads the body as text, since
/// the command needs a live `AppHandle`.
#[test]
fn the_chat_ai_source_command_aims_settings_at_the_picker() {
    let source = include_str!("../settings_window.rs");
    let from = source
        .find("async fn show_ai_source(")
        .expect("the command exists");
    let body = &source[from..source[from..]
        .find("\n}")
        .map(|n| from + n)
        .expect("body ends")];
    assert!(body.contains("open_settings_at(&app, settings::form::Reveal::AiSource)"));
    assert!(!body.contains("present_settings"));
}

/// Pins the Chat entry points as `async`. On Windows a sync command builds
/// Settings on WebView2's pump thread and the window stays blank. Tray and
/// the menu call `present_settings` on the shell thread.
#[test]
fn settings_opened_from_chat_stays_off_the_webview_pump() {
    fn show<F, Fut>(_f: F)
    where
        F: Fn(tauri::AppHandle) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
    }
    show(show_settings);
    show(show_ai_source);

    fn hint(action: String, app: tauri::AppHandle, state: tauri::State<'_, SettingsState>) {
        let fut = names_hint_act(action, app, state);
        fn assert_send<T: Send>(_: &T) {}
        assert_send(&fut);
        let _: &dyn std::future::Future<Output = Result<names_hint::HintPush, String>> = &fut;
    }
    let _ = hint as fn(String, tauri::AppHandle, tauri::State<'_, SettingsState>);
}

/// Sync commands run on the main thread. This one must stay async so a
/// settings save or a keychain prompt cannot freeze Chat and the character.
fn settings_event_returns_a_future(app: tauri::AppHandle, payload: SettingsEventPayload) {
    let fut = settings_event(app, payload);
    fn assert_send<T: Send>(_: &T) {}
    assert_send(&fut);
    let _: &dyn std::future::Future<Output = Result<SettingsEventResponse, String>> = &fut;
}
