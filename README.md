# TinyHandsWin

**Version 0.5.0** — die Version stammt aus `version` in
[`Cargo.toml`](Cargo.toml) (einzige Quelle) und wird in der App über
`CARGO_PKG_VERSION` ausgegeben: About-Box in den Einstellungen,
Tray-Tooltip und Startlog-Zeile.

Eine kleine Hand an einem Stiel, die auf Dingen auf deinem **Windows**-
Bildschirm zeigt — die native Windows-Portierung der macOS-App
**[TinyHand](https://github.com/nilbuild/tinyhand)** von
[Kamran Ahmed](https://github.com/nilbuild) („A tiny hand on a stick that
points at things on your Mac screen").

TinyHandsWin setzt die Funktionen der Original-App mit derselben
Hand-Punktewelt (alle 36 Hand-Styles + Laser-Dot), demselben
Zeichnen-Verhalten und denselben Hotkeys als native Windows-App (Rust +
Win32/GDI+) um.

> **Referenz-App:** Das Original-Repository liegt unverändert in
> [`tinyhands-mac-reference/`](tinyhands-mac-reference/). Alle
> Hand-PNGs, Tap-Sounds und Tray-Icons stammen direkt aus der Original-App
> (MIT, Copyright Kamran Ahmed — siehe [LICENSE](LICENSE)).
> Die Analyse der Original-App steht in [`docs/`](docs/), das
> macOS→Windows-Mapping inkl. dokumentierter Abweichungen in
> [`docs/PORTING.md`](docs/PORTING.md).

## Features

| Funktion | Verhalten (wie in der Original-App) |
|---|---|
| **Tiny-Tap** | Klick → die Hand „tippt" (Press-Animation + Tap-Sound); der Klick kommt nie bei der App darunter an |
| **Zeichnen** | **Shift** (Draw-Key, in den Settings wählbar: Shift/Ctrl/Win/aus) halten und Ziehen → Tinten-Strich (glatt, runde Enden, Freeze + Fade) — ohne gedrückte Draw-Key sind normale Klicks Default-Verhalten (Tiny-Tap bzw. Durchgang); Strg+Alt+X bzw. Clear leert alles |
| **Echter Klick** | Alt (Interact-Key) + Klick → der Klick geht durch, die Hand versteckt sich, der System-Cursor ist sichtbar |
| **Pointer an/aus** | ⌃⌥H, Tray-Icon (Linksklick) oder Tray-Menü (beides funktioniert, der Pointer sei an **oder** aus — v0.4: zwei Tray-Klick-Fixes, s. [docs/PORTING.md](docs/PORTING.md) §5) |
| **System-Cursor** | Aktivem Pointer ist der System-Cursor **versteckt** (die Hand ist der Pointer); der Cursor erscheint wieder über Taskbar/Toolbar, während der Interact-Key gehalten wird und bei Deaktivierung (v0.4). Self-Heal: wurde die App zwangsweise beendet, während der Cursor versteckt war, stellt der nächste Start das `ShowCursor`-Balance automatisch wieder her |
| **Esc** | Tinte löschen **und** Pointer ausschalten |
| **Toolbar** | Unten zentriert: gewählte (gepinnte) Hands + Laser, Ink-Farbe, Tap-Sound an/aus, Exit; blendet sich aus, bleibt in Reichweite sichtbar |
| **37 Pointer-Styles** | 36 Hand-Styles aus der Original-App + Laser-Dot (Default: *Lavender*) |
| **Custom Hands** | „Make your own…": PNG mit transparentem Hintergrund importieren — die App validiert (Einzel-Objekt, aufrecht, Finger oben, Handgelenk unten, kein Schatten), setzt die Hand auf das 1024×1536-Canvas mit Stange und wählt die Ink-Farbe aus dem Bild; Remove mit Fallback auf *Lavender* |
| **Stil-Pinnung** | Toolbar-Zeile (max. 8): per Klick in der Listbox „In your toolbar" an-/abpinnen, „Reset to defaults" |
| **Shortcuts** | Toggle- und Clear-Shortcut in den Settings neu aufzeichnen (Modificer + Taste; beide oder keine — belegte Shortcuts werden abgelehnt mit Fehleranzeige) |
| **Ink-Farben** | „Match the pointer" (Style-Farbe, z. B. `#8754F2`) oder fix: Red/Orange/Yellow/Green/Blue/Purple/White/Black; optionaler Ink-Button in der Toolbar („Show ink button") |
| **Fade** | Striche verschwinden nach 3 s (0 = permanent, 6 s, 10 s wählbar) |
| **Tap-Sounds** | 6 Sounds aus der Original-App: thock, click, pop, wood, boop, squeak |
| **Interact-Key** | Alt/Win/Ctrl (oder aus); „While holding, keep the hand" hält die Hand ohne System-Cursor |
| **Arm-Schatten** | Silhouettenschatten unter Arm/Hand („Show shadow") |
| **Capture-Modus** | Alternativ-Renderer (Settings → Render mode, Default GDI+): D3D11 + Direct2D mit Flip-Swapchain; das Vollbild-Overlay zeigt ein live aktualisiertes Desktop-Capture als Hintergrund und zeichnet Hand, Laser und Ink darüber (CPU-Komposition, Einzel-`DrawBitmap` pro Frame) — Details in [docs/PORTING.md](docs/PORTING.md) §3 |
| **Launch-at-Login** | „Start TinyHands when I log in" — HKCU-Run-Key, vom App-Start abgeglichen |
| **Getting-Started-Wizard** | Erster Start: 3-Seiten-„Was ist das / So funktioniert's / Wo geht's hin"-Fenster öffnet sich automatisch (wird genau einmal abgehakt); danach jederzeit über das Tray-Menü („Help / Getting started") oder Settings → General („Getting started…") wieder aufrufbar |
| **Settings** | Fenster mit 7 Tabs (Pointer, Ink, Sound, Hotkeys, Toolbar, Hands, General): Style/-Größe, Schatten, Ink-Button, Ink-Farbe, Fade, Sound-Wahl, Interact-Key, Shortcuts, Pinnung, Custom Hands, Login, **Render mode (overlay/capture)**, „Getting started…", About, Reset |
| **Tray-Icon** | Linksklick = Toggle (nach Ablauf des Doppelklick-Fensters), Doppelklick = Settings, Rechtsklick = Menü (Toggle, Clear, Tap Sound, Settings, Help / Getting started, Quit) |

## Installation & Build

Voraussetzung: Rust-Toolchain (MSVC), Windows 10/11.

```powershell
cargo build --release
# EXE: target\release\tinyhands-win.exe
```

Das `assets/`-Verzeichnis (Hands, Sounds, Icons) liegt neben der EXE bzw.
im Projekt-Root; die App findet es über den Exe-Pfad (`exeDir\assets`).

### Distribution

Fertiges Zip im Repo-Root: `TinyHandsWin-0.5.0-win64.zip`
(≈ 62 MB) mit `TinyHandsWin.exe`, `assets/` (alle 36 Hand-PNGs,
Menüleisten-Icons, 6 Tap-Sounds), `LICENSE` und `README.md`.
Inhalt: entpacken und `TinyHandsWin.exe` starten — `assets/` liegt
direkt neben der EXE, die App findet es ohne Weiteres über den
Exe-Pfad.

## Bedienung

| Aktion | Effekt |
|---|---|
| Klick (irgendwo) | Tiny-Tap — die Hand tippt, nichts darunter wird geklickt |
| **Shift** + Halten + Ziehen | Zeichnen (Draw-Key in den Settings wählbar; ohne Key = nur Default-Verhalten) |
| **Alt** + Klick | Echter Klick (Modifier-Durchgang, Hand versteckt sich) |
| **⌃⌥H** → **Strg+Alt+H** | Pointer an/aus |
| **⌃⌥X** → **Strg+Alt+X** | Zeichnen leeren |
| **Esc** | Alles leeren + Pointer aus |
| Tray-Icon Linksklick | Pointer an/aus (nach Ablauf des Doppelklick-Fensters) |
| Tray-Icon Doppelklick | Settings-Fenster |
| Tray-Icon Rechtsklick | Menü (Toggle, Clear, Tap Sound, Settings, Help / Getting started, Quit) |

Beim ersten Aktivieren erscheint unten ein 10-sekündiger Hint
(„Click to tap / Drag to draw / Hold Alt to click for real / Esc to exit"),
wie in der Original-App.

## Ablageorte

| Zweck | Pfad |
|---|---|
| Settings (JSON) | `%APPDATA%\TinyHandsWin\settings.json` |
| Custom Hands | `%APPDATA%\TinyHandsWin\Hands\` (`hands.json` + `custom-<id>.png` pro Hand; Overide: `TH_HANDS_DIR`) |
| Log | `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log` |
| Assets | `assets\` neben der EXE (im Dev-Tree findet die EXE automatisch das `assets\`-Verzeichnis des Repos, indem sie von ihrem eigenen Verzeichnis aufwärts sucht — die gebaute EXE lässt sich also aus jedem Arbeitsverzeichnis starten) |

## Unterschied zur Original-App (Auszug)

Windows-Mechaniken sind dort anders; die wichtigsten dokumentierten
Abweichungen (vollständig in [docs/PORTING.md](docs/PORTING.md)):

- **Drag-Ereignisse** können unter `WH_MOUSE_LL` nicht zu `mouseMoved`
  umgeschrieben werden (macOS: `CGEventTap` kann). Apps unter dem
  Overlay sehen während des Zeichnens Moves mit gedrückter Taste; die
  Klicks selbst werden weiterhin vollständig geschluckt.
- **Alt-Flag-Strip entfällt**: Der echte Klick geht mit dem Alt-Modifier
  durch (macOS entfernt ihn aus den Event-Flags).
- **Single-Instance** via benannter Mutex (auf macOS nicht vorhanden, hier
  ergänzt).
- **Esc** läuft über einen Tastatur-Hook, da `RegisterHotKey` keine
  Modifier-freien Shortcuts erlaubt (nur aktiv + kein offenes Menü).
- **Overlay** deckt den Virtual Screen ab (macOS: der Screen unter der
  Maus).
- **Auto-Update** ist bewusst nicht enthalten (Sparkle ist
  macOS-`.app`-spezifisch; die Einstellung wird gespeichert —
  siehe [PROJECT_PLAN.md](PROJECT_PLAN.md), Abschnitt „Scope").

## Tests

```powershell
cargo test                                   # Unit-Tests
target\release\tinyhands-win.exe --render-test out.png   # 37 Style-Panels
target\release\tinyhands-win.exe --e2e-test             # E2E (SendInput + Catcher)
target\release\tinyhands-win.exe --capture-test         # Capture-Modus (5 Erwartungen)
```

## Lizenz

MIT — Lizenztext in [LICENSE](LICENSE). Die Original-App **TinyHand**
(MIT, Copyright (c) 2026 Kamran Ahmed) ist die Referenz; alle Pointer-
Assets und Sounds stammen unverändert aus ihr. Neue Dokumentation mit
klaren Referenzen: dieses README, `docs/` und `PROJECT_PLAN.md`.
