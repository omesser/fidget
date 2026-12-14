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
  input. **Keep:** a new State or animation that changes on every tick returns
  `Active` from `mode`, or it freezes. `crates/core/src/scheduler.rs` `mode`.
- **A rest sleeps to its next change (#2339, #2349):** A resting Character
  reports how long it can go untouched, and when its art next changes. The loop
  sleeps to the soonest of those. **Keep:** anything new that changes a resting
  sprite on a tick makes `still_for` return `None` or counts in it.
  `art_changes_in` picks art through `draw`'s resolver.
  `crates/core/src/engine/idle.rs` `still_for`, `crates/core/src/character.rs` `art_changes_in`.
- **The Engine coasts through a rest (#2339):** A tick hands the Engine at most
  100 ms (`MAX_ELAPSED_MS`). `coast` runs the rest clocks across the remainder of
  the wait. **Keep:** a new rest clock also advances in `coast`, or it runs slow
  by the ratio of the wait to 100 ms. `crates/core/src/engine/idle.rs` `coast`.
- **Doorbell (#2339):** The idle wait blocks on one condvar. Input listeners,
  Harness replies, Chat, MCP, menu and Settings ring it. A ring that came while
  the loop was busy ends the next wait at once. A rest turns no faster than the
  16 ms tick. **Keep:** a new channel into the loop goes through `relay` or
  rings, or its message waits out the rest deadline, up to 1 s.
  `src-tauri/src/doorbell.rs` `relay`.
- **Idle back-off without a motion listener (#718, #2339):** Windows, Wayland,
  and macOS without Input Monitoring poll the cursor every 100 ms during a rest
  or within 48 px of a sprite, and every 1 s otherwise. Click-through flips from
  that read. **Keep:** anything that must react to the cursor at rest either
  wakes the loop or accepts up to 100 ms of lag. On Windows that lag let a fast
  press both grab the Character and click the window below (#2355); #2359 (open)
  wakes the loop from the mouse hook near a sprite.
  `src-tauri/src/frame_loop.rs` `cursor_near_sprite`.
- **Active ticks keep their deadline (#1133, #1165):** A moving tick counts from
  the last deadline, so a late wake shortens the next sleep. A still tick counts
  from the wake and keeps a slower rate. **Keep:** do not reset a moving deadline
  to the wake, or a walk drifts slow. A deadline a tick behind is stale.
  `crates/core/src/scheduler.rs` `next_tick`.
- **Precise and coalesced sleep (#1284):** On macOS a moving tick sleeps on a
  one-shot `NOTE_CRITICAL` kqueue timer, since `thread::sleep` lands up to 4 ms
  late. A still tick keeps the coalesced `thread::sleep`. **Keep:** still ticks
  stay coalesced, and `THREAD_TIME_CONSTRAINT_POLICY` is not a substitute: the
  thread never gets its timer slack back.
  `src-tauri/src/platform/macos/precise_sleep.rs` `sleep_precisely`.
- **Window list cadence (#99):** The window list is read every 100 ms, and every
  16 ms only while a Character rides a window. A ride's first read is
  immediate. **Keep:** a Perched rest is capped at the 100 ms read, because a
  Perch can start moving at any read.
  `crates/core/src/window_source.rs` `POLL_INTERVAL`, `crates/core/src/snapshot.rs` `poll_fast`.
- **Window list poll thread (#1209):** On macOS the read costs milliseconds, so
  it runs on its own thread. The tick copies the last finished sample.
  **Keep:** the tick never waits on a read, and the geometry can be one read
  old. One read runs at a time. `crates/core/src/snapshot.rs` `detach_poll`.
- **Display cache (#56):** The loop reads displays from a cache the main thread
  refreshes. Reserved strips are re-read every 500 ms. **Keep:** the loop never
  asks a monitor itself; on macOS that is `NSScreen`, main thread only.
  `src-tauri/src/platform.rs` `DisplayCache`, `USABLE_FRAME_REFRESH`.

## Rendering and overlays

- **Frame resend dedupe (#760, #1166):** The Shell skips an emit when the
  serialized Placement repeats, and resends it every 250 ms. Each emit is a
  JavaScript eval. The overlay arms a draw only when that string changed.
  **Keep:** everything the overlay draws from rides in the Placement, or a
  change to it is never sent. `FRAME_RESEND` stays under a hide-rule fade.
  `src-tauri/src/frame_loop.rs` `FRAME_RESEND`, `src/main.js` `told`.
- **Armed draw, not a draw loop (#760, #790):** The overlay calls
  `requestAnimationFrame` only while a sprite is between two placements on its
  own display. A looping page keeps a `CVDisplayLink` thread running on macOS.
  **Keep:** a new animation in the overlay arms the next frame itself, or it
  stops after one. `src/main.js` `arm`, `needsFrame`.
- **Sprite art written on change (#163):** A display frame moves the sprite by
  transform. It rewrites `src` and size only when the Character, Animation,
  frame or size changed. **Keep:** a new input to which art is drawn joins the
  `placement` key in `drawView`. `src/main.js` `drawView`.
- **Art encoded once (#1847, #2039):** Every Character's art is encoded to JSON
  once, off the setup path, and served from a `OnceLock`. Characters load in
  parallel. Two Instances of one Character share one sheet. **Keep:** art that
  changes after setup needs a new `ArtJson`; the cached string does not follow.
  `src-tauri/src/main.rs` `ArtJson`, `src-tauri/src/instances.rs` `characters_in`.
- **Pixel budget before decode (#75, #203):** A Character Package's frame
  headers are summed before any mask is built, and a package over budget is
  refused. **Keep:** the budget check stays ahead of every decode.
  `crates/core/src/character/resolve.rs` `MAX_CHARACTER_PIXELS`.

## Platform specifics

- **One main-thread post per overlay:** The loop queues at most one region
  apply, one click-through toggle and one configure per overlay at a time. On
  Windows the apply takes the newest queued region when it runs (#2354).
  **Keep:** a region wanted while an apply is in flight goes in `queued_region`,
  or a frame lands after a region older than its art.
  `src-tauri/src/frame_loop.rs` `wanted_region`, `apply_newest_region`.
- **Region before frame (#2353):** A Windows region clips drawing. The region
  post goes on the main thread's queue before the frame that needs it.
  **Keep:** never emit a frame ahead of its region, and keep both on the same
  queue. `src-tauri/src/frame_loop.rs` `overlay_posts`.
- **Region set only when it changed:** The loop compares the new swept region
  with the last applied one. An unchanged region with a new click-through state
  toggles the style alone. **Keep:** compare the swept region, not the sprite
  position, so a trail that settles after a walk still updates.
  `src-tauri/src/frame_loop.rs` `decide_overlay_action`, `RegionParams`.
- **Windows region reuse (#2161):** Each Character keeps its 32 most recent
  region shapes, built at the origin. Art that only moved reuses one through
  `OffsetRgn` and `CombineRgn`. **Keep:** a kept region is never handed to
  `SetWindowRgn`, which takes ownership; union it into a fresh one. Free every
  evicted handle. `src-tauri/src/platform/windows/overlay.rs` `add_art`,
  `crates/core/src/overlay_region.rs` `RegionShapes`.
- **Mask rects by run (#1378):** A mask becomes one rectangle per horizontal run
  of ink, stretched over every spot the renderer may draw. **Keep:** the region
  covers both spans in `clip_rects`, since a region can land before or after
  its frame. `crates/core/src/overlay.rs` `swept_rects`, `clip_rects`.
- **X11 mask and pixmap caches (#1519, #1705):** The loop skips the input mask
  when its parameters repeat. A sprite's mask pixmap is rebuilt only when its
  shape changes; a move reuses it at a new offset. An uncomposited bounding
  shape is sent only on change. **Keep:** the cache key holds everything that
  changes the pixels: opaque bits, size, mirroring and scale, never position.
  `src-tauri/src/platform/x11/overlay.rs` `should_rebuild_mask`, `crates/core/src/overlay_region.rs` `change_for`.
- **X11 atoms interned once (#271):** Every EWMH atom is interned on first use
  and kept for the process. **Keep:** add a new atom to `Atoms`, not an
  `intern` call on a hot path. `src-tauri/src/platform/x11/atoms.rs` `atoms`.
- **Native taskbar anchor (#1212, #1308):** The taskbar button that opens
  Settings is a GTK window on Linux and a Win32 window on Windows. A webview
  there cost a web process on Linux. **Keep:** no web content in the anchor.
  `src-tauri/src/anchor_window.rs` `build_anchor_window`.

## Input

- **XI2 on X11 (#562):** Raw XI2 events on the root window are the only button
  source and wake the idle loop. Buttons latch, so a click shorter than a tick
  still reads as one press. **Keep:** motion only wakes; the loop reads the
  cursor position itself.
  `src-tauri/src/platform/x11/input_events.rs` `InputEvent`.
- **macOS event tap (#856):** A listen-only mouse tap wakes the idle loop on
  button edges and motion, once Input Monitoring is checked and granted. The
  loop asks for it only while idle, since a TCC check every tick costs more
  than the tap saves. **Keep:** with no tap the 100 ms and 1 s back-off applies.
  `src-tauri/src/platform/macos/input_events.rs` `MOUSE_EVENTS`.
- **Windows mouse hook for button edges (#2107):** A low-level mouse hook wakes
  the loop on a button edge. Motion does not wake it, since a wake per move
  ticks the loop for every step across the desktop. **Keep:** the hook returns
  at once and always calls `CallNextHookEx`.
  `src-tauri/src/platform/windows/input_events.rs` `spawn_press_listener`.
- **Press origin (#2107):** X11 and Windows store where a button went down. A
  slow tick hit-tests that point, not the cursor it wakes to, which a drag has
  already moved. **Keep:** a new press reaction hit-tests `press_at`.
  `src-tauri/src/platform/press_origin.rs` `PressRecord`, `src-tauri/src/frame_loop.rs` `press_at`.
- **One cursor read per turn:** The loop reads and scales the cursor once and
  shares it across hover and every Instance's hit-test. **Keep:** a new hit-test
  uses the same read, so hover and press agree within a turn.
  `src-tauri/src/frame_loop.rs` `cursor_points`.

## Harness and IO

- **Model connection reuse (#303):** Each model endpoint holds one
  `ureq::Agent`, which keeps the pooled connection across Director wakes.
  **Keep:** no `ureq::get` or `ureq::post`; each is a use-once Agent.
  `src-tauri/src/model.rs` `agent`.
- **Chat webview kept after close (#2113):** Closing a Chat hides its window.
  Rebuilding the webview holds the main thread. **Keep:** a reopened Chat is
  the same page, so nothing that must reset on open can wait for a page load.
  `src-tauri/src/chat.rs` `prevent_close`.
