# TinyHand macOS – Analysebericht für die Windows-Portierung

Referenzdateien (vollständig analysiert): `OverlayController.swift` (591 Zeilen), `InputTap.swift` (195), `CursorHider.swift` (139), `Ink.swift` (128), `ArmView.swift` (254), `AppDelegate.swift` (261).

## 1. Overlay-Fenster (OverlayController)

### 1.1 Window-Klasse und -Eigenschaften

Die Window ist eine **eigene NSWindow-Subklasse** (`OverlayWindow`, *keine* NSPanel), die nur zwei Overrides hat: `canBecomeKey = false` und `canBecomeMain = false` — das Fenster übernimmt nie die Tastatur-Fokus und wird nie „Main"-Fenster.

| Eigenschaft | Wert | Zweck |
|---|---|---|
| `styleMask` | `.borderless` | keine Titelleiste/Rahmen |
| `backing` / `defer` | `.buffered` / `false` | sofortiger Backing-Store |
| `isOpaque` | `false` | |
| `backgroundColor` | `.clear` | transparente Hintergrund |
| `hasShadow` | `false` | kein Fenster-Schatten |
| `ignoresMouseEvents` | `true` (Default) | alle Mouse-Events gehen durch zum darunterliegenden Fenster — wird aber dynamisch getoggelt (s. u.) |
| `isReleasedWhenClosed` | `false` | Fenster-Objekt überlebt `orderOut` |
| `level` | `NSWindow.Level.screenSaver.rawValue + 2` ≈ **1002** | über allen normalen Fenstern, über Menüleiste (24) und Popups (10) — das Overlay bedeckt auch die Menüleiste optisch |
| `collectionBehavior` | `[.canJoinAllSpaces, .stationary, .ignoresCycle, .fullScreenAuxiliary]` | in allen Spaces sichtbar, folgt Mission Control nicht, im Cmd-`-Zyklus ausgeschlossen, funktioniert neben Fullscreen-Apps |
| Content-View | `ArmView` (ganzer Screen) | Arm + Ink + Laser-Punkt |

**Dynamisches `ignoresMouseEvents`:** In `tick()` wird pro Frame berechnet:
`catchMouse = overDock && tapInstalled && !normalCursor && !interactHeld`.
Nur wenn `catchMouse` sich ändert, wird `ignoresMouseEvents` umgeschaltet (also `false` genau über der Dock-Area). Zweck: Wenn der Cursor über der Dock liegt, nimmt das Overlay die Mausevents selbst auf, damit die Dock keine Hover-/Cursor-Reaktionen auslöst (Zusammenarbeit mit `CursorHider.reassert(fighting:)`, s. §5.4).

### 1.2 Größe und Position relativ zum Screen

- Rahmen = **exakt der `frame` des Screens, auf dem die Maus steht** (`currentScreen()` = erster Screen, dessen frame die Maus enthält; Fallback `NSScreen.main`, dann `screens.first`).
- Initialisierung: Frame von `NSScreen.main ?? screens.first`, Fallback-Default **1440×900** (falls kein Screen gefunden).
- Das Overlay ist **single-Screen**: Es deckt immer nur den einen Screen unter der Maus vollständig ab und „springt" mit der Maus zwischen Screens (§1.3).

### 1.3 Verhalten bei Monitor-Änderungen

In `tick()` wird jede Frame gegen `currentFrame` geprüft. Bei `currentFrame != screen.frame`:
1. `currentFrame` wird auf den neuen Screen gesetzt.
2. Falls das Fenster bereits einmal platziert war (`moving == true`): `release()` wird aufgerufen (aktiven Strich enden lassen, `held`/`downPoint` zurücksetzen) und `revealUntil = now + 1.5 s` (Toolbar blinkt kurz auf).
3. Immer: `armView.ink.clear()` — **alle Tinte wird gelöscht**.
4. `window.setFrame(screen.frame, display: false)` — das Fenster springt auf den vollen Frame des neuen Screens.
5. `armView.frame` = neue Größe; `toolbar.place(on: screen)` — Toolbar wird neu platziert.

### 1.4 Lebenszyklus

**`activate()`** — Aufrufreihenfolge, Guards inklusive:
- Guard: schon aktiv → nur `inputTap.isInstalled` zurückgeben. Guard: `AXIsProcessTrusted()` false → `onNeedsPermission()` (Welcome-Fenster), `false` zurück.
- `isActive = true`, `currentFrame = nil`, Tap-Sound warmen (`tapSound.warm()`).
- `CursorHider.hide()`, erster `tick()`, `window.orderFrontRegardless()`.
- Busy-Timer starten: 120 Hz (s. §1.5).
- `ProcessInfo.beginActivity(.userInitiated, .latencyCritical)` — Schlaf-Verhinderung + Latenz-Kritikalität.
- `inputTap.install()`, `interactKey` setzen, `inputTap.setActive(installed)`.
- Toolbar auf den Screen platzieren, `setNeedsPermission(!installed)`, `toolbar.show()`, `revealUntil = now + 3 s`.
- Erster Lauf (UserDefaults-Schlüssel `firstRunHintShown`, einmalig): Hint „Click to tap / Drag to draw / (Hold ⌥ to click for real) / Esc to exit", `revealUntil = +10 s`, Hint nach 10 s automatisch ausgeblendet.
- Esc-Hotkey registrieren, `onActiveChanged()` (→ Menubar-Icon aktualisieren).

**`deactivate()`**: Timer + Idle-Monitore stoppen, `inputTap.setActive(false)`, `endActivity`, `held = false`, `downPoint = nil`, `ink.clear()`, `ignoresMouseEvents = true`, `window.orderOut`, Toolbar ausblenden, `normalCursor`/`pointerHidden` zurücksetzen, `passThroughRects` leeren, Esc-Hotkey entfernen, `ownMenuOpen = false`, `CursorHider.show()`, `onActiveChanged()`.

**`exit()`** = `clearInk()` + `deactivate()` (Pfad über Esc, Menü, Settings/Welcome/Updates öffnen).

**`toggle()`**: `isActive ? deactivate() : activate()`.

### 1.5 Tick-Loop und Pace-Regelung

`tick()` läuft als `Timer` auf `RunLoop.main` im `.common`-Modus und macht pro Durchlauf:
Screen-Wechsel-Check (§1.3) → Mouse-Bewegung merken (`stillSince`) → `updateZones()` (§2.5) → Dock-Logik (`overDock`, `catchMouse`-Toggle) → `CursorHider.reassert(fighting:overDock, urgent: urgent)` (`urgent = interactHeld || menuHover || now < guardCursorUntil`) → `checkPermission()` (1-s-Polling, §6.6) → `armView.aim(cursor: lokale Mausposition)` → falls `downPoint == nil`: `updatePace(busy:)` und Ende; sonst: **Button-State-Polling** (`CGEventSource.buttonState(hidSystemState, .left)`) als Sicherheitsnetz (s. §2.7) und `drag()`.

**Pace**:
- Busy: **120 Hz** (`busyInterval = 1.0/120.0 s` ≈ 8,33 ms).
- Idle: **20 Hz** (`idleInterval = 1.0/20.0 s` = 50 ms), abgestuft nach **0,5 s** (`idleAfter`) ohne Mouse-Bewegung **und** ohne Button-Down **und** ohne `armView.isSettling` **und** ohne `ink.isDrawing` **und** ohne Busy-Bedingung (Dock/Hover/Settling).
- Aufwachen aus Idle: Mouse-Bewegung, Button-Event (`noteButtonEvent()` → `wake()`), Drag, oder `NSEvent`-Global-/Local-Monitore für `[.mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .leftMouseDown, .rightMouseDown, .otherMouseDown, .flagsChanged]`.

### 1.6 Konstanten (OverlayController)

| Konstante | Wert |
|---|---|
| Busy-Interval | 1/120 s ≈ 8,33 ms |
| Idle-Interval | 1/20 s = 50 ms |
| Idle nach | 0,5 s |
| Fallback-Screen | 1440 × 900 px |
| Window-Level | screenSaver + 2 ≈ 1002 |
| Menu-Scan slow / fast | 0,25 s / 0,05 s |
| „recent button event" | 2 s |
| `menuOpeningUntil` | 1 s |
| `revealUntil` (aktiv) / (Screen-Wechsel) / (First-Run-Hint) | 3 s / 1,5 s / 10 s |
| Hint auto-hide | 10 s |
| Toolbar-Nähezone | Frame `insetBy(dx:-80, dy:0)` ∪ `offsetBy(dy:90)` ∪ `insetBy(dy:-10)` |
| Menüleiste-Höhe | `max(24, frame.maxY − visibleFrame.maxY)` |
| Menüleiste-„unter"-Zone | 40 px unter der Menüleiste (Menu-Scan-Auslöser) |
| Permission-Polling | 1 s |
| `guardCursorUntil` nach ⌥-Up | 2 s |

### 1.7 Zustandsmaschine (Fenster)

| Zustand | Ein | Transitionen |
|---|---|---|
| OFF | App-Start, `deactivate()` | `toggle()` + `AXIsProcessTrusted()` → ON (aktiv); ohne Trust → Welcome-Fenster, bleibt OFF |
| ON (aktiv) | `activate()` | Esc / Tray-Toggle / Menü / Settings-Öffnen → OFF; Monitor-Wechsel → bleibt ON, Fenster wird neu geframed + Ink.clear + `release()` (s. §1.3) |

```
OFF ──toggle (trusted)──▶ ON ──Esc/Tray/Menü──▶ OFF
                            │
                            └──Screen-Wechsel──▶ ON (neu geframed, Ink geleert)
```

## 2. Klick- und Eingabe-Logik (InputTap + OverlayController)

### 2.1 Tap-Konfiguration

`CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap)` — **session-level Tap, am Kopf der Kette, aktiv** (d. h. er darf Events schlucken und ändern).

**Event-Maske (9 CGEventTypes):**

| CGEventType | Raw | Rolle im Tap |
|---|---|---|
| `leftMouseDown` | 1 | geschluckt → „Tiny-Tap" (Arm-Press + Sound) |
| `leftMouseDragged` | 2 | Callback + **Umschreiben auf `mouseMoved`** (Raw 7) |
| `leftMouseUp` | 3 | geschluckt → Release |
| `rightMouseDown` | 4 | geschluckt (wie links) |
| `rightMouseDragged` | 5 | umgeschrieben auf `mouseMoved` (kein Callback) |
| `rightMouseUp` | 6 | geschluckt |
| `otherMouseDown` | 25 | geschluckt (weitere Maustasten) |
| `otherMouseDragged` | 26 | umgeschrieben auf `mouseMoved` |
| `otherMouseUp` | 27 | geschluckt |

Zusätzlich behandelt: `tapDisabledByTimeout` (20) und `tapDisabledByUserInput` (21).

Der Tap läuft auf einer **dedizierten Thread** („TinyHand event tap", QoS `.userInteractive`) mit `CFMachPortCreateRunLoopSource` im `.commonModes`; er wird **erst nach Installation deaktiviert erstellt** und mit `setActive(true)` aktiviert. Alle Callbacks werden über `DispatchQueue.main.async` in den Main-Thread gepusht — der Tap-Thread selbst macht nur O(1)-Arbeit (Flag-Checks, `passThroughRects`-Lookup), daher ist ein Timeout unwahrscheinlich, falls doch: sofort re-Enable.

### 2.2 Entscheidungsreihenfolge pro Event (`handle`)

| Schritt | Bedingung | Aktion | Ergebnis |
|---|---|---|---|
| 1 | jedes Event | Latenz messen (`maxWaitMs`, nur wenn < 600 s) | Diagnostik (max. Delay Event-Timestamp → Tap-Callback) |
| 2 | `tapDisabledByTimeout` / `tapDisabledByUserInput` | wenn aktiv: Tap sofort wieder aktivieren | Durchreichen |
| 3 | Tap inaktiv | – | Durchreichen |
| 4 | Button-Down (L/R/O) **und** Interact-Key (⌥) in `event.flags` **oder** in `CGEventSource.flagsState(.hidSystemState)` | `interactPress = true`, `onInteractDown` (Main) | weiter mit Schritt 5 |
| 5 | `interactPress` aktiv | Interact-Key **aus `event.flags` entfernen**; bei jedem Mouse-Up: `interactPress = false` + `onInteractUp` | **Durchreichen** — „realer Klick" ohne ⌥-Modifier |
| 6 | Button-Down + Position in `passThroughRects` | `passingThrough = true`, `onPassThroughPress(position)` | weiter mit Schritt 7 |
| 7 | `passingThrough` | bei jedem Mouse-Up: `passingThrough = false` | Durchreichen |
| 8 | Button-Down (L/R/O) | `onMouseDown` (Main) | **Schlucken** (Callback liefert `nil`) |
| 9 | Button-Up (L/R/O) | `onMouseUp` (Main) | **Schlucken** |
| 10 | Drag (L/R/O) | bei `leftMouseDragged`: `onLeftDragged` (Main); dann `event.type := mouseMoved` | Durchreichen **als `mouseMoved`** — die App sieht nur Cursor-Bewegung, keine Button-Drag-Events |
| 11 | alles andere | – | Durchreichen |

Reihenfolge ist entscheidend: Interact-Key-Check **vor** Pass-Through-Check (ein ⌥-Klick in der Menüleiste ist trotzdem ein realer Klick), Pass-Through **vor** Schlucken.

### 2.3 Was ein Tap macht („Hand an der Klickposition")

Die Hand erscheint **nicht** an der Klickposition — sie folgt dem Cursor in jedem Tick (`aim()`, §4.3). Ein Tap löst nur die **Press-Animation** der bereits aimierten Hand aus:

- `onMouseDown`: `armView.press()` (`pressAmount = 1` → Hand schrumpft 6 %, Lift sinkt 80 %, Schatten wird kräftiger), `held = true`, Tap-Sound abspielen, First-Run-Hint ausblenden, `downPoint = Mausposition`, `dragEvents = 0`, Log, `noteButtonEvent()` (→ 120 Hz).
- Down + Up ohne ≥ 4 pt Bewegung: `release()` → `held = false`, `downPoint = nil`, `ink.end()` ist ein No-Op (kein Strich begonnen).
- Der Klick kommt **nie** bei der App darunter an (geschluckt, Schritt 8/9).

### 2.4 „Hold and drag to draw" — welcher Event startet welche Mode

- **Start der Mode**: `onLeftDragged` (Tap-Schritt 10, Callback) **und** parallel das Tick-Loop-Polling (§2.7).
- `onLeftDragged`: `dragEvents += 1`, `drag()`, `wake()` (erzwingt 120 Hz).
- `drag()`:
  - wenn `!ink.isDrawing` und `distance(Maus, downPoint) ≥ 4 pt` → `ink.begin(at: downPoint, width: inkWidth)` — der Strich startet an der **ursprünglichen Down-Position**, nicht am ersten Drag-Punkt;
  - sonst/immer: `ink.extend(to: Maus)` — Punkte werden nur bei **≥ 1,5 pt** Distanz zum letzten Punkt angehängt (Rauschunterdrückung, §3).
- **Drag während Drawing**: jeder weitere `leftMouseDragged`-Event verlängert den aktiven Strich; für die App darunter wird er zu `mouseMoved` umgeschrieben — sie sieht also nur reine Cursor-Bewegung, weder Button-Down noch Drag. Zusätzlich ruft `tick()` bei gesetztem `downPoint` pro Frame `drag()` auf → der Strich folgt auch ohne Drag-Events (gepollte Mausposition).
- **Beenden**: `onMouseUp` (Tap-Schritt 9) **oder** Button-Polling im Tick (wenn `buttonSeenDown && !down`) → `release()`: `held = false`, `downPoint = nil`, `ink.end()` (Strich einfrieren + Fade oder Keep, §3).

### 2.5 Pass-Through-Regionen (`passThroughRects`)

Pro Tick in `updateZones()` berechnet und an den Tap übergeben (in CG-Koordinaten, d. h. y-Flipp über die Primär-Screen-Höhe):

| Region | Quelle |
|---|---|
| Menüleiste des aktuellen Screens | `height = max(24, frame.maxY − visibleFrame.maxY)`, oben am Screen |
| Offene Menüs | `CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements])`, Fenster mit Layer == `CGWindowLevelForKey(.popUpMenuWindow)`; Scan-Intervall 0,25 s, 0,05 s wenn Menü „wahrscheinlich" (Menu-Rects nicht leer, eigenes Menü offen, `menuOpeningUntil` aktiv, Button-Event < 2 s her, Maus in Menüleiste + 40 px darunter) |
| Toolbar | nur wenn `revealed` |
| Status-Item (Menubar-Icon) | `extraPassThrough` = Window-Frame der `statusItem.button` (AppDelegate) |

Zusätzlich: `suspendInput(true)` während des **eigenen Menüs** offen ist (`menuWillOpen`/`menuDidClose`) → Tap komplett deaktiviert. Ein Klick **in die Menüleiste** setzt `menuOpeningUntil = now + 1 s` (Gnadenfenster, bis das Menü erscheint).

### 2.6 ⌥ (Option) = „real click"

- `Preferences.interactKey` (Default **⌥**, konfigurierbar, `.off` möglich) wird als `CGEventFlags` an den Tap übergeben.
- Wenn der Interact-Key gedrückt ist (geprüft an `event.flags` **und** im HID-System-Zustand):
  - **alle** Klicks (L/R/O) gehen **ungeändert** durch — nur der Interact-Key wird aus den Flags entfernt → „reeller" Klick **ohne** Option-Modifier (App-spezifische ⌥-Verhalten wie Wort-Sprung in Textfeldern werden ausgelöst, nicht die TinyHand-Logik);
  - Arm-Press-Animation, `held = true` (**kein** Tap-Sound — der liegt nur im geschluckten Pfad);
  - `updateZones`: `normal = true` → **System-Cursor wird sichtbar**, Hand wird ausgeblendet (`pointerHidden = true`), solange `!drawing && !interactKeepsHand && (interacting || über Menü)`;
  - bei jedem Mouse-Up: `onInteractUp` → `held = false`, `guardCursorUntil = now + 2 s`, `CursorHider.reassert(urgent: true)`.
- `Preferences.interactKeepsHand`: falls gesetzt, bleibt die Hand auch im Interact-Modus sichtbar.

### 2.7 Timeout-Verhalten und Sicherheitsnetz

- **Kein Klick-Timeout**: Die `held`/`downPoint`-Zustände gelten solange wie die physische Taste gehalten wird. `tick()` pollt `CGEventSource.buttonState(.hidSystemState, .left)`:
  - `down` → `buttonSeenDown = true`;
  - `buttonSeenDown && !down` → `release()` — fängt Mouse-Up-Events, die der Tap verpasst hat (z. B. nachdem er zeitweise deaktiviert war), und endet den Strich/Press zuverlässig.
- Das OS deaktiviert nicht antwortende Taps → App erhält `tapDisabledByTimeout` (20) / `tapDisabledByUserInput` (21) und **aktiviert den Tap sofort wieder**, wenn er aktiv war.
- `maxWaitMs`: reine Diagnostik — größtes gemessenes Delay zwischen Event-Timestamp und Tap-Callback (nur Werte < 600 s); `tapMaxWaitMs`/`resetTapWait()` exponieren sie (für die Settings/Latenz-Anzeige).

### 2.8 Konstanten (Eingabe)

| Konstante | Wert |
|---|---|
| Strich-Start-Schwelle | 4 pt (Drag-Distanz ab `downPoint`) |
| Punktabstand (Ink) | 1,5 pt |
| Strichbreite | `max(3, screenH × 0.0055)` pt (z. B. 900 pt → ≈ 5 pt) |
| `guardCursorUntil` | 2 s nach ⌥-Up |
| `menuOpeningUntil` | 1 s nach Klick in Menüleiste |
| „recent" Button-Event-Fenster | 2 s |
| `maxWaitMs`-Diagnostik | nur Werte < 600 s |
| Interact-Key | ⌥ (Option), konfigurierbar, `.off` möglich |

### 2.9 Zustandsmaschine (Pointer-Interaktion)

```
 OFF ──toggle (trusted)──▶ ON-IDLE
                            │
   ┌────────────────────────┤
   │                        │ Button-Down (geschluckt)
   │                        ▼
   │                      PRESS ──Drag ≥ 4 pt──▶ DRAWING
   │                        │                      │
   │                        │  Mouse-Up            │ Mouse-Up (Tap oder
   │                        ▼ (Tap oder Tick)      │ Button-Polling)
   │                     ON-IDLE ◀─────────────────┘
   │                        │
   │ Button-Down + ⌥        ▼ (realer Klick, Flag gestrippt,
   │ (Pass-Through,         System-Cursor sichtbar, Hand hidden)
   │  Cursor gezeigt)   INTERACT ──⌥ Up / Mouse-Up──▶ ON-IDLE
   │                        │ (guardCursorUntil + 2 s)
   └──deactivate (Esc / Tray / Menü / Settings)──
```

Ergänzend **NORMAL MODE** (System-Cursor sichtbar, Hand ausgeblendet): aktiv bei ⌥-Interact, Menüleiste-Hover, offenem Menü, eigenem Menü — **und** `!drawing && !interactKeepsHand`. Monitor-Wechsel in jedem ON-Zustand: `release()` + `ink.clear()` + Re-Frame (§1.3).

## 3. Ink / Drawing (Ink)

### 3.1 Datenstruktur

- `points: [CGPoint]` — nur für den **aktiven** Strich.
- Aktiver Strich = ein einzelnes `CAShapeLayer` (`stroke`) im `ink.layer` (`CALayer`, `masksToBounds = false`, Füllung = ganze Window).
- Beendete Striche bleiben als Sublayer im `ink.layer` liegen (erst Fade-Ablauf oder `clear()` entfernt sie); `isDrawing = (stroke != nil)`; `inkStrokes = layer.sublayers.count` (Debug).

### 3.2 Pfadkonstruktion (`redraw()` bei jedem Punkt)

- `move` zum ersten Punkt; bei nur einem Punkt: `addLine` zu sich selbst → **Punkt** (sichtbar durch den runden Line-Cap).
- Glättung: für jedes aufeinanderfolgende Punkt-Paar eine **quadratische Kurve zur Mittelpunkt-Hälfte** (Kontrollpunkt = vorheriger Punkt) — klassische Midpoint-Glättung; der Pfad läuft daher um ein halbes Segment hinter der Maus.
- Letztes Segment: gerade Linie zum letzten Punkt.
- Der gesamte Pfad wird bei jedem `extend` **neu aufgebaut** (kein inkrementeller Append).

### 3.3 Rendering-Eigenschaften

| Eigenschaft | Wert |
|---|---|
| Strichbreite | `inkWidth = max(3, screenH × 0.0055)` pt (z. B. 900 pt → ≈ 5 pt) |
| Line-Cap / Line-Join | round / round |
| Farbe | §3.4 |
| Schatten | schwarz, Opacity 0.18, Radius 1,5 pt, Offset (1, −1,5) |
| Fill | none (`fillColor = nil`) |
| Rasterisierung (nach `end`) | `shouldRasterize = true`, `rasterizationScale = backingScaleFactor` (Retina: 2) |

### 3.4 Farben

- Default **lila**: `sRGB(0.53, 0.33, 0.95)` = `#8754F2`
- **Rot**: `sRGB(1.0, 0.16, 0.12)` = `#FF291F` (wird vom Laser-Pointer als Fill + Glow verwendet)
- Benutzercolor: `Ink.hex(0xRRGGBB)` (UInt32 → sRGB-Channel /255, alpha 1)
- Propagation: `Preferences.changed` → `armView.updateInkColor()` → `ink.color = Preferences.inkChoice.resolved(for: style)` (die Farbe kann pro Pointer-Stil differieren); zusätzlich bei `setStyle()`.

### 3.5 Strich-Lebenszyklus

1. `begin(at: width:)` — Shape-Layer anlegen (Stroke-Color, keine Fill, Line-Width, runde Caps/Joints, Schatten), zum Layer hinzufügen, erster Punkt, `redraw()`.
2. `extend(to:)` — Punkt anhängen **nur bei ≥ 1,5 pt** Distanz zum letzten Punkt; Pfad neu bauen.
3. `end()` — `stroke = nil`, `points = []`, `freeze()`, dann Fade (oder Keep).
4. `clear()` — aktiven Strich verwerfen + **alle** Sublayer entfernen.

**`freeze()`**: Bounding-Box des Pfads + Padding `lineWidth/2 + shadowRadius × 3 + max(|shadowOffset|) + 2`, auf Ganzzahl gerundet; die Layer-Bounds/Position werden darauf gesetzt und der Strich wird **rasterisiert** (Performance: keine Vektor-Re-Rendering mehr).

**Fade**: `end()` bei `fadeSeconds > 0` (`keep == false`): Opacity-Animation 1 → 0 nach `delay = max(0.5, fadeSeconds)`, Dauer **0,6 s**, Ease-In, `fillMode forwards`; das Sublayer wird nach `delay + duration` aus dem Layer entfernt. Bei `fadeSeconds ≤ 0` (`keep`): der Strich bleibt dauerhaft.

### 3.6 Maximalgrößen / Grenzen

- **Keine** Obergrenze für Strichanzahl, Punktan Zahl oder Strichgröße (keine Cap im Code).
- Implizite Grenzen: Window = Screen-Frame; Punktabstand ≥ 1,5 pt; Strich-Start erst ab ≥ 4 pt Drag; Fade begrenzt die Akkumulation bei `fadeSeconds > 0`.

### 3.7 Zustandsmaschine (Ink)

```
EMPTY ──begin (Drag ≥ 4 pt)──▶ ACTIVE ──extend (≥ 1,5 pt/Punkt)──▶ ACTIVE
                                │
                                │ end (Mouse-Up / release)
                                ▼
                            FROZEN ──fadeSeconds > 0──▶ FADE (delay ≥ 0,5 s + 0,6 s) ──▶ entfernt
                                  └──fadeSeconds ≤ 0──▶ KEEP (bleibt, bis clear)
CLEAR (aus jedem Zustand): deactivate, Screen-Wechsel, „Clear Drawing" (Menü/Hotkey), exit
```

## 4. ArmView (Arm- und Hand-Rendering)

### 4.1 Struktur

`NSView` mit `CALayer`-Baum (in dieser Reihenfolge, d. h. Ink liegt unter dem Arm):

```
root
├─ ink.layer      (Tinten-Ebene, §3)
├─ group          (Arm)
│  ├─ rodLayer    (Arm-Stiel: stretchbare Bild-Ausschnitt)
│  └─ handLayer   (Hand: Bild-Ausschnitt am Arm-Ende)
└─ dotLayer       (Laser-Punkt, + dotCore)
```

- `rodLayer`/`handLayer`: `contentsGravity = .resize`, `anchorPoint = (0.5, 0)` (Anker unten), `contentsScale = backingScaleFactor` (Retina: 2), initiale Schatten schwarz @ 0,38 Opacity.
- `dotLayer`: Fill `Ink.red` (`#FF291F`), roter Glow-Schatten (Opacity 1, Offset 0, Radius dynamisch); `dotCore`: Fill `sRGB(1, 0.86, 0.82, α 0.95)` ≈ `#FFDBD1`.

### 4.2 Bild-Split (ein Asset, zwei UV-Fenster)

Ein `HandAsset`-Bild pro Stil (z. B. `.lavender`), geschnitten über `contentsRect` (normierte Asset-Parameter `rodX, rodEnd, wrist, handTop, tip, tipX, aspect`):
- Rod: `(0, 1 − rodEnd, 1, rodEnd − wrist)` — vom Handgelenk bis zum Arm-Ende (wird gestreckt)
- Hand: `(0, 1 − wrist, 1, wrist − handTop)` — vom Hand-Top bis zum Handgelenk (fixe Größe, sitzt am Rod-Ende)
- Display-Bild wird gecacht: Höhe in **64-px-Schritten** gerundet, Deckel bei **90 %** der vollen Höhe; nur neu zugeführt, wenn die benötigte Höhe sich ändert.

### 4.3 Geometrie pro Tick (`aim(cursor:)`)

1. **Grip-Ziel** `x = cursor.x + 0.30 × screenWidth` (der Arm kommt von rechts/unten), geclampt auf `[0.15, 1.05] × screenWidth`.
2. **Grip-Glättung**: `gripX += (target − gripX) × 0.08` (exponentieller Ansatz pro Tick; 120 Hz).
3. **Grip-Position**: `(gripX, −0.12 × screenHeight)` — der Anker liegt **12 % der Screenhöhe unterhalb der sichtbaren Fläche**.
4. `reach = |cursor − grip|`, `aimAngle = atan2(Δy, Δx)`.
5. `handPts = pointerSize × screenHeight × (1 − 0.06 × pressAmount)` (bei Press 6 % kürzer); `s = handPts / (wrist − handTop)`; `widthPts = s × aspect`.
6. Seitlicher Tipp-Offset `tipOffX = (tipX − rodX) × widthPts`; `along = √(reach² − tipOffX²)`; `rodLen = along − handTipPts`, **Minimum `0.05 × screenHeight`**.
7. `rotation = aimAngle − atan2(rodLen + handTipPts, tipOffX)`; die `group` wird um den Grip rotiert.
8. Anwendung: `rodLayer` Bounds `(widthPts, rodLen)` am Grip; `handLayer` Bounds `(widthPts, handPts)` am Rod-Ende; `group` Bounds `(widthPts, rodLen + handPts)`, Position = Grip, `CATransform3DMakeRotation(rotation, 0, 0, 1)`.

→ Die **Fingerspitze** (lateral um `tipX` versetzt) zeigt auf den Cursor; der Arm stretcht sich so lange, dass sie ihn erreicht.

### 4.4 Press-Animation

- Bei Press: `pressAmount = 1` (`press()` bei Mouse-Down / Interact-Down).
- Bei `!held`: `pressAmount += (0 − pressAmount) × 0.18` pro Tick → **× 0,82 Dekay (Decay) pro Tick**.
- Effekte: Hand **6 % kürzer**; **Lift** `lift = 0.06 × screenHeight × (1 − 0.8 × pressAmount)` (bei Press 80 % tiefer → Hand „drückt"); Laser-Radius **+ 20 %**; Schatten-Radius `+ 5 pt`; Schatten-Opacity `+ 0.02`.
- Schatten: Offset `(lift × 0.6, −lift)` rotiert um `−rotation` (Schatten bleibt „unter" dem Arm); Radius `max(1, lift × 0.35) + 5 × pressAmount`; Opacity `0.26 + 0.02 × pressAmount` (nur bei `showShadow`).

### 4.5 Laser-Stil

- Kein Arm; **Punkt direkt an der Cursor-Position**:
  - `r = max(4, screenHeight × 0.0038 × pointerSize / 0.13) × (1 + 0.2 × press)` (Default `pointerSize ≈ 0.13` → `r = max(4, 0.0038 × H)`).
  - Core = `0.45 × r` (heller Kern `#FFDBD1` @ 0,95); roter Glow-Schatten, Radius `r × (2.2 + press)`.
- Sichtbarkeit: `pointerHidden` → Hand-Stil: `group` hidden; Laser-Stil: `dotLayer` hidden (jeder Stil blendet die Layer des anderen aus).

### 4.6 Update-Deduplizierung und Settling

- Pose = `[rotation, rodLen, handPts, widthPts, gripX, lift, pressAmount, showShadow?, aspect]` quantisiert auf 0,01 (× 100 gerundet); **kein Layer-Update, wenn sich nichts geändert hat**.
- Laser-Pose = `[r, x, y]` quantisiert.
- `isSettling = pressAmount > 0.002 || |gripTarget − gripX| > 0.5 pt` → hält das 120-Hz-Pace (s. §1.5).

### 4.7 Ink-Farb-Propagation

- `ink.color` wird von `updateInkColor()` gesetzt: `Preferences.inkChoice.resolved(for: style)` — bei `Preferences.changed` (beobachtet in `ArmView.init` via NotificationCenter, Trigger in `OverlayController`) und bei `setStyle()`.
- `setStyle()`: Stilfechsel lädt das Asset; **Fallback**: nicht-laser Stil ohne Asset → `style = .laser`; setzt `group.anchorPoint = (a.rodX, 0)` und die UV-`contentsRect` (s. §4.2).

### 4.8 Konstanten (ArmView)

| Konstante | Wert |
|---|---|
| Grip-Lean | 0,30 × screenWidth |
| Grip-Clamp | [0,15, 1,05] × screenWidth |
| Grip-Depth (unterhalb des Screens) | 0,12 × screenHeight |
| Grip-Follow (Glättung) | 0,08 pro Tick |
| Min-Rod-Länge | 0,05 × screenHeight |
| Lift | 0,06 × screenHeight × (1 − 0,8 × press) |
| Press-Decay | × 0,82 pro Tick |
| Press-Hand-Skalierung | − 6 % |
| Strichbreite (`inkWidth`) | max(3, screenH × 0,0055) pt |
| Laser-Radius | max(4, H × 0,0038 × pointerSize / 0,13) × (1 + 0,2 × press) |
| Laser-Core | 0,45 × r |
| Laser-Glow | r × (2,2 + press) |
| Laser-Kern-Farbe | sRGB(1, 0,86, 0,82, α 0,95) ≈ `#FFDBD1` |
| Pose-Quantisierung | 0,01 |
| Settling-Schwelle | press > 0,002; Δgrip > 0,5 pt |
| Bild-Schritt / -Deckel | 64 px / 90 % der vollen Höhe |
| Schatten (init) | schwarz, Opacity 0,38 |
| Schatten (pro Tick) | Opacity 0,26 + 0,02 × press (bei showShadow); Radius max(1, lift × 0,35) + 5 × press |

## 5. CursorHider

### 5.1 Wann versteckt / wann gezeigt

- **Versteckt**: bei `activate()` (`CursorHider.hide()`), und aus NORMAL MODE heraus wieder bei jedem Tick (wenn die Normal-Bedingung endet).
- **Gezeigt**: bei `deactivate()` (`CursorHider.show()`), und in **NORMAL MODE** (`updateZones`: Interact-Key ⌥, Menüleiste-Hover, offenes Menü, eigenes Menü offen — **und** `!drawing && !interactKeepsHand`).

### 5.2 Mechanik (Zähler-Gleichgewicht)

- `hide()`: idempotent; `CGDisplayHideCursor(CGMainDisplayID())` (display-basierter Referenzzähler), `hideCount = 1`, `hiddenAt = now`.
- `show()`: idempotent; `CGDisplayShowCursor` wird **`hideCount`-mal** aufgerufen (Gleichgewicht — jedes Reassert hatte ein Hide dazugeladen), `hideCount = 0`.
- `reassert(fighting, urgent)`: wird **pro Tick** aufgerufen, solange versteckt; wirkt nur, wenn
  - der **Cursor-Seed** sich geändert hat (`CGSCurrentCursorSeed() != lastSeed` — z. B. App setzt einen Custom-Cursor), **oder**
  - das Intervall abgelaufen ist: **urgent = 0 s** (Interact, Menü-Hover, innerhalb `guardCursorUntil`), **fighting = 0,03 s** (über der Dock), **settling = 0,05 s** (erste 1 s nach Hide), **steady = 1 s**.
  - Jedes Reassert: `SetsCursorInBackground = true` + `CGDisplayHideCursor`, `hideCount += 1`.
- `isSettling` (versteckt && < 1 s) → hält das 120-Hz-Pace (§1.5).

### 5.3 Background-Hiding

- Private CoreGraphics-Window-Server-API: `dlopen(nil)` + `dlsym` für `CGSMainConnectionID` und `CGSSetConnectionProperty`, Property `"SetsCursorInBackground" = kCFBooleanTrue`.
- Wirkung: Der Cursor bleibt versteckt, **auch wenn eine andere App im Vordergrund ist** — notwendig, weil TinyHand eine Menubar-Hintergrund-App ist und der System-Cursor in fremden Fenstern liegt.

### 5.4 Dock-Fight

- `DockArea.contains(cgPoint)`: Dock-Window-Frame wird **alle 1 s** auf einer Utility-Queue via Accessibility gelesen (`com.apple.dock` → `AXChildren[0]` → Position/Größe, `AXUIElementSetMessagingTimeout = 0,25 s`); `contains()` mit **8-px-Marge**.
- `overDock` → `reassert(fighting: true)` (30-ms-Cadence, weil die Dock versucht, ihren Cursor/Hover zurückzuholen) + **`catchMouse`** (das Overlay nimmt in der Dock-Area die Mausevents selbst auf → `ignoresMouseEvents = false`, s. §1.1) + Busy-Pace.

### 5.5 Konstanten (CursorHider)

| Konstante | Wert |
|---|---|
| Reassert-Intervall urgent / fighting / settling / steady | 0 s / 0,03 s / 0,05 s / 1 s |
| Settling-Fenster | 1 s nach Hide |
| `guardCursorUntil` (urgent) | 2 s nach ⌥-Up |
| Dock-Leseintervall | 1 s |
| Dock-AX-Timeout | 0,25 s |
| Dock-Marge | 8 px |

### 5.6 Zustandsmaschine (Cursor)

```
VON-SICHTBAR ──activate()──▶ HIDDEN
HIDDEN ──NORMAL MODE (⌥ / Menüleiste / Menü / eigenes Menü, !drawing, !interactKeepsHand)──▶ SICHTBAR
SICHTBAR ──Bedingung endet──▶ HIDDEN (Reassert-Cadence)
HIDDEN ──deactivate()──▶ VON-SICHTBAR (hideCount-mal Show, Zähler ausgeglichen)
```

## 6. AppDelegate

### 6.1 Start-Sequenz (`applicationDidFinishLaunching`)

1. `NSApp.mainMenu = editingMenu()` — App-Menü (Close ⌘W, Quit ⌘Q) + Edit-Menü (Undo/Redo/Cut/Copy/Paste/Select All); nötig für Shortcut-Aufnahme in den Settings.
2. `HandAsset.preloadThumbnails` für alle Stile.
3. Log des Launch-Pfads + `AXIsProcessTrusted()`.
4. `CursorHider.enableBackgroundHiding()` (s. §5.3).
5. Callbacks verdrahten: `overlay.onActiveChanged → updateIcon`; `overlay.onSoundChanged → refreshMenu`; `overlay.extraPassThrough → [statusItem-Button-Window-Frame]`; `overlay.onNeedsPermission → welcome.show()`; `welcome.onTryIt → overlay.activate()`.
6. `enableLaunchAtLoginOnFirstRun()` (§6.5).
7. `updater.start()`.
8. `setupStatusItem()` (§6.2).
9. `setupSettings()` (Shortcut-Apply mit Rollback; während der Aufnahme werden die Global-Hotkeys ausgeblendet).
10. `registerHotKeys()` (Toggle + Clear, §6.4).
11. Welcome-Fenster zeigen, wenn `!WelcomeWindow.shownKey` **oder** `!AXIsProcessTrusted()`.

`applicationWillTerminate`: `overlay.deactivate()`.

### 6.2 Menubar-Icon

- `NSStatusItem` mit `variableLength`; Icon **18 × 18 px**, Template (Dark-Mode-fähig): `menubar_on` / `menubar_off`, Fallback SF Symbol `hand.point.up.left` bzw. `hand.point.up.left.fill`.
- **Linksklick → `overlay.toggle()`**; Rechtsklick **oder** Ctrl+Klick → Menü.
- Icon + Tooltip werden bei jeder Aktivitätsänderung aktualisiert (`updateIcon`).

### 6.3 Menü

| Eintrag | Aktion |
|---|---|
| „Allow Accessibility…" | bei `AXIsProcessTrusted()` ausgeblendet; → Welcome-Fenster |
| „Turn Pointer On/Off" + Shortcut-Anzeige | `overlay.toggle()` |
| „Clear Drawing" + Shortcut-Anzeige | `overlay.clearInk()` |
| „Tap Sound" | checkbar; Sound pro Stil umschalten |
| Separator | |
| „Settings…" (⌘,) | `overlay.exit()` + Settings-Fenster |
| „Check for Updates…" | nur wenn verfügbar; `overlay.exit()` + Updater |
| Separator | |
| „Quit TinyHand" (⌘Q) | `overlay.deactivate()` + `NSApp.terminate` |

- `menuWillOpen` → `overlay.suspendInput(true)`, `menuDidClose` → `overlay.suspendInput(false)` (Tap während des eigenen Menüs komplett deaktiviert; s. §2.5).
- `refreshMenu()` vor jedem Öffnen (Titel, Shortcut-Anzeigen, Sound-Check, Permission-Sichtbarkeit).

### 6.4 Global-Hotkeys

- `HotKeyCenter` (Carbon-Event-Registry): **Toggle-Shortcut** → `overlay.toggle()`, **Clear-Shortcut** → `overlay.clearInk()`.
- Registrierung ist **atomar**: beide oder keine; bei Fehlschlag werden die alten Shortcuts wiederhergestellt.
- Settings-Aufnahme: `onRecording` → Hotkeys deregistrieren, danach neu registrieren.
- Esc (`kVK_Escape`, keine Modifier) wird von der OverlayController registriert (nur aktiv && kein offenes Menü, §1.4).

### 6.5 First-Run und Single-Instance

- **Single-Instance: in den sichtbaren Dateien nicht vorhanden** — keine Single-Instance-Prüfung (kein `NSWorkspace`/`runningApplications`-Guard). Für die Windows-Portierung muss dies explizit ergänzt werden (s. §8).
- First-Run-Flags (UserDefaults): `firstRunHintShown` (Overlay-Hint), `loginItemSetUp` (Launch-at-Login, **nur** wenn die App in `/Applications/` oder `~/Applications/` installiert ist; setzt `Preferences.launchAtLogin = true`), `WelcomeWindow.shownKey`.
- Permission-Modell: `AXIsProcessTrusted()` — **kein automatischer TCC-Prompt**; das Welcome-Fenster bietet den „Try it"-Knopf; `checkPermission()` im Tick pollt **alle 1 s**: wird die App vertrauenswürdig, wird der Tap **live** installiert und die Toolbar-Permanence-Anzeige entfernt.

### 6.6 Konstanten (AppDelegate)

| Konstante | Wert |
|---|---|
| Menubar-Icon | 18 × 18 px, Template |
| Permission-Polling | 1 s |
| Launch-at-Login-Flag | `loginItemSetUp` (nur in /Applications) |
| Welcome-Trigger | `!shownKey` oder `!AXIsProcessTrusted()` |

## 8. Windows-Mapping

| macOS-Mechanismus | Win32-Äquivalent | Hinweise / Abweichungen |
|---|---|---|
| Borderless, transparente, fokusfreie Overlay-Window (eigene NSWindow-Subklasse) | `HWND` mit `WS_POPUP \| WS_EX_LAYERED \| WS_EX_TOPMOST \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE` | kein Taskbar-Eintrag, keine Aktivierung; Transparenz per Per-Pixel-Alpha (Layered-Window) oder eigener Rendering |
| Window-Level `screenSaver + 2` (≈1002) | `WS_EX_TOPMOST` + periodisches `SetWindowPos(hwnd, 0, 0, 0, 0, SWP_NOMOVE \| SWP_NOSIZE \| SWP_NOACTIVATE, HWND_TOPMOST)` | Win32 hat keine freien Z-Level; „über allem" = Z-Order-Reassert im Tick (120/20 Hz); Menüleiste wird auf Windows per Pass-Through-Logik behandelt |
| `canBecomeKey`/`canBecomeMain = false` | `WS_EX_NOACTIVATE` | Fenster wird nie Vordergrund-Fenster |
| `ignoresMouseEvents` (Pro-Tick-Toggle, Dock) | `WS_EX_TRANSPARENT` umschalten via `SetWindowLongPtr(GWL_EXSTYLE, …)` | Hit-Test-Pass-Through; exakt das `catchMouse`-Verhalten (§1.1) abbilden |
| `collectionBehavior` (Spaces/Fullscreen) | kein Äquivalent | Windows kennt keine Spaces; ignorieren |
| `CGEventTap` (`.cgSessionEventTap`, `.headInsertEventTap`, `.defaultTap`; 9 Mouse-Types; schlucken + umschreiben) | `SetWindowsHookEx(WH_MOUSE_LL, …)` auf dedizierter Thread mit eigener Message-Loop | LL-Hook: schlucken = `1` zurückgeben statt `CallNextHookEx`; Callback läuft auf der installierenden Thread → 1:1-Mapping der dedizierten Tap-Thread; Hook-Callback muss schlank bleiben (wie hier: nur O(1)-Arbeit, UI-Arbeit asynchron dispatchen) |
| Klicks schlucken (L/R/O Down + Up) | im Hook: `WM_LBUTTONDOWN/UP`, `WM_RBUTTONDOWN/UP`, `WM_XBUTTONDOWN/UP` (other = XButton 1/2) → `1` zurückgeben | direkte Entsprechung |
| Drag → `mouseMoved` umschreiben | **mit `WH_MOUSE_LL` nicht möglich** (Events können nicht typ-umgeschrieben, nur blockiert oder durchgereicht) | Approximation: `WM_LBUTTONDOWN` sowieso schlucken (Tiny-Tap) → die App erhält kein Click-Start; die physische Bewegung erzeugt weiterhin `WM_MOUSEMOVE` (der Button-State liegt im `wParam`). Folge: die App sieht Bewegung **mit** gedrücktener Taste statt reiner Bewegung — für die meisten Apps akzeptabel; strikte Äquivalenz gäbe es erst mit In-Prozess-Hooks (kein User-Level-Äquivalent) |
| ⌥ „real click" (Flag-Strip + Pass-Through) | im Hook `GetKeyState(VK_MENU)` (bzw. konfigurierbarer Interact-Key) prüfen → `CallNextHookEx` | **Flag-Strip nicht möglich** → die App sieht Alt gedrückt (z. B. Wort-Sprung in Textfeldern). Abweichung dokumentieren oder akzeptieren; tiefgreifendere Umschreibung = kein User-Level-Äquivalent |
| Pass-Through-Regionen (Menüleiste, Menüs, Toolbar, Status-Item) | im Hook: `GetCursorPos()` + Regionslogik — Menüleiste: Frame der Foreground-App (`GetForegroundWindow()` + Titelbereich + `SM_CYMENU`); offene Menüs: `GetGUIThreadInfo(fgThreadID).hwndActiveMenu`; Toolbar/Status: `GetWindowRect` | Die macOS-Menüleiste (globales, oben, ≥ 24 px) hat auf Windows kein exaktes Gegenstück (pro-App-Menüleiste im Fenster); pro-App-Approximation nötig |
| Menü-Erkennung (`CGWindowListCopyWindowInfo`, `popUpMenuWindow`-Level) | `EnumWindows` für `WS_POPUP`-Fenster der Class `#32768` (Kontextmenüs) + `GetGUIThreadInfo().hwndActiveMenu` | für die Pass-Through-Rects offener Menüs |
| Status-Item-Frame (`extraPassThrough`) | Taskbar/Tray-Region: `FindWindow("Shell_TrayWnd")` + `GetWindowRect` | Tray-Icon-Klicks durchlassen |
| `CGDisplayHideCursor`/`CGDisplayShowCursor` (Display-Zähler) | `ShowCursor(FALSE)` / `ShowCursor(TRUE)` | **thread-basierter Referenzzähler, nicht display-basierend** — das `hideCount`-Gleichgewicht muss angepasst werden; `ShowCursor` wirkt pro Thread, der Cursor ist sichtbar, solange der Zähler > 0 ist |
| „SetsCursorInBackground" (private CGS-API) | nicht nötig | `ShowCursor(FALSE)` versteckt den Cursor global, unabhängig von der Vordergrund-App |
| Cursor-Seed-Wechsel (`CGSCurrentCursorSeed`) | keine öffentliche API | Substitut: Reassert-Timer (1 s / 30 ms) reicht; optional `GetCursorInfo`-Abfrage, aber kein Seed |
| Dock-Area (AX, 1 s, 8-px-Marge) | `FindWindow("Shell_TrayWnd")` + `GetWindowRect`; Auto-Hide-Handling (Sichtbarkeit/Position der Taskbar) | 8-px-Marge beibehalten |
| NSEvent Global-/Local-Monitore (Wake) | der `WH_MOUSE_LL`-Hook selbst ist die Wake-Quelle (jedes Event → 120-Hz-Loop wecken) | keine separaten Monitore nötig |
| `tapDisabledByTimeout` (20) | LL-Hooks werden nicht automatisch deaktiviert | Windows kann bei träge Hooks die Hook entfernen (Task-Manager); Callback schlank halten; optional `GetModuleHandle`-Basierter Re-Install auf `WH_MOUSE_LL`-Fehler |
| `AXIsProcessTrusted` (TCC) | keine Permission für `WH_MOUSE_LL` (User-Scope, ohne Admin) | Welcome/Permission-Screen entfällt; das 1-s-Permission-Polling wird überflüssig |
| `ProcessInfo.beginActivity(.latencyCritical)` | `SetThreadPriority(THREAD_PRIORITY_TIME_CRITICAL)` auf der Hook-/Timer-Thread; `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED)` gegen Sleep | QoS `.userInteractive` → `THREAD_PRIORITY_ABOVE_NORMAL` |
| Dedizierte Tap-Thread + CFRunLoop | dedizierte Thread mit eigener Message-Loop (`GetMessage`-Loop), in der der Hook installiert wird | LL-Hook-Callbacks werden auf der installierenden Thread geliefert |
| Tick-Loop 120/20 Hz (RunLoop-Timer) | dedizierte Timer-Thread oder `WaitForMultipleObjects`-Loop mit `timeBeginPeriod(1)`; `SetTimer` (ab ~1 ms) | 120 Hz benötigt sub-8-ms-Auflösung → `timeBeginPeriod(1)` |
| `UserDefaults` | Registry `HKCU\Software\TinyHands\…` oder JSON-Datei | Change-Benachrichtigung wie `Preferences.changed` manuell implementieren |
| Menubar-Icon (`NSStatusItem`) | `Shell_NotifyIcon` (Taskbar-Tray) über message-only-Window (`HWND_MESSAGE`); `WM_LBUTTONUP` → Toggle, `WM_RBUTTONUP` → `TrackPopupMenu` | Links/Rechts-Klick-Semantik direkt übertragbar; Icon-Update via `NIM_MODIFY` |
| Global-Hotkeys (`HotKeyCenter`/Carbon) | `RegisterHotKey` / `UnregisterHotKey` (user32) | direktes Äquivalent (Toggle + Clear + Esc); atomare Registrierung + Rollback 1:1 übertragbar |
| Esc-Hotkey (`kVK_Escape`, keine Modifier, nur aktiv && kein Menü) | `RegisterHotKey(VK_ESCAPE, 0, …)` nur während aktiv; deregistrieren, wenn ein Menü offen ist (via `hwndActiveMenu`-Check bzw. laufende `TrackPopupMenu`) | globaler Esc ohne Modifier kann mit Apps kollidieren — gleiche Caveat wie auf macOS |
| Launch-at-Login (nur in /Applications) | Registry-Run-Key `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` + Install-Verzeichnis-Check | First-Run-Flags analog in der Registry |
| Single-Instance | **auf macOS nicht vorhanden — muss ergänzt werden**: benannter Mutex (`CreateMutexW("Local\TinyHands…")`) | bei `ERROR_ALREADY_EXISTS` → beenden (oder in die bestehende Instanz signalisieren) |
| Rendering (CALayer: Ink + ArmView + Laser) | GDI+ oder Direct2D im Layered-Window (pro Frame `UpdateLayeredWindow`) bzw. Direct2D-Child-HWND mit Flip-Model-Swap-Chain | D2D ist für 120 Hz effizienter als GDI+; Layered-Window mit 32-Bit-Alpha-Buffer |
| Ink-Fade (CABasicAnimation Opacity) | Alpha-Animation im Render-Loop (der Tick-Loop läuft bereits 120/20 Hz) | Fade = `max(0.5, fadeSeconds)` Delay + 0,6 s; Strich-Entfernung nach Delay + Dauer |
| Rasterisierungs-Freeze (`shouldRasterize`) | pro-Strich-Bitmap-Cache (beendeten Strich einmal in eine DIB/Textur rendern) | gleiche Performance-Zielrichtung: keine Vektor-Re-Rendering |
| `runClickTest` (Dev-Timing-Harness) | nicht portpflichtig | Test-Utility; bei Bedarf analog per synthetischen Events im Hook-Thread |

<!-- END -->
