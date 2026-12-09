//! Where the anchor window parks.
use crate::anchor_window::*;

#[test]
fn a_move_parks_the_anchor_off_the_virtual_screen() {
    let (x, y) = anchor_origin((540, 260), false);
    let (wide, tall) = (200, 200);
    let span = 16_384;
    let misses_x = x + wide <= -span || x >= span;
    let misses_y = y + tall <= -span || y >= span;
    assert!(
        misses_x && misses_y,
        "anchor at {x},{y} size {wide}x{tall} still meets a screen inside +/-{span}"
    );
}

#[test]
fn a_suppressed_move_leaves_the_anchor_where_it_is() {
    assert_eq!(anchor_origin((12, 34), true), (12, 34));
    assert!(anchor_position_locked(2 | 1, 2));
    assert!(anchor_position_locked(2, 2));
    assert!(!anchor_position_locked(1, 2));
    assert!(!anchor_position_locked(0, 2));
}

/// Production change that would fail this: opening Settings on WA_ACTIVE (1)
/// or WA_INACTIVE (0) in addition to WA_CLICKACTIVE (2).
#[cfg(target_os = "windows")]
#[cfg(target_os = "windows")]
mod windows_anchor_tests {
    use super::*;

    #[test]
    fn clickactive_opens_settings() {
        const WA_CLICKACTIVE: u16 = 2;
        assert!(
            anchor_click_opens_settings(WA_CLICKACTIVE),
            "WA_CLICKACTIVE (2) should open Settings"
        );
    }

    #[test]
    fn active_does_not_open() {
        const WA_ACTIVE: u16 = 1;
        assert!(
            !anchor_click_opens_settings(WA_ACTIVE),
            "WA_ACTIVE (1) should not open Settings"
        );
    }

    #[test]
    fn inactive_does_not_open() {
        const WA_INACTIVE: u16 = 0;
        assert!(
            !anchor_click_opens_settings(WA_INACTIVE),
            "WA_INACTIVE (0) should not open Settings"
        );
    }
}
