# Project plan — TinyHandsWin (native Windows port of TinyHand/macOS)

Status: 2026-11-26 · v0.6.0 — `cargo check` clean, 59 unit tests,
`--render-test` (37 style panels), `--e2e-test` (13/13) and
`--capture-test` (5/5) all green; complete feature set of the
reference (see section 3) plus the alternative capture mode with
D3D11/Direct2D (see section 3, row 19, and section 7). v0.2 added the
Getting-Started-Wizard (first start + tray/settings re-open, row 20),
the render-mode combo in the settings General tab and the tray menu
item "Help / Getting started" (M8). v0.3 (M9) made the app a pure
tray program (no console window), repaired the tray right-click menu
in the foreign-foreground state ("after first hand use"), opened
settings via tray double-click, bound activation/deactivation to the
shortcuts (Ctrl+Alt+H/Ctrl+Alt+X, E2E step 11) and made drawing
draw-key-gated (default Shift, selectable in settings; without the
key = default behaviour only — tiny tap or click passthrough). v0.4
(M10) hides the system cursor while the pointer is active (balanced
`ShowCursor` counter, marker file + self-heal after a force-kill,
E2E steps 12/13) and repaired the tray clicks for good: the taskbar
as a passthrough region (swapped `FindWindowW` arguments in
`taskbar_rect`) and the `uCallbackMessage` re-declaration on
`NIM_MODIFY` icon change — right- and left-click on the tray icon now
work in **both** states, the pointer on **or** off (live tests, see
`docs/PORTING.md` §5). v0.5 (M11) reworked the settings dialog
(readable tab labels, compact layout, populated render-mode combo,
re-recordable shortcuts); v0.5.1 fixed the settings-combo dropdown
scrolling. v0.6.0 adds auto-discovery of extra hand assets in the
assets folder (`src/discovery.rs`, startup scan; the repo ships
`assets/hand_cat.png` as a discovered demo asset) and fixes the
"Make your own…" PNG picker (typed `OPENFILENAMEW` +
`GetOpenFileNameW`, see `docs/PORTING.md` §5/§6).

## 1. Goal

Implement the features of the reference app **TinyHand** (macOS,
Swift, MIT — original: *Kamran Ahmed,
[`nilbuild/tinyhand`](https://github.com/nilbuild/tinyhand)*; a local
reference copy may be kept in the gitignored `tinyhands-mac-reference/`)
as a **native Windows app**: a small hand on a
stick that points at the screen; clicks become "tiny taps" (nothing
underneath gets clicked), hold+drag draws ink strokes, and
option-click (Alt-click on Windows) lets a real click through.

The license (MIT) is carried over; the documentation references the
original app explicitly (see `README.md`).

## 2. Analysis results (reference)

Full analyses: `docs/analysis-mac-reference.md` (Overlay, InputTap,
Ink, ArmView, CursorHider, AppDelegate) and
`docs/MAC-REFERENZ-ANALYSE.md` (Toolbar, 37 pointer styles,
HandMaker, tests, constants). Key points:

| Area | Reference behaviour |
|---|---|
| Overlay | borderless, transparent, topmost (level ≈ screenSaver+2), never focusable, `ignoresMouseEvents` (except dock logic); 120 Hz busy / 20 Hz idle after 0.5 s |
| Click | CGEventTap (9 mouse types) swallows L/R/O down+up → tiny tap (press animation + sound); drag → `mouseMoved` rewrite |
| Drawing | drag ≥ 4 pt → stroke starting at the down position; points ≥ 1.5 pt apart; midpoint-quadratic smoothing; width `max(3, screenH·0.0055)`; freeze + fade (`max(0,5, fadeSeconds)` s delay, 0.6 s ease-in; `fadeSeconds ≤ 0` = permanent) |
| Option-click | real click, modifier stripped from the flags, system cursor visible, hand hidden, `guardCursorUntil +2 s` |
| Arm | one PNG (hand+rod) → hand/rod `contentsRect`; grip below the screen bottom (−0.12·H), lean 0.30·W, clamp [0.15; 1.05]·W, follow 0.08/tick; rotation so the fingertip points at the cursor; press −6 % hand, decay ×0.82/tick |
| Laser | red dot at the cursor, `r = max(4, H·0.0038·size/0.13)·(1+0.2·press)`, core `#FFDBD1@0.95`, glow `r·(2.2+press)` |
| Toolbar | bottom-centre, 14 px above the visible bottom edge; style buttons (pinned, default 6 + laser), ink button, sound button, exit; auto-hide `revealed = !drawing && (near ±80/90/10 px \|\| now < revealUntil)`; fades 150/350 ms; pass-through region |
| Hotkeys | ⌃⌥H toggle, ⌃⌥X clear, Esc (no modifier) = clear+off |
| Styles | 36 hand PNGs + laser; default `lavender`; default pinning [lavender, glove, coral, plush, robot, laser], max 8 |
| Settings | 6 sections, ~15 settings; UserDefaults |
| Other | status-bar icon (left=toggle, right=menu), 6 tap sounds, first-run hint (10 s), logging, auto-update (Sparkle), custom hands |

## 3. Scope

### V1 — complete first version (this repo)

| # | Feature | Implementation |
|---|---|---|
| 1 | Overlay (transparent, topmost, click-through) | layered window (`WS_EX_LAYERED\|TOPMOST\|TOOLWINDOW\|NOACTIVATE\|TRANSPARENT`), per-pixel alpha via `UpdateLayeredWindow`, virtual-screen sized |
| 2 | Hand follows the cursor, points at it via the rod | GDI+ rendering, 1:1 pose formulas of the reference (grip/rod/hand split from the asset measurement) |
| 3 | Tiny-tap: click swallowed, press animation + sound | `WH_MOUSE_LL` hook (down/up swallowed), dedicated hook thread |
| 4 | Drawing (draw key + drag) | ink strokes with midpoint smoothing, freeze+fade, clear; v0.3: only with the draw key held (default Shift, settings: Shift/Ctrl/Win/none) — without the key a press stays a tiny tap |
| 5 | Option-click = real click | hook passes through while the interact key (default Alt) is held; hand hidden, cursor visible (flag strip **not** possible on Windows — documented deviation) |
| 6 | Hotkeys (reassignable) | `RegisterHotKey` (default Ctrl+Alt+H / Ctrl+Alt+X), re-recordable in the settings via a recorder — atomic both-or-none re-registration with rollback + error display; bare Esc via `WH_KEYBOARD_LL` (only active + no open menu) |
| 7 | Toolbar (bottom) | second layered window, drawn buttons (pinned styles + laser, ink, sound, exit), auto-hide formula 1:1; clicks caught by the hook and routed over the main thread (OS hit-testing for layered panels is unreliable in some environments — `docs/PORTING.md`) |
| 8 | Ink tray + first-run hint | small layered windows, 9 swatches (match + 8 colours), hint 10 s |
| 9 | Tray icon | `Shell_NotifyIcon`; left-click=toggle (after the double-click window), **double-click=settings (v0.3)**, right=menu (Toggle, Clear, Tap Sound, Settings, **Help / Getting started** (v0.2), Quit); v0.3: menu fix in the foreign-foreground state (real anchor window as menu owner + `AttachThreadInput`/`SetForegroundWindow` assertion, restore afterwards; probe `bin/traymenu_probe.rs`) |
| 10 | Settings window | **7 native tabs** (`SysTabControl32`: Pointer, Ink, Sound, Hotkeys, Toolbar, Hands, General; window 460×310): style, size, shadow, ink button, ink colour, fade, sound choice + on/off, interact key (+ "While holding, keep the hand"), shortcut recorders, style pinning listbox, custom-hands listbox + "Make your own…"/Remove (PNG dialog), launch-at-login, **render-mode combo** (overlay/capture, v0.2) + **"Getting started…"** button (v0.2); About (license + reference to the original app); Reset — tab switching via `TCM_GETCURSEL` polling in the app tick (`TCN_SELCHANGE` is not delivered in this session, probe `bin/tabmode_probe.rs`) |
| 11 | Preferences | JSON `%APPDATA%\TinyHandsWin\settings.json` (atomic), schema mirrors the macOS table (incl. `interactKeepsHand`, `showInkButton`, `pinnedStyles`, `shortcut.*`, `launchAtLogin`) |
| 16 | Custom hands (HandMaker pipeline) | `custom_hands.rs`: 1:1 port of `HandMaker.swift`/`CustomHands.swift` — validation battery (transparent, ≥64×64, one component >97 %, aspect 1.05–2.8, finger on top, wrist below, <8 % soft pixels), 1024×1536 canvas (hand on top, capsule rod with the reference 5-stop gradient), ink picking (5×5×5 RGB buckets, gray/brightness fallbacks), `hands.json` + `custom-<id>.png` in `%APPDATA%\TinyHandsWin\Hands\` (override `TH_HANDS_DIR`); add → pinned + current, remove → unpin + fallback *Lavender* |
| 17 | Launch at login | `login.rs`: `HKCU\...\CurrentVersion\Run` → `TinyHandsWin` = quoted EXE (raw advapi32 registry externs); app-start reconciliation, settings toggle with revert on write failure |
| 18 | Arm shadow | 3-pass silhouette in `render.rs::draw_arm_shadow` (GDI+ colour matrix on the asset, offset/scale/opacity from `showShadow`/press) — 1:1 equivalent of the reference CALayer shadow |
| 19 | Capture mode (alternative renderer, "modern Windows techniques") | `capture.rs`: D3D11 + Direct2D + `FLIP_SEQUENTIAL` swap chain (probe finding: only opaque flip presentation is available in the target session, see `docs/PORTING.md` §3); live background via a refresh cycle (window briefly hidden, DWM-composition wait via probe pixel, `BitBlt` into a clean DIB, `BG_REFRESH_SECS` = 0.2 s) against the self-capture of the opaque fullscreen window; all layers (ink GDI+, arm shadow, arm, laser) composed on the CPU into the work DIB, one `DrawBitmap` per frame; Z-order finding (swap-chain windows don't move within the topmost band in the VNC session) → `reassert_bg_below_overlay` lowers the plain background window; `force_render` renders synchronously in capture mode (probe wait-loop until DWM has composited); own test module `capture_test.rs` (`--capture-test`, 5 expectations) |
| 20 | Getting-started wizard (v0.2) | `wizard.rs`: classic 560×460 top-level window (only `Button`/`Static`, no GDI+), 3 pages (What is TinyHands / How it works / Where to go), shared Back/Next/Done buttons (Back disabled on page 1), page static lists swapped via `SW_SHOWNOACTIVATE`/`SW_HIDE`, "Page X of 3" counter; first start: `run()` opens it automatically while `Prefs::flags.welcome_shown` is false (reference flag `welcomeShown`), WM_CLOSE/Done → static closed flag → `pump_messages()` sets the flag exactly once + `prefs.save()`; afterwards re-openable via the tray menu ("Help / Getting started") or settings → General ("Getting started…"); tick: `reassert_topmost` |
| 21 | Auto-discovery of extra hand assets (v0.6.0) | `discovery.rs`: at startup the assets folder is scanned for `hand_<id>.png` files beyond the built-in styles (`.png` matched case-insensitively, id = stem after `hand_`, built-in ids and the `custom-*` namespace skipped); valid = image loads + `measure::measure_alpha` yields a hand+rod profile (fist + wrist); id = stem, title = capitalised stem (underscores → spaces), ink colour from the opaque pixels via the custom-hand 5×5×5 bucket logic (`custom_hands::pick_ink`); registered hands appear in the settings style combo and pin list, pin to the toolbar (max 8) with a thumbnail, and are accepted by `Prefs::validate` while the file is registered; the scan is logged as `assets discovery: N valid hand(s), M invalid file(s)`; invalid files report one user-facing error line each (Settings → Hands tab, max 3 lines + "… (N more)", and the app log). Startup scan only — no hot reload |
| 12 | Sounds | 6 tap WAVs from the original app, `PlaySoundW` |
| 13 | Logging | `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log`, format like the reference |
| 14 | Single-instance | named mutex (not present on macOS — added here) |
| 15 | Assets | 36 hand PNGs + 6 WAVs + tray icons unmodified from the original app (MIT, license kept); v0.6.0: `assets/hand_cat.png` ships as a discovered demo asset |

### V2 — deliberately out of V1 (documented)

- Auto-update (WinSparkle or a JSON feed of the GitHub releases; the
  reference uses Sparkle — macOS-`.app`-specific; the `autoUpdate`
  setting is stored)
- Rasterisation freeze of finished strokes (performance; V1
  re-renders vectors per frame)
- Multi-monitor: per-monitor overlay instead of the virtual screen
  (V1 covers all monitors)
- Welcome window (the macOS permission flow is completely skipped on
  Windows; since v0.2 there is a native getting-started wizard
  instead — scope row 20, no 1:1 port of the permission flow)
- Hot reload of discovered hands — v0.6.0 scans the assets folder at
  startup only; a running app does not pick up new or changed
  `hand_<id>.png` files until the next start

## 4. Architecture

**Tech stack:** Rust (native, MSVC toolchain available),
`windows` crate 0.61.3 (Win32 FFI: User32, Gdi32, GDI+, Shell, MM),
`serde`/`serde_json`.

```
┌─────────────────────────── Main thread (message loop) ───────────────────────────┐
│  MainWindow (hidden)    Overlay (layered)   Toolbar (layered)   Settings (hidden) │
│  Self-paced pump (8 ms busy / 50 ms idle): GetCursorPos → pose → GDI+            │
│  frame → UpdateLayeredWindow; tray menu, settings events, PostMessages from the  │
│  hook threads; RegisterHotKey: Ctrl+Alt+H / Ctrl+Alt+X (on the MainWindow)       │
└──────────────────────────────────────────────────────────────────────────────────┘
┌─────────────────────────── Hook thread (message loop) ───────────────────────────┐
│  WH_MOUSE_LL:  swallow down/up (except pass-through/interact) → PostMessage      │
│  WH_KEYBOARD_LL: Esc (active, no menu) → WM_APP_ESC_EXIT → exit()                │
└──────────────────────────────────────────────────────────────────────────────────┘
```

**Modules** (`src/`):

| Module | Responsibility | Reference counterpart |
|---|---|---|
| `main.rs` | Entry, single-instance mutex, CLI (`--e2e-test`, `--render-test`, `--capture-test`) | `main.swift` |
| `app.rs` | State machine (OFF/ON/Press/Drawing/Interact), tick loop, orchestration; v0.4: taskbar passthrough rect via class lookup (`taskbar_rect`), balanced `ShowCursor` cursor hiding (`cursor_counter_transition`) + marker file + `self_heal_cursor`; v0.6.0: asset discovery at `App::new` (before `Prefs::load`) | `OverlayController.swift` |
| `overlay.rs` | Layered window, DIB frame, `UpdateLayeredWindow` | `OverlayWindow`/`CursorHider` |
| `capture.rs` | Capture mode: D3D11/D2D flip-swap-chain overlay, live background via hide-capture cycle, CPU composition (ink/arm/laser), synchronous test rendering | — (Windows-specific; the macOS reference uses Metal/CA) |
| `armview.rs` | Pose math (grip/lean/clamp/follow, press/decay, laser) — pure, testable | `ArmView.swift` |
| `render.rs` | GDI+ drawing of one frame (ink, arm, laser) into the DIB | `ArmView.layer` |
| `measure.rs` | PNG alpha-profile measurement (hand/rod split) | `HandAsset.measure` in `PointerStyle.swift` |
| `ink.rs` | Stroke structure, smoothing, freeze/fade | `Ink.swift` |
| `styles.rs` | 37 styles (name, ink, asset), pinning, ink-choice resolution, custom-style recognition | `PointerStyle.swift` |
| `discovery.rs` | Auto-discovery of extra hand assets in the assets folder (v0.6.0) | — (no reference counterpart) |
| `custom_hands.rs` | Custom hands: validation, canvas composition, ink picking, `hands.json` index, remove | `HandMaker.swift` / `CustomHands.swift` |
| `login.rs` | Launch at login (HKCU Run key, raw advapi32 externs) | `SMAppService` login (reference) |
| `hook.rs` | Mouse/keyboard low-level hooks, pass-through regions | `InputTap.swift` |
| `hotkeys.rs` | `RegisterHotKey` toggle/clear | `HotKeyCenter.swift` |
| `toolbar.rs` | Toolbar window, buttons, auto-hide, hit test, ink tray, hint | `Toolbar.swift` |
| `tray.rs` | Tray icon + context menu (v0.3: double-click → settings via `GetDoubleClickTime` window, left-click toggle only after it elapses; menu fix: real anchor window as menu owner + `AttachThreadInput`/`SetForegroundWindow` assertion in the foreign-foreground state, restore afterwards; v0.4: `uCallbackMessage` re-declared on every `NIM_MODIFY` so the icon change doesn't reset the shell callback to `WM_NULL`) | `AppDelegate.statusItem` |
| `settings.rs` | Settings window (7 native tabs `SysTabControl32`; tab switching via `TCM_GETCURSEL` polling because `TCN_SELCHANGE` is not delivered in this session — probe `bin/tabmode_probe.rs`) + render-mode combo + getting-started button (v0.2) + draw-key combo in the Ink tab (v0.3) + About/Reset; v0.6.0: the "Make your own…" PNG picker via typed `OPENFILENAMEW` + `GetOpenFileNameW` | `SettingsView/Window.swift` |
| `wizard.rs` | Getting-started wizard (v0.2): 3-page explainer window, first start automatically via `Prefs::flags.welcome_shown`, afterwards via tray menu / settings button | (Windows-native; the macOS permission flow is skipped) |
| `prefs.rs` | JSON settings (load/save/defaults/reset) | `Preferences.swift` |
| `sound.rs` | Tap sounds | `TapSound.swift` |
| `log.rs` | File log | `Log.swift` |
| `gdiplus.rs` | GDI+ init, PNG loading, framebuffer, draw primitives, icon creation | `HandAsset.load` |
| `render_test.rs` | `--render-test` (37 panels, PNG) | `RenderTest.swift` |
| `capture_test.rs` | `--capture-test` (5 steps for the capture mode: architecture, live background, hand on top, live update, click-through) | — (new for the capture mode) |
| `e2e.rs` | `--e2e-test` (13 steps incl. draw-key gating + hotkey toggle, SendInput + catcher) | `E2ETest.swift` |
| `types.rs` | `Pt`/`Rect`, cursor/key queries | — |
| `paths.rs` | EXE-relative asset/settings/log paths | — |

**State machine (1:1 from the reference):**

```
OFF ──toggle──▶ ON-IDLE
                  │ Button-Down (swallowed)
                  ▼
                PRESS ──Draw-Key + Drag ≥ 4 pt──▶ DRAWING
                  │  Mouse-Up            │ Mouse-Up
                  ▼                      ▼
               ON-IDLE ◀────────────────┘
    Button-Down + Interact-Key (Alt) → INTERACT (click passes, cursor
    visible, hand hidden)
    Esc / Tray / Menu → exit() = ink.clear() + OFF
    Button-Down + Draw-Key (default Shift) + Drag → DRAWING
    (v0.3: without the draw key = default behaviour; "none" = no drawing)
```

## 5. Milestones

| M | Content | Status |
|---|---|---|
| M0 | Analysis of the reference repo (parallel workers) | ✅ `docs/` |
| M1 | Project scaffold: license, docs, Cargo scaffold, module contracts, assets | ✅ |
| M2 | Parallel implementation (5 workers: Input, Render-Core, Overlay, UI-Chrome, Support+Tests) | ✅ |
| M3 | Integration + build (`cargo build --release`) | ✅ |
| M4 | Tests: unit tests, `--render-test`, `--e2e-test` | ✅ |
| M5 | Acceptance: feature checklist against the reference, documentation finished | ✅ |
| M6 | Alternative capture mode (D3D11/D2D flip swap chain, live background against self-capture) + `--capture-test` (5/5) | ✅ |
| M7 | Settings UI rework: 7 native tabs (`SysTabControl32`, window 460×430) with tab-poll switching + probe `bin/tabmode_probe.rs` | ✅ |
| M8 | v0.2: Getting-Started-Wizard (`wizard.rs`, first start + tray-menu/settings re-open) + settings General tab: render-mode combo + "Getting started…" + tray "Help / Getting started"; version 0.2.0, new dist zip | ✅ |
| M9 | v0.3: tray-only start without console window (`windows_subsystem`), tray right-click menu fix (anchor window + foreground assertion, probe `bin/traymenu_probe.rs`), tray double-click → settings, draw-key gating (default Shift, selectable in settings; without the key = default behaviour), E2E 10→12 steps (draw-key steps + hotkey toggle); version 0.3.0, new dist zip | ✅ |
| M10 | v0.4: system-cursor hiding (balanced `ShowCursor` counter via `cursor_counter_transition`, marker file + `self_heal_cursor` after a force-kill, E2E 12→13 steps: cursor hide + Esc re-show), taskbar passthrough fix (swapped `FindWindowW` arguments in `taskbar_rect` + regression test), `uCallbackMessage` re-declaration on `NIM_MODIFY` icon change — tray right/left click proven live in **both** states; version 0.4.0, new dist zip | ✅ |
| M11 | v0.5: settings dialog completely reworked — tab labels finally readable (crate `TCITEMW` 7 fields with `cchTextMax = len`; classic 5-field `TCITEMW`: `cch = 0` → no text, `cch > 0` → AV, matrix probe `bin/settingsprobe3.rs` + visual proof `bin/settingsprobe4.rs`), compact window 460×430 → 460×310 (group boxes 330 → 216 tall, "Show ink button in the toolbar" on full width), render-mode combo populated (previously an empty dropdown: 2 items "Overlay window" / "Live capture"), shortcuts re-recordable via the visible Hotkeys tab; probe `bin/settingsprobe.rs` (43 children, all combos/selections) + before/after screenshots; version 0.5.0, new dist zip | ✅ |
| M12 | v0.5.1: settings-combo dropdown scroll fix (adaptive list height, top positioning on open, wheel scrolling via the LL hook with `LB_SETTOPINDEX` — the session's `ComboLBox` has no `WS_VSCROLL` and ignores `WM_MOUSEWHEEL`; wheel-delta quirk normalised, probes `bin/combodump.rs`/`bin/wheelprobe.rs`), hooks installed at startup in Normal mode (previously at first activation) | ✅ |
| M13 | v0.6.0: auto-discovery of extra hand assets in the assets folder (`src/discovery.rs`; startup scan, registry used by `styles`/`prefs`/`toolbar`/`app`; per-file error lines on Settings → Hands and in the log; `assets/hand_cat.png` shipped as the discovered demo asset) + "Make your own…" picker fix (typed `OPENFILENAMEW` + `GetOpenFileNameW`, feature `Win32_UI_Controls_Dialogs`); 2 new unit tests (discovery title + registry); version 0.6.0 | ✅ |

## 6. Test strategy

1. **Unit tests** (Rust `#[test]`, no GUI, 59 tests): `armview.rs`
   (8, pose math at fictitious coordinates), `custom_hands.rs` (3,
   synthetic import → validation/canvas/ink + remove, opaque
   rejected, unknown ids), `discovery.rs` (2, title shaping +
   process-wide registry lifecycle), `gdiplus.rs` (1, smoke draw
   into the framebuffer), `hotkeys.rs` (5), `ink.rs` (9, smoothing,
   dedup, fade timing), `login.rs` (2, Run-key round-trip + exe
   quoting), `log.rs` (1), `measure.rs` (4, alpha profile on
   synthetic matrices), `prefs.rs` (5, load/save/defaults/reset,
   atomic write), `sound.rs` (2), `styles.rs` (6, 37 styles, ink
   resolution, pinning), `tray.rs` (9, event normalisation,
   foreground assertion (v0.3), double-click window logic (v0.3)),
   `app.rs` (2, v0.4: taskbar class-lookup regression +
   `ShowCursor` counter transition).
2. **Render test** (`--render-test <out.png>`): offscreen 37 panels
   (420×560), pressed pose + ink ellipse + target marker — 1:1 with
   the reference, visual comparison of the arm geometry across all
   styles.
3. **E2E test** (`--e2e-test`, 13 steps): the app activated,
   `SendInput` synthesis, a catcher window counts the clicks that
   got through — expectations like the reference: a drag **with the
   draw key held** creates 1 stroke, a drag **without** the draw key
   0 strokes (v0.3), plain clicks 0 strokes, a toolbar laser click
   sets style `laser` with 0 leaks, **Ctrl+Alt+H toggles the pointer
   off and on again** (v0.3, the test mode registers the hotkeys
   itself), Esc deactivates and re-shows the cursor (v0.4: step 12
   "Cursor hidden" — `ShowCursor` hide count ≠ 0, step 13 "Esc" —
   balanced re-show). Exit code 0/1 for CI.
4. **Capture test** (`--capture-test`): the app in capture mode
   (flip swap chain) against the same background window as the E2E
   (red/green flip every 500 ms). 5 steps: window without
   `WS_EX_LAYERED` (plain swap-chain window); a background pixel not
   covered by the hand shows the live window colour (the desktop
   under the overlay is rendered); the hand zone contains >300
   hand pixels over the captured background; between two captures
   ~0.65 s apart the background colour flips and the tick counter
   advances (the captured desktop is live, not frozen); plain click
   0 leaks, interact-key click exactly 1 down. `render_mode` is
   saved and restored around the run. Exit code 0/1 for CI.

## 7. Risks and documented deviations

| Risk / deviation | Handling |
|---|---|
| Drag→`mouseMoved` rewrite not possible (`WH_MOUSE_LL` cannot rewrite events) | Documented: apps below see moves with the button pressed instead of plain moves; the clicks themselves are fully swallowed |
| Alt flag strip not possible | The real click passes through with the Alt modifier (documented) |
| `ShowCursor` is a global reference counter (macOS: display-based) | balanced hide count (pure transition `cursor_counter_transition` — one hide/show pair suffices, no periodic re-assert); v0.4: marker file + `self_heal_cursor` on normal start (a force-kill would otherwise leave the cursor hidden system-wide; other apps' hides stay untouched) |
| Bare Esc not registrable via `RegisterHotKey` | `WH_KEYBOARD_LL`, only while the pointer is active + no open menu |
| Arm shadow (macOS CALayer shadow) | 1:1 equivalent rendered as a 3-pass silhouette (`render.rs::draw_arm_shadow`, GDI+ colour matrix on the asset) |
| Stroke rasterisation freeze | V1: vector re-render per frame (documented) |
| Multi-monitor | V1: one overlay over the virtual screen (macOS: one screen under the mouse) |
| Hook callback must stay < 300 ms | Only O(1) work in the callback; UI work via PostMessage to the main thread |
| OS hit-testing for layered panels unreliable (in the target VM an environment-topmost window won the hit test) | toolbar clicks (L-down in the panel frame) are caught by the hook and routed deterministically over the main thread (`Toolbar::hit_screen`); the panel WndProc stays as a fallback |
| Assets are large (36 × ~2 MB PNG) | carried over unmodified (license); decode on style change, cache |
| Flip swap chain presents only opaque in the target session (probe `capmode_probe`: flip+unspecified OK, flip+straight/premultiplied `DXGI_ERROR_INVALID_CALL`, legacy sequential `DXGI_ERROR_DEVICE_REMOVED`) | capture window stays opaque; live background via the refresh cycle: window briefly hidden, probe-pixel wait-loop until DWM has composited the hidden state, `BitBlt` into a clean DIB, window re-shown (`BG_REFRESH_SECS` = 0.2 s) — price: one short invisibility per refresh (~1 vsync, here ~72 ms) |
| Self-capture: an opaque fullscreen window cannot see the desktop below it via `BitBlt` — the background would freeze on the first frame | hide-wait-capture cycle in `capture.rs::refresh_background`; timeout (300 ms) → fallback to a one-frame trail behind the hand. Desktop Duplication and `Windows.Graphics.Capture` rejected (they mirror the DWM output *including* the own overlay; Desktop Duplication additionally unusable in this session) |
| `SetWindowPos` on the swap-chain window doesn't move it within the topmost band of the VNC session (stable Z-order probe) | `e2e::reassert_bg_below_overlay` raises the overlay and lowers the plain background window below it (plain windows always move); `App::force_render` renders synchronously in capture mode (probe wait-loop until DWM has composited the presented frame) |
| `SysTabControl32` in the VNC session: `TCN_SELCHANGE` is never delivered (neither by click nor `TCM_SETCURSEL`), the crate `TCM_*` values (0x1300 base) are honored, the documented 0x0400 values do nothing, `TCM_HITTEST` crashes (probe `bin/tabmode_probe.rs`) | tab switching via `TCM_GETCURSEL` polling in `Settings::poll_changes` (app tick) with per-tab control lists and `SW_SHOWNOACTIVATE`/`SW_HIDE`; `TCM_HITTEST` is not used |

## 8. License and documentation

- **License:** MIT (carried over, original copyright kept) →
  `LICENSE`
- **Documentation:** `README.md` (new documentation with clear
  references to the original app), `docs/` (analysis reports),
  `docs/PORTING.md` (macOS→Windows mapping incl. deviations),
  `CHANGELOG.md` (version history)
- **Attribution:** original app *TinyHand* by Kamran Ahmed
  (`nilbuild/tinyhand`); assets reused unmodified.
