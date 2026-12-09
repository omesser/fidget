# Scenarios

End-to-end scenarios that run the real app and assert on what it shows. Each
one launches Fidget, so each run is a GUI takeover. Read
[`docs/agents/gui-takeover.md`](../../docs/agents/gui-takeover.md) before you
run one: set up, post the prompt, and wait for a go-ahead for that run.

## Layout

| Folder | Holds |
|---|---|
| `ci/` | Leaves a CI job runs. The `E2E Scenarios` workflow's `e2e-windows` job runs every `ci/*.win.ps1`, `e2e-linux` every `ci/*.x11.sh` and `e2e-macos` every `ci/*.macos.sh`, each on a hosted runner. A pull request that changes a leaf runs it; one that changes a helper, or a tool in `scripts/` they load, runs every leaf of each platform whose leaves load it. |
| `manual-only/` | Every other leaf. Until a leaf passes in an automatic run, treat it as manual: some need a person or a second display, and the rest wait for a CI job on their platform. |
| `helpers/` | Waits, the fixture Harness launcher, and the Swift and Python tools the leaves share. |
| `fixtures/` | Saved dumps and traces for each leaf's fixture mode. |

A leaf's suffix names its platform: `.macos.sh`, `.x11.sh` (it drives an X
server) or `.win.ps1`. `fidget-verify` and the e2e workflows read no other file
as a leaf. A helper may carry a suffix too, as the wait helpers do, and
`.linux.sh` marks a Linux helper not tied to X11. A plain `.sh` is shared, and
never a leaf.

A scenario's leaves can sit in both leaf folders: `chat-close-pill-type.x11.sh`
is in `ci/`, its macOS and Windows leaves in `manual-only/`. `fidget-verify
scenario <name>` finds this host's leaf in either one. A follow-up that gets a
leaf passing in a CI job moves it to `ci/`.

## Run one

Print the scenario's header. That is setup, not the takeover:

```sh
cargo run -p fidget-verify -- scenario thinking-row
```

Post the header as the takeover prompt. Once you have the go-ahead:

```sh
cargo run -p fidget-verify -- scenario thinking-row --go
```

`--go` builds `target/debug/fidget`, and the test binary when the scenario's
`Usage` line names one, then runs the script with them. The test binary's
`harness::tests::fake_acp_agent` is the fixture Harness. Arguments after `--`
go to the script after the binaries, as in `scenario hero-gif --go --
--harness claude`. The exit code is `fidget-verify`'s: 0 passed, 1 failed, 2
skipped or printed the header, 3 a tool error.

`chat-header-narrow.macos.sh` takes the same two binaries. It resizes Chat to 420,
360 and 320 points and checks that the header keeps one row and never scrolls
sideways.

`chat-glass.macos.sh` takes the same two binaries. It opens Glass Chat over a
full-screen stripes window from `stripes-window.swift`. It checks the window's
median alpha and that the stripes show through blurred, so an opaque window, a
doubled tint or a lost blur fails. `pixel-stats.swift` reads both numbers.

`chat-level.macos.sh` takes the same two binaries. It checks that Chat stays at
layer 0 while focused (a Perch under the overlay), and that minimizing Chat,
focused or not, logs the change.

`chat-perch.macos.sh` checks all four macOS acceptance cases from #1502: focused
Chat stays at layer 0, the Character perches on its ledge, the composer accepts
a click and typing, and the bubble's chat button works while overlapping Chat.
Every click is preceded by an Accessibility check of its owning process and
window. The bubble check requires a new `bubble: open-chat invoked instance=…`
line for that Character after the click; an already-focused Chat cannot pass it.
The line is emitted only with `FIDGET_TRACE_BUBBLE=1`.

Prepare before requesting the screen:

```sh
cargo build -p fidget -p fidget-verify
cargo test -p fidget --no-run
bash scripts/scenarios/manual-only/chat-perch.macos.sh --prepare
cargo run -p fidget-verify -- scenario chat-perch
```

After the owner's go-ahead, run `cargo run -p fidget-verify -- scenario
chat-perch --go`. It uses an isolated HOME and captures two regions. Those
regions can include desktop content above Chat; inspect them before publishing.
`node --test tests/chat-perch-trace.test.js` tests the log assertion without
launching an app, including stale and wrong-Character events.

`question-bubble.macos.sh` takes the same two binaries. Its fixture asks a permission
question on the first turn, then the scenario pokes the sprite at the position
the frame trace logs. It checks that no question cue shows before the Poke, and
that after it the bubble reads "Question for you in the" with a `chat` link
button.

`streaming-bubble.macos.sh` takes the same two binaries. Its fixture answers the
first wake one word at a time. It photographs the region around the sprite
twice mid-reply and once after, and checks from the overlay's Accessibility
dump that the bubble grows, never shows the Behavior name, and ends on the
whole line, and from the frame trace that `talk` plays while it grows. It has
no X11 or Windows leaf yet.

`tool-narration.macos.sh` takes the same two binaries. Its fixture replies the way
grok does: planning, a tool call, then `behavior: walk` with the dialogue on
its line, and no `messageId`. It checks from the overlay's and Chat's
Accessibility dumps that both say only the dialogue, never the planning or
the marker, and that Chat has a Thinking row. It has no X11 or Windows leaf
yet.

`poke-mid-climb.macos.sh` takes only the app binary and runs no Harness. It throws
the sprite at a display's side edge with a real drag
(`scripts/scenarios/helpers/throw-sprite.swift`), then clicks it until one click lands
as a Poke while it climbs. From the frame trace, it checks that the Poke
starts `react` over, that the sprite stays Climbing at one position in one
climb frame for the first 2.3 s of the 2.5 s cooldown, and that it climbs on
by 3.5 s (`poke-mid-climb-check.py`). Set `FIDGET_SCENARIO_TRACE` to a saved
app log to run only the check, as `fixtures/poke-mid-climb-trace.txt` does in
`crates/verify`.

`possession-keyup.macos.sh` takes only the app binary and runs no Harness. It
right-drags from the sprite onto the Possess row
(`scripts/scenarios/helpers/possession-input.swift`), and posts arrow key
edges. From the frame trace, it checks that a held arrow walks the sprite and
that its keyup stops it for the next 30 frames. It then holds the arrow, brings
Finder to the front so the keyup lands there, clicks the sprite to give the
overlay focus back, and checks that the sprite still stands. It has no X11 or
Windows leaf yet.

`possession-card-drag.macos.sh` takes only the app binary and runs no Harness. It
possesses the sprite from the menu bar icon's Possess row (`ax open <pid>
Possess ""`, where an empty title waits for no window), drags the bindings card by its heading with
`throw-sprite.swift`'s slow drag, clicks a `type-target.swift` window, drags
the paused card, and clicks it. From the `FIDGET_TRACE_BUBBLE` card line, it
checks that the card follows each drag and does not move when focus leaves or
comes back, that a plain click on the paused card resumes it in place, that
an arrow still walks the sprite, and that the next possession seats the
card in the corner again. It has no X11 or Windows leaf yet.

`launcher-dies-at-startup.macos.sh` takes the same two binaries. Its fixture aborts
on the first launch, the way `npx` does over a broken Node. It opens Chat from
the menu bar icon's Chat… row, checks that at 420 and 320 points the Harness
error landing's boxes end inside the window and Error output starts above the
composer, then presses Codex and checks that the Harness launches again at
once. The landing's copy and the capture are unit-tested, not checked here.
The menu bar icon takes one real click; Chat… and Codex go through AXPress,
with a click at the control's centre only if AXPress is refused.

`landing-link-click.macos.sh` takes only the app binary: it picks Codex with no
`npx` on `PATH`, so no Harness runs. It opens Chat from the menu bar icon,
checks that the "Codex needs `npx`" landing draws `npx` and the install link as
their own elements, then clicks the link. A recording `open` on `PATH` takes
the hand-off, so the check is that exactly `https://nodejs.org/` reached it and
that Chat still shows the landing. No browser opens.

`hero-gif.macos.sh` takes the same two binaries and records the display for 45 s
while you throw, poke, double-click and chat with the Character for the README
hero. Its `--crop` pass re-encodes the saved recording to an MP4 beside it,
or an animated WebP with `--webp`, and launches nothing. The README embeds the
MP4 as a `user-attachments` video. `--harness claude` runs the real
Claude Code adapter: the private `HOME` links your `~/.claude`,
`~/.claude.json`, `~/.npm` and `~/Library/Keychains`; Fidget's settings and
memory still land under the private `HOME`. Keep Chat open from the
double-click on: the first-run gesture tour bubble fires 25 s after launch
unless Chat is open.

## Windows and X11

`quick-grab.win.ps1` presses on a resting sprite and drags away immediately,
without waiting for a hit-test flip. It asserts that the recorded press remains
on the sprite after the cursor leaves and that the gesture becomes a Grab.

`thinking-row`, `chat-header-narrow`, `landing-link-click`,
`launcher-dies-at-startup`, `sign-in-button`, `question-bubble`,
`control-click-menu` and `poke-mid-climb` each have `.x11.sh` and `.win.ps1`
leaves.
`chat-close-pill-type` has a `.win.ps1` leaf. It types into a uniquely named
file in Notepad, leaves other Notepad tabs and windows alone, and on cleanup
closes only its own tab. If it started Notepad, it also closes that one window,
and only when no tab is left in it. It skips while
Fidget is running. A fullscreen app keeps running: the leaf logs it to
`focus.log` and never focuses or moves it. Each run writes a new
`chat-close-pill-type-<time>-<hex>` folder under the evidence dir it is given,
or under `$env:TEMP`. It prints Fidget's `overlay: pill open
SetForegroundWindow(...)` line, which shows whether Windows let the pill take
the foreground (#1577). It checks that Escape and Enter hand typing back to
Notepad (Fidget's `overlay: hand back Restore ...` line), and that with the
window in front at pill-open closed (a small window of the leaf's own), Escape
steps aside to Notepad (`hand back StepAside ...`). After a click into Notepad closes
the empty pill, hover opens a new one, a click on it keeps typing in the pill,
and Escape then hands it back to Notepad. A double-click then opens Chat, a
pill over that Chat hands the keyboard back to Chat's window, and Chat closes. At startup it waits 3 s for each of the first frame,
the overlay's `overlay: <label> page loaded` line and its first draft report.
WebView2's profile is one folder every run reuses,
`%LOCALAPPDATA%\fidget-scenarios\webview2`, so only the first run on a PC
starts it cold, and that run says to rerun if it misses a step.
`fidget-verify scenario <name>` prints the leaf for this host. With `--go` it
runs that leaf, or skips when this host has none.

`possession-displays` has a `.macos.sh` and a `.win.ps1` leaf. It has
no X11 leaf: Xvfb gives GDK one display (#2147). It needs a display beside the
sprite's display at the sprite's height, and skips without one. It
possesses BMO from the menu and holds the arrow toward that display until the
whole sprite is past the border. It checks that the new display's overlay
takes the keyboard, that the arrow's keyup lands there and stops the sprite,
and that an arrow and Space still drive it. It then checks that the card
follows to that display, that a click into Notepad pauses possession and a
click on the card resumes it there, and that Escape releases. Both overlays
are titled Fidget, so it reads the card through the new overlay's own window,
found by its top-left corner. The macOS leaf clicks a fidget-type-target
window instead of Notepad, and reads the card from every overlay's
Accessibility dump, keeping the one on the new display.

`tray-taskbar-icons-hidpi` has only a `.win.ps1` leaf. It is the live check
for the taskbar icon at a HiDPI scale (#2054), and it never changes the scale:
set the primary display to 150% or 200% before the run. It sends no input. It reads the
icons off Fidget's `FidgetAnchor` window and checks that `WM_GETICON`
`ICON_SMALL` and `GCLP_HICONSM` are `SM_CXSMICON`×`SM_CYSMICON` at Fidget's
own system DPI (`GetSystemDpiForProcess`), and that `ICON_BIG` and
`GCLP_HICON` are 256×256. System DPI is set per process at launch, so a scale
changed in this session can leave Fidget at 100% until you sign out. The run
prints Fidget's scale and the taskbar display's scale, and skips when Fidget's
is 100%. It saves `taskbar-button.png` and `tray-icon.png`, small crops around
each, for a person to compare with a 100% run. `FIDGET_SCENARIO_ICONS` judges
a line of saved readings, as `readings.txt` holds them, and launches nothing.

These stay macOS only on purpose:

- `chat-level` asserts focused Chat stays at macOS layer 0 so it remains a
  Perch. Windows has only a topmost flag, and X11 leaves stacking to the window
  manager. Its minimize check could still get its own leaf.
- `hero-gif` records the README video, and the README needs one recording, not
  one per OS.
- `codex-sign-in-link` and `antigravity-sign-in` check a sign-in flow that is
  the Harness's own and the same on every OS. A port would need a person at
  the browser on each OS to recheck only how Chat draws it.

X11 reads the Chat window through AT-SPI (`scripts/ax-window-linux.py`) and
needs `python3-pyatspi` plus `DISPLAY`. Windows reads it through UI Automation
(`scripts/ax-window-win.ps1`). Dump lines are `role|name`. Pass `frames` to
append `|x,y,w,h`. `size` resizes the window and prints `x,y,w,h`.

`thinking-row` asserts the same open and collapsed Thinking-row shapes as
macOS. `chat-header-narrow` resizes Chat to 420, 360 and 320 and asserts one
header row with no sideways scroll.

`landing-link-click`, `launcher-dies-at-startup` and `sign-in-button` open
Chat from the tray's Chat… row. X11 clicks it over the tray's dbusmenu
(`ax-window-linux.py tray`), so it needs a StatusNotifierWatcher and skips
without one. Windows clicks the taskbar icon and then the row
(`ax-window-win.ps1 tray`), so the icon must not sit in the hidden-icons
overflow. On X11 a recording `xdg-open` on `PATH` takes the URL, as `open`
does on macOS. Windows hands it to `ShellExecuteW`, which is not a program
on `PATH`. `landing-link-click` records the URL passed to `ShellExecuteW`
and still opens the browser. `sign-in-button` does not record its URL.

`question-bubble` and `control-click-menu` find the sprite from the frame
trace, as on macOS. `question-bubble` pokes it with a real click and dumps the
overlay window, titled `Fidget`. X11 and Windows have no Control-click, so
`control-click-menu` right-clicks the sprite instead. `ax-window-linux.py menu`
and `ax-window-win.ps1 menu` send that click, print the open menu's items and
press Escape. Pass a row name and that row is pressed instead.

`possession-live` opens that same menu and presses Possess. It holds Right and
Space, clicks a scratch editor, and checks the frame trace: the sprite walked,
the pause did not launch the held jump, and Escape released possession after
a click on the paused card. The editor's text has to contain the letter typed
while the card was paused. The X11 leaf is in `ci/`. The macOS and Windows
leaves stay in `manual-only/` until they pass an automatic run.

`possession-card-shots` is a Windows-only manual leaf. It seats a plain grey
window behind the bindings card, possesses BMO through the same menu path as
`possession-live`, holds Space, and writes `win-card-charging.png` and
`win-card-paused.png` only when every margin pixel is that grey. It takes
`-OutDir` (default `.verify/possession-card-shots` under the checkout) and
builds `target/debug/fidget.exe` when `--go` does not name a binary. There is
no prompt. The helper checks in `helpers/test-possession-card-shots.ps1` parse
the card line, size the crop (no bar on the paused card), read a part-full
charge bar, and refuse a leaking margin or a card the grab missed. It presses Space
through `helpers/send-input.win.ps1`, whose `helpers/test-send-input.ps1`
checks that the INPUT struct is the size SendInput expects; `--self-test`
runs both.

The macOS leaf asserts each step live instead of reading the trace afterwards.
It right-drags from the sprite onto the Possess row, which it finds through
Accessibility: on macOS 27 the pop-up menu is not in the window list as a
Fidget window at layer 100. It types into `helpers/type-target.swift`, a
window that logs the keys it receives, and after the card click it checks
that Right walks again.

`poke-mid-climb` clicks the same way as on macOS, from the frame trace and
the `overlay:` lines, but places the sprite instead of throwing it. It holds
the sprite a quarter of its width inboard of its centre and drags the pointer
to the screen edge named by `FIDGET_SCENARIO_EDGE` (`left`, the default, or
`right`), so the centre is past the edge and the Engine catches it on that
wall. The same input gives the same climb every run. X11 sends each gesture as
one `xdotool` call.
Windows sends it from a class the leaf compiles once, because a fresh
`ax-window-win.ps1` takes longer to start than a climb takes to pass the
cursor. The Windows leaf reads `process.log` from its private `APPDATA`. The
macOS and X11 leaves share `poke-mid-climb-check.py`. Windows has the same
check in PowerShell, with the same messages, so the one broken-fixture table
in `crates/verify` covers all three.

`no-compositor-clip` is X11 only. It starts its own 800x600 Xvfb display with
xfwm4 compositing off and two idle BMOs, then starts and stops picom. Each
capture must be under 1% black outside the sprites while both sprites show art
(#1699). Under picom a stale clip looks the same as none, so it also asks the
server for the overlay's bounding shape: shaped with no compositor and after
picom stops, unshaped under picom. `no-compositor-clip.py` paints the root through a pixmap, because picom
draws `_XROOTPMAP_ID` and not a solid root colour.

`see-through-chat` is X11 only. It starts its own Xvfb display with xfwm4
compositing off and launches Fidget three times with Chat and Settings open,
reading each window's colour depth: 24 (opaque) with no compositor, 32
(see-through) under picom, and under picom with
`WEBKIT_DISABLE_DMABUF_RENDERER=1`, 24 when the WebKitGTK that Fidget logs as
loaded is 2.54 or newer and 32 below it (#1734). An AppImage bundles its own.

`chat-close-pill-type` also has an `.x11.sh` leaf. It starts
its own Xvfb display with xfwm4 and mousepad, so it leaves your display alone,
and skips when one of those, `xdotool`, `xprop` or `inotifywait` is missing.
It reads the editor's text by saving with Ctrl+S and waiting for the rename
that lands the file. Its first sprite click waits until the overlay is ready,
which is when its first draft report lands. #1578 is a related,
unconfirmed issue.
It sets `FIDGET_HOVER_DELAY_MS=300`, so each hover opens the pill in 0.3 s
instead of 1.5 s, still longer than a press on the sprite takes.

To check an assertion without a desktop, point the leaf at fixture dumps and
skip the launch:

```sh
FIDGET_SCENARIO_AX_OPEN=scripts/scenarios/fixtures/thinking-row-open.txt \
FIDGET_SCENARIO_AX_DONE=scripts/scenarios/fixtures/thinking-row-done.txt \
scripts/scenarios/ci/thinking-row.x11.sh --go /bin/true /bin/true
```

```sh
FIDGET_SCENARIO_AX_420=scripts/scenarios/fixtures/chat-header-narrow-420.txt \
FIDGET_SCENARIO_AX_360=scripts/scenarios/fixtures/chat-header-narrow-360.txt \
FIDGET_SCENARIO_AX_320=scripts/scenarios/fixtures/chat-header-narrow-320.txt \
scripts/scenarios/ci/chat-header-narrow.x11.sh --go /bin/true /bin/true
```

Those runs do not prove the live window. A live `--go` still needs the
go-ahead in `docs/agents/gui-takeover.md`.

## codex-sign-in-link

`codex-sign-in-link.macos.sh` checks the sign-in link against the real codex-acp,
because the URL elicitation under test is codex-acp's own. It needs a ChatGPT
account, the network, and you at the keyboard: the terminal prompts each click.
It takes only the app binary:

```sh
cargo run -p fidget-verify -- scenario codex-sign-in-link --go
```

codex runs against a fresh `CODEX_HOME` with file credential storage, so your
`~/.codex` and your keychain stay untouched. The run deletes that directory on
exit, and the tokens with it.

## antigravity-sign-in

`antigravity-sign-in.macos.sh` checks Chat's Google sign-in against Google's real ACP
server, because the browser flow under test is the server's own. It needs a
Google account, the network, and you at the keyboard. It takes the app binary
and the folder you unzipped the `antigravity-acp` registry archive into:

```sh
cargo run -p fidget-verify -- scenario antigravity-sign-in --go -- ~/agy-acp
```

The server runs against a fresh `GEMINI_HOME`, so your `~/.gemini` stays
untouched. The run deletes that directory on exit, and the tokens with it.
After the sign-in it quits Fidget and runs `--probe-harness` twice, fresh and
resumed, against the same login.

## The header

The comment block at the top of each scenario, one field per line:

| Field | Says |
|---|---|
| `Scenario` | Name and platform |
| `On screen` | What appears, what takes focus, what gets captured |
| `Input` | Clicks or keys sent, or `none` |
| `Duration` | Expected time, and the maximum |
| `Grants` | macOS permissions the terminal needs |
| `Asserts` | What makes the run fail |

## Rules

- Isolated `HOME` under the evidence directory, so a run never reads or writes
  the owner's settings.
- A fixture Harness from `src-tauri/src/harness/tests.rs`, never a real one and
  never a stub agent script. The two sign-in scenarios above and `hero-gif.macos.sh
  --harness claude` are the exceptions.
- Kill what the run started on exit, and nothing else.
- Assert and exit non-zero. A count printed for someone to read is not a check.

## Evidence

Each run writes to `$TMPDIR/fidget-scenario-<name>-<timestamp>/`, outside the
repository: the app log, the fixture Harness log, screenshots, and the
Accessibility dump each assertion read. The last line of output names the
directory.
