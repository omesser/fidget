//! Where the anchor window parks.
use super::*;

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
#[test]
fn a_suppressed_move_leaves_the_anchor_where_it_is() {
    assert_eq!(anchor_origin((12, 34), true), (12, 34));
    assert!(anchor_position_locked(2 | 1, 2));
    assert!(anchor_position_locked(2, 2));
    assert!(!anchor_position_locked(1, 2));
    assert!(!anchor_position_locked(0, 2));
}
