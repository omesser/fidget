//! Where the anchor window parks, what a click on it opens, and its icons.
use super::*;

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

#[cfg(target_os = "windows")]
mod anchor_icon_tests {
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetIconInfo, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON, SM_CYSMICON,
    };

    fn icon_size(icon: HICON) -> (i32, i32) {
        let mut info: ICONINFO = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetIconInfo(icon, &mut info) }, 0, "GetIconInfo");
        let mut bitmap: BITMAP = unsafe { std::mem::zeroed() };
        let read = unsafe {
            GetObjectW(
                info.hbmColor,
                std::mem::size_of::<BITMAP>() as i32,
                (&raw mut bitmap).cast(),
            )
        };
        unsafe {
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
        }
        assert_ne!(read, 0, "GetObjectW");
        (bitmap.bmWidth, bitmap.bmHeight)
    }

    #[test]
    fn the_taskbar_gets_a_256px_icon_and_a_small_icon_sized_for_the_shell() {
        let (big, small) = super::anchor_icons();
        assert!(!big.is_null() && !small.is_null());
        assert_eq!(icon_size(big), (256, 256));
        let small_size = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
        assert_eq!(icon_size(small), small_size);
    }
}
