# PORTING.md — Windows-Portierung der TinyHand-Referenz

Dieses Dokument beschreibt, wie die Funktionen der macOS-Referenz-App
(**TinyHand** für macOS, MIT-Lizenz, Quellcode unter
`tinyhands-mac-reference/` in diesem Repo) in die native Windows-App
**TinyHandsWin** (Rust + Win32, `windows`-Crate 0.61.3) übertragen
wurden. Es ist die zentrale Referenz für die Moduldokumentation
(alle `//!`-Header verweisen hierher) und für alle dokumentierten
Abweichungen von der Referenz.

- **Original-App:** TinyHand (macOS, Swift) — `tinyhands-mac-reference/`
- **Port:** TinyHandsWin (Windows, Rust) — `src/`
- **Lizenz:** MIT — die Original-Lizenz wurde in `LICENSE` übernommen;
  die Assets (36 Hand-PNGs, 6 Tap-Sounds, Tray-Silhouetten) wurden
  unverändert aus der Original-App übernommen.
- **Analyse:** vollständiger Analysebericht der Referenz in
  [`docs/analysis-mac-reference.md`](analysis-mac-reference.md) (de);
  Kurzfassung in [`docs/MAC-REFERENZ-ANALYSE.md`](MAC-REFERENZ-ANALYSE.md).
  Projektplan in [`PROJECT_PLAN.md`](../PROJECT_PLAN.md).

## 1. Modul-Mapping (Referenz → Port)

| Referenz (Swift) | Port (Rust, `src/`) | Anmerkungen |
|---|---|---|
| `main.swift` | `main.rs` | Entry, CLI (`--e2e-test`, `--render-test`), Single-Instance-Mutex (ergänzt, s. u.) |
| `OverlayController.swift` | `app.rs` | Zustandsmaschine, Tick-Loop, Orchestrierung |
| `OverlayWindow` / `CursorHider` | `overlay.rs` | Layered Window + DIB-Frame + `UpdateLayeredWindow` |
| `ArmView.swift` | `armview.rs` (Pose-Math) + `render.rs` (Zeichnung) | Aufgeteilt in reine Mathematik (testbar) und GDI+-Rendering |
| `HandAsset.load` / `measure` | `gdiplus.rs` + `measure.rs` | PNG-Decode (GDI+) + Alpha-Profil-Messung |
| `PointerStyle.swift` | `styles.rs` | 37 Styles, Pinnung, Ink-Choice-Resolution, Custom-Style-Anerkennung |
| `HandMaker.swift` / `CustomHands.swift` | `custom_hands.rs` | Custom-Hands: Validierung, 1024×1536-Canvas-Komposition (Capsule-Rod + Gradient), Ink-Auswahl, `hands.json`-Index, `%APPDATA%\TinyHandsWin\Hands\` (Overide `TH_HANDS_DIR`) |
| `Ink.swift` | `ink.rs` | Strich-Struktur, Midpoint-Glättung, Freeze/Fade |
| `SMAppService`-Login (in `Preferences`/`SettingsView`) | `login.rs` | Launch-at-Login über die HKCU-Run-Key (s. Abschnitt 5) |
| `InputTap.swift` | `hook.rs` | Low-Level-Hooks auf dediziertem Thread |
| `HotKeyCenter.swift` | `hotkeys.rs` | `RegisterHotKey` (Toggle/Clear) |
| `Toolbar.swift` | `toolbar.rs` | 3 Layered Windows (Panel, Ink-Tray, Hint), Auto-Hide |
| `AppDelegate.statusItem` | `tray.rs` | `Shell_NotifyIconW` + Kontextmenü |
| `SettingsView.swift` / `SettingsWindow.swift` | `settings.rs` | Native Controls (Combo/Trackbar/Checkbox) in 7 Tabs (`SysTabControl32`) |
| (neue) `wizard.rs` | Getting-Started-Wizard | 3-Seiten-Erklärungsfenster, Erster-Start + Tray-Menü („Help / Getting started") / Settings-Button |
| `Preferences.swift` | `prefs.rs` | JSON in `%APPDATA%\TinyHandsWin\settings.json` |
| `TapSound.swift` | `sound.rs` | `PlaySoundW` mit den 6 Original-WAVs |
| `Log.swift` | `log.rs` | `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log` |
| `RenderTest.swift` | `render_test.rs` | `--render-test` (37 Panels, PNG) |
| `E2ETest.swift` | `e2e.rs` | `--e2e-test` (12 Schritte inkl. Draw-Key-Gating + Hotkey-Toggle, `SendInput`) |

## 2. Architektur

Zwei Threads, beide mit eigener Message-Loop (1:1 zur Referenz, die
auf macOS zwei RunLoops nutzt):

- **Main-Thread:** MainWindow (hidden, empfängt Hotkeys/PostMessages),
  Overlay, Toolbar, Settings, Tray. Selbstgepacerter Pump
  (`app::pump(seconds)`, aktiv 8 ms / idle 50 ms) pumpt
  `PeekMessageW → TranslateMessage → DispatchMessageW` und führt
  jeden Tick die Orchestrierung durch: Cursor lesen → Pose berechnen
  → Ink/Arm/Laser-Entscheidungen → Toolbar-Tick → Tray-Poll →
  Rendering (nur bei Änderung) → `UpdateLayeredWindow`.
- **Hook-Thread:** besitzt `WH_MOUSE_LL` (Left/Right/X Down+Up
  schlucken, außer in Pass-Through-Regionen oder mit Interact-Key;
  Left-Klicks im revealed Toolbar-Frame fängt der Hook ab, s. u.
  „Hook-routed Toolbar-Klicks") und `WH_KEYBOARD_LL`
  (Esc → `WM_APP_ESC_EXIT`). Die Pass-Through-Rechtecke (Taskbar,
  offene Menüs, Toolbar-Frame) und der Toolbar-Capture-Region werden
  vom Main-Thread pro Tick über `HookShared` (Atomics + kurze
  Mutexe) publiziert — der Hook-Callback macht nur O(1)-Arbeit
  (der Hook-Callback muss < 300 ms bleiben, sonst bricht Windows
  den Hook ab).

Zustandsmaschine (1:1 aus der Referenz):

```
OFF ──toggle──▶ ON-IDLE
                 │ Button-Down (geschluckt)
                 ▼
               PRESS ──Drag ≥ 4 pt──▶ DRAWING
                 │  Mouse-Up          │ Mouse-Up
                 ▼                    ▼
              ON-IDLE ◀───────────────┘
   Button-Down + Interact-Key (Alt) → INTERACT (Klick durch,
   Cursor sichtbar, Hand hidden)
   Esc / Tray-Menü → exit() = ink.clear() + OFF
   Button-Down + Draw-Key (Shift, in Settings wählbar) + Drag ≥ 4 pt
   → DRAWING (v0.3: ohne gedrückte Draw-Key bleibt ein Press ein
   Tiny-Tap — Draw-Key „none“ deaktiviert das Zeichnen komplett)
```

## 3. Rendering

- **GDI+** (`gdiplus.rs` kapselt die `windows`-Crate-Bindings):
  `GdiplusStartup` einmal pro Prozess; alle Grafikobjekte über die
  Wrapper der Module (Pens, Fills, Paths, Matrizen, Text).
- **Frame-Buffer:** eine 32bpp **top-down DIB-Section**
  (`CreateDIBSection` mit negativem `biHeight`) an einem privaten
  `CreateCompatibleDC(NULL)`. `gdiplus::Framebuffer` ist der
  gemeinsame Baustein für Overlay-Frame, Render-Test-PNG und
  Toolbar-Buttons.
- **Präsentation:** `UpdateLayeredWindow` mit
  `BLENDFUNCTION{BlendOp=AC_SRC_OVER, AlphaFormat=AC_SRC_ALPHA}` +
  `ULW_ALPHA` — per-pixel Alpha, 1:1 wie die Referenz-
  `NSWindow`-Transparenz. **Dokumentierte Abweichung:**
  `ULW_OPAQUE` *assertet* ein opakes Quellbitmap (Blend-Sprung mit
  `AC_SRC_OVER`) und würde das per-pixel Alpha zerstören —
  `ULW_ALPHA` ist der korrekte Flag. **Achtung:** das Ziel-`POINT`
  (`ppt_dst`) ist in **Bildschirmkoordinaten** und positioniert das
  Fenster mit — `UpdateLayeredWindow` *verschiebt* das Layered
  Window bei jeder Präsentation zu diesem Punkt. Die echte
  Screen-Position des Panels muss daher bei jedem Present mitgegeben
  werden (eine Präsentation an `(0,0)` wandert das Panel in die
  linke obere Bildschirm-Ecke, und die Klicks kommen nie an).
  `toolbar::present_dc()` nimmt die Position deshalb als Parameter.
- **Layer-Baum** pro Frame (1:1 `ArmView`): 1. Ink (schatten-
  kopie in Schwarz α≈0.18, Offset (1, +1.5) px, danach der farbige
  Strich), 2. Arm (Rod- und Hand-Strip aus dem einen Asset, s. u.),
  3. Laser-Dot (3 Glow-Pässe + Kern).
- **Arm aus einem Asset** (1:1 `ArmView`/`PointerStyle`): das PNG
  liefert über die Alpha-Profil-Messung (`measure.rs`) normalisierte
  Zeilen `hand_top`, `wrist`, `rod_end`. Der Renderer zieht zwei
  Streifen: Rod (Zeilen `[wrist, rod_end]` → Zielrechteck
  `width_pts × rod_len`) und Hand (Zeilen `[hand_top, wrist]` →
  `width_pts × hand_pts` direkt darüber), unter der World-Transform
  `translate(grip) · rotate(rotation) · translate(rod_shift)` in
  Arm-lokalen Koordinaten (Grip im Ursprung, Spitze = −y).
- **Koordinatensystem:** Bildschirmkoordinaten, y nach unten
  (Windows-Konvention, `types.rs`). GDI+-Matrizen werden in
  **Prepend-Reihenfolge** aufgebaut (`translate → rotate →
  translate`), was der Klemmschreibweise
  `CGAffineTransformTranslate/Rotate` der Referenz entspricht.
  `armview::Pose::rotation` (Bogensekunden, positiv =
  im Uhrzeigersinn auf dem Bildschirm, y nach unten) ist exakt
  der Winkel in GDI+-Grad.
- **Kein `GdipCreateGraphicsFromBitmap`** in `windows` 0.61.3 —
  alle `GpGraphics`-Objekte entstehen mit `GdipCreateFromHDC` auf
  der DIB-DC (ein Graphics pro DC zur gleichen Zeit).
- **Graphics-Lebenszyklus:** `gdiplus::finish_graphics(g, dc)` =
  `GdipFlush` + `GdipDeleteGraphics` — bewusst **kein**
  `GdipReleaseDC`: auf dem Ziel-Host liefert
  `GdipReleaseDC`-Aufruf mit dem ursprünglichen DC Status 0x02;
  `GdipDeleteGraphics` löst die DC-Assoziation selbst auf.
- **Multi-Monitor (V1):** ein Overlay über dem kompletten
  Virtual-Screen (die Referenz nutzt auf macOS den Bildschirm unter
  der Maus; pro-Monitor-Overlays sind ein V2-Punkt).

### Capture-Modus (D3D11/Direct2D, alternative Render-Pfad)

`render_mode = "capture"` wählt `src/capture.rs` statt der GDI+-
Layered-Window. Fenstervertrag identisch (topmost, Tool-Window,
`NOACTIVATE`, `TRANSPARENT`, Virtual-Screen-groß, Klick-Through per
`HTTRANSPARENT`); die Pixel gelangen über D3D11 + Direct2D auf den
Screen. Der Modus ist über die Einstellung *Render mode* schaltbar
(Standard: `overlay`/GDI+).

- **Probe-Befund (`src/bin/capmode_probe.rs`):** Diese Display-
  Session (VNC, Microsoft Basic Render Driver) präsentiert *keine*
  Swapchain-Variante mit per-pixel-Alpha: Flip +
  `DXGI_ALPHA_MODE_UNSPECIFIED` präsentiert, ist aber **opak**; Flip
  + `STRAIGHT`/`PREMULTIPLIED` (auch auf WARP) →
  `DXGI_ERROR_INVALID_CALL` bereits bei der Erstellung; legacy
  `SEQUENTIAL` → `DXGI_ERROR_DEVICE_REMOVED` bei jedem `Present`
  (auch in einem frischen Prozess). Per-pixel-Alpha ist hier daher
  nicht verfügbar, das Fenster bleibt opak. Desktop Duplication
  (`AcquireNextFrame`) ist in dieser Session unbrauchbar — und würde
  ohnehin die DWM-Ausgabe *inklusive* des eigenen Overlays spiegeln
  (dieselbe Selbst-Erfassung). `Windows.Graphics.Capture` wurde nicht
  verfolgt: gleicher komponierter Desktop (Selbst-Erfassung mit
  inbegriffen) plus WinRT-Stack, in dieser VNC-/Basic-Render-Session
  unzuverlässig.
- **Live-Hintergrund (Gegenmassnahme zur Selbst-Erfassung):** Das
  opake Vollbild-Fenster würde bei einem simplen `BitBlt` von
  `GetDC(NULL)` pro Frame *eigene* letzte präsentierte Frame
  erfassen — der Hintergrund friert auf dem ersten Frame ein
  (empirisch beobachtet: die Bg-Fenster-Region hielt die
  Erstdesktop-Farbe, der rot/grün-Flip war nicht sichtbar).
  Gegenmassnahme: der Hintergrund wird in einem Takt
  (`BG_REFRESH_SECS` = 0.2 s) erneuert — das Fenster wird kurz
  ausgeblendet (`SW_HIDE`), der Screen-DC wird befragt (Probe-Pixel
  gegen den zuletzt präsentierten Inhalt) bis DWM den
  ausgeblendeten Zustand kompositorisiert hat (DWM kompositorisiert
  Zustandsänderungen am Vsync, hier ~72 ms), dann `BitBlt` den
  Screen in ein separates *Clean-DIB*, das Fenster wird wieder
  eingeblendet und die Topmost-Lage neu behauptet. Zwischen den
  Erneueringen animiert die Hand auf dem letzten Clean-Snapshot.
  Preis: ein kurzes Invisibles pro Erneuerung (~1 Vsync hier,
  ~16 ms auf einem 60-Hz-Panel); Timeout (300 ms) → Fallback auf
  das vorherige Verhalten (Hintergrund = letzter Frame, Ein-Frame-
  Trail hinter der Hand).
- **CPU-Komposition:** In dieser Umgebung erreicht nur der *erste*
  Draw-Befehl pro Frame das präsentierte Bild (nachgewiesen per
  Marker-Pixel und zweiten Draw-Befehl im Capture-Test). Deshalb
  werden alle Layer auf der CPU in das Work-DIB rasterisiert — Ink
  per GDI+ (`render::draw_ink`), Arm-Schatten (3-Pass-Silhouette) und
  Arm (invertierte Pixel-Mapping, bilineares Sampling der
  pro-Asset-cacheten premultiplizierten Hand-Pixel), Laser
  (konzentrische Disks) — und als *ein* `DrawBitmap` präsentiert.
  Pro-Frame-Re-Bind (`GetBuffer(0)` → `D2D1CreateDeviceContext` →
  `Present(1, 0)`) wegen des Flip-Modells (Puffer-Rollen tauschen
  nach jedem Present).
- **Z-Order-Befund:** `SetWindowPos` auf dem Flip-Swapchain-Fenster
  bewegt es in dieser VNC-Session *nicht* innerhalb des Topmost-
  Bands (stabile Z-Order-Proben: wiederholtes Re-Assert auf
  `HWND_TOPMOST` ließ das Fenster fixiert unter einem plainen
  Topmost-Fenster). Deshalb hebt `e2e::reassert_bg_below_overlay`
  das Overlay an und *senkt* dann das plaine Background-Fenster
  darunter — plain Window moves immer zuverlässig.
- **Test-Determinismus:** `App::force_render` rendert im Capture-
  Modus synchron (Hintergrund-Erneuerung + Present + Probe-Warteschleife,
  bis DWM den präsentierten Frame kompositorisiert hat) — die
  Harness-Screen-Captures rennen damit dem Vsync-Composite nicht
  mehr hinterher. Der GDI+-Modus behält das Flag-only-Verhalten.

## 4. Eingabe

- `WH_MOUSE_LL`: Left/Right/Middle Button **Down und Up** werden
  außerhalb der Pass-Through-Regionen geschluckt (Tiny-Tap +
  Zeichnen). Wheel-Events werden **immer** durchgereicht (wie die
  Referenz). Interact-Key (Standard **Alt**) + Klick →
  Pass-Through (reeller Klick), Hand hidden, Cursor sichtbar.
- **Dokumentierte Abweichung:** die Referenz entfernt die
  Alt-Flagge aus dem durchgereichten Event (Flag-Strip). Auf
  Windows ist das bei Low-Level-Hooks nicht möglich — der reale
  Klick geht **mit** Alt-Modifier durch.
- **Dokumentierte Abweichung:** die Referenz umschreibt
  Drag-Events in `mouseMoved`-Events (Taste losgelassen).
  `WH_MOUSE_LL` kann Ereignisse nicht umschreiben — Apps unter dem
  Overlay sehen Moves mit gedrückter Taste statt reiner Moves. Die
  Klicks selbst werden vollständig geschluckt.
- **Esc** (ohne Modifier) kommt über `WH_KEYBOARD_LL`
  (`RegisterHotKey` kann Esc ohne Modifier nicht registrieren), nur
  bei aktivem Pointer und ohne offenes Tray-Menü. Die Menü-Erkennung
  (`menu_open_system_wide()`) prüft `GUITHREADINFO.hwndMenuOwner`
  des Vordergrund-Threads — gesetzt nur, während ein Menü wirklich
  offen ist. (`hwndActive`/`hwndFocus` sind bei praktisch jeder
  Vordergrund-App gesetzt und würden das Esc-Schlucken dauerhaft
  blockieren — eine Phantom-Pass-Through-Region.)
- **Hook-routed Toolbar-Klicks:** der OS-Hit-Test für Layered
  Windows mit Per-Pixel-Alpha ist in manchen Umgebungen
  unzuverlässig (in der Ziel-VM gewann ein topmost Browser-Fenster
  konsistent den Hit-Test, obwohl das Panel topmost, sichtbar,
  korrekt positioniert und mit opaken Pixeln unter dem Cursor war —
  `WindowFromPoint` lieferte das Browser-Child statt des Panels).
  Left-Downs im revealed Toolbar-Frame fängt der Hook deshalb ab
  (`HookShared::toolbar_region` → `toolbar_click`; der Klick wird
  geschluckt, kein Leak an die App dahinter), und `App::tick`
  routet sie deterministisch: Screen → Panel-Lokal →
  Button-Hit-Test (`Toolbar::hit_screen`, gleiche Rechtecke und
  Reihenfolge wie die WndProc) → normaler `ToolAction`-Pfad. Die
  Panel-WndProc bleibt als Fallback für Umgebungen, in denen die
  OS-Zustellung funktioniert.
- **Held-State aus dem Hook:** ein vom LL-Hook geschlucktes
  Button-Down (Rückgabe 1) wird vor dem Input-Queue-Eingang
  entfernt — `GetAsyncKeyState` meldet es als *nicht* gedrückt. Der
  Hook trackt den physischen Tastenzustand deshalb in einem
  Bitmasken (`HookShared::pressed`, Bits L/R/X1/X2, aktualisiert bei
  jedem Down/Up unabhängig von der Swallow-Entscheidung); `app.rs`
  OR-t das Bitmasken mit dem Async-State in die Press-State-Maschine
  (der Async-State deckt Pressen ab, die vor `activate()` begannen).
- **`PostMessageW` und der `WM_APP`-Bereich:** empirisch lehnt
  `PostMessageW` auf dem Ziel-Host Nachrichten-Codes
  `0x8000–0xBFFF` mit `E_INVALIDARG` (87) ab — selbst
  Same-Thread-Self-Posts scheitern, während `WM_USER`-Codes
  durchkommen. Die App-Nachrichten nutzen daher `0x0401`
  (`WM_APP_ESC_EXIT`) und `0x0402` (`WM_APP_SETTINGS_CHANGE`)
  trotz der `WM_APP_`-Namen (siehe `hook.rs`/`app.rs`).
- **Cursor-Verbergung:** `ShowCursor` ist ein globaler
  Referenzzähler (macOS: display-basiert) → `app.rs` hält einen
  balancierten hide-Count; die reine Transition
  `cursor_counter_transition(count, want_hidden)` garantiert genau
  einen `ShowCursor`-Aufruf pro State-Wechsel (ein Hide/Show-Paar
  genügt — kein periodisches Reassert). v0.4: der Zähler wird von
  **allen** Apps geteilt; ein Force-Kill (taskkill/Crash) lässt das
  balancierte `ShowCursor(true)` aus, und der Cursor bleibt
  systemweit unsichtbar. Deshalb schreibt `manage_cursor` beim
  Verbergen eine Marker-Datei
  (`%LOCALAPPDATA%\TinyHandsWin\state\cursor-hidden.flag`) und
  entfernt sie beim balancierten Zeigen; der nächste Normal-Start
  (`app::self_heal_cursor`) erkennt den Marker und ruft `ShowCursor`
  genau einmal auf — die eigene Unbalance wird korrigiert, fremde
  Hides anderer Apps bleiben unberührt.
- **Hotkeys:** Default `Ctrl+Alt+H` (Toggle), `Ctrl+Alt+X` (Clear)
  über `RegisterHotKey` am MainWindow; in den Settings neu zuweisbar
  („Record:"-Buttons nehmen eine Taste- Kombination auf:
  Ctrl/Alt/Win/Shift + Buchstabe/Ziffer/F1–F12, Esc bricht ab —
  `WM_KEYDOWN` am Settings-Fenster, Modifiers per
  `GetAsyncKeyState`). Die App registriert beides **atomar
  (both-or-none)** vor; schlägt die Registrierung fehl (Shortcut
  belegt / ungültige Kombination), wird die alte Paarung
  wiederhergestellt und die Fehlermeldung in der Hotkeys-Karte
  angezeigt (`app::reassign_shortcut`).
- **Sitzungsspezifisches Hotkey-Verhalten (Probe `src/bin/hotkeyprobe2.rs`,
   `src/bin/hotkeyprobe.rs`, v0.5):** auf diesem Ziel-Host werden
   global registrierte Hotkeys, deren Chord `MOD_SHIFT` enthält, von
   `SendInput`-Kombinationen *nicht* ausgelöst — `WM_HOTKEY` kommt
   nie an. Nachweis in einem eigenen Probe-Prozess (drei Akkorde,
   keiner davon von der App gehalten): `Ctrl+Alt+Z` (id 91) feuert
   zuverlässig, `Ctrl+Shift+Z` (id 92) nie, und `Ctrl+Alt+Shift+Z`
   (id 93) feuert nur die `Ctrl+Alt+Z`-*Teilmenge* (id 91) — das
   Hotkey-Subsystem sieht den Chord also offenbar *ohne* den
   Shift-Modifier (der `SendInput`-Shift-Down mit `wScan = 0`
   schlägt in dieser VNC-/Basic-Render-Session anscheinend im
   Modifier-State des Hosts durch). Die App-Seite ist intakt:
   `RegisterHotKey` für den App-Chord schlägt aus einem Fremdprozess
   mit `last_error=1409` fehl, solange die App ihn hält
   (`hotkeyprobe.rs`), und die Dispatch-Kette (`WM_HOTKEY` →
   `App::toggle`/`clear_ink`) ist per Log nachgewiesen
   (`Ctrl+Alt+H` → „pointer activated"). Konsequenz: per Settings
   aufgezeichnete Shortcuts *mit* Shift (z. B. `Ctrl+Shift+Y`) sind
   auf diesem Host tote Shortcuts; der Default `Ctrl+Alt+H` und alle
   Shift-freien Chords funktionieren.

## 5. Windows-spezifisches

- **Single-Instance:** benannter Mutex `Local\TinyHandsWin.Instance`
  (ergänzt — die macOS-Referenz hat keinen, sie stützt sich auf
  Launch-Verhalten).
- **Tray-Icon:** `Shell_NotifyIconW` an einem Message-only-Window
  (`HWND_MESSAGE`); die Icons werden zur Laufzeit aus den
  Original-Menüleisten-PNGs (`menubar_on/off.png`) über
  `gdiplus::icon_from_png` erzeugt (weiß getönt, 16 px), damit die
  schwarzen Vorlagen-Silhouetten auf hellen und dunklen Taskbars
  sichtbar bleiben. Kontextmenü seit v0.2: Toggle, Clear, Tap Sound,
  Separator, Settings, **Help / Getting started** (öffnet den
  Wizard, `TrayAction::Help`), Separator, Quit. v0.4: zwei
  Klick-Fixes, beide per Live-Test nachgewiesen —
  (a) **Taskbar-Passthrough:** das Taskbar-Rect für die
  `WH_MOUSE_LL`-Passthrough-Region wurde mit vertauschten
  `FindWindowW`-Argumenten gesucht (`Shell_TrayWnd` als
  *Fenstertitel* statt als *Klasse* — der Taskbar-Titel ist leer)
  → die Taskbar war nie eine Passthrough-Region, und der Hook
  schluckte bei aktivem Pointer **jeden** Taskbar-Klick (Tray-Icon
  inklusive): Rechts- wie Linksklick aufs Tray-Icon „funktionierten
  nicht mehr, sobald die Hand an ist". Jetzt Klassen-Lookup
  (`app.rs::taskbar_rect`) + Regressionstest
  (`taskbar_rect_uses_the_class_lookup`).
  (b) **Callback-Message beim Icon-Wechsel:** `Tray::update`
  sendete `NIM_MODIFY` mit `NIF_MESSAGE`, aber `uCallbackMessage`
  war der Default 0 (`WM_NULL`) → das Shell übernahm die Meldung
  unverändert, und nach dem ersten Icon-Wechsel (erster
  Pointer-An-/Ausschalten) gingen alle Tray-Klicks an eine
  Nachricht, die niemand bearbeitet („Menü tot nach der ersten
  Hand-Nutzung"). Jetzt wird `WM_TRAY_CALLBACK` bei jedem Modify
  neu deklariert.
- **Settings-Fenster:** klassisches Top-Level-Fenster (460×310) mit
  nativen Controls (`ComboBox`, `msctls_trackbar32`,
  `Button`/Checkbox) in **7 Tabs** (`SysTabControl32`: Pointer, Ink,
  Sound, Hotkeys, Toolbar, Hands, General) — die Controls bleiben
  Kinder des Fensters (damit die Notifications die WndProc erreichen),
  jeder Tab besitzt eine eigene Control-Liste, die beim Tab-Wechsel
  per `SW_SHOWNOACTIVATE`/`SW_HIDE` umgeschaltet wird.
  `InitCommonControlsEx` einmalig inkl. `ICC_TAB_CLASSES`; in
  `windows` 0.61.3 gibt es für diese Controls keine High-Level-Helper,
  alle CB_*/TBM_*/TCM_*-Meldungen laufen über `SendMessageW`.
  **Tab-Labels (Probe `src/bin/settingsprobe3.rs` /
  `settingsprobe4.rs`, v0.5):** die Tab-Items werden mit der
  Crate-`TCITEMW` (erweiterte 7-Felder-Layout, `cchTextMax = len`)
  eingefügt — die comctl32 dieser Session liest genau dieses Layout.
  Die klassische 5-Felder-`TCITEMW` mit `cch = 0` speicherte gar
  keinen Text (leere Tab-Labels), und mit `cch > 0` stürzte sie ab
  (Access Violation); die Crate-`TCITEMW` ist der einzig stabile
  Einfüge-Weg. Seit v0.5 trägt das Fenster ein kompaktes Layout
  (Group-Boxes 216 hoch statt 330, Zeilen-Pitch ~34 px, „Show ink
  button in the toolbar" auf voller Breite statt abgeschnitten) und
  das Render-Mode-Combo ist endlich befüllt (zuvor nur `CB_SETCURSEL`
  ohne `CB_ADDSTRING` → leeres Dropdown).
  **Sitzungsspezifik (Probe `src/bin/tabmode_probe.rs`):** die
  `TCN_SELCHANGE`-Notification wird von der Windowing-Layer dieser
  Session weder bei Klick noch bei `TCM_SETCURSEL` zugestellt —
  `poll_changes()` pollt deshalb `TCM_GETCURSEL` (App-Tick) und
  reagiert auf Änderungen; die Crate-`TCM_*`-Konstanten (0x1300-Basis)
  sind die Werte, die dieser Session's comctl32 akzeptiert
  (dokumentierte 0x0400-Werte tun hier nichts); `TCM_HITTEST`
  stürzt hier ab und wird nicht verwendet. Änderungen werden live
  über eine statische Warteschlange in den App-Tick gemeldet (selbes
  Muster wie die WndProc-Queue in `app.rs`).
   **Ghost-Rendering-Fix (v0.5):** das Fenster-`WNDCLASSW` trug
   `hbrBackground = NULL` (Crate-`default()`) — bei `SW_HIDE` eines
   Tab-Controls löschte `DefWindowProcW` die frei werdende
   Parent-Region im `WM_ERASEBKGND`-Pfad dann nichts, und die
   Controls des vorher sichtbaren Tabs blieben als Ghost-Pixel im
   neuen Tab stehen (Nachweis: Screenshot zeigte das Pointer-Tab-
   Combo und die „Show ink button"-Zeile auf dem Hotkeys-Tab,
   während `tabdump` korrekt nur die aktiven Controls als sichtbar
   meldete). Jetzt
   `wc.hbrBackground = GetSysColorBrush(COLOR_BTNFACE)`
   (Standard-Dialogfarbe) in `ensure_class()` — die freigegebene
   Fläche wird wieder mit der Dialogfarbe übermalt.
    **Dropdown-Popup-Fix (v0.5):** alle `CBS_DROPDOWNLIST`-Combos
    öffneten in dieser Session ein `ComboLBox`-Popup (Top-Level-
    Fenster, kein Combo-Kind) mit korrektem Left/Top/Breite, aber
    nur **2 px Höhe** (0 Zeilen + Rahmen) — der Nutzer sah einen
    einzelnen Streifen unter dem Combo, Auswahl war unmöglich; alle
    7 Combos betroffen (38/9/6/4/4/38/2 Items — die Item-Zahl ist
    irrelevant), die Item-Listen selbst waren vollständig befüllt.
    Nachweis: `src/bin/combodump.rs` (`resizelist`) — `MoveWindow`
    auf das `ComboLBox`-Fenster *selbst* vergrößerte den Streifen
    auf die volle Höhe (ab da rendern alle Zeilen,
    `WindowFromPoint` trifft die Liste, ein physischer Klick wählt
    die Zeile und die App verarbeitet `CBN_SELCHANGE`); externe
    Geometrie-Refreshes am Combo (MoveWindow, `CB_SETDROPPEDWIDTH`,
    kompletter Rebuild, Parent-Refresh) brachten nichts.
    `src/bin/comboprobe.rs` (eigenes Top-Level-Fenster mit
    identisch befülltem Combo, Env-Flags zur App-Context-Bisektion:
    HIDDEN_PARENT/ICC/TAB/EXTRATOP/HOOKS) zeigte, dass selbst die
    flaglose Probe mitten in der Session auf 2 px degenerierte,
    während sie zu Session-Beginn gesund war → der Quirk ist
    sitzungsglobaler Host-Zustand, kein App-Prozess-Trigger.
    Fix: pollende Reparatur in `settings.rs` — `poll_open_lists()`
    (jeder App-Tick über `poll_changes()`, selbes Polling-Vertrag
    wie die Tab-Auswahl, da die `CBN_DROPDOWN`-Notification in
    dieser Host-Session nicht vertrauenswürdig ist) prüft
    `CB_GETDROPPEDSTATE` (343) an allen 7 Combos; bei offenem
    Dropdown scannt `force_open_combo_list_geometry()` die
    sichtbaren `ComboLBox`-Fenster nach der mit dem Combo
    ausgerichteten Liste und setzt deren Höhe auf
    `min(count,8)×CB_GETITEMHEIGHT+2` px (8 sichtbare Zeilen, der
    Rest scrollbar). Eine gesunde Liste (Höhe ≥ gewünschte) wird
    nicht angefasst — eine wieder hergestellte Host-Session wird
    nicht „korrigiert". Live-Nachweis: die Dropdowns öffnen ab dem
    ersten App-Tick in voller Höhe (300×130 Pointer-Style,
    220×130 Ink), alle Zeilen gerendert (Screenshots), physischer
    Klick auf „Mint" → `cursel=7`, „Mint (current)" im Combo + Log
    „style → mint".
    **Dropdown-Scroll-Fix (v0.5.1):** die reparierte 8-Zeilen-Liste
     ließ sich nicht scrollen (kein Scrollbalken) und verankerte beim
     Öffnen den Top-Index um die aktuelle Auswahl — wer eine
     untere Zeile wählte, bekam die Liste ersetzt und sah „nur noch
     von dort an" die restlichen Items (alle 7 Combos betroffen,
     gravierend beim 38-Item-Pointer-Style). Diagnose
     (Probe `src/bin/combodump.rs` `scrolltest`, Live-App): die
     `ComboLBox` dieser Session (`style=54808041`) hat **kein
     `WS_VSCROLL`**, ignoriert `WM_MOUSEWHEEL` vollständig, aber
     `LB_SETTOPINDEX`/`LB_GETTOPINDEX` funktionieren; beim frischen
     Öffnen setzt der Host den Top-Index um die aktuelle Auswahl
     (`top=27, cursel=27`). Fix in drei Teilen:
     (a) **adaptive Listenhöhe** — `repair_open_combo_list()`
     (Namenfolge der v0.5-Reparatur) setzt die Höhe auf
     `min(count, Screenraum)/CB_GETITEMHEIGHT` Zeilen: die
     38-Item-Liste wird 300×562 (35 Zeilen), kurze Combos exakt so
     hoch wie ihre Items (Ink 9 → 220×146, Fade 4 → 220×66,
     Render-Mode 2 → 220×34 — Live-Nachweis via `combodump snap`);
     (b) **Top-Positionierung beim Öffnen** —
     `position_open_list_top()` (Just-Opened-Transition in
     `poll_open_lists()`, selbes Polling-Vertrags-Muster wie Tab
     und Pop-up-Reparatur): `top=0`, solange die Auswahl in das
     sichtbare Fenster passt, sonst Auswahl auf der letzten Zeile —
     jede Eröffnung zeigt die volle Liste;
     (c) **Rad-Scrollen** — die `WH_MOUSE_LL`-Hook
     (`hook.rs::mouse_hook_proc`) fängt Wheel-Events über dem
     veröffentlichten Listen-Rect ab (`HookShared::list_rect`,
     jeder App-Tick aus `Settings::open_list_rect()`) und postet
     `WM_APP_LIST_WHEEL` (0x0403) ins Hauptfenster;
     `Settings::apply_list_wheel()` akkumuliert ±120 pro
     Raster und setzt `LB_SETTOPINDEX`-Schritte, geklemmt auf
     `count−visible` (Maus-Rastern und Trackpad-Schwipsen
     funktionieren beide).
     **Wheel-Quirk dieser Session (Probe `src/bin/wheelprobe.rs`,
     Ground Truth auf einem eigenen LL-Hook):** die Hook meldet
     das Wheel-Delta im **High-Word von
     `MSLLHOOKSTRUCT.mouseData`** — `wparam` trägt die Nachricht
     selbst (0x020A), nicht `MAKEWHEELRESULT`; negative Deltas
     sind **sign-only** (−120 trifft als `0x8000` ein, d. h.
     i16 −32768), positive exakt (+120 → `0x0078`). Die Hook
     normalisiert jedes negative Delta auf ein Standard-
     Raster −120.
     **Hook-Install-Zeitpunkt:** die Hooks wurden bisher erst
     bei der ersten Pointer-Aktivierung installiert
     (`App::activate()`) — in einer Session, in der der Pointer
     noch nie aktiviert war, sah die Wheel-Capture gar keine
     Events (Live-Nachweis: `combodump wheeltest` ohne
     Aktivierung liefert keinen `hook wheel`-Log, ein echter
     Rechtsklick kein `hook right-down`). Die Hooks werden jetzt
     beim Start in Normal-Modus installiert; solange `active`
     false ist, ideln sie (jede Schluck-Entscheidung ist an den
     aktiven Zustand oder eine veröffentlichte Region
     gebunden), d. h. kein Verhaltenswechsel vor der ersten
     Aktivierung. `App::activate()` behält seinen
     `hook_installed`-Guard; das `OnceLock` in `hook::install`
     macht eine zweite Installation harmlos (Test-Modus und
     e2e-Schritt „tap install" unverändert).
     Live-Nachweis: `combodump wheeltest` (5 Wheel-down →
     `top` 0→3, geklemmt bei `count−visible=3`), `combodump
     clickrow` (Klick auf Zeile 34 → `cursel=34`,
     `pointer_style` in `settings.json` aktualisiert), erneutes
     Öffnen nach tiefer Auswahl → `top=0` (volle Liste,
     Auswahl sichtbar), in-prozess GDI-Capture
     (`combodump snap`) zeigt das frische Öffnen bei `top=0`
     mit allen 35 Zeilen gerendert.
- **Getting-Started-Wizard** (`wizard.rs`, neu in v0.2): klassisches
  Top-Level-Fenster (560×460, nur `Button`/`Static`, ohne GDI+) mit
  drei Seiten (Was ist TinyHands / So funktioniert's: Tap,
  Halten+Ziehen zeichnet Ink, Interact-Key-Lass-Durchgang,
  Clear-Shortcut / Wo geht's hin: Settings-Tabs, Pinnung, Custom
  Hands, Render-Modus, Wiedereröffnung). Gemeinsame Back/Next/Done-
  Buttons, die Back auf Seite 1 deaktiviert; die Seiten-Static-
  Listen wechseln per `SW_SHOWNOACTIVATE`/`SW_HIDE`, ein Static
  zählt „Page X of 3". Erster Start: `run()` öffnet den Wizard
  automatisch, solange `Prefs::flags.welcome_shown` false ist
  (Referenz-UserDefaults-Flag `welcomeShown`); WM_CLOSE/Done setzt
  ein statisches Closed-Flag, das `pump_messages()` leert und das
  Flag genau einmal auf true + `prefs.save()` setzt. Danach
  wiedereröffnungsbar über das Tray-Menü („Help / Getting
  started", `TrayAction::Help`) und den Settings-Button; der Tick
  behält es mit `reassert_topmost` über dem Overlay. Der General-Tab
  trägt seit v0.2 das **Render-Mode-Combo** (ids „overlay" /
  „capture" — die README bewarb `Settings → Render mode` bereits,
  das Control fehlte; es meldet `SettingsChange::RenderMode`, den
  die App über `App::set_render_mode` live in-place umsetzt) und
  den Button „Getting started…" (`SettingsChange::OpenHelp`), der
  den Wizard neu öffnet.
- **Launch-at-Login** (Referenz: `SMAppService.mainApp`):
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, Wert
  `TinyHandsWin` = `REG_SZ` mit „`<quoted exe>`". Die App ist
  Eigentümer des Werts: bei Start wird der Zustand mit der
  Einstellung abgeglichen (angekreuzt + fehlender/verschobener Wert
  → neu geschrieben; ausgekreuzt + vorhandener Wert → gelöscht),
  und das Settings-Toggle schreibt direkt (Schreibfehler → Toggle
  wird wiederhergestellt). `prefs.rs` verwendet dafür rohe
  advapi32-Externs (`RegOpenKeyExW`/`RegSetValueExW`/
  `RegDeleteValueW`/`RegQueryValueExW`/`RegCloseKey`), weil
  `Win32_System_Registry` nicht in den `Cargo.toml`-Features
  aktiviert ist (s. Abschnitt 6).
- **Datenpfade:** Settings `%APPDATA%\TinyHandsWin\settings.json`
  (atomares Schreiben: Temp-Datei + Rename), Log
  `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log`, Custom Hands
  `%APPDATA%\TinyHandsWin\Hands\` (`hands.json` + ein
  `custom-<id>.png` pro Hand; Overide per `TH_HANDS_DIR`-Umweltvariable
  wie in der Referenz).
- **Assets:** `paths::assets_dir()` sucht `<exe dir>/assets`, dann
  aufwärts den Exe-Pfad (begrenzt auf 8 Ebenen — der Release-Build
  liegt in `<repo>/target/release`, die `assets/` im Repo-Root), dann
  `<cwd>/assets`, Fallback: das Exe-Verzeichnis. Damit ist die
  gebaute EXE aus jedem Arbeitsverzeichnis ausführbar (Referenz:
  Assets im App-Bundle, `exeDir`-relativ; ohne die Aufwärts-Suche
  scheiterte ein Start direkt aus `target\release` beim Tray-Icon-
  Load mit GDI+ Status 0x03/InvalidObject, weil die PNG nicht fand).
- **Sounds:** `PlaySoundW` mit den 6 Original-WAVs aus `assets/`.

## 6. GDI+/`windows`-Crate (0.61.3) — API-Notizen

Für alle, die an `gdiplus.rs`/`render.rs`/`overlay.rs` ansetzen:

- GDI+-Handle-Typen (`GpGraphics`, `GpImage`, `GpPen`,
  `GpSolidFill`, `GpBrush`, `GpPath`, `GpFont`, `GpFontFamily`,
  `GpStringFormat`) sind in `windows` 0.61.3 1-Byte-`u8`-Strukturen —
  die einzig gültige Handle-Form ist der **rohe `*mut GpX`-Zeiger**
  (`Matrix` kapselt ein `isize`).
- **Creation-Funktionen** (`GdipCreateFromHDC`,
  `GdipLoadImageFromFile`, `GdipCreateBitmapFromHBITMAP`,
  `GdipCreatePen1`, `GdipCreateSolidFill`, `GdipCreatePath`,
  `GdipCreateMatrix`) nehmen `*mut *mut GpX` — via
  `addr_of_mut!` eines lokalen `*mut GpX` aufrufen.
- **Usage-Funktionen** (`GdipDrawImage`, `GdipDrawImageRectRectI`,
  `GdipFlush`, `GdipReleaseDC`, `GdipDeleteGraphics`,
  `GdipDisposeImage`, `GdipGetImageWidth/Height`,
  `GdipSetInterpolationMode`, `GdipSaveImageToFile`,
  `GdipDrawString`, …) nehmen `*mut GpX`.
- Die Wrapper in `gdiplus.rs` vereinheitlichen das: sie nehmen und
  liefern **rohe `*mut GpX`-Pointer** (ein `&GpX`-Token wäre als
  Handle ungültig — nur der Pointer selbst ist es); die aufrufenden
  Module speichern die Pointer in ihren Strukturen.
- **Wrapper-Rückgabewerte:** alle Objekt-Wrapper (`create_*`,
  `Framebuffer::graphics`, …) liefern `std::io::Result<…>` — die
  aufrufenden Module verarbeiten sie mit `?` (Fire-and-forget-
  Helper mit `.unwrap()`); GDI+ läuft einmal pro Prozess
  initialisiert, Fehler sind praktisch nicht vorstellbar.
- `BI_RGB` ist ein Enum — als `BI_RGB.0` in `biCompression: u32`.
- `windows::core::TRUE/FALSE` existiert nicht — `TRUE`/`FALSE`
  (`windows_core::BOOL`) kommen aus `Win32::Foundation`.
- `CreateDIBSection` hat 6 Parameter (letzter: `offset: u32 = 0`)
  und liefert `Result<HBITMAP>`.
- `GdipSaveImageToFile`: Encoder-CLSID per
  `GdipGetImageEncoders`/`GdipGetImageEncodersSize` mit
  `MimeType == "image/png"` ermitteln.
- **PNG-Save und Alpha:** `Framebuffer::save_png` baut das
  zu speichernde Bitmap über `GdipCreateBitmapFromScan0`
  **direkt auf der DIB-Speicherstelle** (ein top-down BI_RGB 32bpp
  DIB ist byteweise exakt GDI+ `32bppARGB`). Das HBITMAP-View
  (`GdipCreateBitmapFromHBITMAP`, `Framebuffer::as_image`)
  darf *nicht* zum Speichern verwendet werden: HBITMAPs haben
  keinen Alpha-Kanal, und GDI+ flacht die Transparenz der DIB
  auf opak (α = 255) ab — das PNG verliert dann den
  Hintergrund (empirisch bestätigt: leerer Bereich wurde
  `(0,0,0,255)` statt `(0,0,0,0)`).
- **`PixelFormat`-Konstante:** die `PixelFormat`-Werte sind in
  `windows` 0.61.3 nicht gebunden. `32bppARGB` ist laut
  `gdipluspixelformats.h` des SDK
  `10 | (32 << 8) | PixelFormatAlpha | PixelFormatGDI |
  PixelFormatCanonical` = `0x0026200A` (`gdiplus.rs::
  PIXEL_FORMAT_32BPP_ARGB`) — *nicht* der oft zitierte
  .NET-Scheinwert `0x820`: `GdipCreateBitmapFromScan0` liefert
  für alle anderen Werte `InvalidParameter` (0x02). GDI+-
  Status `0x07` = `Win32Error` (z. B. Zielverzeichnis beim
  Speichern existiert nicht).
- **`MatrixOrder`-Konstanten sind in der Crate vertauscht (Ursache
  „unsichtbare Hand"):** die `MatrixOrder`-Werte in `windows` 0.61.3
  stehen vertauscht gegenüber dem GDI+-ABI —
  `MatrixOrderPrepend` ist `0`, das gdiplus.dll als *Append* liest.
  `translate_matrix`/`rotate_matrix` müssen daher den rohen ABI-Wert
  `1` übergeben (`gdiplus.rs::MATRIX_ORDER_PREPEND`). Andernfalls
  komponiert sich die Arm-World-Matrix rückwärts: statt um den
  Grip rotiert der Arm um den Bildschirm-Origin, die Hand landet
  komplett außerhalb des Canvases und der Live-Frame bleibt leer —
  die Hand ist unsichtbar (gemeldet über eine VNC-Session;
  `UpdateLayeredWindow` bzw. die VNC-Erfassung per-pixel-alpha-
  Layer war per `capture_probe` ausgeschlossen — GDI `BitBlt`
  erfasst den Layer-Alpha-Inhalt zuverlässig, auch auf 1920×1080).
  Nachgewiesen mit dem `--handflow`-Bisection (Kontrollen A–G:
  Crate-Konstante → 0 px Arm; ABI-Wert → Hand an der Cursor-
  Position, Arm zum Bildschirmrand).
- **`UpdateLayeredWindow` + doppelt selektiertes DIB (0x8007001F):**
  Das Präsentieren des vollbildgroßen `ULW_ALPHA`-Overlays schlägt
  mit `ERROR_GEN_FAILURE` fehl, wenn das Quell-DIB *gleichzeitig in
  zwei DCs* selektiert ist (Memory-DC + Fenster-DC).
  `Overlay::render_frame` präsentiert daher über genau einen DC:
  `self.fb.dc()`. Nachgewiesen per `--appflow`/`--appflow-fbdc`
  (frischer `src_dc` schlägt fehl, `fb.dc()` funktioniert; GDI-
  `BitBlt`-Readback vom Bildschirm zeigt den gezeichneten Inhalt).
- **Nicht gebundene Symbole (Rust-rohe Externs, `raw-dylib`):**
  `GdipDisposeImageAttributes` (Achtung: *Dispose*, nicht
  `GdipDeleteImageAttributes` — exakte Export-Namensgebung
  von gdiplus.dll) direkt gegen gdiplus.dll; `RegOpenKeyExW`
  & Co. gegen advapi32.dll (`login.rs`); `GetOpenFileNameW`
  gegen comdlg32.dll mit hand-definiertem `OPENFILENAMEW`
  (`settings.rs`). Trigger: die Feature-Module
  `Win32_System_Registry` und `Win32_UI_Controls::Dialogs`
  sind in `Cargo.toml` nicht aktiviert, und `Cargo.toml` darf
  laut Projektregeln nicht editiert werden.
- Edition 2021 (siehe `Cargo.toml`): Raw-Pointer-Operationen
  (`add`, Dereferenz) brauchen `unsafe`-Blöcke; `BOOL`-
  Rückgabewerte sind must-use (`let _ =`).

## 7. Tests

1. **Unit-Tests** (`cargo test`, ohne GUI): `measure.rs`, `ink.rs`,
   `styles.rs`, `prefs.rs`, `armview.rs`, `gdiplus.rs`,
   `tray.rs`, `login.rs`, `custom_hands.rs`, `app.rs` (2, v0.4:
   Taskbar-Klassen-Lookup-Regression + `ShowCursor`-Counter-
   Transition) — 57 Tests,
   1:1 zu den Referenz-Behavior-Erwartungen.
2. **Render-Test** (`--render-test <out.png>`): ein horizontales
   Canvas 37·420×560 (15540×560; 1 Framebuffer + 1 Graphics für
   das ganze Canvas, der Panel-Offset wird zu den Koordinaten
   addiert — die Referenz übersetzt pro Panel den CGContext),
   420×560-Panel pro Built-in-Style in `STYLES`-Reihenfolge,
   Background `#EDEFEA`, Arm in **gedrückter Pose** auf Panelziel
   (190, 380 = `panel.width − 230`), Ink-Ellipse (61 Punkte,
   Radien 40/32, Zentrum (230, 372), Startwinkel
   `atan2(target − center)`, `extend(to: target)` am Ende,
   Fade 0 = behalten, Style-Standard-Ink „match“), 6×6 px Marker
   `#F2CC1A` (α 255; Referenz `CGColor(0.95, 0.8, 0.1, 1)` →
   0xFFF2CC1A) zentriert auf das Ziel — alle Styles außer Laser,
   der mit seinem Dot zielt. **Dokumentierte Abweichung:** der
   Arm wird in **Panel-Lokal-Koordinaten** gezielt und Pose/Laser
   anschließend um den Panel-Offset verschoben (die Referenz
   rendert panel-lokal unter einem übersetzten Kontext); das
   Griff-Clamping ist panel-relativ — ein Ziel in
   Canvas-Koordinaten würde es bei Panel i ≥ 1 verletzen.
   Exit-Codes: **0** ok, **3** kein GDI+-Kontext, **4**
   Styles-PNG fehlt, **5** PNG-Schreiben fehlgeschlagen (1:1
   `RenderTest.swift`).
3. **E2E-Test** (`--e2e-test`): echte App im `AppMode::Test`
   (ohne Tray/Settings/Hotkeys/Hint) mit manuellem Pump und
   `SendInput`-Synthetik; Catcher-Fenster (520×360, topmost) zählt
   durchgekommene Events. 10 Schritte: (1) Tap-Installation,
   (2) Press, (3) Drag → genau 1 Strich, (4) Release, (5)
   Scroll-Pass-Through (5 Wheel-Ticks ankommen), (6) Plain-Click
   (0 Klicks beim Catcher, keine neuen Striche), (7)
   **Background rendert weiter unter dem Overlay** — ein
   Background-Fenster (400×300, topmost, vor `activate()`
   erzeugt, sitzt also im Topmost-Band *unter* dem Overlay)
   flippt rot/grün alle 500 ms (`WM_TIMER`): zwischen zwei
   `BitBlt`-Screen-Captures muss der Tick-Zähler vorrücken
   (der echte Bildschirm rendert aktiv unter dem Overlay),
   eine handfreie Bandbreite (Majorität der gestapelten Pixel)
   muss eine der beiden Eigencolours des Fensters durch das
   transparente Overlay zeigen (Zeichnen passiert im separaten
   Framebuffer-Space des Overlays und wird über die Fenster
   komposiert) und die Hand-Zone muss Hand-Pixel auf der
   Hintergrundfarbe enthalten; die Overlay-über-Background-
   Z-Ordnung wird direkt vor der Messung neu behauptet und die
   Aufnahme bis zu 5× mit Z-Ordnungs-Re-Assert und erzwungenem
   Re-Render wiederholt (ein umgebungsseitiges Topmost-Fenster
   kann in der Zwischenzeit über beide Fenster steigen), (8)
   **Click-Through** — dasselbe Background-Fenster zählt die
   Button-Downs, die es tatsächlich erhält: Plain-Click wird
   vom Hook geschluckt (Tiny-Tap, 0 neue Downs — das Overlay
   interceptet nie selbst) und Interact-Key-Click (konfigurierter
   Key gehaltten, per `SendInput` synthetisiert, das
   `GetAsyncKeyState` des Hooks aktualisiert) muss durch das
   `WS_EX_TRANSPARENT`-Overlay zum Fenster darunter durchkommen
   (genau 1 neuer Down), (9) Toolbar-Laser-Klick (Style wird
   `laser`, 0 geleakte Klicks), (10) Esc → inaktiv. Exit-Code
   **0** = alle Erwartungen erfüllt, sonst 1.

4. **Capture-Test** (`--capture-test`): echte App im `AppMode::Test`
   mit `render_mode = "capture"` **vor** `activate()` (das Overlay
   wird also als Flip-Swapchain-Renderer angelegt), dasselbe
   Background-Fenster wie im E2E (400×300, topmost, rot/grün-Flip
   alle 500 ms). 5 Schritte: (1) **Fenster-Architektur** — Overlay-
   Handle existiert und der Exstyle enthält **kein**
   `WS_EX_LAYERED` (plaines Swapchain-Fenster, keine Layered
   Surface); (2) **Live-Hintergrund durch die Erfassung** — ein Pixel
   im Bg-Fenster, den die Hand nicht bedeckt, zeigt die eigene
   Fensterfarbe durch den erfassten Hintergrund (der Desktop unter
   dem Overlay wird rendert); (3) **Hand oben** — die Hand-Zone
   (Hand-Bbox ∩ Bg-Fenster) enthält >300 Nicht-Bg-Pixel (die
   CPU-komponierten Arm + Schatten sitzen über dem erfassten
   Hintergrund); (4) **Hintergrund bleibt aktuell** — zwischen zwei
   ~0.65 s auseinander liegenden Captures flippt die Bg-Farbe
   rot↔grün und der Tick-Zähler rückt vor (der erfaschte Desktop
   unter dem Overlay ist live, nicht eingefroren); (5)
   **Click-Through** — Plain-Click wird vom Hook geschluckt (0 neue
   Downs), Interact-Key-Click kommt durch das
   `WS_EX_TRANSPARENT`-Overlay exakt 1× am Bg-Fenster an.
   `render_mode` wird nach dem Lauf wiederhergestellt. Exit-Code
   **0** = alle Erwartungen erfüllt, sonst 1.

## 8. V1-Umfang und bewusste Auslassungen (V2)

Umgesetzt in V1 (vollständiges Feature-Set der Referenz, soweit
plattform-möglich): Overlay, Arm/Laser-Pose-Math + Rendering inkl.
**Arm-Schatten** (3-Pass-Silhouette, `render.rs::draw_arm_shadow`),
Tiny-Taps, Hold-Drag-Ink (Glättung, Freeze, Fade, Clear),
Interact-Key-Pass-Through (Default Alt) inkl. „While holding, keep
the hand" (`interactKeepsHand`), **neu zuweisbare Shortcuts**
(Recorder in den Settings, atomare Re-Registration both-or-none mit
Rollback + Fehleranzeige, Defaults Ctrl+Alt+H / Ctrl+Alt+X),
Toolbar mit Auto-Hide + Ink-Tray + First-Run-Hint + optionalem
Ink-Button (`showInkButton`), **Stil-Pinnung** (Toolbar-Zeile,
max. 8, Listbox „In your toolbar" + Reset-to-defaults), Tray-Icon +
Menü (Rechtsklick via normalisierte `NIN_SELECT`/
`WM_RBUTTONUP`/`WM_CONTEXTMENU`-Events, `TPM_RETURNCMD`; seit v0.2
inkl. „Help / Getting started"),
**Getting-Started-Wizard** (3 Seiten, Erster Start automatisch per
`Prefs::flags.welcome_shown`, danach per Tray-Menü oder
Settings-Button, `wizard.rs`),
Settings-Fenster (7 native Tabs `SysTabControl32`, Combos,
Trackbar, Checkboxes, Listboxes, Shortcut-Recorder, PNG-Dialog,
Render-Mode-Combo + Getting-started-Button im General-Tab),
JSON-Preferences,
6 Original-Tap-Sounds, Datei-Log, Single-Instance,
**Launch-at-Login** (HKCU-Run-Key, Abschnitt 5), alle 37 Styles +
36 Original-Assets + **Custom Hands** (Import-Pipeline aus
`HandMaker.swift`: Validierungsbatterie, 1024×1536-Canvas mit
Capsule-Rod und 5-Stop-Gradient, Ink-Auswahl aus 5×5×5-RGB-Buckets,
`hands.json`-Index, „Make your own…"-Dialog, Remove mit
Fallback auf *Lavender* + Default-Pinnung bei leerer Liste).

Bewusst aus V1 heraus (dokumentiert, wie in `PROJECT_PLAN.md`):

- **Auto-Update** (Referenz: Sparkle, macOS-`.app`-spezifisch; die
  Einstellung `autoUpdate` wird gespeichert, der Updater selbst
  ist ein dokumentierter V2-Punkt).
- **Rasterisierungs-Freeze** beendeter Striche — V1 rendert Striche
  pro Frame vektor-basiert neu.
- **Pro-Monitor-Overlay** — V1: ein Overlay über dem Virtual-Screen.
- **Welcome-Fenster (macOS-Permission-Flow)** — die macOS-
  Berechtigungs-Fragen entfallen auf Windows komplett; stattdessen
  gibt es seit v0.2 den nativen Getting-Started-Wizard
  (Funktionserklärung, keine Berechtigungen — s. Abschnitt 5).
- Flag-Strip des Interact-Keys und Drag→Move-Umschreibung
  (s. Abschnitt 4, technisch nicht machbar).

## 9. Lizenz

Die MIT-Lizenz der Original-App wurde in `LICENSE` übernommen
(Original-Copyright beibehalten). Die Assets unter `assets/`
(stehen unter derselben MIT-Lizenz) wurden unverändert
übernommen. Dieser Port ist eine eigenständige Neudokumentierung:
`README.md`, `PROJECT_PLAN.md`, `docs/analysis-mac-reference.md` und
dieses Dokument referenzieren die Original-App durchgängig.
