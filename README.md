# TinyHandsWin

**Version 0.10.1** — the version comes from `version` in
[`Cargo.toml`](Cargo.toml) (single source of truth) and is surfaced
by the app via `CARGO_PKG_VERSION`: the About box in the settings,
the tray tooltip and the start log line.

A small hand on a stick that points at things on your **Windows**
screen — the native Windows port of the macOS app
**[TinyHand](https://github.com/nilbuild/tinyhand)** by
[Kamran Ahmed](https://github.com/nilbuild) ("A tiny hand on a stick
that points at things on your Mac screen").

TinyHandsWin implements the features of the original app with the
same hand-pointing world (all 36 hand styles + laser dot), the same
drawing behaviour and the same hotkeys, as a native Windows app
(Rust + Win32/GDI+).

> **Reference app:** the original TinyHand for macOS (Kamran Ahmed,
> [`nilbuild/tinyhand`](https://github.com/nilbuild/tinyhand), MIT).
> All hand PNGs, tap sounds and tray icons come straight from the
> original app (MIT, Copyright Kamran Ahmed — see [LICENSE](LICENSE)).
> A local reference copy may be kept in `tinyhands-mac-reference/`
> (gitignored; it is not part of this repository).
> The analysis of the original app is in [`docs/`](docs/), the
> macOS→Windows mapping incl. documented deviations in
> [`docs/PORTING.md`](docs/PORTING.md).

## Features

| Feature | Behaviour (as in the original app) |
|---|---|
| **Tiny-Tap** | Click → the hand "taps" (press animation + tap sound); the click never reaches the app underneath |
| **Drawing** | Hold **Shift** (the draw key, selectable in settings: Shift/Ctrl/Win/off) and drag → ink stroke (smooth, rounded ends, freeze + fade) — without a held draw key, normal clicks keep their default behaviour (tiny tap or passthrough); Ctrl+Alt+X or Clear wipes everything |
| **Real click** | Default: Alt (the interact key) + click → the click passes through, the hand stays visible, the system cursor is visible (v0.9.1: the hand is no longer dropped for real clicks); with "Interact taps" mode (v0.9) this is inverted: a bare click passes through and holding the interact key taps; in taps mode an optional "tap + passthrough" (v0.9.3) makes the passing click additionally trigger the hand tap (animation + sound) |
| **Pointer on/off** | ⌃⌥H, tray icon (left click) or the tray menu (both work, the pointer on **or** off — v0.4: two tray-click fixes, see [docs/PORTING.md](docs/PORTING.md) §5) |
| **System cursor** | While the pointer is active the system cursor is **hidden** (the hand is the pointer); the cursor reappears over taskbar/toolbar, while the interact key is held, and on deactivation (v0.4). Self-heal: if the app was force-killed while the cursor was hidden, the next start automatically restores the `ShowCursor` balance |
| **Esc** | Clear the ink **and** turn the pointer off |
| **Toolbar** | Bottom-centre: the chosen (pinned) hands + laser, ink colour, tap sound on/off, Exit; fades out, stays within reach visible; can be turned off entirely in Settings → Toolbar ("Enable toolbar", default on, v0.9.3) |
| **37 pointer styles** | 36 hand styles from the original app + laser dot (default: *Lavender*) |
| **Discovered hands** (v0.6.0) | Extra `hand_<id>.png` files in the assets folder are auto-discovered at startup and become additional pointer styles (settings style combo, pin list, toolbar with thumbnail); the repo ships `assets/hand_cat.png` as a discovered demo asset; invalid files report one error line each on Settings → Hands and in the log |
| **Custom hands** | "Make your own…": import a PNG with a transparent background — the app validates (single object, upright, finger on top, wrist at the bottom, no shadow), places the hand on the 1024×1536 canvas with the rod, and picks the ink colour from the image; Remove with fallback to *Lavender* |
| **Style pinning** | Toolbar row (max 8): click an entry in the "In your toolbar" listbox to pin/unpin, "Reset to defaults" |
| **Shortcuts** | Re-record the toggle and clear shortcuts in the settings (modifier + key; both or none — taken shortcuts are rejected with an error display) |
| **Ink colours** | "Match the pointer" (style colour, e.g. `#8754F2`) or fixed: Red/Orange/Yellow/Green/Blue/Purple/White/Black; optional ink button in the toolbar ("Show ink button") |
| **Fade** | Strokes disappear after 3 s (0 = permanent, 6 s, 10 s selectable) |
| **Tap sounds** | 6 sounds from the original app: thock, click, pop, wood, boop, squeak |
| **Interact key** | Alt/Win/Ctrl (or off); "While holding, keep the hand" keeps the hand as the pointer in every state — the system cursor stays hidden while the pointer is on (v0.10.2) |
| **Interact taps mode** (v0.9.0) | Optional invert (Settings → Hotkeys → "Invert: click passes through, hold key to tap"): a bare click passes through as a real click and holding the interact key makes the hand tap instead — the default behaviour is unchanged when it is off; v0.9.3: an additional "Also tap (with sound) when the click passes through" option, and ink drawing works in this mode as in the default mode |
| **Arm shadow** | Silhouette shadow under arm/hand ("Show shadow") |
| **Capture mode** | Alternative renderer (Settings → Render mode, default GDI+): D3D11 + Direct2D with a flip swap chain; the fullscreen overlay shows a live-updated desktop capture as background and draws hand, laser and ink on top (CPU composition, single `DrawBitmap` per frame) — details in [docs/PORTING.md](docs/PORTING.md) §3 |
| **Launch at login** | "Start TinyHands when I log in" — HKCU Run key, reconciled at app start |
| **Getting-started wizard** | First start: a 3-page "what is this / how it works / where to go" window opens automatically (checked exactly once); afterwards anytime via the tray menu ("Help / Getting started") or Settings → General ("Getting started…") |
| **Settings** | Window with 7 tabs (Pointer, Ink, Sound, Hotkeys, Toolbar, Hands, General): style/size (style combo + "In your toolbar" list show a hand-only thumbnail per row — no rod, v0.10.0), shadow, ink button, ink colour, fade, sound choice, interact key, shortcuts, pinning, custom hands, login, **render mode (overlay/capture)**, "Getting started…", About, Reset |
| **Tray icon** | Left click = toggle (after the double-click window), double click = settings, right click = menu (Toggle, Clear, Tap Sound, Settings, Help / Getting started, Quit) |

## Installation & Build

Requirements: Rust toolchain (MSVC), Windows 10/11.

```powershell
cargo build --release
# EXE: target\release\tinyhands-win.exe
```

The `assets/` directory (hands, sounds, icons) lives next to the EXE
or in the project root; the app finds it via the EXE path
(`exeDir\assets`), falling back to an upward search along the EXE
path (up to 8 levels — dev trees) and then `<cwd>\assets`.

### Distribution

Ready-made zips live in the repo root (latest:
`TinyHandsWin-0.10.1-win64.zip`) with `TinyHandsWin.exe`,
`assets/` (37 hand PNGs: the 36 built-ins + the discovered demo asset
`hand_cat.png`, menubar icons, 6 tap sounds), `LICENSE` and `README.md`.
Content: unzip and start `TinyHandsWin.exe` — `assets/` sits directly
next to the EXE and the app finds it via the EXE path without further
setup. The v0.10.1 distribution zip is produced at release time.

## Usage

| Action | Effect |
|---|---|
| Click (anywhere) | Tiny-Tap — the hand taps, nothing underneath gets clicked |
| **Shift** + hold + drag | Draw (draw key selectable in settings; without the key = default behaviour only) |
| **Alt** + click | Real click (modifier passthrough; system cursor appears, the hand stays visible) |
| **⌃⌥H** → **Ctrl+Alt+H** | Pointer on/off |
| **⌃⌥X** → **Ctrl+Alt+X** | Clear the drawing |
| **Esc** | Clear everything + pointer off |
| Tray icon left click | Pointer on/off (after the double-click window) |
| Tray icon double click | Settings window |
| Tray icon right click | Menu (Toggle, Clear, Tap Sound, Settings, Help / Getting started, Quit) |

On the first activation a 10-second hint appears at the bottom
("Click to tap / Drag to draw / Hold Alt to click for real / Esc to
exit"), as in the original app.

## Storage locations

| Purpose | Path |
|---|---|
| Settings (JSON) | `%APPDATA%\TinyHandsWin\settings.json` |
| Custom hands | `%APPDATA%\TinyHandsWin\Hands\` (`hands.json` + one `custom-<id>.png` per hand; override: `TH_HANDS_DIR`) |
| Log | `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log` |
| Assets | `assets\` next to the EXE (in dev trees the EXE finds the repo's `assets\` folder by searching upward from its own directory — the built EXE can be started from any working directory) |

## Differences from the original app (excerpt)

Windows mechanics differ; the most important documented deviations
(full list in [docs/PORTING.md](docs/PORTING.md)):

- **Drag events** cannot be rewritten to `mouseMoved` under
  `WH_MOUSE_LL` (macOS: `CGEventTap` can). Apps under the overlay
  see moves with the button pressed while drawing; the clicks
  themselves are still fully swallowed.
- **Alt flag strip does not apply**: the real click passes through
  with the Alt modifier (macOS removes it from the event flags).
- **Single-instance** via a named mutex (not present on macOS,
  added here).
- **Esc** runs through a keyboard hook, because `RegisterHotKey`
  does not allow modifier-free shortcuts (only active + no open
  menu).
- **Overlay** covers the virtual screen (macOS: the screen under the
  mouse).
- **Auto-update** is deliberately not included (Sparkle is
  macOS-`.app`-specific; the setting is stored — see
  [PROJECT_PLAN.md](PROJECT_PLAN.md), section "Scope").

## Tests

```powershell
cargo check                                   # must be clean
cargo test                                    # 62 unit tests
target\release\tinyhands-win.exe --render-test out.png   # 37 style panels
target\release\tinyhands-win.exe --e2e-test              # E2E (SendInput + catcher), 16/16
target\release\tinyhands-win.exe --capture-test          # capture mode (5 expectations), 5/5
```

## Developer tools

Rust binaries in `src/bin/` — **not** part of the shipped app; they
probe this display session's Win32 quirks and drive the live app for
diagnosis:

| Tool | Purpose |
|---|---|
| `addhandprobe` | Drives the "Make your own…" flow in the live app with real `SendInput` keyboard/mouse events (`addhandprobe.exe <png>` fires the add-hand button, focuses the dialog's filename edit, types the path, presses Enter; `addhandprobe.exe dump` lists the app's top-level windows). Documented quirk: the modern common file dialog ignores synthetic `WM_COMMAND` IDOK/EN_CHANGE — only hardware-level input through the system input queue works |
| `dialogprobe` | Standalone `GetOpenFileNameW` probe (typed `OPENFILENAMEW`, fresh console thread, no owner window) |
| `dragprobe` | Hand-tracking check during click-drag on the natural render path (no forced render): hand-pixel centroid in the E2E background window before and after a click-drag — overlay mode, capture mode, and a real click-drag with the interact key held (v0.9.1 contract: the hand stays visible and follows the drag) |
| `handprobe` | Reproduces the custom-hand import pipeline in-process (`add` / `load` / `pixels` / `measure`) |
| `settingsprobe` | One-shot capability probe for the settings window (43 children, tab labels, combo ground truth) |
| `settingsprobe2` | Standalone tab-control / trackbar experiment (tab-label `cch` variants, `TBM_GETPOS`) |
| `settingsprobe3` | Tab-text strategy matrix (modes A–E, one process each for crash isolation) |
| `settingsprobe4` | Final visual proof for the tab-text fix (two tab controls in the known-good screen region) |
| `settingsverify` | Settings-dialog rework verifier (`open` / `tab` / `esc` / `rec` subcommands) |
| `tabdump` | Live tab-state dump for the running app's settings window |
| `tabmode_probe` | One-shot capability probe for the `SysTabControl32` tab control (which `TCM_*` values are honored, `TCN_SELCHANGE` delivery) |
| `trayrc` | Simulates a left/right click at the tray icon and reports the context-menu window (#32768) (`trayrc <x> <y> r --last-item` = tray right click + last menu item click; `trayrc k <vk>` sends a key) |
| `traymenu_probe` | Empirical probe for the tray context menu (real production path, `--overlay` / `--other-fg` flags) |
| `trayhotkey` | Live end-to-end shortcut-configuration probe (tray double-click → Hotkeys tab → recorder → chord) |
| `capmode_probe` | One-shot capability probe for the capture mode (D3D11 device matrix, swap-chain matrix, D2D device context, `Present` frames, Desktop Duplication self-capture check) |
| `capture_probe` | Matrix test for `UpdateLayeredWindow(ULW_ALPHA)` failures (`0x8007001F`) by window size/source; `--capture <path>` BitBlts the primary screen to a BMP |
| `combodump` | Live combo-box / listbox ground-truth dump for the running settings window (incl. `scrolltest`, `wheeltest`, `clickrow`, `snap`) |
| `comboprobe` | Standalone combo-box bisection probe (fresh top-level window, env flags mirroring app-process context elements) |
| `hotkeyprobe` / `hotkeyprobe2` | Hotkey ownership + delivery probes (multi-chord pipeline, isolating Shift-modifier behaviour) |
| `hotkeyreg_probe` | Tries `RegisterHotKey` for the app's default chords (Ctrl+Alt+H / Ctrl+Alt+X) on a hidden `WS_POPUP` window like `App::new` and reports the Win32 error code (1409 = chord already held by another app/thread) |
| `hotkeytest` | Sends the app's default toggle chord (Ctrl+Alt+H) via `SendInput` to verify the live app's pump loop |
| `keychord` | Synthesizes the Ctrl+Alt+H (or Ctrl+Alt+X) chord via `SendInput` — live verification for Normal-mode global hotkeys |
| `chordy` | Sends the re-registered toggle chord to prove the new hotkey works end to end |
| `clickat` | Sends one mouse click at env-given screen coordinates (`X`, `Y`, `B`) |
| `movetest` | Mouse coordinate probe (virtual desktop, cursor move via `SendInput`, position read-back) |
| `pointwin` | `WindowFromPoint` probe: which window is on top at a screen point |
| `wheelprobe` | Ground-truth probe: how this host's `WH_MOUSE_LL` encodes `WM_MOUSEWHEEL` |
| `wmapp_test` | Empirical test of the host's `PostMessageW` WM_APP-range rejection |
| `winsnap` | Window screen-capture helper (BitBlt of the first top-level window of a given class into a BMP) |

## License

MIT — license text in [LICENSE](LICENSE). The original app
**TinyHand** (MIT, Copyright (c) 2026 Kamran Ahmed) is the reference;
all pointer assets and sounds come from it unmodified. New
documentation with clear references: this README, `docs/` and
`PROJECT_PLAN.md`.
