# Projektplan — TinyHandsWin (native Windows-Port von TinyHand/macOS)

Stand: 2026-11-16 · Status: V1 (erste vollständige Version) **abgeschlossen** —
Build, 57 Unit-Tests, `--render-test`, `--e2e-test` (13/13) und
`--capture-test` (5/5) grün; vollständiges Feature-Set der Referenz
(s. Abschnitt 3) plus alternativer Capture-Modus mit D3D11/Direct2D
(s. Abschnitt 3, Zeile 19, und 7.). v0.2 ergänzt den
Getting-Started-Wizard (Erster Start + Tray-/Settings-Re-Open, Zeile 20),
das Render-Mode-Combo im Settings-General-Tab und das Tray-Menü-Item
„Help / Getting started" (M8). v0.3 (M9) macht die App zu einem reinen
Tray-Programm (kein Konsolenfenster), repariert das Tray-Rechtsklickmenü
im Fremd-Foreground-Zustand („nach der ersten Hand-Nutzung"), öffnet
Settings per Tray-Doppelklick, bindet Aktivierung/Deaktivierung fest an
die Shortcuts (Ctrl+Alt+H/Ctrl+Alt+X, E2E-Schritt 11) und macht das
Zeichnen Draw-Key-gated (Default Shift, Settings wählbar; ohne Key =
nur Default-Verhalten — Tiny-Tap bzw. Klick-Durchgang). v0.4 (M10)
versteckt den System-Cursor, während der Pointer aktiv ist (balancierter
`ShowCursor`-Counter, Marker-Datei + Self-Heal nach Force-Kill,
E2E-Schritte 12/13), und repariert die Tray-Klicks endgültig: Taskbar
als Passthrough-Region (vertauschte `FindWindowW`-Argumente in
`taskbar_rect`) und `uCallbackMessage`-Neu-Deklaration beim
`NIM_MODIFY`-Icon-Wechsel — Rechts- wie Linksklick am Tray-Icon
funktionieren jetzt, der Pointer sei an **oder** aus (Live-Tests,
s. `docs/PORTING.md` §5).

## 1. Ziel

Die Funktionen der Referenz-App **TinyHand** (macOS, Swift, MIT —
`tinyhands-mac-reference/`, Original: *Kamran Ahmed, `nilbuild/tinyhand`*)
als **native Windows-App** umsetzen: Eine kleine Hand an einem Stiel,
die auf dem Bildschirm zeigt; Klicks werden zu „Tiny-Taps" (nichts
Unterdas wird geklickt), Halten+Ziehen zeichnet Tinten-Striche,
⌥-Klick (auf Windows: Alt-Klick) lässt einen echten Klick durch.

Die Lizenz (MIT) wird übernommen; die Dokumentation referenziert die
Original-App explizit (siehe `README.md`).

## 2. Analyse-Ergebnisse (Referenz)

Vollständige Analysen: `docs/analysis-mac-reference.md` (Overlay,
InputTap, Ink, ArmView, CursorHider, AppDelegate) und
`docs/MAC-REFERENZ-ANALYSE.md` (Toolbar, 37 Pointer-Styles, HandMaker,
Tests, Konstanten). Kernpunkte:

| Bereich | Referenz-Verhalten |
|---|---|
| Overlay | borderless, transparent, topmost (Level ≈ screenSaver+2), nie fokusfähig, `ignoresMouseEvents` (außer Dock-Logik); 120 Hz busy / 20 Hz idle nach 0,5 s |
| Klick | CGEventTap (9 Mouse-Types) schluckt L/R/O Down+Up → Tiny-Tap (Press-Animation + Sound); Drag → `mouseMoved`-Umschreibung |
| Zeichnen | Drag ≥ 4 pt → Strich ab Down-Position; Punkte ≥ 1,5 pt; Midpoint-Quadratik-Glättung; Breite `max(3, screenH·0.0055)`; Freeze + Fade (`max(0,5, fadeSeconds)` s Delay, 0,6 s ease-in; `fadeSeconds ≤ 0` = permanent) |
| Alt-Klick | realer Klick, Modifier aus Flags gestrippt, System-Cursor sichtbar, Hand hidden, `guardCursorUntil +2 s` |
| Arm | ein PNG (Hand+Stange) → Hand-/Rod-`contentsRect`; Grip unterhalb der Screen-Unterkante (−0,12·H), Lean 0,30·W, Clamp [0,15; 1,05]·W, Follow 0,08/Tick; Rotation so, dass die Fingerspitze den Cursor zeigt; Press −6 % Hand, Decay ×0,82/Tick |
| Laser | roter Punkt am Cursor, `r = max(4, H·0,0038·size/0,13)·(1+0,2·press)`, Core `#FFDBD1@0,95`, Glow `r·(2,2+press)` |
| Toolbar | bottom-zentriert, 14 px über sichtbarer Unterkante; Style-Buttons (gepinnt, Default 6 + Laser), Ink-Button, Sound-Button, Exit; Auto-Hide `revealed = !drawing && (near ±80/90/10 px || now < revealUntil)`; Fades 150/350 ms; Pass-Through-Region |
| Hotkeys | ⌃⌥H Toggle, ⌃⌥X Clear, Esc (ohne Modifier) = Clear+Off |
| Styles | 36 Hand-PNGs + Laser; Default `lavender`; Default-Pinnung [lavender, glove, coral, plush, robot, laser], max 8 |
| Settings | 6 Sektionen, ~15 Einstellungen; UserDefaults |
| Sonst | Tray-Icon (Links=Toggle, Rechts=Menü), 6 Tap-Sounds, First-Run-Hint (10 s), Logging, Auto-Update (Sparkle), Custom Hands |

## 3. Scope

### V1 — vollständige erste Version (dieses Repo)

| # | Feature | Umsetzung |
|---|---|---|
| 1 | Overlay (transparent, topmost, click-through) | Layered Window (`WS_EX_LAYERED\|TOPMOST\|TOOLWINDOW\|NOACTIVATE\|TRANSPARENT`), Per-Pixel-Alpha via `UpdateLayeredWindow`, virtual-screen-groß |
| 2 | Hand folgt dem Cursor, zeigt per Stange auf ihn | GDI+-Rendering, 1:1 Pose-Formeln der Referenz (Grip/Rod/Hand-Split aus Asset-Messung) |
| 3 | Tiny-Tap: Klick wird geschluckt, Press-Animation + Sound | `WH_MOUSE_LL`-Hook (Down/Up schlucken), Dedizierter Hook-Thread |
| 4 | Zeichnen (Draw-Key + Drag) | Ink-Striche mit Midpoint-Glättung, Freeze+Fade, Clear; v0.3: nur mit gedrückter Draw-Key (Default Shift, Settings: Shift/Ctrl/Win/none) — ohne Key bleibt ein Press ein Tiny-Tap |
| 5 | Alt-Klick = realer Klick | Hook lässt bei gedrücktem Interact-Key (Default Alt) durch; Hand hidden, Cursor sichtbar (Flag-Strip **nicht** möglich auf Windows — dokumentierte Abweichung) |
| 6 | Hotkeys (neu zuweisbar) | `RegisterHotKey` (Default Ctrl+Alt+H / Ctrl+Alt+X), in den Settings per Recorder neu aufzeichnen — atomare Re-Registration both-or-none mit Rollback + Fehleranzeige; Esc ohne Modifier via `WH_KEYBOARD_LL` (nur aktiv + kein offenes Menü) |
| 7 | Toolbar (bottom) | Zweites Layered Window, gezeichnete Buttons (gepinnte Styles + Laser, Ink, Sound, Exit), Auto-Hide-Formel 1:1; Klicks fängt der Hook und routet sie über den Main-Thread (OS-Hit-Test für Layered Panels ist in manchen Umgebungen unzuverlässig — `docs/PORTING.md`) |
| 8 | Ink-Tray + First-Run-Hint | Kleine Layered Windows, 9 Swatches (Match + 8 Farben), Hint 10 s |
| 9 | Tray-Icon | `Shell_NotifyIcon`; Linksklick=Toggle (nach Doppelklick-Fenster), **Doppelklick=Settings (v0.3)**, Rechts=Menü (Toggle, Clear, Tap Sound, Settings, **Help / Getting started** (v0.2), Quit); v0.3: Menü-Fix im Fremd-Foreground-Zustand (echtes Anker-Fenster als Menü-Owner + `AttachThreadInput`/`SetForegroundWindow`-Assertion, Rücksetzung danach; Probe `bin/traymenu_probe.rs`) |
| 10 | Settings-Fenster | **7 native Tabs** (`SysTabControl32`: Pointer, Ink, Sound, Hotkeys, Toolbar, Hands, General; Fenster 460×430): Style, Größe, Schatten, Ink-Button, Ink-Farbe, Fade, Sound-Wahl + An/aus, Interact-Key (+ „While holding, keep the hand"), Shortcut-Recorder, Stil-Pinnung-Listbox, Custom-Hands-Listbox + „Make your own…"/Remove (PNG-Dialog), Launch-at-Login, **Render-Mode-Combo** (overlay/capture, v0.2) + **„Getting started…"**-Button (v0.2); About (Lizenz + Referenz auf Original-App); Reset — Tab-Umschaltung per `TCM_GETCURSEL`-Poll im App-Tick (`TCN_SELCHANGE` wird in dieser Session nicht zugestellt, Probe `bin/tabmode_probe.rs`) |
| 11 | Preferences | JSON `%APPDATA%\TinyHandsWin\settings.json` (atomar), Schema entspricht der macOS-Tabelle (inkl. `interactKeepsHand`, `showInkButton`, `pinnedStyles`, `shortcut.*`, `launchAtLogin`) |
| 16 | Custom Hands (HandMaker-Pipeline) | `custom_hands.rs`: 1:1-Port von `HandMaker.swift`/`CustomHands.swift` — Validierungsbatterie (transparent, ≥64×64, Ein-Komponente >97 %, Aspekt 1.05–2.8, Finger oben, Handgelenk unten, <8 % Soft-Pixel), 1024×1536-Canvas (Hand oben, Capsule-Rod mit 5-Stop-Gradient), Ink-Auswahl (5×5×5-RGB-Buckets, Grau-/Helligkeits-Fallbacks), `hands.json` + `custom-<id>.png` in `%APPDATA%\TinyHandsWin\Hands\` (Overide `TH_HANDS_DIR`); Add → pinned + current, Remove → unpin + Fallback *Lavender* |
| 17 | Launch-at-Login | `login.rs`: `HKCU\...\CurrentVersion\Run` → `TinyHandsWin` = zitierte EXE (raw advapi32-Registry-Externs); App-Start-Reconciliation, Settings-Toggle mit Revert bei Schreibfehler |
| 18 | Arm-Schatten | 3-Pass-Silhouette in `render.rs::draw_arm_shadow` (GDI+-Color-Matrix auf dem Asset, Offset/Skala/Opazität aus `showShadow`/Press) — 1:1-Äquivalent zum CALayer-Shadow der Referenz |
| 19 | Capture-Modus (alternativer Renderer, „moderne Windows-Techniken") | `capture.rs`: D3D11 + Direct2D + `FLIP_SEQUENTIAL`-Swapchain (Probe-Befund: nur opakes Flip-Präsentieren verfügbar, s. `docs/PORTING.md` §3); Live-Hintergrund per Takt-Erneuerung (Fenster kurz ausblenden, DWM-Compose-Wartezeit per Probe-Pixel, `BitBlt` in Clean-DIB, `BG_REFRESH_SECS` = 0.2 s) gegen die Selbst-Erfassung des opaken Vollbild-Fensters; alle Layer (Ink GDI+, Arm-Schatten, Arm, Laser) auf der CPU in das Work-DIB komponiert, ein `DrawBitmap` pro Frame; Z-Order-Befund (Swapchain-Fenster bewegt `SetWindowPos` im Topmost-Band in der VNC-Session nicht) → `reassert_bg_below_overlay` senkt das plain Background-Fenster; `force_render` rendert im Capture-Modus synchron (Probe-Warteschleife bis DWM ge-composet); eigenes Test-Modul `capture_test.rs` (`--capture-test`, 5 Erwartungen) |
| 20 | Getting-Started-Wizard (v0.2) | `wizard.rs`: klassisches 560×460-Top-Level-Fenster (nur `Button`/`Static`, ohne GDI+), 3 Seiten (Was ist TinyHands / So funktioniert's / Wo geht's hin), gemeinsame Back/Next/Done-Buttons (Back auf Seite 1 deaktiviert), Seiten-Static-Listen per `SW_SHOWNOACTIVATE`/`SW_HIDE`, „Page X of 3"-Zähler; Erster Start: `run()` öffnet automatisch, solange `Prefs::flags.welcome_shown` false ist (Referenz-Flag `welcomeShown`), WM_CLOSE/Done → statisches Closed-Flag → `pump_messages()` setzt das Flag genau einmal + `prefs.save()`; danach per Tray-Menü „Help / Getting started" (`TrayAction::Help`) oder Settings → General „Getting started…" (`SettingsChange::OpenHelp`) wiedereröffnbar; Tick: `reassert_topmost` |
| 12 | Sounds | 6 Tap-WAVs der Original-App, `PlaySoundW` |
| 13 | Logging | `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log`, Format wie Referenz |
| 14 | Single-Instance | Benannter Mutex (auf macOS nicht vorhanden — hier ergänzt) |
| 15 | Assets | 36 Hand-PNGs + 6 WAVs + Tray-Icons unverändert aus der Original-App (MIT, Lizenz beibehalten) |

### V2 — bewusst außerhalb von V1 (dokumentiert)

- Auto-Update (WinSparkle oder JSON-Feed der GitHub-Releases; die
  Referenz nutzt Sparkle — macOS-`.app`-spezifisch; die
  `autoUpdate`-Einstellung wird gespeichert)
- Rasterisierungs-Freeze beendeter Striche (Performance, V1: Vektor-Re-Render)
- Multi-Monitor: pro-Monitor-Overlay statt Virtual-Screen (V1 deckt alle Monitore ab)
- Welcome-Fenster (auf Windows entfällt der macOS-Permission-Flow
  komplett; es gibt seit v0.2 den nativen Getting-Started-Wizard -
  Scope-Zeile 20, kein 1:1-Port des Permission-Flows)

## 4. Architektur

**Tech-Stack:** Rust (nativ, MSVC-Toolchain vorhanden), `windows`-Crate
0.61 (Win32-FFI: User32, Gdi32, GDI+, Shell, MM), `serde`/`serde_json`.

```
┌─────────────────────────── Main-Thread (Message-Loop) ───────────────────────────┐
│  MainWindow (hidden)    Overlay (layered)   Toolbar (layered)   Settings (hidden) │
│  Selbstgepacerter Pump (8 ms busy / 50 ms idle): GetCursorPos → Pose → GDI+      │
│  Frame → UpdateLayeredWindow; Tray-Menü, Settings-Events, PostMessages des       │
│  Hook-Threads; RegisterHotKey: Ctrl+Alt+H / Ctrl+Alt+X (am MainWindow)           │
└──────────────────────────────────────────────────────────────────────────────────┘
┌─────────────────────────── Hook-Thread (Message-Loop) ───────────────────────────┐
│  WH_MOUSE_LL:  Down/Up schlucken (außer Pass-Through/Interact) → PostMessage     │
│  WH_KEYBOARD_LL: Esc (aktiv, kein Menü) → WM_APP_ESC_EXIT → exit()               │
└──────────────────────────────────────────────────────────────────────────────────┘
```

**Module** (`src/`):

| Modul | Verantwortung | Referenz-Vorlage |
|---|---|---|
| `main.rs` | Entry, Single-Instance-Mutex, CLI (`--e2e-test`, `--render-test`, `--capture-test`) | `main.swift` |
| `app.rs` | Zustandsmaschine (OFF/ON/Press/Drawing/Interact), Tick-Loop, Orchestrierung; v0.4: Taskbar-Passthrough-Rect per Klassen-Lookup (`taskbar_rect`), balancierte `ShowCursor`-Cursor-Verbergung (`cursor_counter_transition`) + Marker-Datei + `self_heal_cursor` | `OverlayController.swift` |
| `overlay.rs` | Layered-Window, DIB-Frame, `UpdateLayeredWindow` | `OverlayWindow`/`CursorHider` |
| `capture.rs` | Capture-Modus: D3D11/D2D-Flip-Swapchain-Overlay, Live-Hintergrund per Hide-Capture-Takt, CPU-Komposition (Ink/Arm/Laser), synchroner Test-Render | — (Windows-spezifisch, macOS-Referenz nutzt Metal/CA) |
| `armview.rs` | Pose-Math (Grip/Lean/Clamp/Follow, Press/Decay, Laser) — rein, testbar | `ArmView.swift` |
| `render.rs` | GDI+-Zeichnung eines Frames (Ink, Arm, Laser) auf der DIB | `ArmView.layer` |
| `measure.rs` | PNG-Alpha-Profilmessung (Hand/Rod-Split) | `HandAsset.measure` in `PointerStyle.swift` |
| `ink.rs` | Strich-Struktur, Glättung, Freeze/Fade | `Ink.swift` |
| `styles.rs` | 37 Styles (Name, Ink, Asset), Pinnung, Ink-Choice-Resolution, Custom-Style-Anerkennung | `PointerStyle.swift` |
| `custom_hands.rs` | Custom-Hands: Validierung, Canvas-Komposition, Ink-Auswahl, `hands.json`-Index, Remove | `HandMaker.swift` / `CustomHands.swift` |
| `login.rs` | Launch-at-Login (HKCU-Run-Key, raw advapi32-Externs) | `SMAppService`-Login (Referenz) |
| `hook.rs` | Maus-/Tastatur-Low-Level-Hooks, Pass-Through-Regionen | `InputTap.swift` |
| `hotkeys.rs` | `RegisterHotKey` Toggle/Clear | `HotKeyCenter.swift` |
| `toolbar.rs` | Toolbar-Fenster, Buttons, Auto-Hide, Hit-Test, Ink-Tray, Hint | `Toolbar.swift` |
| `tray.rs` | Tray-Icon + Kontextmenü (v0.3: Doppelklick → Settings per `GetDoubleClickTime`-Fenster, Linksklick-Toggle erst nach Ablauf des Fensters; Menü-Fix: echtes Anker-Fenster als Menü-Owner + `AttachThreadInput`/`SetForegroundWindow`-Assertion im Fremd-Foreground-Zustand, Rücksetzung danach; v0.4: `uCallbackMessage` bei jedem `NIM_MODIFY` neu deklariert, damit der Icon-Wechsel die Shell-Callback nicht auf `WM_NULL` umschreibt) | `AppDelegate.statusItem` |
| `settings.rs` | Settings-Fenster (7 native Tabs `SysTabControl32`; Tab-Umschaltung per `TCM_GETCURSEL`-Poll, da `TCN_SELCHANGE` in dieser Session nicht zugestellt wird — Probe `bin/tabmode_probe.rs`) + Render-Mode-Combo + Getting-started-Button (v0.2) + Draw-Key-Combo im Ink-Tab (v0.3) + About/Reset | `SettingsView/Window.swift` |
| `wizard.rs` | Getting-Started-Wizard (v0.2): 3-Seiten-Erklärungsfenster, Erster Start automatisch per `Prefs::flags.welcome_shown`, danach per Tray-Menü / Settings-Button | (Windows-native; macOS-Permission-Flow entfällt) |
| `prefs.rs` | JSON-Settings (Load/Save/Defaults/Reset) | `Preferences.swift` |
| `sound.rs` | Tap-Sounds | `TapSound.swift` |
| `log.rs` | Datei-Log | `Log.swift` |
| `gdiplus.rs` | GDI+-Init, PNG-Loading, Framebuffer, Draw-Primitives, Icon-Erzeugung | `HandAsset.load` |
| `render_test.rs` | `--render-test` (37 Panels, PNG) | `RenderTest.swift` |
| `capture_test.rs` | `--capture-test` (5 Schritte für den Capture-Modus: Architektur, Live-Hintergrund, Hand oben, Live-Update, Click-Through) | — (neu für den Capture-Modus) |
| `bin/capmode_probe.rs` | Probe-Binär für Swapchain-Fähigkeiten dieser Display-Session (Alpha-Modi, Present-Verhalten, Desktop-Duplication) | — (Session-Diagnose) |
| `bin/tabmode_probe.rs` | Probe-Binär für `SysTabControl32` in dieser Display-Session (welche `TCM_*`-Werte akzeptiert werden, `TCN_SELCHANGE`-Zustellung, Klick-Verhalten) | — (Session-Diagnose) |
| `e2e.rs` | `--e2e-test` (12 Schritte inkl. Draw-Key-Gating + Hotkey-Toggle, SendInput + Catcher) | `E2ETest.swift` |
| `capture_test.rs` | `--capture-test` (5 Schritte für den Capture-Modus: Architektur, Live-Hintergrund, Hand oben, Live-Update, Click-Through) | — (neu für den Capture-Modus) |
| `types.rs` | `Pt`/`Rect`, Cursor-/Taste-Abfragen | — |
| `paths.rs` | Exe-relative Asset-/Settings-/Log-Pfade | — |

**Zustandsmaschine (1:1 aus der Referenz):**

```
OFF ──toggle──▶ ON-IDLE
                 │ Button-Down (geschluckt)
                 ▼
               PRESS ──Draw-Key + Drag ≥ 4 pt──▶ DRAWING
                 │  Mouse-Up            │ Mouse-Up
                 ▼                      ▼
              ON-IDLE ◀────────────────┘
   Button-Down + Alt → INTERACT (Klick durch, Cursor sichtbar, Hand hidden)
   Esc / Tray / Menü → exit() = ink.clear() + OFF
    Button-Down + Draw-Key (Default Shift) + Drag → DRAWING
    (v0.3: ohne Draw-Key = Default-Verhalten; „none“ = kein Zeichnen)
```

## 5. Meilensteine

| M | Inhalt | Status |
|---|---|---|
| M0 | Analyse des Referenz-Repos (parallele Worker) | ✅ `docs/` |
| M1 | Projektgerüst: Lizenz, Doku, Cargo-Gerüst, Modul-Verträge, Assets | ✅ |
| M2 | Parallel-Implementierung (5 Worker: Input, Render-Core, Overlay, UI-Chrome, Support+Tests) | ✅ |
| M3 | Integration + Build (`cargo build --release`) | ✅ |
| M4 | Tests: Unit-Tests, `--render-test`, `--e2e-test` | ✅ |
| M5 | Abnahme: Feature-Checkliste gegen die Referenz, Dokumentation schliessen | ✅ |
| M6 | Alternativer Capture-Modus (D3D11/D2D-Flip-Swapchain, Live-Hintergrund gegen Selbst-Erfassung) + `--capture-test` (5/5) | ✅ |
| M7 | Settings-UI-Überarbeitung: 7 native Tabs (`SysTabControl32`, Fenster 460×430) mit Tab-Poll-Umschaltung + Probe `bin/tabmode_probe.rs` | ✅ |
| M8 | v0.2: Getting-Started-Wizard (`wizard.rs`, Erster-Start + Tray-Menü/Settings-Re-Open) + Settings-General-Tab: Render-Mode-Combo + „Getting started…" + Tray-„Help / Getting started"; Version 0.2.0, neues Dist-Zip | ✅ |
| M9 | v0.3: Tray-only-Start ohne Konsolenfenster (`windows_subsystem`), Tray-Rechtsklickmenü-Fix (Anker-Fenster + Foreground-Assertion, Probe `bin/traymenu_probe.rs`), Tray-Doppelklick → Settings, Draw-Key-Gating (Default Shift, Settings wählbar; ohne Key = Default-Verhalten), E2E 10→12 Schritte (Draw-Key-Steps + Hotkey-Toggle); Version 0.3.0, neues Dist-Zip | ✅ |
| M10 | v0.4: System-Cursor-Verbergung (balancierter `ShowCursor`-Counter per `cursor_counter_transition`, Marker-Datei + `self_heal_cursor` nach Force-Kill, E2E 12→13 Schritte: Cursor-Hide + Esc-Re-Show), Taskbar-Passthrough-Fix (vertauschte `FindWindowW`-Argumente in `taskbar_rect` + Regressionstest), `uCallbackMessage`-Neu-Deklaration bei `NIM_MODIFY`-Icon-Wechsel — Tray-Rechts-/Linksklick in **beiden** Zuständen live nachgewiesen; Version 0.4.0, neues Dist-Zip | ✅ |
| M11 | v0.5: Settings-Dialog komplett überarbeitet — Tab-Labels endlich lesbar (Crate-`TCITEMW` 7-Felder mit `cchTextMax = len`; klassische 5-Felder-`TCITEMW`: `cch = 0` → kein Text, `cch > 0` → AV, Matrix-Probe `bin/settingsprobe3.rs` + visueller Beweis `bin/settingsprobe4.rs`), kompaktes Fenster 460×430 → 460×310 (Group-Boxes 330 → 216 hoch, „Show ink button in the toolbar" auf voller Breite), Render-Mode-Combo befüllt (zuvor leeres Dropdown: 2 Items „Overlay window" / „Live capture"), Shortcuts über den sichtbaren Hotkeys-Tab neu aufzeichnbar; Probe `bin/settingsprobe.rs` (43 Children, alle Combos/Selectionen) + Vorher/Nachher-Screenshots; Version 0.5.0, neues Dist-Zip | ✅ |

## 6. Test-Strategie

1. **Unit-Tests** (Rust `#[test]`, ohne GUI, 57 Tests): `armview.rs`
   (8, Pose-Math an fiktiven Koordinaten), `custom_hands.rs` (3,
   synthetischer Import → Validierung/Canvas/Ink + Remove,
   opak ablehnen, unbekannte IDs), `gdiplus.rs` (1, Smoke-Draw in
   den Framebuffer), `hotkeys.rs` (5), `ink.rs`
   (9, Glättung, Dedup, Fade-Timing), `login.rs` (2, Run-Key-Roundtrip +
   Exe-Quoting), `log.rs` (1), `measure.rs` (4,
   Alpha-Profil an synthetischen Matrizen), `prefs.rs` (5,
   Load/Save/Defaults/Reset, atomares Schreiben), `sound.rs` (2),
   `styles.rs` (6, 37 Styles, Ink-Resolution, Pinnung), `tray.rs` (9,
   Event-Normalisierung, Foreground-Assertion (v0.3), Doppelklick-
   Fenster-Logik (v0.3)), `app.rs` (2, v0.4: Taskbar-Klassen-Lookup-
   Regression + `ShowCursor`-Counter-Transition).
2. **Render-Test** (`--render-test <out.png>`): offscreen 37 Panels
   (420×560), gedrückte Pose + Ink-Ellipse + Ziel-Marker — 1:1 zur
   Referenz, visueller Abgleich Arm-Geometrie über alle Styles.
3. **E2E-Test** (`--e2e-test`, 13 Schritte): App aktiviert,
   `SendInput`-Synthetisierung, Catcher-Fenster zählt durchgekommen
   Klicks — Erwartungen wie Referenz: Drag **mit gedrückter Draw-Key**
   erzeugt 1 Strich, Drag **ohne** Draw-Key 0 Striche (v0.3),
   Plain-Click 0 Striche, Toolbar-Laser-Klick setzt Style `laser`
   mit 0 Leaks, **Ctrl+Alt+H schaltet den Pointer aus und wieder an**
   (v0.3, Test-Modus registriert die Hotkeys selbst), Esc deaktiviert
   und zeigt den Cursor wieder (v0.4: Schritt 12 „Cursor hidden" —
   `ShowCursor`-Hide-Count ≠ 0, Schritt 13 „Esc" — balanciertes
   Re-Show).
   Exit-Code 0/1 für CI.
4. **Capture-Test** (`--capture-test`): die App im Capture-Modus
   (Flip-Swapchain) gegen dasselbe Background-Fenster wie der E2E
   (rot/grün-Flip alle 500 ms). 5 Schritte: Fenster ohne
   `WS_EX_LAYERED` (plaines Swapchain-Fenster); ein nicht von der Hand
   bedeckter Bg-Pixel zeigt die Live-Fensterfarbe des
   Background-Fensters; die Hand-Zone enthält >300 Hand-Pixel über dem
   erfaschten Hintergrund; zwischen zwei Captures ~0.65 s auseinander
   flippt die Hintergrundfarbe und der Bg-Tick-Zähler rückt vor (der
   erfaschte Desktop ist live, nicht eingefroren); Plain-Click 0 Leaks,
   Interact-Key-Click genau 1 Down. `render_mode` wird vorher
   gesichert und wiederhergestellt. Exit-Code 0/1 für CI.

## 7. Risiken und dokumentierte Abweichungen

| Risiko / Abweichung | Behandlung |
|---|---|
| Drag→`mouseMoved`-Umschreibung nicht möglich (`WH_MOUSE_LL` kann nicht umschreiben) | Dokumentiert: Apps darunter sehen Moves mit gedrückter Taste statt reiner Moves; Klicks selbst werden vollständig geschluckt |
| Alt-Flag-Strip nicht möglich | Realer Klick geht mit Alt-Modifier durch (dokumentiert) |
| `ShowCursor` ist globaler Referenzzähler (macOS: display-basiert) | balancierter hide-Count (reine Transition `cursor_counter_transition` — ein Hide/Show-Paar genügt, kein periodisches Reassert); v0.4: Marker-Datei + `self_heal_cursor` beim Normal-Start (ein Force-Kill lässt sonst den Cursor systemweit unsichtbar; fremde Hides anderer Apps bleiben unberührt) |
| Esc ohne Modifier über `RegisterHotKey` nicht registrierbar | `WH_KEYBOARD_LL`, nur bei aktivem Pointer + ohne offenes Menü |
| Arm-Schatten (macOS CALayer-Shadow) | 1:1-Äquivalent als 3-Pass-Silhouette gerendert (`render.rs::draw_arm_shadow`, GDI+-Color-Matrix auf dem Asset) |
| Rasterisierungs-Freeze der Striche | V1: Vektor-Re-Render pro Frame (dokumentiert) |
| Multi-Monitor | V1: ein Overlay über dem Virtual Screen (macOS: 1 Screen unter der Maus) |
| Hook-Callback muss < 300 ms bleiben | Nur O(1)-Arbeit im Callback; UI-Arbeit per PostMessage auf Main-Thread |
| OS-Hit-Test für Layered Panels unzuverlässig (in der Ziel-VM gewann ein umgebungs-topmost-Fenster die Hit-Test) | Toolbar-Klicks (L-Down im Panel-Frame) fängt der Hook und routet sie deterministisch über den Main-Thread (`Toolbar::hit_screen`); Panel-WndProc bleibt als Fallback |
| Assets sind groß (36 × ~2 MB PNG) | Unverändert übernommen (Lizenz); Decoding beim Style-Wechsel, Cache |
| Flip-Swapchain präsentiert in der Ziel-Session nur opak (Probe `capmode_probe`: flip+unspecified OK, flip+straight/premultiplied `DXGI_ERROR_INVALID_CALL`, legacy sequential `DXGI_ERROR_DEVICE_REMOVED`) | Capture-Fenster bleibt opak; Live-Hintergrund per Takt-Erneuerung: Fenster kurz ausblenden, Probe-Pixel-Warteschleife bis DWM den ausgeblendeten Zustand kompositorisiert, `BitBlt` in Clean-DIB, Fenster einblenden (`BG_REFRESH_SECS` = 0.2 s) — Preis: ein kurzes Invisibles pro Erneuerung (~1 Vsync, hier ~72 ms) |
| Selbst-Erfassung: ein opakes Vollbild-Fenster kann den Desktop darunter per `BitBlt` nicht sehen — der Hintergrund würde auf dem ersten Frame einfrieren | Hide-Wait-Capture-Zyklus in `capture.rs::refresh_background`; Timeout (300 ms) → Fallback auf Ein-Frame-Trail hinter der Hand. Desktop Duplication und `Windows.Graphics.Capture` abgelehnt (spiegeln die DWM-Ausgabe *inklusive* des eigenen Overlays; Desktop-Duplication in dieser Session zudem unbrauchbar) |
| `SetWindowPos` auf dem Swapchain-Fenster bewegt es im Topmost-Band der VNC-Session nicht (stabile Z-Order-Probe) | `e2e::reassert_bg_below_overlay` hebt das Overlay an und senkt das plain Background-Fenster darunter (plain Window moves immer); `App::force_render` rendert im Capture-Modus synchron (Probe-Warteschleife, bis DWM den präsentierten Frame kompositorisiert) |
| `SysTabControl32` in der VNC-Session: `TCN_SELCHANGE` wird nie zugestellt (weder Klick noch `TCM_SETCURSEL`), die Crate-`TCM_*`-Werte (0x1300-Basis) werden akzeptiert, die dokumentierten 0x0400-Werte tun nichts, `TCM_HITTEST` stürzt ab (Probe `bin/tabmode_probe.rs`) | Tab-Umschaltung per `TCM_GETCURSEL`-Poll in `Settings::poll_changes` (App-Tick) mit per-Tab Control-Listen und `SW_SHOWNOACTIVATE`/`SW_HIDE`; `TCM_HITTEST` wird nicht verwendet |

## 8. Lizenz und Dokumentation

- **Lizenz:** MIT (übernommen, Original-Copyright beibehalten) → `LICENSE`
- **Dokumentation:** `README.md` (neue Doku mit klaren Referenzen zur
  Original-App), `docs/` (Analyseberichte), `docs/PORTING.md` (macOS→Windows-
  Mapping inkl. Abweichungen)
- **Attribution:** Original-App *TinyHand* von Kamran Ahmed
  (`nilbuild/tinyhand`); Assets unverändert wiederverwendet.
