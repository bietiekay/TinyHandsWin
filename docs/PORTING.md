# PORTING.md — Windows port of the TinyHand reference

This document describes how the features of the macOS reference app
(**TinyHand** for macOS, MIT licensed, source at
[`nilbuild/tinyhand`](https://github.com/nilbuild/tinyhand); a local
reference copy may be kept in the gitignored `tinyhands-mac-reference/`)
were transferred to the native Windows app **TinyHandsWin** (Rust +
Win32, `windows` crate 0.61.3). It is the central reference for the module documentation
(all `//!` headers point here) and for all documented deviations
from the reference.

- **Original app:** TinyHand (macOS, Swift) —
  [`nilbuild/tinyhand`](https://github.com/nilbuild/tinyhand) (local
  reference copy: `tinyhands-mac-reference/`, gitignored)
- **Port:** TinyHandsWin (Windows, Rust) — `src/`
- **License:** MIT — the original license was carried over into
  `LICENSE`; the assets (36 hand PNGs + the discovered demo asset
  `hand_cat.png`, 6 tap sounds, tray silhouettes) were carried over
  unmodified from the original app.
- **Analysis:** the full analysis report of the reference in
  [`docs/analysis-mac-reference.md`](analysis-mac-reference.md);
  condensed version in
  [`docs/MAC-REFERENZ-ANALYSE.md`](MAC-REFERENZ-ANALYSE.md).
  Project plan in [`PROJECT_PLAN.md`](../PROJECT_PLAN.md).

## 1. Module mapping (reference → port)

| Reference (Swift) | Port (Rust, `src/`) | Notes |
|---|---|---|
| `main.swift` | `main.rs` | Entry, CLI (`--e2e-test`, `--render-test`, `--capture-test`), single-instance mutex (added, see below) |
| `OverlayController.swift` | `app.rs` | State machine, tick loop, orchestration |
| `OverlayWindow` / `CursorHider` | `overlay.rs` | Layered window + DIB frame + `UpdateLayeredWindow` |
| `ArmView.swift` | `armview.rs` (pose math) + `render.rs` (drawing) | Split into pure math (testable) and GDI+ rendering |
| `HandAsset.load` / `measure` | `gdiplus.rs` + `measure.rs` | PNG decode (GDI+) + alpha-profile measurement |
| `PointerStyle.swift` | `styles.rs` | 37 styles, pinning, ink-choice resolution, custom-style recognition |
| `HandMaker.swift` / `CustomHands.swift` | `custom_hands.rs` | Custom hands: validation, 1024×1536 canvas composition (capsule rod + gradient), ink picking, `hands.json` index, `%APPDATA%\TinyHandsWin\Hands\` (override `TH_HANDS_DIR`) |
| `Ink.swift` | `ink.rs` | Stroke structure, midpoint smoothing, freeze/fade |
| `SMAppService` login (in `Preferences`/`SettingsView`) | `login.rs` | Launch at login via the HKCU Run key (see section 5) |
| `InputTap.swift` | `hook.rs` | Low-level hooks on a dedicated thread |
| `HotKeyCenter.swift` | `hotkeys.rs` | `RegisterHotKey` (toggle/clear) |
| `Toolbar.swift` | `toolbar.rs` | 3 layered windows (panel, ink tray, hint), auto-hide |
| `AppDelegate.statusItem` | `tray.rs` | `Shell_NotifyIconW` + context menu |
| `SettingsView.swift` / `SettingsWindow.swift` | `settings.rs` | Native controls (combo/trackbar/checkbox) in 7 tabs (`SysTabControl32`); the "Make your own…" PNG picker uses the typed `OPENFILENAMEW` + `GetOpenFileNameW` (v0.6.0, feature `Win32_UI_Controls_Dialogs`) |
| (new) `wizard.rs` | Getting-started wizard | 3-page explainer window, first start + tray menu ("Help / Getting started") / settings button |
| (new) `discovery.rs` | Auto-discovery of extra hand assets | `hand_<id>.png` in the assets folder beyond the built-ins → extra pointer styles (v0.6.0); registry read by `styles`/`prefs`/`toolbar`/`app` |
| (new) `zorder.rs` | Reactive topmost re-assert (v0.9.3) | `WM_WINDOWPOSCHANGED` handler shared by overlay/capture/toolbar: when a visible topmost window moves in front, re-assert `HWND_TOPMOST` (100 ms cooldown) |
| `Preferences.swift` | `prefs.rs` | JSON in `%APPDATA%\TinyHandsWin\settings.json` |
| `TapSound.swift` | `sound.rs` | `PlaySoundW` with the 6 original WAVs |
| `Log.swift` | `log.rs` | `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log` |
| `RenderTest.swift` | `render_test.rs` | `--render-test` (37 panels, PNG) |
| `E2ETest.swift` | `e2e.rs` | `--e2e-test` (16 steps incl. draw-key gating, hotkey toggle, interact-taps draw/tap+passthrough, wizard, toolbar enable/disable; `SendInput`) |

## 2. Architecture

Two threads, each with its own message loop (1:1 with the reference,
which uses two run loops on macOS):

- **Main thread:** main window (hidden, receives hotkeys/post
  messages), overlay, toolbar, settings, tray. Self-paced pump
  (`app::pump(seconds)`, 8 ms active / 50 ms idle) pumps
  `PeekMessageW → TranslateMessage → DispatchMessageW` and runs the
  orchestration each tick: read cursor → compute pose →
  ink/arm/laser decisions → toolbar tick → tray poll → render (only
  on change) → `UpdateLayeredWindow`.
- **Hook thread:** owns `WH_MOUSE_LL` (left/right/X down+up
  swallowed, except in pass-through regions or with the interact
  key; left clicks in the revealed toolbar frame are caught by the
  hook, see "Hook-routed toolbar clicks" below) and
  `WH_KEYBOARD_LL` (Esc → `WM_APP_ESC_EXIT`). The pass-through rects
  (taskbar, open menus, toolbar frame) and the toolbar capture
  region are published by the main thread per tick via `HookShared`
  (atomics + short mutexes) — the hook callback does only O(1) work
  (the hook callback must stay < 300 ms, otherwise Windows drops the
  hook).
- **Reactive topmost re-assert (v0.9.3, `zorder.rs`):** Windows has no
  window levels, so a newly created visible topmost window (video
  call, file explorer, IDE) can land in front of the hand. The app
  re-asserts `HWND_TOPMOST` two ways: (a) the tick loop does it
  periodically (0.25 s, backstop — `App::tick` step 8) and (b) the
  overlay, capture and toolbar window procs handle
  `WM_WINDOWPOSCHANGED` — `zorder::reassert_if_demoted` checks the
  `WINDOWPOS.hwndInsertAfter` entry (special values
  HWND_TOP/BOTTOM/TOPMOST/NOTOPMOST and null are skipped) and, if it
  is a *visible* `WS_EX_TOPMOST` window, re-asserts `HWND_TOPMOST`
  immediately behind a shared 100 ms CAS cooldown. Settings and
  wizard windows are intentionally not reactive (interactive
  windows).

State machine (1:1 from the reference):

```
OFF ──toggle──▶ ON-IDLE
                  │ Button-Down (swallowed)
                  ▼
                PRESS ──Drag ≥ 4 pt──▶ DRAWING
                  │  Mouse-Up          │ Mouse-Up
                  ▼                    ▼
               ON-IDLE ◀───────────────┘
    Button-Down + Interact-Key (Alt) → INTERACT (click passes,
    cursor visible, hand hidden)
    Esc / Tray menu → exit() = ink.clear() + OFF
    Button-Down + Draw-Key (Shift, selectable in settings) + Drag ≥ 4 pt
    → DRAWING (v0.3: without a held draw key a press stays a tiny
    tap — draw key "none" disables drawing entirely)
```

## 3. Rendering

- **GDI+** (`gdiplus.rs` wraps the `windows`-crate bindings):
  `GdiplusStartup` once per process; all graphics objects via the
  module wrappers (pens, fills, paths, matrices, text).
- **Frame buffer:** a 32bpp **top-down DIB section**
  (`CreateDIBSection` with negative `biHeight`) on a private
  `CreateCompatibleDC(NULL)`. `gdiplus::Framebuffer` is the shared
  building block for the overlay frame, the render-test PNG and the
  toolbar buttons.
- **Presentation:** `UpdateLayeredWindow` with
  `BLENDFUNCTION{BlendOp=AC_SRC_OVER, AlphaFormat=AC_SRC_ALPHA}` +
  `ULW_ALPHA` — per-pixel alpha, 1:1 with the reference
  `NSWindow` transparency. **Documented deviation:**
  `ULW_OPAQUE` *asserts* an opaque source bitmap (blend jump with
  `AC_SRC_OVER`) and would destroy the per-pixel alpha —
  `ULW_ALPHA` is the correct flag. **Caution:** the destination
  `POINT` (`ppt_dst`) is in **screen coordinates** and positions the
  window with it — `UpdateLayeredWindow` *moves* the layered window
  to this point on every presentation. The real screen position of
  the panel must therefore be passed on each present (presenting at
  `(0,0)` moves the panel to the top-left screen corner, and the
  clicks never arrive). `toolbar::present_dc()` takes the position
  as a parameter for this reason.
- **Layer tree** per frame (1:1 `ArmView`): 1. ink (shadow copy in
  black α≈0.18, offset (1, +1.5) px, then the coloured stroke), 2.
  arm (rod and hand strips from the single asset, see below), 3.
  laser dot (3 glow passes + core).
- **Arm from one asset** (1:1 `ArmView`/`PointerStyle`): the PNG
  yields, via the alpha-profile measurement (`measure.rs`),
  normalised rows `hand_top`, `wrist`, `rod_end`. The renderer
  draws two strips: rod (rows `[wrist, rod_end]` → target rect
  `width_pts × rod_len`) and hand (rows `[hand_top, wrist]` →
  `width_pts × hand_pts` directly above), under the world transform
  `translate(grip) · rotate(rotation) · translate(rod_shift)` in
  arm-local coordinates (grip at the origin, tip = −y).
- **Coordinate system:** screen coordinates, y down
  (Windows convention, `types.rs`). GDI+ matrices are built in
  **prepend order** (`translate → rotate → translate`), matching the
  reference's `CGAffineTransformTranslate/Rotate` chain.
  `armview::Pose::rotation` (radians, positive = clockwise on
  screen, y down) is exactly the angle in GDI+ degrees.
- **No `GdipCreateGraphicsFromBitmap`** in `windows` 0.61.3 — all
  `GpGraphics` objects are created with `GdipCreateFromHDC` on the
  DIB DC (one graphics per DC at a time).
- **Graphics lifecycle:** `gdiplus::finish_graphics(g, dc)` =
  `GdipFlush` + `GdipDeleteGraphics` — deliberately **no**
  `GdipReleaseDC`: on the target host a `GdipReleaseDC` call with
  the original DC returns status 0x02; `GdipDeleteGraphics`
  releases the DC association itself.
- **Multi-monitor (V1):** one overlay over the whole virtual screen
  (the reference uses the screen under the mouse on macOS;
  per-monitor overlays are a V2 item).

### Capture mode (D3D11/Direct2D, alternative render path)

`render_mode = "capture"` selects `src/capture.rs` instead of the
GDI+ layered window. Window contract identical (topmost, tool
window, `NOACTIVATE`, `TRANSPARENT`, virtual-screen sized,
click-through via `HTTRANSPARENT`); the pixels get to the screen
via D3D11 + Direct2D. The mode is switchable via the *Render mode*
setting (default: `overlay`/GDI+).

- **Probe finding (`src/bin/capmode_probe.rs`):** this display
  session (VNC, Microsoft Basic Render Driver) presents *no*
  swap-chain variant with per-pixel alpha: flip +
  `DXGI_ALPHA_MODE_UNSPECIFIED` presents but is **opaque**; flip +
  `STRAIGHT`/`PREMULTIPLIED` (also on WARP) →
  `DXGI_ERROR_INVALID_CALL` already at creation; legacy
  `SEQUENTIAL` → `DXGI_ERROR_DEVICE_REMOVED` on every `Present`
  (also in a fresh process). Per-pixel alpha is therefore not
  available here, and the window stays opaque. Desktop Duplication
  (`AcquireNextFrame`) is unusable in this session — and would
  mirror the DWM output *including* the own overlay anyway
  (the same self-capture). `Windows.Graphics.Capture` was not
  pursued: same composited desktop (self-capture included) plus a
  WinRT stack, unreliable in this VNC/basic-render session.
- **Live background (countermeasure to self-capture):** a plain
  `BitBlt` from `GetDC(NULL)` per frame on the opaque fullscreen
  window would capture the window's *own* last presented frame —
  the background would freeze on the first frame (empirically
  observed: the bg window region kept the initial desktop colour,
  the red/green flip was not visible). Countermeasure: the
  background is refreshed on a cycle (`BG_REFRESH_SECS` = 0.2 s) —
  the window is briefly hidden (`SW_HIDE`), the screen DC is
  queried (probe pixel against the last presented content) until
  DWM has composited the hidden state (DWM composites state
  changes on vsync, here ~72 ms), then `BitBlt` the screen into a
  separate *clean DIB*, the window is re-shown and its topmost
  position re-asserted. Between refreshes the hand animates on the
  last clean snapshot. Price: one short invisibility per refresh
  (~1 vsync here, ~16 ms on a 60 Hz panel); timeout (300 ms) →
  fallback to the previous behaviour (background = last frame,
  one-frame trail behind the hand).
- **CPU composition:** in this environment only the *first* draw
  call per frame reaches the presented image (proven via
  marker-pixel and second draw call in the capture test). All
  layers are therefore rasterised on the CPU into the work DIB —
  ink via GDI+ (`render::draw_ink`), arm shadow (3-pass
  silhouette) and arm (inverted pixel mapping, bilinear sampling
  of the per-asset-cached premultiplied hand pixels), laser
  (concentric disks) — and presented as *one* `DrawBitmap`.
  Per-frame re-bind (`GetBuffer(0)` → `D2D1CreateDeviceContext` →
  `Present(1, 0)`) because of the flip model (buffer roles swap
  after every present).
- **Z-order finding:** `SetWindowPos` on the flip swap-chain window
  does *not* move it within the topmost band in this VNC session
  (stable Z-order probes: repeated re-assert to `HWND_TOPMOST` left
  the window fixed below a plain topmost window). Therefore
  `e2e::reassert_bg_below_overlay` raises the overlay and then
  *lowers* the plain background window below it — plain windows
  always move reliably.
- **Test determinism:** `App::force_render` renders synchronously
  in capture mode (background refresh + present + probe wait-loop
  until DWM has composited the presented frame) — the harness
  screen captures no longer race the vsync composite. The GDI+
  mode keeps the flag-only behaviour.

## 4. Input

- `WH_MOUSE_LL`: left/right/middle button **down and up** are
  swallowed outside the pass-through regions (tiny tap + drawing).
  Wheel events are **always** passed through (like the reference).
  Interact key (default **Alt**) + click → pass-through (real
  click), hand hidden, cursor visible.
- **Documented deviation:** the reference strips the Alt flag from
  the passed-through event (flag strip). On Windows that is not
  possible with low-level hooks — the real click passes through
  **with** the Alt modifier.
- **Documented deviation:** the reference rewrites drag events to
  `mouseMoved` events (button released). `WH_MOUSE_LL` cannot
  rewrite events — apps under the overlay see moves with the button
  pressed instead of plain moves. The clicks themselves are fully
  swallowed.
- **Esc** (no modifier) comes via `WH_KEYBOARD_LL`
  (`RegisterHotKey` cannot register bare Esc), only while the
  pointer is active and no tray menu is open. The menu detection
  (`menu_open_system_wide()`) checks `GUITHREADINFO.hwndMenuOwner`
  of the foreground thread — set only while a menu is actually
  open. (`hwndActive`/`hwndFocus` are set in practically every
  foreground app and would block the Esc swallow permanently — a
  phantom pass-through region.)
- **Hook-routed toolbar clicks:** the OS hit-test for layered
  windows with per-pixel alpha is unreliable in some environments
  (in the target VM a topmost browser window consistently won the
  hit test, although the panel was topmost, visible, correctly
  positioned and had opaque pixels under the cursor —
  `WindowFromPoint` delivered the browser's child instead of the
  panel). Left-downs in the revealed toolbar frame are therefore
  caught by the hook (`HookShared::toolbar_region` →
  `toolbar_click`; the click is swallowed, no leak to the app
  behind), and `App::tick` routes them deterministically: screen →
  panel-local → button hit test (`Toolbar::hit_screen`, same rects
  and order as the WndProc) → normal `ToolAction` path. The panel
  WndProc stays as a fallback for environments where the OS
  delivery works.
- **Held state from the hook:** a button-down swallowed by the LL
  hook (returning 1) is removed before entering the input queue —
  `GetAsyncKeyState` reports it as *not* pressed. The hook
  therefore tracks the physical key state in a bitmask
  (`HookShared::pressed`, bits L/R/X1/X2, updated on every down/up
  regardless of the swallow decision); `app.rs` ORs the bitmask
  with the async state into the press state machine (the async
  state covers presses that began before `activate()`).
- **`PostMessageW` and the `WM_APP` range:** empirically,
  `PostMessageW` on the target host rejects message codes
  `0x8000–0xBFFF` with `E_INVALIDARG` (87) — even same-thread
  self-posts fail, while `WM_USER`-range codes get through. The
  app messages therefore use `0x0401` (`WM_APP_ESC_EXIT`) and
  `0x0402` (`WM_APP_SETTINGS_CHANGE`) despite the `WM_APP_` names
  (see `hook.rs`/`app.rs`).
- **Cursor hiding:** `ShowCursor` is a global reference counter
  (macOS: display-based) → `app.rs` keeps a balanced hide count;
  the pure transition `cursor_counter_transition(count,
  want_hidden)` guarantees exactly one `ShowCursor` call per state
  change (one hide/show pair suffices — no periodic re-assert).
  v0.4: the counter is shared by **all** apps; a force-kill
  (taskkill/crash) skips the balanced `ShowCursor(true)`, leaving
  the cursor hidden system-wide. Therefore `manage_cursor` writes a
  marker file
  (`%LOCALAPPDATA%\TinyHandsWin\state\cursor-hidden.flag`) while
  hiding and removes it on the balanced re-show; the next normal
  start (`app::self_heal_cursor`) detects the marker and calls
  `ShowCursor` exactly once — the own imbalance is corrected,
  other apps' hides stay untouched.
- **Hotkeys:** default `Ctrl+Alt+H` (toggle), `Ctrl+Alt+X` (clear)
  via `RegisterHotKey` on the main window; reassignable in the
  settings ("Record:" buttons capture a key chord:
  Ctrl/Alt/Win/Shift + letter/digit/F1–F12, Esc cancels —
  `WM_KEYDOWN` on the settings window, modifiers via
  `GetAsyncKeyState`). The app registers both **atomically
  (both-or-none)** first; if registration fails (shortcut taken /
  invalid combination), the old pairing is restored and the error
  message is shown in the hotkeys card (`app::reassign_shortcut`).
- **Session-specific hotkey behaviour (probes
  `src/bin/hotkeyprobe2.rs`, `src/bin/hotkeyprobe.rs`, v0.5):** on
  this target host, globally registered hotkeys whose chord
  contains `MOD_SHIFT` are *not* triggered by `SendInput`
  combinations — `WM_HOTKEY` never arrives. Proven in a separate
  probe process (three chords, none held by the app): `Ctrl+Alt+Z`
  (id 91) fires reliably, `Ctrl+Shift+Z` (id 92) never, and
  `Ctrl+Alt+Shift+Z` (id 93) fires only the `Ctrl+Alt+Z` *subset*
  (id 91) — the hotkey subsystem apparently sees the chord
  *without* the Shift modifier (the `SendInput` Shift-down with
  `wScan = 0` apparently fails in the host's modifier state in
  this VNC/basic-render session). The app side is intact:
  `RegisterHotKey` for the app chord fails from a foreign process
  with `last_error=1409` while the app holds it (`hotkeyprobe.rs`),
  and the dispatch chain (`WM_HOTKEY` → `App::toggle`/`clear_ink`)
  is proven via the log (`Ctrl+Alt+H` → "pointer activated").
  Consequence: shortcuts recorded in the settings *with* Shift
  (e.g. `Ctrl+Shift+Y`) are dead shortcuts on this host; the
  default `Ctrl+Alt+H` and all Shift-free chords work.

## 5. Windows-specific notes

- **Single-instance:** named mutex `Local\TinyHandsWin.Instance`
  (added — the macOS reference has none, it relies on launch
  behaviour).
- **Tray icon:** `Shell_NotifyIconW` on a message-only window
  (`HWND_MESSAGE`); the icons are generated at runtime from the
  original menubar PNGs (`menubar_on/off.png`) via
  `gdiplus::icon_from_png` (white-tinted, 16 px) so the black
  template silhouettes stay visible on light and dark taskbars.
  Context menu since v0.2: Toggle, Clear, Tap Sound, separator,
  Settings, **Help / Getting started** (opens the wizard,
  `TrayAction::Help`), separator, Quit. v0.4: two click fixes,
  both live-verified — (a) **taskbar passthrough:** the taskbar
  rect for the `WH_MOUSE_LL` passthrough region was searched with
  swapped `FindWindowW` arguments (`Shell_TrayWnd` as *window
  title* instead of *class* — the taskbar title is empty) → the
  taskbar was never a passthrough region, and the hook swallowed
  **every** taskbar click (tray icon included) while the pointer
  was active: right- and left-click on the tray icon "stopped
  working once the hand was on". Now a class lookup
  (`app.rs::taskbar_rect`) + regression test
  (`taskbar_rect_uses_the_class_lookup`). (b) **Callback message
  on icon change:** `Tray::update` sent `NIM_MODIFY` with
  `NIF_MESSAGE`, but `uCallbackMessage` was the default 0
  (`WM_NULL`) → the shell took the message over verbatim, and
  after the first icon change (first pointer on/off) all tray
  clicks went to a message nobody handles ("menu dead after first
  hand use"). Now `WM_TRAY_CALLBACK` is re-declared on every
  modify.
- **Settings window:** classic top-level window (460×310) with
  native controls (`ComboBox`, `msctls_trackbar32`,
  `Button`/checkbox) in **7 tabs** (`SysTabControl32`: Pointer,
  Ink, Sound, Hotkeys, Toolbar, Hands, General) — the controls
  stay children of the window (so the notifications reach the
  WndProc), each tab owns its own control list, switched on tab
  change via `SW_SHOWNOACTIVATE`/`SW_HIDE`.
  `InitCommonControlsEx` once incl. `ICC_TAB_CLASSES`; in
  `windows` 0.61.3 there are no high-level helpers for these
  controls, all CB_*/TBM_*/TCM_* messages run via
  `SendMessageW`.
  **Tab labels (probes `src/bin/settingsprobe3.rs` /
  `settingsprobe4.rs`, v0.5):** the tab items are inserted with
  the crate `TCITEMW` (extended 7-field layout,
  `cchTextMax = len`) — the comctl32 of this session reads exactly
  that layout. The classic 5-field `TCITEMW` with `cch = 0` stored
  no text at all (blank tab labels), and with `cch > 0` it crashed
  (access violation); the crate `TCITEMW` is the only stable
  insertion path. Since v0.5 the window carries a compact layout
  (group boxes 216 tall instead of 330, row pitch ~34 px, "Show
  ink button in the toolbar" on full width instead of clipped) and
  the render-mode combo is finally populated (previously only
  `CB_SETCURSEL` without `CB_ADDSTRING` → empty dropdown).
  **Session specifics (probe `src/bin/tabmode_probe.rs`):** the
  `TCN_SELCHANGE` notification is not delivered by this display
  session's windowing layer, neither on click nor on
  `TCM_SETCURSEL` — `poll_changes()` therefore polls
  `TCM_GETCURSEL` (app tick) and reacts to changes; the crate
  `TCM_*` constants (0x1300 base) are the values this session's
  comctl32 honors (documented 0x0400 values do nothing here);
  `TCM_HITTEST` crashes here and is not used. Changes are reported
  live via a static queue into the app tick (same pattern as the
  WndProc queue in `app.rs`).
  **Ghost-rendering fix (v0.5):** the window `WNDCLASSW` carried
  `hbrBackground = NULL` (crate `default()`) — on `SW_HIDE` of a
  tab control, `DefWindowProcW` then erased nothing in the freed
  parent region on the `WM_ERASEBKGND` path, and the controls of
  the previously visible tab remained as ghost pixels on the new
  tab (proof: a screenshot showed the pointer-tab combo and the
  "Show ink button" row on the hotkeys tab, while `tabdump`
  correctly reported only the active controls as visible). Now
  `wc.hbrBackground = GetSysColorBrush(COLOR_BTNFACE)` (standard
  dialog colour) in `ensure_class()` — the freed area is repainted
  with the dialog colour again.
  **Dropdown popup fix (v0.5):** all `CBS_DROPDOWNLIST` combos
  opened a `ComboLBox` popup in this session (top-level window,
  not a combo child) with correct left/top/width, but only
  **2 px height** (0 rows + border) — the user saw a single strip
  under the combo, selection was impossible; all 7 combos affected
  (38/9/6/4/4/38/2 items — the item count is irrelevant), the item
  lists themselves were fully populated. Proof:
  `src/bin/combodump.rs` (`resizelist`) — `MoveWindow` on the
  `ComboLBox` window *itself* enlarged the strip to full height
  (from then on all rows render, `WindowFromPoint` hits the list,
  a physical click selects the row and the app processes
  `CBN_SELCHANGE`); external geometry refreshes on the combo
  (MoveWindow, `CB_SETDROPPEDWIDTH`, full rebuild, parent
  refresh) changed nothing.
  `src/bin/comboprobe.rs` (own top-level window with an identically
  populated combo, env flags for app-context bisection:
  HIDDEN_PARENT/ICC/TAB/EXTRATOP/HOOKS) showed that even the
  flag-free probe degenerated to 2 px in the middle of the
  session, while it was healthy at session start → the quirk is
  session-global host state, not an app-process trigger.
  Fix: polling repair in `settings.rs` — `poll_open_lists()`
  (every app tick via `poll_changes()`, same polling contract as
  the tab selection, since the `CBN_DROPDOWN` notification is not
  trustworthy in this host session) checks `CB_GETDROPPEDSTATE`
  (343) on all 7 combos; on an open dropdown
  `force_open_combo_list_geometry()` scans the visible
  `ComboLBox` windows for the list aligned with the combo and sets
  its height to `min(count,8)×CB_GETITEMHEIGHT+2` px (8 visible
  rows, the rest scrollable). A healthy list (height ≥ desired) is
  not touched — a restored host session is not "corrected".
  Live proof: the dropdowns open at full height from the first app
  tick (300×130 pointer style, 220×130 ink), all rows rendered
  (screenshots), physical click on "Mint" → `cursel=7`, "Mint
  (current)" in the combo + log "style → mint".
  **Dropdown scroll fix (v0.5.1):** the repaired 8-row list could
  not be scrolled (no scroll bar) and anchored the top index around
  the current selection on open — choosing a lower row replaced
  the list and showed "only from there on" the remaining items
  (all 7 combos affected, most severe in the 38-item pointer
  style). Diagnosis (probe `src/bin/combodump.rs` `scrolltest`,
  live app): the `ComboLBox` of this session (`style=54808041`)
  has **no `WS_VSCROLL`**, ignores `WM_MOUSEWHEEL` completely, but
  `LB_SETTOPINDEX`/`LB_GETTOPINDEX` work; on a fresh open the host
  sets the top index around the current selection (`top=27,
  cursel=27`). Fix in three parts: (a) **adaptive list height** —
  `repair_open_combo_list()` (name successor of the v0.5 repair)
  sets the height to `min(count, screen space)/CB_GETITEMHEIGHT`
  rows: the 38-item list becomes 300×562 (35 rows), short combos
  exactly as tall as their items (ink 9 → 220×146, fade 4 →
  220×66, render mode 2 → 220×34 — live proof via `combodump
  snap`); (b) **top positioning on open** —
  `position_open_list_top()` (just-opened transition in
  `poll_open_lists()`, same polling-contract pattern as tab and
  popup repair): `top=0` while the selection fits in the visible
  window, otherwise the selection on the last row — every opening
  shows the full list; (c) **wheel scrolling** — the
  `WH_MOUSE_LL` hook (`hook.rs::mouse_hook_proc`) catches wheel
  events over the published list rect (`HookShared::list_rect`,
  every app tick from `Settings::open_list_rect()`) and posts
  `WM_APP_LIST_WHEEL` (0x0403) to the main window;
  `Settings::apply_list_wheel()` accumulates ±120 per notch and
  sets `LB_SETTOPINDEX` steps, clamped to `count−visible` (both
  mouse notching and trackpad flicks work).
  **Wheel quirk of this session (probe `src/bin/wheelprobe.rs`,
  ground truth on a own LL hook):** the hook reports the wheel
  delta in the **high word of `MSLLHOOKSTRUCT.mouseData`** —
  `wparam` carries the message itself (0x020A), not
  `MAKEWHEELRESULT`; negative deltas are **sign-only** (−120
  arrives as `0x8000`, i.e. i16 −32768), positive exactly
  (+120 → `0x0078`). The hook normalises every negative delta to a
  standard −120 notch.
  **Hook install timing:** the hooks were previously installed
  only at the first pointer activation (`App::activate()`) — in a
  session where the pointer had never been activated, the wheel
  capture saw no events at all (live proof: `combodump wheeltest`
  without activation produces no `hook wheel` log, a real right
  click no `hook right-down`). The hooks are now installed at
  startup in Normal mode; while `active` is false they idle (every
  swallow decision is bound to the active state or a published
  region), i.e. no behaviour change before the first activation.
  `App::activate()` keeps its `hook_installed` guard; the
  `OnceLock` in `hook::install` makes a second installation
  harmless (test mode and e2e step "tap install" unchanged).
  Live proof: `combodump wheeltest` (5 wheel-down → `top` 0→3,
  clamped at `count−visible=3`), `combodump clickrow` (click on
  row 34 → `cursel=34`, `pointer_style` in `settings.json`
  updated), re-open after a deep selection → `top=0` (full list,
  selection visible), in-process GDI capture (`combodump snap`)
  shows the fresh open at `top=0` with all 35 rows rendered.
  **"Make your own…" PNG picker (v0.6.0):** the previous
  hand-rolled 23-field `OPENFILENAMEW` had the field order wrong
  from offset 60 on (`flags` at 88 instead of 92): comdlg32 then
  read a garbage `lpstrTitle` pointer (the low word of the title
  string's address), and `GetOpenFileNameW` returned 0 immediately
  without showing the dialog — an isolated probe with that layout
  even crashed with a stack-buffer overrun. The picker
  (`settings.rs::pick_png_file`) now uses the windows crate's
  typed `OPENFILENAMEW` + `GetOpenFileNameW`
  (`Win32_UI_Controls_Dialogs` feature in `Cargo.toml`), with
  `OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY`, a
  260-wide Unicode buffer, filter "PNG images\0*.png" and a
  NUL-terminated title; on failure the log distinguishes the Win32
  error (user cancel vs. dialog error). The import validation
  itself is unchanged (see `custom_hands::add` and
  `PROJECT_PLAN.md` scope row 16).
- **Getting-started wizard** (`wizard.rs`, new in v0.2): classic
  top-level window (560×460, only `Button`/`Static`, no GDI+) with
  three pages (What is TinyHands / How it works: tap, hold+drag
  draws ink, interact-key passthrough, clear shortcut / Where to
  go: settings tabs, pinning, custom hands, render mode, re-opening).
  Shared Back/Next/Done buttons, Back disabled on page 1; the page
  static lists swap via `SW_SHOWNOACTIVATE`/`SW_HIDE`, a static
  counts "Page X of 3". First start: `run()` opens the wizard
  automatically while `Prefs::flags.welcome_shown` is false
  (reference UserDefaults flag `welcomeShown`); WM_CLOSE/Done sets
  a static closed flag, which `pump_messages()` drains and sets the
  flag exactly once to true + `prefs.save()`. Afterwards
  re-openable via the tray menu ("Help / Getting started",
  `TrayAction::Help`) and the settings button; the tick keeps it
  above the overlay with `reassert_topmost`. The General tab has
  carried the **render-mode combo** since v0.2 (ids "overlay" /
  "capture" — the README advertised `Settings → Render mode`
  already, the control was missing; it reports
  `SettingsChange::RenderMode`, which the app applies live
  in-place via `App::set_render_mode`) and the button "Getting
  started…" (`SettingsChange::OpenHelp`), which re-opens the
  wizard.
- **Launch at login** (reference: `SMAppService.mainApp`):
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value
  `TinyHandsWin` = `REG_SZ` with "`<quoted exe>`". The app is the
  owner of the value: at start the state is reconciled with the
  setting (checked + missing/moved value → rewritten; unchecked +
  existing value → deleted), and the settings toggle writes
  directly (write failure → the toggle is reverted). `prefs.rs`
  uses raw advapi32 externs (`RegOpenKeyExW`/`RegSetValueExW`/
  `RegDeleteValueW`/`RegQueryValueExW`/`RegCloseKey`) because
  `Win32_System_Registry` is not enabled in the `Cargo.toml`
  features (see section 6).
- **Data paths:** settings `%APPDATA%\TinyHandsWin\settings.json`
  (atomic write: temp file + rename), log
  `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log`, custom hands
  `%APPDATA%\TinyHandsWin\Hands\` (`hands.json` + one
  `custom-<id>.png` per hand; override via the `TH_HANDS_DIR`
  environment variable, like in the reference).
- **Assets:** `paths::assets_dir()` searches `<exe dir>/assets`,
  then up the EXE path (capped to 8 levels — a release build lives
  in `<repo>/target/release`, the `assets/` in the repo root), then
  `<cwd>/assets`, fallback: the EXE directory. This makes the
  built EXE runnable from any working directory (reference:
  assets in the app bundle, `exeDir`-relative; without the upward
  search a start directly from `target\release` failed at the
  tray-icon load with GDI+ status 0x03/InvalidObject, because the
  PNG was not found). v0.6.0: the assets folder is scanned at
  startup for extra `hand_<id>.png` files (auto-discovery, see
  section 1, `discovery.rs`; the repo ships `assets/hand_cat.png`
  as a discovered demo asset).
- **Sounds:** `PlaySoundW` with the 6 original WAVs from `assets/`.

## 6. GDI+/`windows`-crate (0.61.3) — API notes

For everyone working on `gdiplus.rs`/`render.rs`/`overlay.rs`:

- GDI+ handle types (`GpGraphics`, `GpImage`, `GpPen`,
  `GpSolidFill`, `GpBrush`, `GpPath`, `GpFont`, `GpFontFamily`,
  `GpStringFormat`) are 1-byte `u8` structs in `windows` 0.61.3 —
  the only valid handle form is the **raw `*mut GpX` pointer**
  (`Matrix` wraps an `isize`).
- **Creation functions** (`GdipCreateFromHDC`,
  `GdipLoadImageFromFile`, `GdipCreateBitmapFromHBITMAP`,
  `GdipCreatePen1`, `GdipCreateSolidFill`, `GdipCreatePath`,
  `GdipCreateMatrix`) take `*mut *mut GpX` — call via
  `addr_of_mut!` of a local `*mut GpX`.
- **Usage functions** (`GdipDrawImage`, `GdipDrawImageRectRectI`,
  `GdipFlush`, `GdipReleaseDC`, `GdipDeleteGraphics`,
  `GdipDisposeImage`, `GdipGetImageWidth/Height`,
  `GdipSetInterpolationMode`, `GdipSaveImageToFile`,
  `GdipDrawString`, …) take `*mut GpX`.
- The wrappers in `gdiplus.rs` unify this: they take and return
  **raw `*mut GpX` pointers** (a `&GpX` token would be invalid as a
  handle — only the pointer itself is); the calling modules store
  the pointers in their structs.
- **Wrapper return values:** all object wrappers (`create_*`,
  `Framebuffer::graphics`, …) return `std::io::Result<…>` — the
  calling modules handle them with `?` (fire-and-forget helpers
  with `.unwrap()`); GDI+ runs initialised once per process,
  errors are practically unimaginable.
- `BI_RGB` is an enum — as `BI_RGB.0` in `biCompression: u32`.
- `windows::core::TRUE/FALSE` does not exist — `TRUE`/`FALSE`
  (`windows_core::BOOL`) come from `Win32::Foundation`.
- `CreateDIBSection` has 6 parameters (last: `offset: u32 = 0`)
  and returns `Result<HBITMAP>`.
- `GdipSaveImageToFile`: encoder CLSID via
  `GdipGetImageEncoders`/`GdipGetImageEncodersSize` with
  `MimeType == "image/png"`.
- **PNG save and alpha:** `Framebuffer::save_png` builds the
  bitmap to save via `GdipCreateBitmapFromScan0` **directly on the
  DIB memory location** (a top-down BI_RGB 32bpp DIB is
  byte-for-byte exactly GDI+ `32bppARGB`). The HBITMAP view
  (`GdipCreateBitmapFromHBITMAP`, `Framebuffer::as_image`) must
  *not* be used for saving: HBITMAPs have no alpha channel, and
  GDI+ flattens the DIB transparency to opaque (α = 255) — the PNG
  then loses the background (empirically confirmed: the empty area
  became `(0,0,0,255)` instead of `(0,0,0,0)`).
- **`PixelFormat` constant:** the `PixelFormat` values are not
  bound in `windows` 0.61.3. `32bppARGB` is, per the SDK's
  `gdipluspixelformats.h`, `10 | (32 << 8) |
  PixelFormatAlpha | PixelFormatGDI | PixelFormatCanonical` =
  `0x0026200A` (`gdiplus.rs::PIXEL_FORMAT_32BPP_ARGB`) — *not* the
  often-quoted .NET fake value `0x820`:
  `GdipCreateBitmapFromScan0` returns `InvalidParameter` (0x02)
  for all other values. GDI+ status `0x07` = `Win32Error` (e.g.
  the target directory does not exist when saving).
- **`MatrixOrder` constants are swapped in the crate (cause of the
  "invisible hand"):** the `MatrixOrder` values in `windows`
  0.61.3 are swapped against the GDI+ ABI — `MatrixOrderPrepend`
  is `0`, which gdiplus.dll reads as *Append*.
  `translate_matrix`/`rotate_matrix` must therefore pass the raw
  ABI value `1` (`gdiplus.rs::MATRIX_ORDER_PREPEND`). Otherwise
  the arm world matrix composes backwards: instead of rotating
  around the grip, the arm rotates around the screen origin, the
  hand lands completely outside the canvas and the live frame
  stays empty — the hand is invisible (reported via a VNC
  session; `UpdateLayeredWindow` respectively the per-pixel-alpha
  layer of the VNC capture was ruled out via `capture_probe` —
  GDI `BitBlt` captures the layer-alpha content reliably, also on
  1920×1080). Proven with the `--handflow` bisection (controls
  A–G: crate constant → 0 px arm; ABI value → hand at the cursor
  position, arm to the screen edge).
- **`UpdateLayeredWindow` + double-selected DIB (0x8007001F):**
  presenting the fullscreen `ULW_ALPHA` overlay fails with
  `ERROR_GEN_FAILURE` if the source DIB is *selected in two DCs
  simultaneously* (memory DC + window DC). `Overlay::render_frame`
  therefore presents via exactly one DC: `self.fb.dc()`. Proven
  via `--appflow`/`--appflow-fbdc` (a fresh `src_dc` fails,
  `fb.dc()` works; GDI `BitBlt` readback from the screen shows the
  drawn content).
- **Unbound symbols (raw Rust externs, `raw-dylib`):**
  `GdipDisposeImageAttributes` (note: *Dispose*, not
  `GdipDeleteImageAttributes` — the exact export naming of
  gdiplus.dll) directly against gdiplus.dll; `RegOpenKeyExW` &
  co. against advapi32.dll (`login.rs`). Trigger: the feature
  module `Win32_System_Registry` is not enabled in `Cargo.toml`.
  (Since v0.6.0, `Win32_UI_Controls_Dialogs` *is* enabled, so the
  "Make your own…" picker uses the crate's typed `OPENFILENAMEW` +
  `GetOpenFileNameW` — the hand-rolled struct from the raw
  `comdlg32.dll` extern is gone, see section 5.)
- Edition 2021 (see `Cargo.toml`): raw-pointer operations (`add`,
  dereference) need `unsafe` blocks; `BOOL` return values are
  must-use (`let _ =`).

## 7. Tests

1. **Unit tests** (`cargo test`, no GUI): `measure.rs`, `ink.rs`,
   `styles.rs`, `prefs.rs`, `armview.rs`, `gdiplus.rs`, `tray.rs`,
   `login.rs`, `custom_hands.rs`, `discovery.rs` (2, v0.6.0: title
   shaping + process-wide registry lifecycle), `app.rs` (2, v0.4:
   taskbar class-lookup regression + `ShowCursor` counter
   transition) — 59 tests, 1:1 with the reference behaviour
   expectations.
2. **Render test** (`--render-test <out.png>`): a horizontal
   canvas 37·420×560 (15540×560; 1 framebuffer + 1 graphics for
   the whole canvas, the panel offset is added to the coordinates
   — the reference translates the CGContext per panel), a 420×560
   panel per built-in style in `STYLES` order, background
   `#EDEFEA`, arm in **pressed pose** on the panel target (190,
   380 = `panel.width − 230`), ink ellipse (61 points, radii
   40/32, centre (230, 372), start angle `atan2(target − center)`,
   `extend(to: target)` at the end, fade 0 = keep, style default
   ink "match"), 6×6 px marker `#F2CC1A` (α 255; reference
   `CGColor(0.95, 0.8, 0.1, 1)` → 0xFFF2CC1A) centred on the
   target — all styles except the laser, which aims with its dot.
   **Documented deviation:** the arm is aimed in
   **panel-local coordinates** and the pose/laser is shifted by
   the panel offset afterwards (the reference renders
   panel-local under a translated context); the grip clamping is
   panel-relative — a target in canvas coordinates would violate
   it at panel i ≥ 1. Exit codes: **0** ok, **3** no GDI+
   context, **4** style PNG missing, **5** PNG write failed (1:1
   `RenderTest.swift`).
3. **E2E test** (`--e2e-test`): the real app in `AppMode::Test`
   (without tray/settings/hotkeys/hint) with a manual pump and
   `SendInput` synthesis; a catcher window (520×360, topmost)
   counts the events that got through. 13 steps: (1) tap
   installation, (2) press, (3) drag → exactly 1 stroke (with the
   draw key held), (4) release, (5) no draw without the key
   (v0.3 — the count may only drop: the pre-existing stroke's fade
   can complete inside this step when host tick latency stretches
   it past the fade delay; plain clicks are default behaviour
   anyway), (6) scroll pass-through (5 wheel ticks arrive), (7)
   plain click (0 new clicks at the catcher, no new strokes),
   (8) **background keeps rendering under the overlay** — a
   background window (400×300, topmost, created before
   `activate()`, so it sits in the topmost band *below* the
   overlay) flips red/green every 500 ms (`WM_TIMER`): between two
   `BitBlt` screen captures the tick counter must advance (the
   real screen keeps actively rendering under the overlay), a
   hand-free band (majority of the stacked pixels) must show one
   of the window's two own colours through the transparent
   overlay (drawing happens in the overlay's separate
   framebuffer space and is composited over the windows) and the
   hand zone must contain hand pixels on the background colour;
   the overlay-above-background z-order is re-asserted right
   before the measurement and the capture is retried up to 5×
   with z-order re-assert and forced re-render (an
   environment-side topmost window may have risen above both in
   the meantime), (9) **click-through** — the same background
   window counts the button-downs it actually receives: a plain
   click is swallowed by the hook (tiny tap, 0 new downs — the
   overlay never intercepts itself) and an interact-key click
   (the configured key held, synthesized via `SendInput`, the
   hook's `GetAsyncKeyState` updated) must pass through the
   `WS_EX_TRANSPARENT` overlay down to the window below (exactly
   1 new down), (10) toolbar laser click (style becomes `laser`,
   0 leaked clicks), (11) hotkey toggle (v0.3 — the harness
   registers the default pair on the app's main window itself,
   mirroring the Normal-mode `App::new` path, synthesizes
   Ctrl+Alt+H → the pointer toggles OFF, a second chord toggles
   it back ON), (12) cursor hide (v0.4 — with the pointer active
   and the cursor over the desktop, the `ShowCursor` hide count is
   non-zero), (13) Esc → inactive and the system cursor is
   re-shown (the hide count is balanced back to zero). Exit code
   **0** = all expectations held, otherwise 1.
4. **Capture test** (`--capture-test`): the real app in
   `AppMode::Test` with `render_mode = "capture"` **before**
   `activate()` (the overlay is therefore created as a
   flip-swap-chain renderer), the same background window as in
   the E2E (400×300, topmost, red/green flip every 500 ms). 5
   steps: (1) **window architecture** — the overlay handle exists
   and its exstyle contains **no** `WS_EX_LAYERED` (plain
   swap-chain window, no layered surface); (2) **live background
   through the capture** — a pixel in the bg window not covered by
   the hand shows the window's own colour through the captured
   background (the desktop under the overlay is rendered); (3)
   **hand on top** — the hand zone (hand bbox ∩ bg window)
   contains >300 non-bg pixels (the CPU-composed arm + shadow sit
   above the captured background); (4) **background stays
   current** — between two captures ~0.65 s apart the bg colour
   flips red↔green and the tick counter advances (the captured
   desktop under the overlay is live, not frozen); (5)
   **click-through** — a plain click is swallowed by the hook (0
   new downs), an interact-key click arrives at the bg window
   exactly once through the `WS_EX_TRANSPARENT` overlay.
   `render_mode` is restored after the run. Exit code **0** = all
   expectations held, otherwise 1.

## 8. V1 scope and deliberate omissions (V2)

Implemented in V1 (the complete feature set of the reference, as
far as platform-possible): overlay, arm/laser pose math +
rendering incl. **arm shadow** (3-pass silhouette,
`render.rs::draw_arm_shadow`), tiny taps, hold-drag ink
(smoothing, freeze, fade, clear), interact-key passthrough
(default Alt) incl. "While holding, keep the hand"
(`interactKeepsHand`), **reassignable shortcuts** (recorder in
the settings, atomic both-or-none re-registration with rollback +
error display, defaults Ctrl+Alt+H / Ctrl+Alt+X), toolbar with
auto-hide + ink tray + first-run hint + optional ink button
(`showInkButton`), **style pinning** (toolbar row, max 8, listbox
"In your toolbar" + reset to defaults), tray icon + menu
(right-click via normalised `NIN_SELECT`/`WM_RBUTTONUP`/
`WM_CONTEXTMENU` events, `TPM_RETURNCMD`; since v0.2 incl. "Help /
Getting started"), **getting-started wizard** (3 pages, first
start automatically via `Prefs::flags.welcome_shown`, afterwards
via tray menu or settings button, `wizard.rs`), settings window
(7 native tabs `SysTabControl32`, combos, trackbar, checkboxes,
listboxes, shortcut recorder, PNG dialog, render-mode combo +
getting-started button in the General tab), JSON preferences, 6
original tap sounds, file log, single-instance, **launch at
login** (HKCU Run key, section 5), all 37 pointer styles + 36
original assets + **custom hands** (import pipeline from
`HandMaker.swift`: validation battery, 1024×1536 canvas with
capsule rod and 5-stop gradient, ink picking from 5×5×5 RGB
buckets, `hands.json` index, "Make your own…" dialog — since
v0.6.0 via the typed `OPENFILENAMEW` + `GetOpenFileNameW` —
remove with fallback to *Lavender* + default pinning for an empty
list) + **auto-discovery of extra hand assets** (v0.6.0:
startup scan of the assets folder for `hand_<id>.png` beyond the
built-ins; valid = image loads + `measure::measure_alpha` yields a
fist+wrist profile; id/stem, capitalised title, ink via the
custom-hand 5×5×5 bucket logic; settings style combo + pin list +
toolbar thumbnails, accepted by `Prefs::validate` while the file
is registered; one error line per invalid file on Settings →
Hands and in the log; startup scan only, no hot reload).

Deliberately out of V1 (documented, as in `PROJECT_PLAN.md`):

- **Auto-update** (reference: Sparkle, macOS-`.app`-specific; the
  `autoUpdate` setting is stored, the updater itself is a
  documented V2 item).
- **Rasterisation freeze** of finished strokes — V1 re-renders
  strokes per frame vector-based.
- **Per-monitor overlay** — V1: one overlay over the virtual
  screen.
- **Welcome window (macOS permission flow)** — the macOS
  permission questions are skipped completely on Windows; instead
  there is a native getting-started wizard since v0.2 (feature
  explainer, no permissions — see section 5).
- **Hot reload of discovered hands** — v0.6.0 scans the assets
  folder at startup only; a running app does not pick up new or
  changed `hand_<id>.png` files until the next start.
- Interact-key flag strip and drag→move rewrite (see section 4,
  technically not possible).

## 9. License

The original app's MIT license was carried over into `LICENSE`
(original copyright kept). The assets under `assets/` (under the
same MIT license) were carried over unmodified. This port is a
standalone re-documentation: `README.md`, `PROJECT_PLAN.md`,
`docs/analysis-mac-reference.md` and this document reference the
original app throughout.
