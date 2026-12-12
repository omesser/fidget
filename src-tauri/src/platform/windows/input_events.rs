//! Where a mouse button went down, and a wake for the idle frame loop.
//!
//! A visible idle sprite is polled, up to a second apart while the cursor is
//! away. Hit-testing the cursor at that tick misses a drag that has already
//! left the sprite. The hook reads the cursor in the button-down, the same
//! point XI2 stores for `press_point`.
//!
//! A move near a sprite wakes the loop too, so click-through is off before a
//! press lands on the art. A move anywhere else returns at once: a wake for
//! each would tick for every step of the pointer across the desktop, which is
//! the cost the back-off avoids. `SetCursorPos` does not reach the hook, so a
//! warped cursor waits for the poll.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEMOVE,
};

use super::super::press_origin::{self, PressRecord};
use crate::frame_loop::cursor_near_sprite;

static PRESS: Mutex<PressRecord> = Mutex::new(PressRecord::new());
static WAKE: OnceLock<SyncSender<()>> = OnceLock::new();
/// Each sprite's rect in points, and the scale that takes the cursor there.
static SPRITES: Mutex<(Vec<SpriteRect>, f64)> = Mutex::new((Vec::new(), 1.0));

type SpriteRect = (i32, i32, i32, i32);

/// Tell the hook where the sprites are now. Held only for the copy, since the
/// hook takes the same lock on every move.
pub fn watch_sprites(sprites: &[SpriteRect], cursor_scale: f64) {
    let mut watched = SPRITES.lock().unwrap_or_else(PoisonError::into_inner);
    watched.0.clear();
    watched.0.extend_from_slice(sprites);
    watched.1 = cursor_scale;
}

/// Consume the latest recent button-down in `GetCursorPos` screen pixels.
/// A missing, consumed, or expired record falls back to the sampled cursor.
pub fn press_point() -> Option<(i32, i32)> {
    PRESS.lock().unwrap_or_else(PoisonError::into_inner).at()
}

/// Store a button-down. The bool is whether this event should wake the loop.
fn note_event(message: u32, at: (i32, i32)) -> bool {
    if message == WM_MOUSEMOVE {
        let watched = SPRITES.lock().unwrap_or_else(PoisonError::into_inner);
        let (sprites, scale) = &*watched;
        let cursor = (f64::from(at.0) / scale, f64::from(at.1) / scale);
        return cursor_near_sprite(Some(cursor), sprites);
    }
    PRESS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .observe(press_origin::edge_of(message), at)
}

/// Listen for button edges and moves near a sprite. `None` if the hook will
/// not install, and the frame loop keeps the poll it already has.
pub fn spawn_press_listener() -> Option<Receiver<()>> {
    let (wake, woken) = mpsc::sync_channel(1);
    let (ready_tx, ready_rx) = mpsc::channel();
    thread::Builder::new()
        .name("mouse-hook".to_string())
        .spawn(move || listen(wake, ready_tx))
        .ok()?;
    match ready_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(true) => Some(woken),
        _ => None,
    }
}

fn listen(wake: SyncSender<()>, ready: mpsc::Sender<bool>) {
    // Installed only after the sender is in place, so a press that lands
    // during setup still has somewhere to go.
    let _ = WAKE.set(wake);
    // SAFETY: the proc outlives the hook. It is unhooked before this thread
    // returns, and the process exit unhooks it if we do not get that far.
    // A null module names this executable, which is where the proc lives.
    let hook = unsafe {
        SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(heard),
            GetModuleHandleW(std::ptr::null()),
            0,
        )
    };
    if hook.is_null() {
        eprintln!("overlay: mouse hook did not install");
        let _ = ready.send(false);
        return;
    }
    let _ = ready.send(true);

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    unsafe { UnhookWindowsHookEx(hook) };
}

/// Low-level mouse hook. Records a button-down, and wakes on a button edge or
/// a move near a sprite.
unsafe extern "system" fn heard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        // SAFETY: for a low-level mouse hook, `lparam` is a pointer to
        // `MSLLHOOKSTRUCT` for this call.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if note_event(wparam as u32, (info.pt.x, info.pt.y)) {
            // Full means a wake is already waiting. Disconnected means the
            // frame loop has gone, and the next press still keeps its point.
            if let Some(sender) = WAKE.get() {
                let _ = sender.try_send(());
            }
            crate::doorbell::ring();
        }
    }
    // SAFETY: a null hook handle asks for the next proc. Swallowing the
    // event would eat the click for every window.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
    };

    use super::{note_event, press_point, watch_sprites};
    use crate::platform::press_origin::{self, PointerEdge};

    #[test]
    fn only_a_move_near_a_sprite_wakes_the_loop() {
        // On a display left of the primary, at a 150% cursor scale: the art
        // covers x -1200..-1011 and y 150..342 in the hook's pixels.
        watch_sprites(&[(-800, 100, 126, 128)], 1.5);
        assert!(note_event(WM_MOUSEMOVE, (-1106, 246)), "on the art");
        assert!(note_event(WM_MOUSEMOVE, (-950, 246)), "about to reach it");
        assert!(!note_event(WM_MOUSEMOVE, (600, 900)), "across the desktop");
        assert!(
            !note_event(WM_MOUSEMOVE, (-737, 164)),
            "the art's middle in points is not where it is in pixels"
        );

        watch_sprites(&[], 1.5);
        assert!(
            !note_event(WM_MOUSEMOVE, (-1106, 246)),
            "the sprite has gone"
        );
    }

    #[test]
    fn a_button_wakes_anywhere_and_a_move_keeps_where_it_went_down() {
        assert!(note_event(WM_LBUTTONDOWN, (9000, 9000)));
        note_event(WM_MOUSEMOVE, (9100, 9000));
        assert!(note_event(WM_LBUTTONUP, (9200, 9000)));
        assert_eq!(press_point(), Some((9000, 9000)));
    }

    #[test]
    fn the_hook_messages_match_the_press_record() {
        assert_eq!(
            press_origin::edge_of(WM_LBUTTONDOWN),
            PointerEdge::PrimaryDown
        );
        assert_eq!(press_origin::edge_of(WM_LBUTTONUP), PointerEdge::PrimaryUp);
        assert_eq!(
            press_origin::edge_of(WM_RBUTTONDOWN),
            PointerEdge::SecondaryDown
        );
        assert_eq!(
            press_origin::edge_of(WM_RBUTTONUP),
            PointerEdge::SecondaryUp
        );
        assert_eq!(press_origin::edge_of(WM_MOUSEMOVE), PointerEdge::Other);
    }
}
