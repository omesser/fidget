# Optimizations

Every non-trivial optimization in Fidget, and the invariant each one asks a
future change to keep. This list tracks `main`. A pull request that adds,
removes, or reshapes one of these updates its entry in the same change.

Each entry says what the optimization does and why it exists. **Keep** names
the trap: what breaks, or quietly costs again, if a change ignores it. Pointers
are a file and a symbol. Numbers in parentheses are the pull requests that
added or shaped it.

## Frame loop and scheduling

- **Two clocks (#562):** The loop runs a 16 ms tick only while a Character moves
  or plays a Behavior. Otherwise it waits, and a hidden overlay sleeps through
  input. **Keep:** a new State or Animation that changes on every tick returns
  `Active` from `mode`, or it freezes. `crates/core/src/scheduler.rs` `mode`.
- **A rest sleeps to its next change (#2339, #2349):** A resting Character
  reports how long it can go untouched, and when its art next changes. The loop
  sleeps to the soonest of those. **Keep:** anything new that changes a resting
  sprite counts in `still_for`, or makes it return `None`.
  `crates/core/src/engine/idle.rs` `still_for`, `crates/core/src/character.rs` `art_changes_in`.
- **The Engine coasts through a rest (#2339):** A tick hands the Engine at most
  100 ms (`MAX_ELAPSED_MS`), and `coast` runs the rest clocks over the rest of
  the wait. **Keep:** a new rest clock also advances in `coast`, or it runs
  slow. `crates/core/src/engine/idle.rs` `coast`.
- **Doorbell (#2339):** The idle wait blocks on one condvar that input
  listeners, Harness replies, the Chat surface, MCP, menu and Settings ring.
  However often it rings, the loop turns at most once per 16 ms tick.
  **Keep:** a new channel into the loop goes through `relay` or rings, or its
  message waits out the rest, up to 1 s. `src-tauri/src/doorbell.rs` `relay`.
- **Idle back-off without a motion listener (#718, #1347, #2339):** Windows,
  Wayland, and macOS without Input Monitoring poll the cursor every 1 s (#718),
  or every 100 ms within 48 px of a sprite (#1347) or during a rest (#2339).
  **Keep:** anything that must react to the cursor at rest either wakes the loop
  or accepts up to 100 ms of lag. On Windows that lag lets a fast press also
  reach the window below (#2355; proposed fix #2364).
  `src-tauri/src/frame_loop.rs` `cursor_near_sprite`.
- **Active ticks keep their deadline (#1133, #1165):** A moving tick counts from
  the last deadline, so a late wake shortens the next sleep. A still tick counts
  from the wake, which keeps it slower. **Keep:** do not count a moving tick
  from the wake, or a walk drifts slow. A wake a whole tick late counts from
  the wake, so the loop does not burst to catch up.
  `crates/core/src/scheduler.rs` `next_tick`.
- **Precise and coalesced sleep (#1284):** On macOS a moving tick sleeps on a
  `NOTE_CRITICAL` kqueue timer, since `thread::sleep` lands up to 4 ms late.
  **Keep:** still ticks stay on the coalesced `thread::sleep`, and
  `THREAD_TIME_CONSTRAINT_POLICY` is no substitute: the thread never gets its
  timer slack back. `src-tauri/src/platform/macos/precise_sleep.rs` `sleep_precisely`.
- **Window list cadence (#99, #2339):** The window list is read every 100 ms,
  and every 16 ms only while a Character rides a window. **Keep:** a Perched
  rest is capped at 100 ms (#2339), because a Perch can start moving at any
  read. `crates/core/src/snapshot.rs` `poll_fast`, `crates/core/src/engine/idle.rs` `still_for`.
- **Window list poll thread (#1209):** On macOS the read costs milliseconds, so
  it runs on its own thread and the tick copies the last finished sample.
  **Keep:** the tick never waits on a read, so geometry can be one read old.
  `crates/core/src/snapshot.rs` `detach_poll`.
- **Display cache (#56):** The loop reads displays from a cache the main thread
  refreshes, and re-reads reserved strips every 500 ms. **Keep:** the loop
  never asks a monitor itself; on macOS that is `NSScreen`, main thread only.
  `src-tauri/src/platform.rs` `DisplayCache`.

## Rendering and overlays

- **Frame resend dedupe (#760, #1166):** Each emit is a JavaScript eval, so the
  Shell skips one when the serialized Placement repeats, and resends every
  250 ms. **Keep:** everything the overlay draws from rides in the Placement,
  or a change to it is never sent. `FRAME_RESEND` stays under a hide-rule fade.
  `src-tauri/src/frame_loop.rs` `FRAME_RESEND`.
- **Armed draw, not a draw loop (#760, #790):** The overlay calls
  `requestAnimationFrame` only while a sprite moves between two placements. A
  looping page keeps a `CVDisplayLink` thread running on macOS. **Keep:** a new
  overlay animation arms the next frame itself, or it stops after one.
  `src/main.js` `arm`, `needsFrame`.
- **Sprite art written on change (#163):** A display frame moves the sprite by
  transform, and rewrites `src` and size only when the art changed. **Keep:** a
  new input to which art is drawn joins the `placement` key.
  `src/main.js` `drawView`.
- **Art encoded once (#1847, #2007, #2039):** Every Character's art is encoded
  to JSON once, in parallel, and served from a `OnceLock`. A shadowed Character
  is skipped before its art is decoded (#2007). **Keep:** art that changes after
  setup needs a new `ArtJson`. `src-tauri/src/main.rs` `ArtJson`,
  `src-tauri/src/instances.rs` `characters_in`.
- **Pixel budget before decode (#203):** A Character Package's frame headers are
  summed before any mask is decoded, so an over-budget package costs no decode.
  **Keep:** the budget check stays ahead of every decode.
  `crates/core/src/character/resolve.rs` `MAX_CHARACTER_PIXELS`.

## Platform specifics

- **One main-thread post per overlay (#191, #1333):** The loop keeps at most one
  region apply, one click-through toggle and one configure in flight per
  overlay. **Keep:** a new per-overlay post checks its in-flight flag, and a
  late region apply takes the newest queued region (#2354).
  `src-tauri/src/frame_loop.rs` `decide_overlay_action`, `apply_newest_region`.
- **Region set only when it changed (#1333, #1378):** On Windows, the loop compares the new
  swept region with the last applied one, and toggles click-through alone when
  only that changed. **Keep:** compare the swept region, not the sprite
  position, so a trail that settles still updates. `src-tauri/src/frame_loop.rs` `wanted_region`.
- **Windows region reuse (#2161):** Each Character keeps its 32 latest region
  shapes, and art that only moved reuses one with `OffsetRgn`. **Keep:** union a
  kept region into a fresh one for `SetWindowRgn`, which takes ownership, and
  post the region before the frame that needs it (#2353).
  `src-tauri/src/platform/windows/overlay.rs` `add_art`.
- **X11 mask and pixmap caches (#1519, #1705):** The loop skips an input mask
  whose parameters repeat, and a move reuses a sprite's mask pixmap at a new
  offset. **Keep:** the cache key holds everything that changes the pixels
  (opaque bits, size, mirroring, scale), never position.
  `src-tauri/src/platform/x11/overlay.rs` `should_rebuild_mask`.
- **X11 atoms interned once (#271):** Every EWMH atom is interned on first use
  and kept. **Keep:** add a new atom to `Atoms`, not an `intern` call on a hot
  path. `src-tauri/src/platform/x11/atoms.rs` `atoms`.
- **Native taskbar anchor (#1212, #1308):** The taskbar button that opens
  Settings is a GTK window on Linux and a Win32 window on Windows, since a
  webview cost a web process on Linux. **Keep:** no web content in the anchor.
  `src-tauri/src/anchor_window.rs` `build_anchor_window`.

## Input

- **XI2 on X11 (#562, #1967):** Raw XI2 events on the root window wake the
  idle loop (#562) and are the only button source (#1967). **Keep:** motion
  only wakes; the loop reads the cursor position itself.
  `src-tauri/src/platform/x11/input_events.rs` `InputEvent`.
- **macOS event tap (#856):** A listen-only mouse tap wakes the idle loop on
  button edges and motion. The loop starts it only while idle, since a TCC
  check every tick costs more than the tap saves. **Keep:** with no tap, idle
  back-off applies. `src-tauri/src/platform/macos/input_events.rs` `MOUSE_EVENTS`.
- **Windows mouse hook for button edges (#2107):** A low-level hook wakes the
  loop on a button edge only, since a wake per move ticks the loop across the
  desktop. **Keep:** the hook returns at once and calls `CallNextHookEx`, and a
  press hit-tests where the button went down (`press_at`).
  `src-tauri/src/platform/windows/input_events.rs` `spawn_press_listener`.
- **One cursor read per turn (#271):** The loop reads and scales the cursor
  once and shares it across hover and every hit-test. **Keep:** a new hit-test
  uses the same read, so hover and press agree within a turn.
  `src-tauri/src/frame_loop.rs` `cursor_points`.

## Harness and IO

- **Model connection reuse (#303):** Each model endpoint holds one
  `ureq::Agent`, which keeps its pooled connection across Director wakes.
  **Keep:** no `ureq::get` or `ureq::post`; each is a use-once Agent.
  `src-tauri/src/model.rs` `agent`.
- **Chat surface kept after close (#2113):** Closing a Chat surface hides it,
  since rebuilding the webview holds the main thread. **Keep:** a reopened Chat
  surface is the same page, so nothing that must reset on open can wait for a
  page load. `src-tauri/src/chat.rs` `prevent_close`.
