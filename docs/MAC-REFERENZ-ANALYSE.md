# TinyHand macOS-Referenz — Analysebericht für die Windows-Portierung

Geanalysiert: `Toolbar.swift` (511), `PointerStyle.swift` (343), `HandMaker.swift` (394),
`AppKitHelpers.swift` (46), `E2ETest.swift` (151), `RenderTest.swift` (69) — dazu zur
Verifikation: `ArmView.swift`, `OverlayController.swift`, `Preferences.swift`, `Ink.swift`,
`InputTap.swift`, `main.swift`, Asset-Verzeichnis (36× `hand_*.png`).

## 1. Toolbar (`Toolbar.swift`)

### 1.1 Fenster-/Panel-Struktur
Drei borderless `NSPanel`s (alle: `canBecomeKey/Main=false`, `nonactivating`,
`isFloatingPanel`, `hidesOnDeactivate=false`, Alpha-Fade, `hasShadow`):

| Panel | Init-Größe | Hintergrund | Radius |
|---|---|---|---|
| Haupt-Panel | 300×56 px (→ `stack.fittingSize`) | `darkGlass(16)` | 16 px |
| Ink-Tray | 200×40 px (→ Fitting-Size) | `darkGlass(14)` | 14 px |
| Hint (`ignoresMouseEvents`) | 300×36 px (→ Fitting-Size) | `darkGlass(12)` | 12 px |

Alle: `level = screenSaver+1`, `collectionBehavior = [canJoinAllSpaces, stationary,
ignoresCycle, fullScreenAuxiliary]`. Buttons: `NSButton`-Subklasse mit
`acceptsFirstMouse → true` (Klick ohne Panel-Aktivierung).

### 1.2 UI-Struktur und Reihenfolge (links → rechts)
Horizontaler `NSStackView`, **Spacing 6 px**, **Insets 8/10/8/10** (top/left/bottom/right):

1. **Style-Buttons** in `Preferences.pinnedStyles`-Reihenfolge (aktueller Style wird
   angehängt, wenn nicht gepinnt). Je **40×40 px**, `cornerRadius 10`, Bild = 64×64-Thumbnail
   (Laser: synthetisches rotes Dot-Icon, siehe §6). Tooltip + Accessibility-Label =
   `style.title` (z. B. „Lavender toy“).
2. **Divider**: 1×24 px, weiß alpha 0.18.
3. **Ink-Button**: 40×40, Tooltip „Ink colour“, Bild = gezeichneter 64×64-Farbdot.
   Versteckbar über `Preferences.showInkButton` (Default true); dann Tray schließt,
   Panel wird per `resizeKeepingCenter` (Zentrum = (midX, minY)) neu platziert.
4. **Sound-Button**: 40×40, SF Symbol `speaker.wave.2.fill` (pointSize 15, medium),
   Tint weiß 0.85, Tooltip „Tap sound“.
5. **Exit-Button**: 40×40, SF Symbol `xmark`, Tooltip „Exit  (Esc)“ (2 Leerzeichen).
6. **Permission-Button** (Default hidden): Höhe **32 px**, Radius 10, Hintergrund
   `systemOrange` alpha 0.9, Icon `exclamationmark.triangle.fill` leading schwarz,
   Text „  Allow clicks & drawing  “ `systemFont 12 semibold` schwarz, Tooltip
   „TinyHand needs Accessibility permission to intercept clicks and draw“.

**Position**: horizontal zentriert (`screen.frame.midX − width/2`), vertikal
`screen.visibleFrame.minY + 14` → **14 px über der unteren Kante des sichtbaren
Bereichs** (über dem Dock). Screen-Wechsel: Release, `revealUntil = +1.5 s`,
Ink geleert, neu platziert.

### 1.3 Ink-Tray
9 Swatches (30×30, Radius 15), Spacing 2, Insets (5,6,5,6): match (Regenbogen-Dot-Icon),
red, orange, yellow, green, blue, purple, white, black. Auswahl-Highlight weiß 0.2.
Öffnet **8 px über der Panel-Oberkante**, zentriert über dem Ink-Button; Fade 0.12 s;
schließt nach Auswahl. `Toolbar.frame` für Pass-Through = `panel ∪ tray`, solange offen.

### 1.4 Hint
12 px über der Panel-Oberkante, zentriert; Spacing 14, Insets (9,16,9,16); Schlüssel
`12.5 semibold` weiß, Rest 12.5 weiß 0.7; Fade-in 0.2 s / out 0.3 s. First-Run
(Key `firstRunHintShown`): „Click to tap“, „Drag to draw“, optional
„Hold ⌥ to click for real“, „Esc to exit“ — 10 s sichtbar.

### 1.5 Verhalten
- **Hand wählen**: `OverlayController.pick` → `ArmView.setStyle`, `PointerStyle.saved`
  speichern, `toolbar.select` (Rebuild + Highlight **weiß 0.18**), Sound-Sync.
- **Laser-Dot**: identisch; Sound-Pref = `laserSound` (Default **false**) statt
  `handSound` (Default true).
- **Mute**: toggelt `soundOn`; Icon → `speaker.slash.fill`, Tint weiß 0.45; Tooltip
  dynamisch: „Tap sound on — click to mute“ / „Tap sound off — click to unmute“.
- **Exit**: `clearInk()` + `deactivate()` (Tap aus, Fenster aus, Toolbar out,
  Esc deregistriert, echter Cursor ein).
- **Permission**: `exit()` + `onNeedsPermission` (öffnet Accessibility-Einstellungen).
- Rebuild auf `Preferences.changed` und `CustomHands.changed`.

### 1.6 Auto-Hide-Logik (`OverlayController.updateZones`, pro Tick)
```
revealed = !drawing && (near || now < revealUntil || needsPermission)
```
- `near` = Toolbar-Frame **±80 px horizontal** ∪ Region **90 px darüber** ∪ **10 px darunter**.
- `revealUntil`: +3 s nach Activate, +10 s First-Run-Hint, +1.5 s Screen-Wechsel.
- `needsPermission` (Tap nicht installiert) → permanent sichtbar.
- **Während Zeichnen (`ink.isDrawing`) immer versteckt.**
- Revealed: `ignoresMouseEvents=false`, alpha→1 in 0.15 s. Hidden: alpha→0 in 0.35 s,
  `ignoresMouseEvents=true`; `hide()` zusätzlich `revealed=false`, Tray+Hint schließen,
  `orderOut`.

### 1.7 Ereignisse, die die Toolbar selbst schluckt
`inputTap.passThroughRects` = Menüleiste, offene Menüs (CGWindowList popUpMenu-Level),
**nur wenn `revealed`** zusätzlich der (vereinte) Toolbar-Frame. Mausedown/Up/Dragged
in diesen Rects: **unverändert durchgereicht** → gehen an das AppKit-Panel, weder an
die Hand noch an die App darunter. (Press in Menüleiste → `menuOpeningUntil = +1 s`.)
Nicht-revealt: Panel ignoriert Maus komplett, Tap schnappt alles (Down/Up → `nil`,
Drag → `mouseMoved`). Interact-Key: Event durchgereicht ohne den Modifier, Hand hält.
Scroll/Key-Events (außer Esc-HotKey) gehen immer an die App.

## 2. PointerStyle (`PointerStyle.swift`) + Rendering

### 2.1 Vollständige Style-Liste (36 Built-ins + Laser)
Format: `id (RawValue)` — Name — Ink. Asset = `hand_<id>.png` (alle 36 vorhanden).
`Ink.purple = sRGB(0.53, 0.33, 0.95) = #8754F2`, `Ink.red = sRGB(1.0, 0.16, 0.12) = #FF281E`.

| # | id | Name | Ink | | # | id | Name | Ink |
|---|---|---|---|---|---|---|---|---|
| 1 | `lavender` | Lavender toy | #8754F2 | | 19 | `pastel` | Pastel | #EE4F98 |
| 2 | `glove` | Cursor glove | #8754F2 | | 20 | `pixel` | Pixel | #1D1D21 |
| 3 | `coral` | Coral vinyl | #FF281E | | 21 | `lowpoly` | Low poly | #8754F2 |
| 4 | `plush` | Plush | #2F86F0 | | 22 | `knit` | Knit | #8754F2 |
| 5 | `robot` | Robot | #16A87A | | 23 | `skeleton` | Skeleton | #9A5E2C |
| 6 | `pink` | Bubblegum | #EE4F98 | | 24 | `astro` | Astronaut | #2F86F0 |
| 7 | `blue` | Sky | #2F86F0 | | 25 | `space` | Space | #FF281E |
| 8 | `mint` | Mint | #16A87A | | 26 | `monster` | Monster | #3E9E2E |
| 9 | `lemon` | Lemon | #F2B705 | | 27 | `water` | Water | #1597E5 |
| 10 | `black` | Midnight | #1D1D21 | | 28 | `lava` | Lava | #F0561D |
| 11 | `chrome` | Chrome | #6B7380 | | 29 | `grass` | Grass | #3E9E2E |
| 12 | `holo` | Holo | #8754F2 | | 30 | `cactus` | Cactus | #3E9E2E |
| 13 | `fuzzy` | Fuzzy | #8754F2 | | 31 | `choco` | Chocolate | #9A5E2C |
| 14 | `wood` | Wood | #9A5E2C | | 32 | `cloud` | Cloud | #2F86F0 |
| 15 | `marble` | Marble | #6B7380 | | 33 | `mech` | Mech | #F0561D |
| 16 | `terrazzo` | Terrazzo | #F0561D | | 34 | `neon` | Neon | #E0309A |
| 17 | `glass` | Glass | #1597E5 | | 35 | `leaf` | Leaf | #3E9E2E |
| 18 | `jelly` | Jelly | #A33FE6 | | 36 | `cookie` | Gingerbread | #9A5E2C |
| + | `laser` | Laser dot | #FF281E (kein Asset) | | + | `custom-xxxxxxxx` | Name aus hands.json | Ink aus hands.json |

### 2.2 Kategorisierung
Keine explizite Kategorie-Feld; drei Gruppen: **Built-in** (statische Tabelle oben),
**Custom** (`CustomHands.all` aus `hands.json`, id-Prefix `custom-`), **Laser**
(sonderbehandelt, `assetName = nil`). `allCases = builtIn + custom + [laser]`.
Die ersten 5 Built-ins (lavender/glove/coral/plush/robot) + laser sind
`defaultPinned` — das ist die einzige „Begruppung“.

### 2.3 Default + Persistenz
- Default-Style: **`lavender`** (`PointerStyle.saved` Fallback).
- Persistenz: UserDefaults `pointerStyle`; Legacy-Mapping `dot` → laser, `sunny` → coral.
- `defaultPinned = [lavender, glove, coral, plush, robot, laser]`;
  `Preferences.maxPinned = 8`.
- `title`: laser → „Laser dot“; custom → Name; built-in → Tabellentitel.
- `inkColor`: laser → `Ink.red`; custom → `Ink.hex(hands.json ink)`; built-in → Tabelle,
  Fallback `Ink.purple`.

### 2.4 HandAsset: Laden und Messung
Laden-Suche (1. Treffer gewinnt): `CustomHands.directory/<name>.png` → Bundle-Ressource
`<name>.png` → `exeDir/<name>.png` → `exeDir/assets/<name>.png` → CWD `assets/<name>.png`.
Cache: **LRU, max. 2 Assets** + separater Thumbnail-Cache (asynchrone Vorladung auf
Utility-Queue).

`measure(image)` — Alpha-Profilerung, Schwellwert **alpha > 128**:
- `top` = erste nicht-leere Zeile; `searchEnd = top + 0.45·h`;
  `maxW` = max. Pixelzahl in `[top, searchEnd)`.
- `fist` = erste Zeile nach `top` mit `count > 0.6·maxW`.
- `wrist` = erste Zeile nach `fist` mit `count < 0.35·maxW`.
- `rodW` = `count` bei `wrist + h/50`; `lastRow` = letzte nicht-leere Zeile.
- `handle` = erste Zeile ab `wrist + h/33` mit `count > 1.8·rodW`;
  `rodEnd = handle ?? lastRow`.
- Normalisiert (÷ h bzw. ÷ w): `handTop = max(0, top − 0.004·h)/h`, `tip = top/h`,
  `wrist`, `rodEnd`; `tipX` = Zeilen-Mitte bei `top + h/200`, `rodX` = Zeilen-Mitte bei
  `(wrist+rodEnd)/2`; `handMinX/handMaxX` über `[top, wrist)`; `aspect = w/h`.

### 2.5 Wie ein Style gerendert wird (`ArmView`)
Eine PNG liefert zwei CALayer mit `contentsGravity=.resize`, `contentsScale =
backingScaleFactor` (Default 2), `shadowOpacity`-Basis 0.38:
- `handLayer.contentsRect = (0, 1−wrist, 1, wrist−handTop)` → Hand-Teil des PNGs.
- `rodLayer.contentsRect = (0, 1−rodEnd, 1, rodEnd−wrist)` → Stick-Teil.
- `group.anchorPoint = (rodX, 0)` → Rotation um die Stick-Achse.

Pose pro `aim(cursor)` (View-Höhe = Screen-Höhe):
- **Grip-Punkt oberhalb des Screens**: `grip = (gripX, −0.12·H)`;
  `targetX = clamp(cursor.x + 0.30·W, 0.15·W, 1.05·W)`;
  Glättung `gripX += (targetX−gripX)·0.08`.
- **Hand-Länge**: `handPts = pointerSize·H·(1 − 0.06·press)`
  (`pointerSize` Default **0.13**, Range 0.08…0.20).
- Skalierung `s = handPts/(wrist−handTop)`; `widthPts = s·aspect`;
  `handTipPts = (wrist−tip)·s`; `tipOffX = (tipX−rodX)·widthPts`.
- **Stick-Länge**: `rodLen = max(0.05·H, √(reach² − tipOffX²) − handTipPts)`,
  `reach = |cursor − grip|`.
- **Rotation**: `aimAngle = atan2(cursor−grip)`;
  `tipAngle = atan2(rodLen + handTipPts, tipOffX)`; `rotation = aimAngle − tipAngle`.
- **Lift/Shadow**: `lift = 0.06·H·(1 − 0.8·press)`; Offset =
  `(lift·0.6, −lift)` rotiert um `−rotation`; Radius `max(1, lift·0.35) + 5·press`;
  Opacity `showShadow ? 0.26 + 0.02·press : 0`.
- Pose-Quantisierung (×100 gerundet): bei unveränderter Pose kein Rendering.
- **Display-Image**: Vor-Skalierung auf Vielfache von **64 px** passend zur Resthöhe
  (volle Höhe, wenn ≥ 90 %); nur bei Höhenwechsel neu berechnet.
- **Laser-Style**: roter Punkt `r = max(4, H·0.0038·handLenFrac/0.13)·(1+0.2·press)`,
  Kern `0.45·r` Farbe sRGB(1, 0.86, 0.82, 0.95), Glow: Shadow `Ink.red`, Opacity 1,
  Radius `r·(2.2+press)`, Offset 0, am Cursor.
- **Ink (Zeichnen)**: Strichbreite `max(3, 0.0055·H)`; Start erst nach **4 px**
  Verschiebung; Punkte < 1.5 px apart werden verworfen; CAShapeLayer, round
  Cap/Join, Schwarz-Shadow Opacity 0.18, Radius 1.5, Offset (1, −1.5). Bei
  `end()` Freeze: Bounding-Box + Padding, `shouldRasterize` mit Backing-Scale;
  Fade-out **0.6 s easeIn** nach `max(0.5, fadeSeconds)` (Default **3 s**);
  `fadeSeconds ≤ 0` → Strich bleibt permanent.
- Ink-Farbe: `Preferences.inkChoice.resolved(for: style)` — „Match the pointer“
  → `style.inkColor`, sonst feste Farbe (siehe §6).
- `pointerHidden`: Hand-Gruppe versteckt bei Laser-Style; Dot-Layer versteckt bei
  allen anderen (wechselt mit `normalCursor`/Menüs).

## 3. HandMaker (`HandMaker.swift`)

Zweck: Aus einem vom Nutzer gelieferten Cartoon-Hand-Bild (per KI-Prompt generiert, Template in
`HandMaker.prompt`) ein **valides Pointer-PNG** erzeugen (Hand + Stange auf
1024×1536-Canvas) und die dominante **Ink-Farbe** extrahieren.

### 3.1 Pipeline `make(from url)`
`CGImageSource` laden → `read` (Alpha erforderlich, ≥ 64×64) → `check` (7 Regeln) →
`compose` (Canvas + Stange) → `ink` (Farbextraktion). Ergebnis: `(CGImage, ink UInt32
0xRRGGBB)`. `write()` speichert PNG atomar.

### 3.2 Validierungsregeln (exakte Schwellwerte)
1. **Transparenz**: `alphaInfo ∈ {none, noneSkipFirst, noneSkipLast}` → Ablehnung
   („Save it as a PNG with transparency“). Kanten: 1-px-Rahmen um das Bild,
   alpha > 32 gezählt; Anteil fester Kanten-Pixel **> 2 %** → Ablehnung
   („Background isn't transparent / hand touches the edge“).
2. **Mindestgröße**: w ≥ 64 und h ≥ 64 (Fehlermeldung sagt „at least 512 pixels tall“ —
   Inconsistency in der Referenz!).
3. **Einzelobjekt**: Downsample-Grid (Step `max(1, min(w,h)/256)`, alpha > 128),
   4-verbundene Flood-Fill-Komponenten; größte Komponente **< 97 %** aller festen Zellen →
   Ablehnung („more than one thing in it“).
4. **Nicht leer**: Bounding-Box (alpha > 128) muss existieren.
5. **Aufrecht**: Aspect `bh/bw` muss **1.05…2.8** liegen.
6. **Größe**: BBox-Höhe **≥ 50 %** der Bildhöhe („Crop it closer“).
7. **Oben einzelner Finger**: Band `max(2, bh·8/100)` px unter BBox-Top; Finger-Span
   **≤ 40 %** der BBox-Breite.
8. **Unten flacher Handgelenks-Bund**: Span der unteren `max(2, bh·4/100)` Zeilen
   **≥ 20 %** der BBox-Breite.
9. **Kein Schatten/Glow**: Sampling Step 2; Pixel mit alpha 20–199 = „soft“, müssen
   **< 8 %** aller alpha > 20-Pixel sein.

### 3.3 Compose (1024×1536-Canvas)
- `handTop = 150`, `handHeight = 560`; `scale = min(560/bh, 700/bw)`
  (max. Handbreite 700 px).
- Hand so platziert, dass der **Handgelenk-Mittelpunkt auf x = 512** (Canvas-Mitte)
  liegt; `originTop = 150 − minY·scale`.
- **Stange**: Breite `clamp(54, 76, bw·scale·0.18)`; von `handBottom − 30` (30 px
  Überlappung unter der Hand) bis `y = 1462` (nahe Canvas-Unterkante);
  Corner-Radius `rodW/2`; horizontaler Gradient
  `#000000 → #121214 → #3A3A3E → #121214 → #000000`, Stops 0 / 0.22 / 0.45 / 0.75 / 1.

### 3.4 Ink-Extraktion
Sampling Step 3, nur alpha > 200, **Unpremultiply** (`r = rgba[i]/a`);
5×5×5-Farbbuckets; Score = `n · (0.25 + sat) · (1 wenn 0.12 < lum < 0.85 sonst 0.15)`,
`lum = 0.3r + 0.59g + 0.11b`, `sat = (hi−lo)/hi`. Start-Best: purple (0.53, 0.33, 0.95).
Nachwahl: wenn `hi−lo < 0.08` (grau) → fester Grau (0.42, 0.45, 0.5); wenn
`hi > 0.82` → auf 0.82 herunter skaliert. Ergebnis `0xRRGGBB`.

### 3.5 Custom-Hand-Verwaltung (`CustomHands`)
- Verzeichnis: Env `TH_HANDS_DIR` oder `~/Library/Application Support/TinyHand/Hands`.
- `hands.json`: `[{id, name, ink}]`, atomares Schreiben, Notification
  `TinyHandCustomHandsChanged`.
- `add(image, ink, name)`: id = `custom-` + UUID-8-Hex, PNG schreiben, Name getrimmt,
  leer → `„My hand N“`, sonst max. **16 Zeichen**.
- `remove(style)`: PNG + JSON-Eintrag entfernen, Asset-Cache leeren.
- `suggestedName`: Dateiname ohne Endung, `_`/`-` → Leerzeichen, erste 2 Wörter,
  max. 16 Zeichen, Ablehnung bei Prefix „chatgpt image“ → Fallback `„My hand N“`.

## 4. AppKitHelpers (`AppKitHelpers.swift`, 46 Zeilen)
- `NSView.removeFocusRings()`: rekursiv `focusRingType = .none` (keine Fokusringe im
  UI; wird auf Panel-Backgrounds aufgerufen).
- `NSVisualEffectView.darkGlass(radius)`: Material `.hudWindow`, Blending
  `.behindWindow`, State `.active`, Appearance `.vibrantDark`, Ecken-Maske Radius,
  dazu Tint-Layer **weiß 0.07 / alpha 0.62** mit 1-px-Border **weiß 0.12**
  (= der „Dark-Glass“-Look der Toolbar-Panel; maschinelle Farbäquivalente in §6).
- `roundCorners(radius)`: NSImage-Maske (2r+1-Quadrat, schwarzes Rounded-Rect),
  `capInsets = radius`, `resizingMode = .stretch`.

## 5. E2ETest + RenderTest

### 5.1 Aufruf (`main.swift`-Dispatch)
- `tinyhand --e2e-test` → `E2ETest.run()` (Exit 0).
- `tinyhand --render-test <outPath>` → `RenderTest.run(outPath)` (Default
  `/tmp/armtest.png`).
- Weitere CLI-Hilfen (für die Windows-Test-Strategie relevant):
  `--toolbar-test [out]` (+ `--hint`, `--ink`, `--needs-permission`) → PNG-Snapshots
  der Toolbar; `--make-hand <in> <out>` → HandMaker-CLI (`ok %06X` /
  `rejected: …` / `failed: …`, Exit 0/1); `--click-test` →
  `OverlayController().runClickTest()` (Timing-Benchmarks für Tick/Tap-Callbacks);
  `--ax-status [out]` → Accessibility/Trust-Diagnose; `--settings-test`,
  `--welcome-test` → Window-Snapshots.

### 5.2 E2ETest — Ablauf und erwartete Werte
Setup: `NSApplication` accessory + `finishLaunching`; Catcher-Fenster (borderless,
**520×360**, zentriert, Level `.statusBar`) mit `CatcherView`, die `mouseDown`
(clicks) und `scrollWheel` (scrolls) zählt; `CGEventSource(.hidSystemState)`;
`pump(seconds)` = manueller Run-Loop mit 5-ms-Event-Slices; `post(type, p)` =
CG-Events auf `.cghidEventTap` (HID-Ebene); Startpunkt = Screen-Mitte − 150 px
x (CG-Coordinates, y um primaryH flippt der Code selbst).

Sequenz (alle Werte per `print`, keine Test-Framework-Assertions):
1. `PointerStyle.saved = .lavender`; `OverlayController().activate()` →
   „tap installed: <bool>“ (erwartet: true).
2. `mouseMoved` → Start, pump 0.2 s, `state("before press")` druckt
   Maus-Position, HID-Button-State und `debugState`
   (`held=… downPoint=… drawing=… strokes=…`).
3. `leftMouseDown` → pump 0.1 s, `state("pressed")`.
4. **40× `leftMouseDragged`** entlang Sinuspfad (`x += 6k`, `y += 30·sin(k/6)`),
   je pump 0.016 s → `state("dragged")` (erwartet: `drawing=yes`,
   `strokes=1` — eine Ink-Stroke für den ganzen Drag).
5. `leftMouseUp` bei Start + 240 px → pump 0.2 s, `state("released")`.
6. **5× Scroll-Ticks** (`scrollWheelEvent2`, line-units, wheel1=−2, je pump 0.03 s) →
   druckt „scroll ticks … that reached the app (of 5)“ (erwartet: **5** — Scroll
   geht immer an die App, auch über das Overlay).
7. **Plain-Click** (down+up ohne Bewegung, pump 0.05/0.2 s) → `state("plain
   click")` + „plain click added strokes:“ (erwartet: **0** — die 4-px-Drag-Schwelle
   darf keinen Stroke erzeugen).
8. **Toolbar-Laser-Click**: `overlay.toolbarButtonCenter(.laser)` (Screen-Mitte des
   Laser-Buttons, y um primaryH geflippt) → `mouseMoved`, pump 0.2 s, down, up,
   pump 0.4 s → druckt „style after clicking the toolbar's laser button:“
   (erwartet: **`laser`**) und „clicks that leaked to the catcher window:“
   (erwartet: **0** — der Pass-Through-Rect der Toolbar hält den Click von der App
   fern).
9. **Stall-Test**: `overlay.resetTapWait()`; Detached Thread postet 3 Clicks
   (je 400 ms gedrückt, 30 ms Pause) während der Main-Thread **2 s** freeze;
   danach: `CGGetEventTapList` → Tap-Latenz (avg/max µs) des eigenen Taps,
   `overlay.tapMaxWaitMs` (längste Wartezeit eines Clicks bis zum Tap-Callback)
   und „clicks that leaked during the stall:“ (erwartet: **0** — Events werden
   gecacht, nicht verloren).
10. **Esc**: CG-Key-Event `virtualKey 0x35` down+up → „active after Esc:“
    (erwartet: **false** — HotKey beendet das Overlay).
11. Cleanup: `deactivate()`, Style restaurieren, Catcher aus, Maus zurückschleppen.

Charakter: **print-basiert** (Mensch/CI liest die Labels), erfordert
Accessibility-Permission; prüft End-to-End: Tap-Installation, Press/Drag/Release,
Ink-Stroke-Zählung, Scroll-Passthrough, Click-Passthrough zum App-Fenster,
Toolbar-Klick-Isolation, Event-Auslieferung bei gefrorenem Main-Thread,
Esc-Deaktivierung.

### 5.3 RenderTest — Ablauf
`run(outPath)`: Panel-Größe **420×560** pro Style; `styles = PointerStyle.allCases`
(36 Built-ins + Laser [+ Custom]); Canvas `420·count × 560` (DeviceRGB,
premultiplied). Pro Style i:
- Hintergrund sRGB(0.93, 0.94, 0.92) gefüllt;
- `ArmView(frame: 420×560)`, `setStyle(style)`;
- `um Env TH_RESTING`: `press()` + `held = true` (sonst Ruhe-Pose);
- **Ink-Ellipse**: 60 Schritte eines vollen Kreises um Zentrum
  `(target.x+40, target.y−8) = (230, 372)` mit Radien 40/32 px, `begin` am ersten
  Punkt (Breite `inkWidth`), `extend` weiter, am Ende `extend(to: target)`
  (`target = (190, 380)`); bei `TH_RESTING` stattdessen `ink.clear()`;
- `aim(cursor: target)`, dann `view.layer?.render(in: ctx)` (CALayer → CGContext);
- **Marker**: 6×6 px gelbes Ellipse (sRGB 0.95/0.8/0.1) bei `target` — außer
  Laser-Style oder Env `TH_NO_MARKER`;
- `saveGState`/`restoreGState` pro Panel.

Ausgabe: PNG nach `outPath`, Print „rendered <outPath> WxH“. Exit-Codes: 3
(keine CGContext), 4 (kein Bild), 5 (keine PNG-Daten).

Zweck: **visuelle Regression** — alle Styles in identischer Pose (gedrückt, mit
Ink-Loop, Cursor auf target) nebeneinander in einem Streifen; dient dem
Abgleich Hand-Position/Stick-Länge/Rotation/Ink-Farbe über alle Styles.

## 6. Konstanten (vollständige Liste)

### 6.1 Toolbar
| Konstante | Wert |
|---|---|
| Button-Größe (Style/Ink/Sound/Exit) | 40×40 px, Corner-Radius 10 |
| Swatch-Größe (Ink-Tray) | 30×30 px, Corner-Radius 15 |
| Permission-Button | Höhe 32 px, Radius 10, orange alpha 0.9 (`#FF9500`-Basis), Text 12 semibold |
| Stack-Spacing / Insets (Haupt-Panel) | 6 px / (8, 10, 8, 10) |
| Tray-Spacing / Insets | 2 px / (5, 6, 5, 6) |
| Hint-Spacing / Insets | 14 px / (9, 16, 9, 16) |
| Panel-Größen (init) | 300×56 (Haupt), 200×40 (Tray), 300×36 (Hint) |
| Position | horizontal zentriert; 14 px über `visibleFrame.minY` (Screen-Unten) |
| Glas-Tint | weiß 0.07 / alpha 0.62 → `#9E121212`; Border 1 px weiß 0.12 → `#1FFFFFFF` |
| Radien | 16 (Haupt), 14 (Tray), 12 (Hint) |
| Divider | 1×24 px, weiß 0.18 (`#2EFFFFFF`) |
| Highlight aktiv | weiß 0.18 (`#2EFFFFFF`); Swatch-Auswahl weiß 0.2 (`#33FFFFFF`) |
| SF-Symbols | pointSize 15 medium; Tint an 0.85 (`#D9FFFFFF`) / aus 0.45 (`#73FFFFFF`) |
| Fades | Show 0.15 s, Hide 0.35 s, Tray 0.12 s, Hint in 0.2 s / out 0.3 s |
| Auto-Hide | Proximity ±80 px h / +90 px ob / +10 px un; reveal 3 s / 10 s (Hint) / 1.5 s (Screen) |
| Ink-Dot-Icon | 64×64, r=13, Schatten r=14.5 Offset(−1.5, −2.5) alpha 0.35, Highlight weiß 0.35 (0.7r × 0.5r) |
| Laser-Icon | Glow rot 0.55→0 (Inset 14), Dot r=7, Core 6 px sRGB(1, 0.86, 0.82, 0.95) |
| Fonts | Permission 12 semibold; Hint 12.5 semibold/regular; sonst SF-Symbols 15 |

### 6.2 Rendering / ArmView
| Konstante | Wert |
|---|---|
| `pointerSize` | Default 0.13, Range 0.08…0.20 (Anteil Screen-Höhe) |
| Grip | `gripLeanFrac 0.30`, `gripDepthFrac 0.12` (oberhalb Screen-Top), `gripFollow 0.08` |
| Stick | `minRodFrac 0.05` (Mindestlänge × Screen-Höhe) |
| Lift | `liftFrac 0.06` × (1 − 0.8·press) |
| Press-Scaling | Hand-Länge ×(1 − 0.06·press); Press-Relaxation-Faktor 0.18 pro Tick |
| Shadow | Opacity 0.26 + 0.02·press; Radius max(1, lift·0.35) + 5·press; Offset (lift·0.6, −lift) rotiert −rotation; Basis 0.38 |
| Laser | r = max(4, H·0.0038·sizeFrac/0.13)·(1+0.2·press); Kern 0.45r; Glow r·(2.2+press) |
| Pose-Quantisierung | 1/100 (×100 gerundet), gleich → kein Render |
| Display-Image-Step | 64 px; volle Höhe ab ≥ 90 % |
| Ink | Breite max(3, 0.0055·H); Drag-Schwelle 4 px; Punkt-Dedup 1.5 px; Shadow 0.18/1.5/Offset(1,−1.5); Fade 0.6 s easeIn nach max(0.5, fadeSeconds), fadeSeconds-Default 3 |
| Tick-Raten | Busy 120 Hz (1/120 s), Idle 20 Hz (1/20 s), Idle nach 0.5 s Stillstand |

### 6.3 Farben (Hex)
| Farbe | Hex | Verwendung |
|---|---|---|
| Ink.purple | #8754F2 | Default-Ink, lavender/glove/holo/fuzzy/lowpoly/knit |
| Ink.red | #FF281E | coral, space, Laser, Laser-Glow |
| #2F86F0 | – | plush, blue, astro, cloud |
| #16A87A | – | robot, mint |
| #EE4F98 | – | pink, pastel |
| #F2B705 | – | lemon |
| #1D1D21 | – | black, pixel; InkChoice black |
| #6B7380 | – | chrome, marble |
| #9A5E2C | – | wood, skeleton, choco, cookie |
| #F0561D | – | terrazzo, lava, mech |
| #1597E5 | – | glass, water |
| #A33FE6 | – | jelly |
| #3E9E2E | – | monster, grass, cactus, leaf |
| #E0309A | – | neon |
| #FF8A00 | – | InkChoice orange |
| #FFCC00 | – | InkChoice yellow |
| #30C25A | – | InkChoice green |
| #0A84FF | – | InkChoice blue |
| #FFFFFF | – | InkChoice white |
| #000000/#121214/#3A3A3E | – | Stangen-Gradient (Stops 0/0.22/0.45/0.75/1) |
| sRGB(1, 0.86, 0.82, 0.95) = #FFDBD1@0.95 | – | Laser-Core |
| #9E121212 / #1FFFFFFF | – | Glas-Tint / -Border |
| #2EFFFFFF / #33FFFFFF | – | Highlights |
| #EDEFEA | – | RenderTest-Panel-Hintergrund |
| #FFCC19 | – | RenderTest-Marker |
| #292929 (weiß 0.16) | – | Snapshot-Hintergrund |
| #F2F2F2 (weiß 0.95) | – | E2E-Catcher-Hintergrund |

### 6.4 Persistenz-Keys & Defaults (UserDefaults)
| Key | Default |
|---|---|
| `pointerStyle` | lavender (Legacy: dot→laser, sunny→coral) |
| `pinnedStyles` | [lavender, glove, coral, plush, robot, laser]; max 8 |
| `pointerSize` | 0.13 (Range 0.08…0.20) |
| `showShadow` | true |
| `fadeSeconds` | 3 (≤0 → permanent) |
| `sound.hands` / `sound.laser` | true / false |
| `tapSound` | thock (Optionen: boop, click, pop, squeak, thock, wood) |
| `interactKey` | option (option/command/control/off) |
| `interactKeepsHand` | false |
| `inkChoice` | match (sonst red/orange/yellow/green/blue/purple/white/black) |
| `showInkButton` | true |
| `firstRunHintShown` | false |
| `shortcut.toggle` / `shortcut.clear` | ⌃⌥H / ⌃⌥X |

## 7. Windows-Mapping

### 7.1 Toolbar → Win32/Direct2D
- **Fenster**: top-level `WS_POPUP` mit `WS_EX_LAYERED | WS_EX_TOPMOST |
  WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` (kein Taskbar-Eintrag, keine Aktivierung —
  Äquivalent zu `nonactivating` + `acceptsFirstMouse`). „Über allem“ über
  `SetWindowPos(HWND_TOPMOST)`; für Fullscreen-Überschreitung bei Bedarf DWM-
  `DWMWA_EXTENDED_FRAME_BOUNDS`/Composition-Trick, für v1 reicht TOPMOST.
- **Rendering**: eine `D2D1_HwndRenderTarget` (transparenter Hintergrund,
  `D2D1_WINDOW_BACKGROUND_TRANSPARENT`). Der Glass-Look als D2D1-Fill:
  #9E121212 auf rounded-rect-Pfad (Radius 16/14/12), 1-px-#1FFFFFFF-Border.
  (Windows-11-Option: `DWMWA_SYSTEMBACKDROP_TYPE` Acrylic unter dem D2D1-Raster —
  Fallback: statische Tint.)
- **Buttons**: keine nativen Controls; ein selbst gezeichneter Streifen (40×40,
  Radius 10, Spacing 6, Insets 8/10), Hit-Testing in `WM_LBUTTONDOWN`/`WM_MOUSEMOVE`;
  Hover/Auswahl = weiß-0.18-Overlay (D2D1-Rounded-Rect). Tooltips via
  `TrackMouseEvent` + eigener Tooltip-Panel oder `ToolTipControl`.
- **Thumbnails**: PNG via WIC (`IWICBitmapDecoder`) → `ID2D1Bitmap`; 128/64-px-
  Crops wie bei `HandAsset.thumbnail`.
- **Auto-Hide**: identische Formel `revealed = !drawing && (near || now < revealUntil
  || needsPermission)`; Proximity ±80/90/10 px; Revealing per 8-ms-`WM_TIMER`
  (Busy) — Fade via `SetLayeredWindowAttributes` Alpha 0↔255 (150/350 ms) oder
  D2D1-Transparenz-Animation. Position: Work-Area-Mitte horizontal, 14 px über
  `SystemParametersInfo(SPI_GETWORKAREA)`-Unterkante.
- **Ink-Tray/Hint**: weitere Layered-Popup-Fenster (8 bzw. 12 px über der
  Toolbar-Oberkante, zentriert; Hint ohne Eingabe: `WS_EX_TRANSPARENT |
  WS_EX_LAYERED | WS_EX_NOACTIVATE`).
- **Pass-Through**: die Low-Level-Maus-Hook (`WH_MOUSE_LL`) muss die
  `passThroughRects` (Menüleiste via `GetSystemMetrics(SM_CYCAPTION)`/Taskbar-Rect,
  offene Popups via `EnumWindows`, Toolbar-Frame nur wenn revealed) kennen: darin
  → Hook liefert `CALL_NEXT_hookProc` ohne Hand-Aktion; daran ist nichts
  AppKit-spezifisch, die Logik wird 1:1 übernommen.

### 7.2 Styles/Assets
- **Asset-Format: PNG (RGBA 8-bit, transparente), identische 37 Dateien**
  (`hand_<id>.png` + Laser ohne Asset). Die Referenz lädt bereits aus
  `exeDir/assets/` — Windows nutzt exakt das Verzeichnis neben der EXE.
  (WIC dekodiert PNG nativ; kein anderes Format nötig, kein DDS/BMP.)
- **Messung** (`HandAsset.measure`): 1:1 portierbar — WIC in Bgra32 konvertieren,
  dieselben Alpha-Profile (Schwellwert >128, Fist >0.6·maxW, Wrist <0.35·maxW,
  Handle >1.8·rodW, Bänder 8 %/4 %, Aspect 1.05–2.8, BBox ≥50 %, Finger ≤40 %,
  Bottom ≥20 %, Soft <8 %, Kanten ≤2 %, Komponente ≥97 %, min 64×64).
  Normale Koordinaten (y-runten) auf der WIC-Pixelmatrix direkt — das
  Mac-`CGImage`-System ist hier schon pixelbasiert.
- **Ink-Extraktion** (HandMaker): identisches Bucket-Verfahren auf WIC-Bgra32
  (Achtung BGR-Reihenfolge, Unpremultiply `r = B[i]/a`), Score/Clamp-Regeln wie §3.4.
- **Custom Hands**: `%APPDATA%\TinyHands\Hands\` (+ `hands.json`, Schema
  `[{id, name, ink}]` unverändert) und `TH_HANDS_DIR`-Override behalten.

### 7.3 ArmView → Direct2D
- `ID2D1HwndRenderTarget` im Overlay-Fenster (borderless topmost, Work-Area-groß,
  `WS_EX_TRANSPARENT` für alle Nicht-Toolbar-Bereiche).
- **Hand + Stange aus einer Bitmap**: zwei `DrawImage`-Aufrufe mit `srcRect`
  (aus den normalisierten `contentsRect`-Werten), Transform =
  `Translate(grip) · Rotate(rotation, um Anchor (rodX, 0)) · Scale(s)` als
  `D2D1_MATRIX_3X2_F`. Pose-Formeln (Grip/Lean/Follow/Rod/Tip/Rotation/Lift)
  unverändert — sie sind rendering-agnostisch.
- **Schatten**: D2D1-`GaussianBlur`-Effect auf dunkler Bitmap-Kopie, Offset
  (lift·0.6, −lift) rotiert, Radius/Opacity wie §6.2; oder GDI+-Shadow bei
  Performance-Problemen.
- **Laser**: gefüllte Ellipse + radiales Glow (GaussianBlur oder Radial-Gradient),
  Core #FFDBD1@0.95, am Cursor.
- **Ink**: D2D1-`ID2D1Path` mit demselben Mittenpunkt-Quadraten-Glättungsalgorithmus,
  round Caps/Joins, Breite max(3, 0.0055·H), 4-px/1.5-px-Schwellen; bei End →
  Freeze in Offscreen-Bitmap, Fade 0.6 s ease-in nach fadeSeconds (Timer-gesteuert),
  `fadeSeconds ≤ 0` → persistent.
- **Tick-Raten** wie auf macOS: Busy 8 ms / Idle 50 ms, Idle nach 0.5 s Stillstand.

### 7.4 Tests auf Windows
- **RenderTest**: offscreen `ID2D1RenderTarget` (420×560-Panel pro Style, identisches
  Layout: Hintergrund #EDEFEA, gedrückte Pose, Ink-Ellipse um (230,372), Marker
  #FFCC19 bei (190,380) außer Laser), WIC-PNG-Encoding nach `outPath`;
  `TH_RESTING`/`TH_NO_MARKER`-Env-Flags behalten; Exit-Codes 3/4/5 für
  Kontext-/Bitmap-/PNG-Fehler. Dient wie auf macOS als visueller Abgleich (optional:
  Pixel-Hash-Assertion für CI).
- **E2ETest**: `SendInput` (MOUSEEVENTF_ABSOLUTE) statt CGEvent; Catcher-Fenster
  520×360, das `WM_LBUTTONDOWN`/`WM_MOUSEWHEEL` zählt. Testsequenz 1:1:
  activate → move → press → 40× drag (Sinuspfad) → release → 5× Scroll (Erwartung 5)
  → Plain-Click (Erwartung 0 Strokes) → Laser-Toolbar-Click (Erwartung Style
  `laser`, 0 Leaks in Catcher) → Stall-Test (3 Clicks bei 2-s-UI-Freeze; Erwartung
  0 Leaks + messbare Hook-Wartezeit; auf Windows statt `CGGetEventTapList`
  Self-Measurement: Zeitstempel vor `SendInput` vs. Hook-Lieferung) → Esc (VK_ESCAPE,
  Erwartung `isActive == false`). Für CI: Assertions mit Exit-Code 0/1 (CTest oder
  schlicht `assert` + Console-Print statt nur Print).
- **Toolbar-Snapshot**: `PrintWindow(PW_RENDERFULLCONTENT)` bzw. Offscreen-D2D1-
  Render → PNG (äquivalent zu `--toolbar-test` mit `--hint`/`--ink`).
- **Make-Hand-CLI**: `--make-hand <in> <out>` via WIC-Decode → dieselbe
  Validierung/Compose → WIC-PNG-Encode; Ausgabe `ok %06X` / `rejected: …`,
  Exit 0/1 (wie Referenz).

**Zusammenfassung**: Alles an UI-Geometrie, Auto-Hide-Formel, Pass-Through-Logik,
Messregeln und Testsequenzen ist 1:1 übertragbar; die AppKit-/Core-Grafik-Schicht
wird durch Win32-Layered-Windows + Direct2D ersetzt, Assets bleiben unveränderte
PNG-Dateien.
