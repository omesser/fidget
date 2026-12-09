//! The hide hotkey, bringing Instances to a display, and quitting.
use super::*;
use crate::menu_action::*;
use tauri_plugin_global_shortcut::Code;

/// A rebound hide hotkey must register the letter the user named, not B.
#[test]
fn a_rebound_hotkey_registers_its_letter() {
    let shortcut = shortcut_from_hotkey(&settings::Hotkey {
        control: true,
        option: false,
        shift: true,
        command: false,
        key: 'H',
    });
    assert_eq!(shortcut.key, Code::KeyH);
    let shipped = shortcut_from_hotkey(&settings::DEFAULT_HIDE_HOTKEY);
    assert_eq!(shipped.key, Code::KeyB);
    let unsupported = settings::Hotkey {
        control: false,
        option: false,
        shift: true,
        command: false,
        key: '1',
    };
    assert_eq!(shortcut_from_hotkey(&unsupported), shipped);
}

/// Both buddies, not the one whose menu it was. The row is about the
/// display. A second click finds them already there and does not move them.
#[test]
fn bring_to_this_display_puts_every_instance_on_the_cursor_monitor() {
    let character = stub_character("BMO");
    let mut roster = Roster::new();
    let left = roster.spawn(
        &character,
        "Left".to_string(),
        Point {
            x: 100.0,
            y: 1080.0,
        },
    );
    let right = roster.spawn(
        &character,
        "Right".to_string(),
        Point {
            x: 400.0,
            y: 1080.0,
        },
    );
    let widths = [(left.clone(), 128.0), (right.clone(), 128.0)];
    let cursor = Point {
        x: 2500.0,
        y: 400.0,
    };

    bring_roster_to_display(
        &mut roster,
        &widths,
        &[PRIMARY, SECOND],
        &[PRIMARY, SECOND],
        cursor,
    );

    assert_eq!(
        roster.get(&left).expect("left").feet(),
        Point {
            x: 2436.0,
            y: 982.0
        }
    );
    assert_eq!(
        roster.get(&right).expect("right").feet(),
        Point {
            x: 2564.0,
            y: 982.0
        }
    );

    bring_roster_to_display(
        &mut roster,
        &widths,
        &[PRIMARY, SECOND],
        &[PRIMARY, SECOND],
        cursor,
    );
    assert_eq!(
        roster.get(&left).expect("left").feet(),
        Point {
            x: 2436.0,
            y: 982.0
        },
        "a second bring does not hop"
    );
    assert_eq!(
        roster.get(&right).expect("right").feet(),
        Point {
            x: 2564.0,
            y: 982.0
        }
    );
}

/// Fullscreen on the second display, the frame loop's call. The free
/// Instance lands on the primary and stays there on the next tick; the one
/// in the user's hand is left out of `widths` and so is not moved.
#[test]
fn a_fullscreen_display_sends_all_but_a_held_instance_to_the_free_one() {
    let character = stub_character("BMO");
    let mut roster = Roster::new();
    let free = roster.spawn(
        &character,
        "Free".to_string(),
        Point {
            x: 2300.0,
            y: 982.0,
        },
    );
    let held_at = Point {
        x: 2800.0,
        y: 982.0,
    };
    let held = roster.spawn(&character, "Held".to_string(), held_at);
    let widths = [(free.clone(), 128.0)];
    let desktop = fidget_core::visibility::Desktop {
        fullscreen: vec![false, true],
    };
    bring_roster_off_fullscreen(
        &mut roster,
        &widths,
        &[PRIMARY, SECOND],
        &[PRIMARY, SECOND],
        &desktop,
    );
    bring_roster_off_fullscreen(
        &mut roster,
        &widths,
        &[PRIMARY, SECOND],
        &[PRIMARY, SECOND],
        &desktop,
    );

    assert_eq!(
        roster.get(&free).expect("free").feet(),
        Point {
            x: 960.0,
            y: 1080.0
        }
    );
    assert_eq!(roster.get(&held).expect("held").feet(), held_at);
}

#[test]
fn bring_to_this_display_leaves_an_instance_already_on_that_monitor() {
    let character = stub_character("BMO");
    let mut roster = Roster::new();
    let home = Point {
        x: 2200.0,
        y: 982.0,
    };
    let staying = roster.spawn(&character, "Here".to_string(), home);
    let away = roster.spawn(
        &character,
        "There".to_string(),
        Point {
            x: 100.0,
            y: 1080.0,
        },
    );
    let widths = [(staying.clone(), 128.0), (away.clone(), 128.0)];

    bring_roster_to_display(
        &mut roster,
        &widths,
        &[PRIMARY, SECOND],
        &[PRIMARY, SECOND],
        Point {
            x: 2500.0,
            y: 400.0,
        },
    );

    assert_eq!(roster.get(&staying).expect("staying").feet(), home);
    assert_eq!(
        roster.get(&away).expect("away").feet(),
        Point {
            x: 2500.0,
            y: 982.0
        }
    );
}

/// Production change that would fail this: `process::exit` from the
/// console handler. That kills the UI thread before WebView2 `Close`.
#[test]
fn windows_ctrl_c_closes_webviews_before_the_event_loop_exits() {
    assert_eq!(
        quit_actions(true, false),
        &[
            QuitAction::Announce,
            QuitAction::ShutdownHarness,
            QuitAction::CloseWebviews,
            QuitAction::ExitEventLoop,
        ]
    );
}

/// Unix has no `Chrome_WidgetWin_0` to unregister, so the first Ctrl+C
/// still leaves immediately. The Windows plan must not leak onto this path.
#[test]
fn unix_ctrl_c_still_exits_the_process() {
    assert_eq!(
        quit_actions(false, false),
        &[
            QuitAction::Announce,
            QuitAction::ShutdownHarness,
            QuitAction::ExitProcess,
        ]
    );
}

#[test]
fn a_second_interrupt_exits_without_nesting_shutdown() {
    assert_eq!(quit_actions(false, true), &[QuitAction::ExitProcess]);
    assert_eq!(quit_actions(true, true), &[QuitAction::ExitProcess]);
}

/// `CloseWebviews` is `Webview::close`. `ExitEventLoop` is `AppHandle::exit`.
/// Neither is `WebviewWindow::close`, and neither calls `process::exit`.
#[test]
fn perform_quit_action_closes_the_webview_then_exits_the_loop() {
    assert_eq!(
        recorded(true, false),
        vec![
            Recorded::Announce,
            Recorded::ShutdownHarness,
            Recorded::CloseWebview,
            Recorded::ExitEventLoop,
        ]
    );
}

#[test]
fn perform_quit_action_on_unix_exits_the_process() {
    assert_eq!(
        recorded(false, false),
        vec![
            Recorded::Announce,
            Recorded::ShutdownHarness,
            Recorded::ExitProcess,
        ]
    );
}

#[test]
fn perform_quit_action_on_a_second_interrupt_only_exits_the_process() {
    assert_eq!(recorded(false, true), vec![Recorded::ExitProcess]);
    assert_eq!(recorded(true, true), vec![Recorded::ExitProcess]);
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
