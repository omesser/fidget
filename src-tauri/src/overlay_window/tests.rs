//! Overlay pages: listening, drawing, hover delay and displays.
use super::*;
use crate::settings;
use crate::tests::*;
use crate::FirstDraw;
use crate::FIRST_DRAW_CEILING;
use std::time::Duration;

/// Production change that would fail this: a reload that leaves the page
/// marked listening, so a reply line goes out before its listener is back.
#[test]
fn a_reloaded_page_is_not_listening_until_it_says_so_again() {
    use tauri::webview::PageLoadEvent;
    let label = "overlay-reload-test";
    // First navigation lands normally: Started, then the page listens.
    overlay_page_loading(label, PageLoadEvent::Started);
    assert!(!crate::platform::overlay_listening(label));
    crate::platform::set_overlay_listening(label, true);
    overlay_page_loading(label, PageLoadEvent::Finished);
    assert!(crate::platform::overlay_listening(label));
    let loads = crate::platform::overlay_page_loads(label);
    assert!(loads >= 1);
    // Reload: Started clears it until the new page listens.
    overlay_page_loading(label, PageLoadEvent::Started);
    assert!(!crate::platform::overlay_listening(label));
    assert_eq!(crate::platform::overlay_page_loads(label), loads + 1);
    crate::platform::set_overlay_listening(label, true);
    assert!(crate::platform::overlay_listening(label));
}

/// Production change that would fail this: the first Started clearing a
/// listen that landed on load 0 (WebView2 can send ContentLoading late),
/// so the page never listens again and its reply lines are never shown.
#[test]
fn the_first_started_keeps_a_listen_that_landed_on_load_zero() {
    use tauri::webview::PageLoadEvent;
    let label = "overlay-started-after-listen";
    assert_eq!(crate::platform::overlay_page_loads(label), 0);
    crate::platform::set_overlay_listening(label, true);
    overlay_page_loading(label, PageLoadEvent::Started);
    assert!(crate::platform::overlay_listening(label));
    assert_eq!(crate::platform::overlay_page_loads(label), 1);
    // A later Started is a reload and still clears.
    overlay_page_loading(label, PageLoadEvent::Started);
    assert!(!crate::platform::overlay_listening(label));
    assert_eq!(crate::platform::overlay_page_loads(label), 2);
}

#[test]
fn an_overlay_label_is_the_prefix_chat_and_settings_do_not_share() {
    assert!(crate::is_overlay_label(&crate::overlay_label(0)));
    assert!(crate::is_overlay_label(&crate::overlay_label(1)));
    assert!(!crate::is_overlay_label(&crate::chat_label("bmo")));
    assert!(!crate::is_overlay_label("settings"));
}

/// The Development row's value, or the default the row's placeholder names.
#[test]
fn the_hover_delay_in_force_is_the_setting_or_the_default() {
    model::tests::with_env(None, None, None, || {
        dev_flags::seed(&settings::Settings::default());
        assert_eq!(hover_delay_ms(), 2500);
        assert_eq!(hover_delay_placeholder(), "2500");

        for unset in ["", "0", "abc"] {
            dev_flags::seed(&settings::Settings {
                hover_delay_ms: unset.into(),
                ..settings::Settings::default()
            });
            assert_eq!(hover_delay_ms(), 2500, "{unset:?} leaves the default");
        }

        dev_flags::seed(&settings::Settings {
            hover_delay_ms: "800".into(),
            ..settings::Settings::default()
        });
        assert_eq!(hover_delay_ms(), 800);
        dev_flags::seed(&settings::Settings::default());
    });
}

#[test]
fn display_loss_keeps_the_unassigned_overlay_inactive() {
    assert_eq!(
        overlay_targets(&[PRIMARY], 2),
        vec![OverlayTarget::Display(PRIMARY), OverlayTarget::Inactive]
    );
}

/// Production change that would fail this: dropping the overlay that lost
/// its display out of the plan, which is what closing it did. A returning
/// display has to find the same label and cover it again.
#[test]
fn a_returning_display_takes_its_overlay_back() {
    assert_eq!(
        overlay_targets(&[PRIMARY, SECOND], 2),
        vec![
            OverlayTarget::Display(PRIMARY),
            OverlayTarget::Display(SECOND)
        ]
    );
}

#[test]
fn a_launch_instance_waits_for_its_overlay_to_draw_then_runs_for_good() {
    let tick = Duration::from_millis(16);
    let mut hold = FirstDraw::Waiting {
        held: Duration::ZERO,
    };
    assert!(!hold.runs("bmo", tick, false, true), "not drawn: no time");
    assert!(!hold.runs("bmo", tick, false, true));
    assert!(
        hold.runs("bmo", tick, true, true),
        "the draw releases it on that tick"
    );
    assert_eq!(hold, FirstDraw::Running);
    assert!(
        hold.runs("bmo", tick, false, true),
        "a reload's lost witness re-holds nothing"
    );
}

#[test]
fn a_launch_instance_nobody_can_see_does_not_wait() {
    let mut hold = FirstDraw::Waiting {
        held: Duration::ZERO,
    };
    assert!(hold.runs("bmo", Duration::from_millis(16), false, false));
    assert_eq!(hold, FirstDraw::Running);
}

#[test]
fn a_draw_that_never_comes_releases_at_the_ceiling() {
    let mut hold = FirstDraw::Waiting {
        held: Duration::ZERO,
    };
    let tick = Duration::from_millis(100);
    let waited = (0..)
        .take_while(|_| !hold.runs("bmo", tick, false, true))
        .count();
    assert_eq!(tick * waited as u32 + tick, FIRST_DRAW_CEILING);
    assert_eq!(hold, FirstDraw::Running);
}

#[test]
fn a_summoned_instance_never_waits() {
    assert!(FirstDraw::Running.runs("bmo", Duration::from_millis(16), false, true));
}

/// One overlay drawing one Character does not release another Instance
/// whose art it has not decoded yet.
#[test]
fn a_draw_counts_only_for_the_instance_and_overlay_that_reported_it() {
    let label = "overlay-drew-test";
    crate::platform::set_overlay_drew(label, "first-drawn");
    assert!(crate::platform::overlay_drew(label, "first-drawn"));
    assert!(!crate::platform::overlay_drew(label, "not-yet-drawn"));
    assert!(!crate::platform::overlay_drew(
        "overlay-other-test",
        "first-drawn"
    ));
}

/// Pins `overlay_open_chat` as `async`. On Windows a sync command builds
/// the Chat webview on WebView2's pump thread and deadlocks. A
/// compile-time witness; the body only has to type-check.
#[test]
fn overlay_open_chat_is_async_so_windows_keeps_chat_off_the_webview_pump() {
    fn takes_async<F, Fut>(_f: F)
    where
        F: Fn(tauri::AppHandle, String) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
    }
    takes_async(overlay_open_chat);
}

// A scenario chains its startup waits on this line: the overlay's own
// document has loaded, between the first frame and the first draft report.
#[test]
fn only_the_overlay_document_finishing_is_traced() {
    assert_eq!(
        page_loaded_line("overlay", "overlay-0", true, "http://tauri.localhost/").as_deref(),
        Some("overlay: overlay-0 page loaded")
    );
    assert_eq!(
        page_loaded_line("overlay", "overlay-0", false, "http://tauri.localhost/"),
        None
    );
    assert_eq!(
        page_loaded_line("overlay", "overlay-0", true, "about:blank"),
        None
    );
}

#[test]
fn a_chat_document_finishing_is_traced_under_chat() {
    assert_eq!(
        page_loaded_line("chat", "chat-a", true, "http://tauri.localhost/chat.html").as_deref(),
        Some("chat: chat-a page loaded")
    );
    assert_eq!(
        page_loaded_line("chat", "chat-a", true, "about:blank"),
        None
    );
}
