# Changelog

All notable changes to TinyHandsWin. The version number follows the
`version` field in [`Cargo.toml`](Cargo.toml) (single source of truth).

## v0.12.2

### Improved (getting-started wizard UI/UX)

- **The wizard now shows the user's *actual* shortcuts and modifier
  keys** instead of hardcoded defaults: the toggle/clear recorder
  labels, the interaction key and the draw key come from the live
  preferences. Previously the guide told e.g. "press Ctrl+Alt+H" and
  "hold Alt and click" even when the user had re-recorded both — and
  "Alt" was wrong whenever the interaction key was Ctrl/Win/off.
  Disabled features (interaction key off, draw key off) now get
  explanatory texts instead of instructions that cannot work.
- **Clear step hierarchy**: each of the nine steps is a bold step
  title above a description (title font via `ui_font`), replacing the
  dense numbered text blocks. The three pages are built by one loop
  instead of three hand-written blocks.
- **Live refresh**: `Wizard::update_labels` rewrites the step texts
  from `App::sync_chrome`, so re-recording a shortcut or changing the
  interaction/draw key updates the open guide immediately (the
  DrawKey settings change now also triggers `sync_chrome`).

## v0.12.1

### Fixed

- **The pointer size slider (Settings → Pointer) never reported a
  change**: the hand-written `TBM_GETPOS` constant was `1028`
  (`TBM_SETTIC`, a setter) instead of the correct `WM_USER+0` = `1024`,
  so reading the slider position returned garbage and no `PointerSize`
  change ever reached the app — the slider has been dead since the
  v0.11.0 UI refresh. Trackbar notifications also arrive as
  `WM_HSCROLL`, which the settings WndProc now handles (the previous
  `WM_COMMAND` path with custom `TBH_*` codes was a dead end). Verified
  end-to-end: setting the position and sending `WM_HSCROLL` updates the
  readout and persists `pointer_size` in `settings.json`.

### Improved (settings dialog)

- **Live value readout for the pointer size**: a "N %" label next to
  the "Pointer size" label shows the current value; it updates while
  dragging the slider and on external state syncs.
- **Toolbar tab**: the pin-list hint moved from a cramped 186 px side
  column to a full-width row below the list; the "Show the toolbar"
  checkbox moved below it.
- **Hands tab**: the hint moved to a full-width row below the list
  (it refreshes after imports/removals); the PNG-requirements and
  discovery-error texts shifted down accordingly.
- **Hotkeys tab**: a "Keyboard shortcuts" section label separates the
  click-behaviour checkboxes from the shortcut recorders; the recorder
  hint moved below the recorders.

## v0.12.0

### Fixed

- The native Windows cursor now disappears across applications as soon
  as the TinyHands pointer is activated and returns when it is turned
  off. `ShowCursor` only affected TinyHands' own thread, which left
  the normal cursor visible over other windows. TinyHands now uses
  transparent system cursor shapes while active and reloads the user's
  configured cursor scheme on deactivation.
- A separate watchdog process restores the cursor scheme if TinyHands
  crashes or is force-killed. The startup recovery marker remains as a
  second safeguard.
- The obsolete "Keep the hand visible" setting was removed. The hand
  stays visible during click-through, and the native cursor stays
  hidden for the whole active session.

## v0.11.0

### Improved

- Settings now use a larger fixed layout, Segoe UI typography, clearer
  labels and contextual help across all seven tabs. The custom-hands
  list explains its empty state, dependent options are disabled when
  unavailable, and resetting settings asks for confirmation.
- The three first-start pages now present short, task-focused steps
  with more readable spacing and keyboard-friendly navigation.

### Fixed

- Choosing the draw modifier in Settings now updates the draw key
  instead of the interaction key.

## v0.10.2

### Fixed

- **The native Windows cursor was re-shown while the pointer was on
  with "While holding, keep the hand (no normal cursor)" enabled**
  (reported issue): the cursor decision respected `interact_keeps_hand`
  only for the real-click branch — passthrough regions (taskbar, open
  menus, toolbar) and the 2 s post-interact guard could still re-show
  the system cursor while the hand was drawn as the pointer (symptom:
  the cat hand visible next to the native cursor outside the settings
  window). The reference gates its NORMAL MODE (cursor visible) with
  `!interactKeepsHand` (`docs/analysis-mac-reference.md` §2.9): with
  the setting on, no state may re-show the cursor while the pointer is
  active. The decision now lives in the pure `cursor_want_hidden()`
  (unit-tested against the reference table): `keeps_hand` short-circuits
  to hidden; otherwise the previous real-click/passthrough/guard
  expression applies. Verified live: with the setting on, moving over
  the taskbar and in/out of the settings window produces no cursor
  transitions; toggling the pointer off re-shows the cursor as before.
- **The capture-mode test harness used hardcoded 1920×1080 sample
  points** (`--capture-test` steps 2/4): the background window is
  placed from the live virtual-screen metrics, so on any other
  resolution the harness sampled outside it (steps failed on this
  machine's 1856×1392 display after a VNC reconnect changed the
  resolution). The corner sample and the hand zone are now derived
  from the background rect exactly like the e2e harness
  (`bg_x + 50, bg_y + 60` + the centre quadrant), so the gate is
  resolution-independent.

## v0.10.1

### Fixed

- **App crash when opening the settings window** (reported issue,
  v0.10.0 regression): the owner-drawn rows of the style combo and
  pin list resolved their display text with `CB_GETLBTEXT` /
  `LB_GETTEXT` sent to the control *from inside the control's own
  `WM_DRAWITEM` dispatch*. That re-entrant send corrupted the
  control's native state and crashed the process on the first
  closed-state draw of the style combo (Windows Event Log:
  `0xC0000005` access violation → `0xC000041D` stack buffer overrun;
  reproduced and isolated with the `settingsprobe` dev binary — the
  identical query from outside the draw dispatch works fine). The row
  text is now read from a static `ROW_TITLES` registry (control id →
  row display titles), populated in lockstep with every
  combo/listbox fill and rebuild (create + `update_state`); the
  registry holds exactly the strings the control was filled with, so
  the rendered text is identical — without any message traffic to an
  owner-drawn control while it is drawing. Verified: the probe opens
  the settings window, draws the style combo row
  ("Lavender toy (current)") and the pin list rows ("● Lavender toy",
  …) in both tabs, and exits cleanly.

## v0.10.0

### Fixed

- **White border / fringe around the hand** (reported issue, e.g.
  "Cursor Glove"): the hand PNGs are anti-aliased against a white
  background, so their edge pixels are nearly transparent with bright
  (whitish) RGB. The CPU arm compositor
  (`armcomp::composite_arm`) blends with the premultiplied Porter–Duff
  "over" formula and expects premultiplied pixels — but
  `GdipBitmapLockBits` returns **straight** (non-premultiplied) ARGB
  (probed: `assets/hand_glove.png`, row y=384, x=412 → A=1, R=G=B=255).
  Fed straight, every semi-transparent edge pixel injected up to its
  full RGB into the frame, rendering as a hard white ring around the
  hand. `HandImage::argb_pixels()` now premultiplies the lock buffer
  once per asset load (`c_pm = round(c · A / 255)` per channel,
  opaque/transparent pixels pass through) — the documented
  "premultiplied, GDI+ convention" contract is now actually true, with
  zero per-frame cost (the pixels are cached in
  `rcache::RenderCache::hand_pixels`). This also makes
  `custom_hands::pick_ink` (which divides RGB by alpha) correct for
  semi-opaque pixels. Verified with unit tests (conversion + the
  `c ≤ A` invariant + a compositor regression test) and the
  `handprobe2` dev probe against the real asset.

### Added

- **Hand-only preview in the hand-selection UI** (requested: "nur der
  Hand selbst" — no rod/stick): the style combo (Settings → Pointer)
  and the pin listbox (Settings → Toolbar, "In your toolbar") are now
  owner-drawn (`CBS_OWNERDRAWFIXED` / `LBS_OWNERDRAWFIXED`, 32 px rows).
  Each row shows a 24 px hand-only thumbnail (the existing
  `HandImage::thumbnail` crop, rod excluded — same crop as the
  toolbar buttons) next to the title; the laser row shows the red dot.
  Thumbnails are loaded lazily per style (one PNG decode + metrics +
  crop, cached for the app's lifetime) and drawn with the
  selection-aware system colours (`COLOR_HILIGHT` /
  `COLOR_HILIGHTTEXT`). No other layout or geometry changed; the
  existing dropdown positioning / wheel logic works on the fixed row
  height as-is.

### Development

- New dev probe `src/bin/handprobe2.rs` (not shipped): asserts the
  premultiplied contract of `HandImage::argb_pixels()` against known
  probe pixels of `assets/hand_glove.png` (straight → premultiplied).

## v0.9.3

### Fixed

- **Ink drawing in "Invert: click passes through, hold key to tap"
  mode** (reported issue): with the interact-taps mode on, a
  draw-key-only press (e.g. Shift held, no interact key) was treated
  as a real click by the tick, so no ink was created — and the hook
  passed the press through to the OS as a real drag. The hook now
  always claims a draw-key-held press in taps mode (swallowed), and
  the tick no longer classifies it as a real click, so the hand draws
  ink exactly as in the default mode. Covered by E2E step 14b
  (swallowed draw drag, exactly one stroke, zero leaked downs).

### Added

- **"Tap + passthrough" option for interact-taps mode** (reported
  issue): a new setting `interact_taps_passthrough` (default off,
  checkbox in Settings → Hotkeys, shown with the "Invert" row). With
  it on, the passthrough click additionally triggers the hand tap —
  animation + sound — while the click still reaches the OS; the
  interact-key click keeps its plain-tap behaviour. No change in the
  default (non-taps) mode. Covered by E2E step 14c (1 leaked down +
  hand held during the press).
- **Enable/disable switch for the toolbar** (reported issue): a new
  setting `toolbar_enabled` (default on, checkbox in Settings →
  Toolbar). Disabling drops the toolbar panel live; enabling
  recreates and reveals it; with the pointer off, the next
  activation honours the pref. Covered by E2E step 16 (on → off →
  on).
- **Reactive topmost re-assert** (reported issue: some topmost
  windows were drawn in front of the hand): the overlay, the capture
  window and the toolbar panels now handle `WM_WINDOWPOSCHANGED` —
  when another *visible* topmost window moves in front of them, they
  re-assert `HWND_TOPMOST` immediately (shared 100 ms cooldown, new
  `zorder` module), closing the up-to-250 ms window the periodic
  0.25 s re-assert left open. The periodic re-assert stays as the
  backstop. (The settings and wizard windows are intentionally not
  topmost.)

### Verified

- **Getting-started wizard last page** (reported issue, third
  report): E2E step 15 — physical page walking with
  `IsWindowVisible`-based child enumeration — asserts Next hidden /
  Done visible on the last page again on the v0.9.3 binary. The v0.9.0
  layout defect was fixed in v0.9.1 and has not reproduced on any
  v0.9.1+ binary; the report is consistent with a pre-v0.9.1
  installation.

### Development

- E2E gate extended from 15 to 16 steps (step 14 gains the 14b draw
  and 14c tap+passthrough sub-checks; new step 16 toggles the
  toolbar).

## v0.9.2

### Fixed

- **README (Features table): the "Real click" row still described the
  pre-v0.9.1 behaviour** ("the hand hides"). Updated to the v0.9.1
  contract: on real-click passthrough the hand stays visible and the
  system cursor appears.
- **README (Tests): the E2E gate count still said 14/14** — it has been
  15/15 since the v0.9.1 wizard step.

### Verified

- **Hand tracking during click-drag** (reported after v0.9.1, not
  reproducible on the v0.9.1 binary): the hand follows the cursor on
  the natural render path (no forced render) during a swallowed
  click-drag in both render modes (overlay, capture) and during a real
  click-drag with the interact key held (the v0.9.1 contract: the hand
  stays visible and follows). Verified with the new `dragprobe`
  diagnostic and the E2E gate (15/15). The report matches the v0.9.0
  regression (hand dropped while the interact key was held — see
  v0.9.1 "Fixed"), i.e. pre-v0.9.1 behaviour.
- **Getting-started wizard last page** (reported after v0.9.1, not
  reproducible on the v0.9.1 binary): E2E step 15 asserts Next hidden /
  Done visible on the last page with physical page walking; a live
  child-window enumeration of the shipped binary confirms the page
  states (page 1: Back disabled, Next visible, Done hidden). Matches
  the v0.9.0 defect fixed in v0.9.1 (c).

### Development tools

- New dev probe `src/bin/dragprobe.rs` (not shipped): checks hand
  tracking during click-drag — hand-pixel centroid in the E2E
  background window before and after a click-drag on the natural
  render path, across overlay and capture render modes plus a real
  click-drag with the interact key held.
- New dev probe `src/bin/hotkeyreg_probe.rs` (not shipped):
  `RegisterHotKey` check for the default chords (Ctrl+Alt+H /
  Ctrl+Alt+X) on a hidden window, with the Win32 error code (1409 =
  chord already held by another app or thread) — the diagnostic that
  isolated the E2E step-11 failures to a stale running instance.

## v0.9.1

### Fixed

- **The hand is now always rendered and tracked while the pointer is
  active** (v0.9.0 regression): the tick used to drop `last_pose` /
  `last_laser` and set the pointer hidden whenever the system cursor
  was shown — i.e. while the interact key was held (default mode) or
  while the key was *not* held (interact-taps mode). During that time
  neither the hand nor the laser was updated or rendered. The two
  concerns are now decoupled: while the pointer is active the hand is
  always aimed and rendered, and the system cursor is only shown for
  real-click passthrough (`real_click && !interact_keeps_hand`). With
  "While holding, keep the hand" on, the system cursor stays hidden
  during real clicks as before (the hand is the pointer).
- **The getting-started wizard is actually usable now** (v0.9.0
  defect): three root causes. (a) The Back/Next/Done buttons were laid
  out with absolute coordinates at y=420 in a 560×460
  `WS_OVERLAPPEDWINDOW` — the visible client area is only about 421 px
  tall, so the buttons sat below it, invisible and unreachable. The
  bottom chrome (counter + buttons) is now positioned relative to
  `GetClientRect`, and the window is fixed-size (`WS_CAPTION |
  WS_SYSMENU`, no resize/maximize) because the child controls use
  absolute positions. (b) The WndProc read the `WM_COMMAND` control id
  from the low word of `lParam` (the control's HWND) instead of the low
  word of `wParam` — no click could ever navigate the pages.
  Navigation now works (Back, Next, Done). (c) `Done` was visible on
  every page although the docs claimed it was hidden until the last
  page: `apply_page` now hides `Next` on the last page and shows `Done`
  only there. The page-2 text was updated to the post-fix behaviour
  (the hand stays visible during real-click passthrough, the system
  cursor appears) and mentions the Hotkeys-tab "Invert" option.

### Testing

- New E2E step 15 verifies the wizard live (Test mode creates its own
  instance; the app wizard is Normal-mode only): the Back/Next/Done and
  counter rects must sit fully inside the window's client rect in
  screen coordinates, and physical clicks at the button centres must
  walk the pages (Next → 2, Next → 3, Back → 2), with Next hidden and
  Done visible on the last page, and Done closing the window. The gate
  is now 15/15.

## v0.9.0

### New

- **Interact-taps mode** (settings → Hotkeys → "Invert: click passes
  through, hold key to tap"): inverts the interact key's role. With the
  toggle on, a bare click passes straight through to the window below
  (as if the interact key were held) and holding the interact key makes
  the hand tap instead (the click is swallowed). With it off (default)
  behaviour is byte-identical to v0.8.0. The row is only shown while the
  interact key is enabled, and the hook's swallow decision flips via a
  new `interact_taps` flag published in `HookShared`.

### Testing

- New E2E step 14 exercises the inverted click-through contract
  (plain click leaks, interact-key click is swallowed); the gate is
  now 14/14.

### Performance

- **CPU arm compositor** (`src/armcomp.rs`): the per-frame GDI+
  `GdipDrawImageRectRectI` arm/shadow resamples (2 arm + 6 shadow
  strips, ~90–150 ms/frame) are replaced by a CPU bilinear composite
  written straight into the frame DIB. Both render modes (GDI+
  overlay and D2D capture) now share this one code path, so their arms
  are pixel-identical. On an opaque destination the premultiplied
  Porter–Duff blend reduces exactly to the previous formula, so capture
  output stays byte-identical to v0.7.0; on the transparent overlay DIB
  the arm composites correctly over the GDI+-drawn ink. The decoded
  hand pixels are cached per asset in the shared render cache, so the
  PNG is decoded once, not per frame. Ink and laser remain GDI+ (they
  are cheap, <0.3 ms combined). Result: stable 60 FPS with shadow on
  and off, at a fraction of the previous machine load.

## v0.7.0

### Performance

- **Cached render pipeline** (both render modes; pixel output verified
  unchanged against the v0.6.0 baseline — the 37-panel render test
  produces a byte-identical PNG, and a shadow-on hand-frame A/B dump
  is byte-identical to the v0.6.0 build):
  - **Shared render cache** (`src/rcache.rs`, used by the GDI+ overlay
    and the render test): finished ink strokes are cached as GDI+ path
    pairs (main + shadow) keyed by a process-unique stroke id plus
    geometry, the shadow pen is created once, and the five laser
    brushes are created once — per-frame path construction is
    eliminated for every stroke that has already ended.
  - **Persistent GDI+ graphics per DC**
    (`gdiplus::PersistentGraphics` + `flush_graphics`): the overlay and
    capture renderers reuse one `GpGraphics` bound to their DC across
    frames instead of creating and destroying it on every frame; a
    per-frame flush keeps the DC up to date.
  - **Capture-mode idle skip** (`src/capture.rs`): the composite is
    re-rendered only when a `FrameSig` changes (pose, laser, ink
    color/width, active stroke points, per-stroke id/alpha/fade state,
    shadow toggle, pointer-hidden flag, background-refresh timestamp);
    idle frames reuse the cached background `ID2D1Bitmap1`. Background
    refresh (0.2 s cadence, hide → poll → show) remains, as inherent to
    the mode.
  - **Stroke identity**: strokes are now keyed by a unique id
    (`Stroke.id`, assigned in `Ink::end`) instead of the raw points
    pointer, which the allocator can reuse and which would silently
    collide in deterministic test runs.
  - Measured on this machine: the 37-panel render test (GDI+
    pipeline) drops from 3318 ms to roughly 1.7–2.4 s (≈ 1.5–2×);
    the capture-test harness drops from about 10 s to about 6.5 s,
    and its phase-sensitive background-update step (pre-existing
    flake) now passes reliably.
- **Per-frame alpha pass removed from capture mode**: the 32-bit alpha
  correction of the captured background now runs once per background
  refresh on the clean DIB (the `BitBlt` copy carries the corrected
  alpha), instead of on every frame.

### Fixed

- **Frame-dump BMP header** (the diagnostic hook
  `%TEMP%\tinyhands-frame.req` → `%TEMP%\tinyhands-frame.bmp`, and the
  `capture_probe` hand-flow dump): `save_bmp` wrote an 8-byte
  file-size field (`usize` instead of `u32`) and 4-byte reserved
  fields (the standard is 2 bytes each), so the header was 62 bytes
  while the pixel-data offset claimed 54 — GDI+ rejected every dump
  (status 0x03). The header is now the standard 54 bytes and dumps
  load again.

## v0.6.0

### New

- **Auto-discovery of extra hand assets in the assets folder**
  (`src/discovery.rs`): at startup the app scans the assets folder for
  `hand_<id>.png` files beyond the built-in hand styles (the `.png`
  suffix is matched case-insensitively; the id is the stem after
  `hand_`; built-in ids and the `custom-*` namespace are skipped). A
  file is valid when the image loads and `measure::measure_alpha`
  yields a hand+rod profile (a fist row and a wrist row). Each valid
  file becomes an extra pointer style:
  - id = the stem after `hand_` (e.g. `hand_neon_mouse.png` → id
    `neon_mouse`);
  - title = first letter capitalised + underscores → spaces (e.g.
    "Neon mouse" — first-letter-only, the same convention as the
    built-in titles such as "Low poly");
  - ink colour picked from the opaque pixels with the same 5×5×5
    bucket logic as the custom-hand import
    (`custom_hands::pick_ink`; falls back to the purple default).
  - Discovered hands appear in the settings style combo and the pin
    list, can be pinned to the toolbar (max 8), render with a
    thumbnail in the toolbar, and are accepted by the Prefs
    validation while the file is registered. The scan result is
    logged as `assets discovery: N valid hand(s), M invalid file(s)
    in <dir>`.
  - Invalid files produce one user-facing error line each (e.g.
    `hand_bad.png: not measurable as a hand on a stick — no fist or
    wrist profile found.`), shown on the Settings → Hands tab below
    the existing hint (max 3 lines + "… (N more)") and in the app
    log.
  - Discovery is a startup scan only (no hot reload).
- The repo ships `assets/hand_cat.png` as a discovered demo asset.

### Fixed

- **"Make your own…" file picker** (Settings → Your hands → Make your
  own…): the PNG picker now uses the windows crate's typed
  `OPENFILENAMEW` + `GetOpenFileNameW` (feature
  `Win32_UI_Controls_Dialogs` in `Cargo.toml`). The previous
  hand-rolled 23-field struct had the field order wrong from offset
  60 on (`flags` at 88 instead of 92), so comdlg32 read a garbage
  `lpstrTitle` pointer (the low word of the title string's address);
  the dialog failed to open and earlier builds crashed. Import
  validation is unchanged: single connected object, upright aspect
  ratio 1.05–2.8 ("taller than it is wide"), one narrow finger in the
  top 8% band, wrist/cuff in the bottom band, object ≥50% of image
  height, no second object — violations show a specific message on
  the Hands tab (e.g. "The hand should stand upright, taller than it
  is wide.").

## v0.5.1

- **Dropdown scroll fix** (settings combos): the repaired 8-row list
  could not be scrolled (no scroll bar) and anchored the top index
  around the current selection on open — choosing a lower row
  replaced the visible list and showed "only from there on" the
  remaining items (all 7 combos affected, most severe in the
  38-item pointer-style combo). Three-part fix: (a) **adaptive list
  height** — `repair_open_combo_list()` sets the height to
  `min(count, screen space)` rows (the 38-item list becomes 35 rows;
  short combos exactly as tall as their items); (b) **top
  positioning on open** — `position_open_list_top()` sets `top=0`
  while the selection fits in the visible window, otherwise puts the
  selection on the last row (every opening shows the full list);
  (c) **wheel scrolling** — the `WH_MOUSE_LL` hook
  (`hook.rs::mouse_hook_proc`) catches wheel events over the
  published list rect (`HookShared::list_rect`) and posts
  `WM_APP_LIST_WHEEL` (0x0403) to the main window;
  `Settings::apply_list_wheel()` accumulates ±120 per notch and sets
  `LB_SETTOPINDEX` steps, clamped to `count−visible` (both mouse
  notching and trackpad flicks work). Session wheel quirk (probe
  `src/bin/wheelprobe.rs`): the hook reports the delta in the high
  word of `MSLLHOOKSTRUCT.mouseData` (`wparam` carries the message
  itself, 0x020A, not `MAKEWHEELRESULT`); negative deltas are
  sign-only (−120 arrives as i16 −32768) — the hook normalises every
  negative delta to a standard −120 notch. The hooks are now
  installed at startup in Normal mode (previously at first pointer
  activation), idling while inactive — no behaviour change before
  the first activation (`App::activate()` keeps its
  `hook_installed` guard; the `OnceLock` in `hook::install` makes a
  second installation harmless).

## v0.5.0

- **Settings dialog rework**: tab labels finally readable (crate
  7-field `TCITEMW` with `cchTextMax = len`; the classic 5-field
  `TCITEMW` stored no text with `cch = 0` and crashed with
  `cch > 0`), compact window 460×430 → 460×310 (group boxes
  330 → 216 tall, "Show ink button in the toolbar" on full width
  instead of clipped), render-mode combo finally populated
  (previously an empty dropdown: `CB_SETCURSEL` without
  `CB_ADDSTRING`; now the two items "Overlay window" / "Live
  capture"), shortcuts re-recordable via the visible Hotkeys tab.
  Plus two session-specific fixes: ghost rendering (the window
  class now carries `hbrBackground = GetSysColorBrush(COLOR_BTNFACE)`
  so the freed area of a hidden tab control is repainted) and the
  dropdown popup geometry (the 2-px-tall `ComboLBox` popup of this
  host session is repaired by a polling geometry fix,
  `poll_open_lists()` / `force_open_combo_list_geometry()`).

## v0.4.0

- **System-cursor hiding while the pointer is active** (balanced
  `ShowCursor` counter per pure transition
  `cursor_counter_transition`; marker file
  `%LOCALAPPDATA%\TinyHandsWin\state\cursor-hidden.flag` +
  `self_heal_cursor` on the next normal start after a force-kill;
  E2E 12 → 13 steps: cursor hide + Esc re-show).
- **Taskbar passthrough fix**: the taskbar rect for the
  `WH_MOUSE_LL` passthrough region was searched with swapped
  `FindWindowW` arguments (`Shell_TrayWnd` as *window title* instead
  of *class* — the taskbar title is empty), so the taskbar was never
  a passthrough region and the hook swallowed **every** taskbar
  click (tray icon included) while the pointer was active. Now a
  class lookup (`app.rs::taskbar_rect`) + regression test.
- **Tray callback message on icon change**: `Tray::update` sent
  `NIM_MODIFY` with `NIF_MESSAGE` but a default `uCallbackMessage`
  (0 = `WM_NULL`), so the shell took the message over verbatim and,
  after the first icon change (first pointer on/off), all tray
  clicks went to a message nobody handles ("menu dead after first
  hand use"). Now `WM_TRAY_CALLBACK` is re-declared on every modify.
  Both fixes live-verified: right- and left-click on the tray icon
  work now in **both** states, the pointer on **or** off.

## v0.3.0

- **Tray-only program**: no console window on launch
  (`#![windows_subsystem = "windows"]`; the file logger in
  `src/log.rs` covers all diagnostics).
- **Tray right-click menu fix** in the foreign-foreground state
  ("menu broken after first hand use"): a real anchor window as menu
  owner + `AttachThreadInput`/`SetForegroundWindow` assertion with
  restore afterwards (probe `src/bin/traymenu_probe.rs`).
- **Double-click on the tray icon opens the settings window**
  (left-click toggle only after the double-click window elapsed, via
  `GetDoubleClickTime`).
- **Activation/deactivation bound to the shortcuts** (Ctrl+Alt+H
  toggle, Ctrl+Alt+X clear) — E2E 10 → 12 steps (draw-key steps +
  hotkey toggle; Test mode registers the hotkeys itself).
- **Draw-key gating**: drawing now requires the configured draw key
  (default Shift; settings: Shift/Ctrl/Win/none) — without a held
  key a press stays default behaviour (tiny tap or passthrough,
  never ink); "none" disables drawing entirely.

## v0.2.0

- **Getting-started wizard** (`wizard.rs`): first-start 3-page
  "what is this / how it works / where to go" window (560×460,
  classic top-level window, only `Button`/`Static`) that opens
  automatically while `Prefs::flags.welcome_shown` is false
  (reference UserDefaults flag `welcomeShown`); re-openable via the
  tray menu ("Help / Getting started", `TrayAction::Help`) and the
  Settings → General button ("Getting started…",
  `SettingsChange::OpenHelp`).
- **Render-mode combo** in the settings General tab (ids "overlay" /
  "capture"; reports `SettingsChange::RenderMode`, which the app
  applies live in-place via `App::set_render_mode`).
- **Tray menu item "Help / Getting started"** (opens the wizard).

## v0.1.0

- First version: the complete feature set of the reference app —
  overlay (per-pixel-alpha layered window over the virtual screen),
  arm/laser pose math + GDI+ rendering incl. the arm shadow
  (3-pass silhouette), tiny taps, hold-drag ink (midpoint smoothing,
  freeze, fade, clear), interact-key passthrough (default Alt) incl.
  "While holding, keep the hand" (`interactKeepsHand`),
  reassignable shortcuts (recorder in the settings, atomic
  both-or-none re-registration with rollback + error display,
  defaults Ctrl+Alt+H / Ctrl+Alt+X), toolbar with auto-hide + ink
  tray + first-run hint + optional ink button (`showInkButton`),
  style pinning (toolbar row, max 8, "In your toolbar" listbox +
  Reset to defaults), tray icon + menu (right-click via
  normalised `NIN_SELECT`/`WM_RBUTTONUP`/`WM_CONTEXTMENU` events,
  `TPM_RETURNCMD`), settings window with 7 native tabs
  (`SysTabControl32`), JSON preferences, 6 original tap sounds,
  file logging, single-instance (named mutex), launch at login
  (HKCU Run-key), all 37 pointer styles + 36 original assets,
  custom hands (import pipeline from `HandMaker.swift`: validation
  battery, 1024×1536 canvas with capsule rod and 5-stop gradient,
  ink picking from 5×5×5 RGB buckets, `hands.json` index, "Make your
  own…" dialog, remove with fallback to *Lavender*), and the
  alternative capture-mode render path (D3D11/D2D flip swap chain
  with live background against self-capture, `--capture-test`
  5/5). Test gate at the time: unit tests (`cargo test`),
  `--render-test` (37 style panels), `--e2e-test` (10/10 at the
  time; grew to 13/13 with v0.3/v0.4) — later versions added unit
  tests and E2E steps on top of this gate.
