# TinyHand macOS — analysis report for the Windows port

Reference files (fully analysed): `OverlayController.swift` (591
lines), `InputTap.swift` (195), `CursorHider.swift` (139),
`Ink.swift` (128), `ArmView.swift` (254), `AppDelegate.swift` (261).

## 1. Overlay window (OverlayController)

### 1.1 Window class and properties

The window is a **custom NSWindow subclass** (`OverlayWindow`, *not*
an NSPanel) with only two overrides: `canBecomeKey = false` and
`canBecomeMain = false` — the window never takes keyboard focus and
never becomes the "main" window.

| Property | Value | Purpose |
|---|---|---|
| `styleMask` | `.borderless` | no title bar/frame |
| `backing` / `defer` | `.buffered` / `false` | immediate backing store |
| `isOpaque` | `false` | |
| `backgroundColor` | `.clear` | transparent background |
| `hasShadow` | `false` | no window shadow |
| `ignoresMouseEvents` | `true` (default) | all mouse events pass through to the window below — but is toggled dynamically (see below) |
| `isReleasedWhenClosed` | `false` | window object survives `orderOut` |
| `level` | `NSWindow.Level.screenSaver.rawValue + 2` ≈ **1002** | above all normal windows, above the menu bar (24) and popups (10) — the overlay visually covers the menu bar too |
| `collectionBehavior` | `[.canJoinAllSpaces, .stationary, .ignoresCycle, .fullScreenAuxiliary]` | visible in all Spaces, doesn't follow Mission Control, excluded from the Cmd-`-` cycle, works alongside fullscreen apps |
| Content view | `ArmView` (full screen) | arm + ink + laser dot |

**Dynamic `ignoresMouseEvents`:** in `tick()`, computed per frame:
`catchMouse = overDock && tapInstalled && !normalCursor &&
!interactHeld`. Only when `catchMouse` changes is
`ignoresMouseEvents` toggled (i.e. `false` exactly over the Dock
area). Purpose: when the cursor is over the Dock, the overlay takes
the mouse events itself so the Dock triggers no hover/cursor
reaction (cooperates with `CursorHider.reassert(fighting:)`, see
§5.4).

### 1.2 Size and position relative to the screen

- Frame = **exactly the `frame` of the screen the mouse is on**
  (`currentScreen()` = first screen whose frame contains the mouse;
  fallback `NSScreen.main`, then `screens.first`).
- Initialisation: frame from `NSScreen.main ?? screens.first`,
  fallback default **1440×900** (if no screen is found).
- The overlay is **single-screen**: it always covers only the one
  screen under the mouse fully and "jumps" with the mouse between
  screens (§1.3).

### 1.3 Behaviour on monitor changes

In `tick()`, every frame is checked against `currentFrame`. On
`currentFrame != screen.frame`:
1. `currentFrame` is set to the new screen.
2. If the window was already placed once (`moving == true`):
   `release()` is called (end the active stroke, reset
   `held`/`downPoint`) and `revealUntil = now + 1.5 s` (toolbar
   flashes briefly).
3. Always: `armView.ink.clear()` — **all ink is deleted**.
4. `window.setFrame(screen.frame, display: false)` — the window
   jumps to the full frame of the new screen.
5. `armView.frame` = new size; `toolbar.place(on: screen)` — the
   toolbar is re-positioned.

### 1.4 Lifecycle

**`activate()`** — call sequence, guards included:
- Guard: already active → only return `inputTap.isInstalled`.
  Guard: `AXIsProcessTrusted()` false → `onNeedsPermission()`
  (welcome window), return `false`.
- `isActive = true`, `currentFrame = nil`, warm the tap sound
  (`tapSound.warm()`).
- `CursorHider.hide()`, first `tick()`, `window.orderFrontRegardless()`.
- Start the busy timer: 120 Hz (see §1.5).
- `ProcessInfo.beginActivity(.userInitiated, .latencyCritical)` —
  sleep prevention + latency criticality.
- `inputTap.install()`, set `interactKey`,
  `inputTap.setActive(installed)`.
- Place the toolbar on the screen, `setNeedsPermission(!installed)`,
  `toolbar.show()`, `revealUntil = now + 3 s`.
- First run (UserDefaults key `firstRunHintShown`, once): hint
  "Click to tap / Drag to draw / (Hold ⌥ to click for real) / Esc
  to exit", `revealUntil = +10 s`, hint auto-hidden after 10 s.
- Register the Esc hotkey, `onActiveChanged()` (→ update the
  menubar icon).

**`deactivate()`**: stop timer + idle monitors,
`inputTap.setActive(false)`, `endActivity`, `held = false`,
`downPoint = nil`, `ink.clear()`, `ignoresMouseEvents = true`,
`window.orderOut`, hide the toolbar, reset `normalCursor`/
`pointerHidden`, clear `passThroughRects`, remove the Esc hotkey,
`ownMenuOpen = false`, `CursorHider.show()`, `onActiveChanged()`.

**`exit()`** = `clearInk()` + `deactivate()` (the path via Esc,
menu, opening Settings/welcome/updates).

**`toggle()`**: `isActive ? deactivate() : activate()`.

### 1.5 Tick loop and pacing

`tick()` runs as a `Timer` on `RunLoop.main` in `.common` mode and
does per pass:
screen-change check (§1.3) → note mouse movement (`stillSince`) →
`updateZones()` (§2.5) → dock logic (`overDock`, `catchMouse`
toggle) → `CursorHider.reassert(fighting:overDock, urgent: urgent)`
(`urgent = interactHeld || menuHover || now < guardCursorUntil`) →
`checkPermission()` (1-s polling, §6.6) →
`armView.aim(cursor: local mouse position)` → if `downPoint ==
nil`: `updatePace(busy:)` and end; otherwise: **button-state
polling** (`CGEventSource.buttonState(hidSystemState, .left)`) as a
safety net (see §2.7) and `drag()`.

**Pacing:**
- Busy: **120 Hz** (`busyInterval = 1.0/120.0 s` ≈ 8.33 ms).
- Idle: **20 Hz** (`idleInterval = 1.0/20.0 s` = 50 ms), stepped
  down after **0.5 s** (`idleAfter`) without mouse movement **and**
  without button-down **and** without `armView.isSettling` **and**
  without `ink.isDrawing` **and** without a busy condition
  (dock/hover/settling).
- Wake from idle: mouse movement, button event (`noteButtonEvent()`
  → `wake()`), drag, or `NSEvent` global/local monitors for
  `[.mouseMoved, .leftMouseDragged, .rightMouseDragged,
  .otherMouseDragged, .leftMouseDown, .rightMouseDown,
  .otherMouseDown, .flagsChanged]`.

### 1.6 Constants (OverlayController)

| Constant | Value |
|---|---|
| Busy interval | 1/120 s ≈ 8.33 ms |
| Idle interval | 1/20 s = 50 ms |
| Idle after | 0.5 s |
| Fallback screen | 1440 × 900 px |
| Window level | screenSaver + 2 ≈ 1002 |
| Menu scan slow / fast | 0.25 s / 0.05 s |
| "recent button event" | 2 s |
| `menuOpeningUntil` | 1 s |
| `revealUntil` (active) / (screen change) / (first-run hint) | 3 s / 1.5 s / 10 s |
| Hint auto-hide | 10 s |
| Toolbar near-zone | frame `insetBy(dx:-80, dy:0)` ∪ `offsetBy(dy:90)` ∪ `insetBy(dy:-10)` |
| Menu bar height | `max(24, frame.maxY − visibleFrame.maxY)` |
| Menu bar "below" zone | 40 px below the menu bar (menu-scan trigger) |
| Permission polling | 1 s |
| `guardCursorUntil` after ⌥-up | 2 s |

### 1.7 State machine (window)

| State | Entry | Transitions |
|---|---|---|
| OFF | app start, `deactivate()` | `toggle()` + `AXIsProcessTrusted()` → ON (active); without trust → welcome window, stays OFF |
| ON (active) | `activate()` | Esc / tray toggle / menu / open settings → OFF; monitor change → stays ON, window re-framed + `ink.clear()` + `release()` (see §1.3) |

```
OFF ──toggle (trusted)──▶ ON ──Esc/tray/menu──▶ OFF
                            │
                            └──screen change──▶ ON (re-framed, ink cleared)
```

## 2. Click and input logic (InputTap + OverlayController)

### 2.1 Tap configuration

`CGEvent.tapCreate(tap: .cgSessionEventTap, place:
.headInsertEventTap, options: .defaultTap)` — **session-level tap,
at the head of the chain, active** (i.e. it may swallow and modify
events).

**Event mask (9 CGEventTypes):**

| CGEventType | Raw | Role in the tap |
|---|---|---|
| `leftMouseDown` | 1 | swallowed → "tiny tap" (arm press + sound) |
| `leftMouseDragged` | 2 | callback + **rewritten to `mouseMoved`** (raw 7) |
| `leftMouseUp` | 3 | swallowed → release |
| `rightMouseDown` | 4 | swallowed (like left) |
| `rightMouseDragged` | 5 | rewritten to `mouseMoved` (no callback) |
| `rightMouseUp` | 6 | swallowed |
| `otherMouseDown` | 25 | swallowed (further mouse buttons) |
| `otherMouseDragged` | 26 | rewritten to `mouseMoved` |
| `otherMouseUp` | 27 | swallowed |

Also handled: `tapDisabledByTimeout` (20) and
`tapDisabledByUserInput` (21).

The tap runs on a **dedicated thread** ("TinyHand event tap", QoS
`.userInteractive`) with a `CFMachPortCreateRunLoopSource` in
`.commonModes`; it is **created deactivated after installation**
and enabled with `setActive(true)`. All callbacks are pushed to the
main thread via `DispatchQueue.main.async` — the tap thread itself
does only O(1) work (flag checks, `passThroughRects` lookup), so a
timeout is unlikely; if one happens anyway: immediate re-enable.

### 2.2 Decision order per event (`handle`)

| Step | Condition | Action | Result |
|---|---|---|---|
| 1 | every event | measure latency (`maxWaitMs`, only if < 600 s) | diagnostic (max delay event-timestamp → tap callback) |
| 2 | `tapDisabledByTimeout` / `tapDisabledByUserInput` | if active: re-enable the tap immediately | pass through |
| 3 | tap inactive | — | pass through |
| 4 | button-down (L/R/O) **and** interact key (⌥) in `event.flags` **or** in `CGEventSource.flagsState(.hidSystemState)` | `interactPress = true`, `onInteractDown` (main) | continue to step 5 |
| 5 | `interactPress` active | remove the interact key **from `event.flags`**; on every mouse-up: `interactPress = false` + `onInteractUp` | **pass through** — "real click" without the ⌥ modifier |
| 6 | button-down + position in `passThroughRects` | `passingThrough = true`, `onPassThroughPress(position)` | continue to step 7 |
| 7 | `passingThrough` | on every mouse-up: `passingThrough = false` | pass through |
| 8 | button-down (L/R/O) | `onMouseDown` (main) | **swallow** (callback returns `nil`) |
| 9 | button-up (L/R/O) | `onMouseUp` (main) | **swallow** |
| 10 | drag (L/R/O) | for `leftMouseDragged`: `onLeftDragged` (main); then `event.type := mouseMoved` | pass through **as `mouseMoved`** — the app sees only cursor movement, no button-drag events |
| 11 | everything else | — | pass through |

Order matters: the interact-key check **before** the pass-through
check (an ⌥-click in the menu bar is still a real click), pass-
through **before** swallowing.

### 2.3 What a tap does ("hand at the click position")

The hand does **not** appear at the click position — it follows
the cursor every tick (`aim()`, §4.3). A tap only triggers the
**press animation** of the already-aimed hand:

- `onMouseDown`: `armView.press()` (`pressAmount = 1` → hand
  shrinks 6 %, lift drops 80 %, shadow gets stronger),
  `held = true`, play the tap sound, hide the first-run hint,
  `downPoint = mouse position`, `dragEvents = 0`, log,
  `noteButtonEvent()` (→ 120 Hz).
- Down + up without ≥ 4 pt movement: `release()` → `held = false`,
  `downPoint = nil`, `ink.end()` is a no-op (no stroke started).
- The click never reaches the app underneath (swallowed, steps
  8/9).

### 2.4 "Hold and drag to draw" — which event starts which mode

- **Mode start**: `onLeftDragged` (tap step 10, callback) **and**
  in parallel the tick-loop polling (§2.7).
- `onLeftDragged`: `dragEvents += 1`, `drag()`, `wake()` (forces
  120 Hz).
- `drag()`:
  - if `!ink.isDrawing` and `distance(mouse, downPoint) ≥ 4 pt` →
    `ink.begin(at: downPoint, width: inkWidth)` — the stroke
    starts at the **original down position**, not the first drag
    point;
  - else/always: `ink.extend(to: mouse)` — points are appended
    only at **≥ 1.5 pt** distance from the last point (noise
    suppression, §3).
- **Drag while drawing**: every further `leftMouseDragged` event
  extends the active stroke; for the app underneath it is rewritten
  to `mouseMoved` — it sees only pure cursor movement, neither
  button-down nor drag. Additionally `tick()` calls `drag()` per
  frame while `downPoint` is set → the stroke also follows without
  drag events (polled mouse position).
- **End**: `onMouseUp` (tap step 9) **or** the button polling in
  the tick (if `buttonSeenDown && !down`) → `release()`:
  `held = false`, `downPoint = nil`, `ink.end()` (freeze + fade or
  keep the stroke, §3).

### 2.5 Pass-through regions (`passThroughRects`)

Computed per tick in `updateZones()` and handed to the tap (in CG
coordinates, i.e. y-flipped over the primary screen height):

| Region | Source |
|---|---|
| Menu bar of the current screen | `height = max(24, frame.maxY − visibleFrame.maxY)`, top of the screen |
| Open menus | `CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements])`, windows with layer == `CGWindowLevelForKey(.popUpMenuWindow)`; scan interval 0.25 s, 0.05 s when a menu is "likely" (menu rects non-empty, own menu open, `menuOpeningUntil` active, button event < 2 s ago, mouse in menu bar + 40 px below) |
| Toolbar | only while `revealed` |
| Status item (menubar icon) | `extraPassThrough` = window frame of the `statusItem.button` (AppDelegate) |

Additionally: `suspendInput(true)` while the **own menu** is open
(`menuWillOpen`/`menuDidClose`) → the tap is fully deactivated. A
click **into the menu bar** sets `menuOpeningUntil = now + 1 s`
(grace window until the menu appears).

### 2.6 ⌥ (Option) = "real click"

- `Preferences.interactKey` (default **⌥**, configurable,
  `.off` possible) is passed to the tap as `CGEventFlags`.
- When the interact key is held (checked at `event.flags`
  **and** in the HID system state):
  - **all** clicks (L/R/O) pass through **unchanged** — only the
    interact key is removed from the flags → a "real" click
    **without** the Option modifier (app-specific ⌥ behaviours
    like word-jumping in text fields are triggered, not the
    TinyHand logic);
  - arm press animation, `held = true` (**no** tap sound — that
    lives only in the swallowed path);
  - `updateZones`: `normal = true` → **system cursor becomes
    visible**, hand is hidden (`pointerHidden = true`), while
    `!drawing && !interactKeepsHand && (interacting || over menu)`;
  - on every mouse-up: `onInteractUp` → `held = false`,
    `guardCursorUntil = now + 2 s`,
    `CursorHider.reassert(urgent: true)`.
- `Preferences.interactKeepsHand`: if set, the hand stays visible
  in interact mode too.

### 2.7 Timeout behaviour and safety net

- **No click timeout**: the `held`/`downPoint` states last as long
  as the physical button is held. `tick()` polls
  `CGEventSource.buttonState(.hidSystemState, .left)`:
  - `down` → `buttonSeenDown = true`;
  - `buttonSeenDown && !down` → `release()` — catches mouse-up
    events the tap missed (e.g. after it was temporarily
    deactivated) and ends the stroke/press reliably.
- The OS deactivates unresponsive taps → the app receives
  `tapDisabledByTimeout` (20) / `tapDisabledByUserInput` (21) and
  **re-enables the tap immediately** if it was active.
- `maxWaitMs`: pure diagnostic — the largest measured delay
  between event timestamp and tap callback (only values < 600 s);
  `tapMaxWaitMs`/`resetTapWait()` expose it (for the
  settings/latency display).

### 2.8 Constants (input)

| Constant | Value |
|---|---|
| Stroke start threshold | 4 pt (drag distance from `downPoint`) |
| Point spacing (ink) | 1.5 pt |
| Stroke width | `max(3, screenH × 0.0055)` pt (e.g. 900 pt → ≈ 5 pt) |
| `guardCursorUntil` | 2 s after ⌥-up |
| `menuOpeningUntil` | 1 s after a click into the menu bar |
| "recent" button-event window | 2 s |
| `maxWaitMs` diagnostic | only values < 600 s |
| Interact key | ⌥ (Option), configurable, `.off` possible |

### 2.9 State machine (pointer interaction)

```
 OFF ──toggle (trusted)──▶ ON-IDLE
                            │
   ┌────────────────────────┤
   │                        │ Button-Down (swallowed)
   │                        ▼
   │                      PRESS ──Drag ≥ 4 pt──▶ DRAWING
   │                        │                      │
   │                        │  Mouse-Up            │ Mouse-Up (tap or
   │                        ▼ (tap or tick)        │ button polling)
   │                     ON-IDLE ◀─────────────────┘
   │                        │
   │ Button-Down + ⌥        ▼ (real click, flag stripped,
   │ (pass-through,         system cursor visible, hand hidden)
   │  cursor shown)   INTERACT ──⌥ up / mouse-up──▶ ON-IDLE
   │                        │ (guardCursorUntil + 2 s)
   └──deactivate (Esc / tray / menu / settings)──
```

Supplementary **NORMAL MODE** (system cursor visible, hand
hidden): active during ⌥-interact, menu-bar hover, an open menu,
the own menu — **and** `!drawing && !interactKeepsHand`. Monitor
change in any ON state: `release()` + `ink.clear()` + re-frame
(§1.3).

## 3. Ink / drawing (Ink)

### 3.1 Data structure

- `points: [CGPoint]` — only for the **active** stroke.
- Active stroke = a single `CAShapeLayer` (`stroke`) in
  `ink.layer` (`CALayer`, `masksToBounds = false`, fill = whole
  window).
- Finished strokes remain as sublayers in `ink.layer` (only the
  fade elapsing or `clear()` removes them);
  `isDrawing = (stroke != nil)`; `inkStrokes = layer.sublayers.count`
  (debug).

### 3.2 Path construction (`redraw()` at every point)

- `move` to the first point; with only one point: `addLine` to
  itself → a **dot** (visible via the round line cap).
- Smoothing: for each successive point pair a **quadratic curve to
  the midpoint** (control point = previous point) — classic
  midpoint smoothing; the path therefore runs half a segment behind
  the mouse.
- Last segment: straight line to the last point.
- The whole path is **rebuilt** at every `extend` (no incremental
  append).

### 3.3 Rendering properties

| Property | Value |
|---|---|
| Stroke width | `inkWidth = max(3, screenH × 0.0055)` pt (e.g. 900 pt → ≈ 5 pt) |
| Line cap / line join | round / round |
| Colour | §3.4 |
| Shadow | black, opacity 0.18, radius 1.5 pt, offset (1, −1.5) |
| Fill | none (`fillColor = nil`) |
| Rasterisation (after `end`) | `shouldRasterize = true`, `rasterizationScale = backingScaleFactor` (Retina: 2) |

### 3.4 Colours

- Default **purple**: `sRGB(0.53, 0.33, 0.95)` = `#8754F2`
- **Red**: `sRGB(1.0, 0.16, 0.12)` = `#FF291F` (used by the laser
  pointer as fill + glow)
- User colour: `Ink.hex(0xRRGGBB)` (UInt32 → sRGB channels /255,
  alpha 1)
- Propagation: `Preferences.changed` →
  `armView.updateInkColor()` →
  `ink.color = Preferences.inkChoice.resolved(for: style)` (the
  colour may differ per pointer style); additionally at
  `setStyle()`.

### 3.5 Stroke lifecycle

1. `begin(at: width:)` — create the shape layer (stroke colour, no
   fill, line width, round caps/joins, shadow), add to the layer,
   first point, `redraw()`.
2. `extend(to:)` — append the point **only at ≥ 1.5 pt** distance
   from the last point; rebuild the path.
3. `end()` — `stroke = nil`, `points = []`, `freeze()`, then fade
   (or keep).
4. `clear()` — discard the active stroke + **remove all**
   sublayers.

**`freeze()`**: bounding box of the path + padding
`lineWidth/2 + shadowRadius × 3 + max(|shadowOffset|) + 2`,
rounded to integers; the layer bounds/position are set to it and
the stroke is **rasterised** (performance: no more vector
re-rendering).

**Fade**: `end()` with `fadeSeconds > 0` (`keep == false`):
opacity animation 1 → 0 after `delay = max(0.5, fadeSeconds)`,
duration **0.6 s**, ease-in, `fillMode forwards`; the sublayer is
removed from the layer after `delay + duration`. With
`fadeSeconds ≤ 0` (`keep`): the stroke stays permanently.

### 3.6 Maximum sizes / limits

- **No** upper bound on stroke count, point count or stroke size
  (no cap in the code).
- Implicit limits: window = screen frame; point spacing ≥ 1.5 pt;
  stroke starts only at ≥ 4 pt drag; fade bounds accumulation at
  `fadeSeconds > 0`.

### 3.7 State machine (ink)

```
EMPTY ──begin (Drag ≥ 4 pt)──▶ ACTIVE ──extend (≥ 1.5 pt/point)──▶ ACTIVE
                                │
                                │ end (mouse-up / release)
                                ▼
                            FROZEN ──fadeSeconds > 0──▶ FADE (delay ≥ 0.5 s + 0.6 s) ──▶ removed
                                  └──fadeSeconds ≤ 0──▶ KEEP (stays until clear)
CLEAR (from any state): deactivate, screen change, "Clear Drawing" (menu/hotkey), exit
```

## 4. ArmView (arm and hand rendering)

### 4.1 Structure

`NSView` with a `CALayer` tree (in this order, i.e. ink is under
the arm):

```
root
├─ ink.layer      (ink plane, §3)
├─ group          (arm)
│  ├─ rodLayer    (arm stick: stretchable image crop)
│  └─ handLayer   (hand: image crop at the arm end)
└─ dotLayer       (laser dot, + dotCore)
```

- `rodLayer`/`handLayer`: `contentsGravity = .resize`,
  `anchorPoint = (0.5, 0)` (anchor at the bottom),
  `contentsScale = backingScaleFactor` (Retina: 2), initial shadow
  black @ 0.38 opacity.
- `dotLayer`: fill `Ink.red` (`#FF291F`), red glow shadow
  (opacity 1, offset 0, radius dynamic); `dotCore`: fill
  `sRGB(1, 0.86, 0.82, α 0.95)` ≈ `#FFDBD1`.

### 4.2 Image split (one asset, two UV windows)

One `HandAsset` image per style (e.g. `.lavender`), cropped via
`contentsRect` (normalised asset parameters
`rodX, rodEnd, wrist, handTop, tip, tipX, aspect`):
- Rod: `(0, 1 − rodEnd, 1, rodEnd − wrist)` — from the wrist down
  to the arm end (gets stretched)
- Hand: `(0, 1 − wrist, 1, wrist − handTop)` — from the hand top
  down to the wrist (fixed size, sits at the rod end)
- The display image is cached: height rounded in **64-px steps**,
  capped at **90 %** of the full height; re-supplied only when the
  needed height changes.

### 4.3 Geometry per tick (`aim(cursor:)`)

1. **Grip target** `x = cursor.x + 0.30 × screenWidth` (the arm
   comes from the right/below), clamped to `[0.15, 1.05] ×
   screenWidth`.
2. **Grip smoothing**: `gripX += (target − gripX) × 0.08`
   (exponential approach per tick; 120 Hz).
3. **Grip position**: `(gripX, −0.12 × screenHeight)` — the anchor
   lies **12 % of the screen height below the visible area**.
4. `reach = |cursor − grip|`, `aimAngle = atan2(Δy, Δx)`.
5. `handPts = pointerSize × screenHeight × (1 − 0.06 ×
   pressAmount)` (6 % shorter on press); `s = handPts /
   (wrist − handTop)`; `widthPts = s × aspect`.
6. Lateral tip offset `tipOffX = (tipX − rodX) × widthPts`;
   `along = √(reach² − tipOffX²)`; `rodLen = along − handTipPts`,
   **minimum `0.05 × screenHeight`**.
7. `rotation = aimAngle − atan2(rodLen + handTipPts, tipOffX)`;
   the `group` is rotated around the grip.
8. Application: `rodLayer` bounds `(widthPts, rodLen)` at the
   grip; `handLayer` bounds `(widthPts, handPts)` at the rod end;
   `group` bounds `(widthPts, rodLen + handPts)`, position =
   grip, `CATransform3DMakeRotation(rotation, 0, 0, 1)`.

→ The **fingertip** (laterally offset by `tipX`) points at the
cursor; the arm stretches until it reaches it.

### 4.4 Press animation

- On press: `pressAmount = 1` (`press()` at mouse-down /
  interact-down).
- While `!held`: `pressAmount += (0 − pressAmount) × 0.18` per
  tick → **× 0.82 decay per tick**.
- Effects: hand **6 % shorter**; **lift** `lift = 0.06 ×
  screenHeight × (1 − 0.8 × pressAmount)` (80 % lower on press →
  the hand "pushes"); laser radius **+ 20 %**; shadow radius
  `+ 5 pt`; shadow opacity `+ 0.02`.
- Shadow: offset `(lift × 0.6, −lift)` rotated by `−rotation`
  (the shadow stays "below" the arm); radius `max(1, lift × 0.35)
  + 5 × pressAmount`; opacity `0.26 + 0.02 × pressAmount` (only
  while `showShadow`).

### 4.5 Laser style

- No arm; **dot directly at the cursor position**:
  - `r = max(4, screenHeight × 0.0038 × pointerSize / 0.13) × (1
    + 0.2 × press)` (default `pointerSize ≈ 0.13` → `r = max(4,
    0.0038 × H)`).
  - Core = `0.45 × r` (lighter core `#FFDBD1` @ 0.95); red glow
    shadow, radius `r × (2.2 + press)`.
- Visibility: `pointerHidden` → hand style: `group` hidden; laser
  style: `dotLayer` hidden (each style hides the other's layers).

### 4.6 Update deduplication and settling

- Pose = `[rotation, rodLen, handPts, widthPts, gripX, lift,
  pressAmount, showShadow?, aspect]` quantised to 0.01 (× 100
  rounded); **no layer update while nothing changed**.
- Laser pose = `[r, x, y]` quantised.
- `isSettling = pressAmount > 0.002 || |gripTarget − gripX| > 0.5
  pt` → keeps the 120-Hz pace (see §1.5).

### 4.7 Ink colour propagation

- `ink.color` is set by `updateInkColor()`:
  `Preferences.inkChoice.resolved(for: style)` — at
  `Preferences.changed` (observed in `ArmView.init` via
  NotificationCenter, triggered in `OverlayController`) and at
  `setStyle()`.
- `setStyle()`: a style change loads the asset; **fallback**: a
  non-laser style without an asset → `style = .laser`; sets
  `group.anchorPoint = (a.rodX, 0)` and the UV `contentsRect`
  (see §4.2).

### 4.8 Constants (ArmView)

| Constant | Value |
|---|---|
| Grip lean | 0.30 × screenWidth |
| Grip clamp | [0.15, 1.05] × screenWidth |
| Grip depth (below the screen) | 0.12 × screenHeight |
| Grip follow (smoothing) | 0.08 per tick |
| Min rod length | 0.05 × screenHeight |
| Lift | 0.06 × screenHeight × (1 − 0.8 × press) |
| Press decay | × 0.82 per tick |
| Press hand scaling | − 6 % |
| Stroke width (`inkWidth`) | max(3, screenH × 0.0055) pt |
| Laser radius | max(4, H × 0.0038 × pointerSize / 0.13) × (1 + 0.2 × press) |
| Laser core | 0.45 × r |
| Laser glow | r × (2.2 + press) |
| Laser core colour | sRGB(1, 0.86, 0.82, α 0.95) ≈ `#FFDBD1` |
| Pose quantisation | 0.01 |
| Settling threshold | press > 0.002; Δgrip > 0.5 pt |
| Image step / cap | 64 px / 90 % of the full height |
| Shadow (initial) | black, opacity 0.38 |
| Shadow (per tick) | opacity 0.26 + 0.02 × press (while showShadow); radius max(1, lift × 0.35) + 5 × press |

## 5. CursorHider

### 5.1 When hidden / when shown

- **Hidden**: at `activate()` (`CursorHider.hide()`), and from
  NORMAL MODE out again on every tick (when the normal condition
  ends).
- **Shown**: at `deactivate()` (`CursorHider.show()`), and in
  **NORMAL MODE** (`updateZones`: interact key ⌥, menu-bar hover,
  open menu, own menu open — **and** `!drawing &&
  !interactKeepsHand`).

### 5.2 Mechanics (counter balance)

- `hide()`: idempotent; `CGDisplayHideCursor(CGMainDisplayID())`
  (display-based reference counter), `hideCount = 1`,
  `hiddenAt = now`.
- `show()`: idempotent; `CGDisplayShowCursor` is called
  **`hideCount` times** (balance — every reassert had added a
  hide), `hideCount = 0`.
- `reassert(fighting, urgent)`: called **per tick** while hidden;
  acts only when
  - the **cursor seed** changed (`CGSCurrentCursorSeed() !=
    lastSeed` — e.g. an app sets a custom cursor), **or**
  - the interval elapsed: **urgent = 0 s** (interact, menu hover,
    within `guardCursorUntil`), **fighting = 0.03 s** (over the
    dock), **settling = 0.05 s** (first 1 s after hide),
    **steady = 1 s**.
  - Each reassert: `SetsCursorInBackground = true` +
    `CGDisplayHideCursor`, `hideCount += 1`.
- `isSettling` (hidden && < 1 s) → keeps the 120-Hz pace (§1.5).

### 5.3 Background hiding

- Private CoreGraphics window-server API: `dlopen(nil)` +
  `dlsym` for `CGSMainConnectionID` and
  `CGSSetConnectionProperty`, property `"SetsCursorInBackground"
  = kCFBooleanTrue`.
- Effect: the cursor stays hidden **even when another app is in
  the foreground** — necessary because TinyHand is a menubar
  background app and the system cursor sits in foreign windows.

### 5.4 Dock fight

- `DockArea.contains(cgPoint)`: the dock window frame is read
  **every 1 s** on a utility queue via Accessibility
  (`com.apple.dock` → `AXChildren[0]` → position/size,
  `AXUIElementSetMessagingTimeout = 0.25 s`); `contains()` with an
  **8-px margin**.
- `overDock` → `reassert(fighting: true)` (30-ms cadence, because
  the dock tries to reclaim its cursor/hover) + **`catchMouse`**
  (the overlay takes the mouse events itself in the dock area →
  `ignoresMouseEvents = false`, see §1.1) + busy pace.

### 5.5 Constants (CursorHider)

| Constant | Value |
|---|---|
| Reassert interval urgent / fighting / settling / steady | 0 s / 0.03 s / 0.05 s / 1 s |
| Settling window | 1 s after hide |
| `guardCursorUntil` (urgent) | 2 s after ⌥-up |
| Dock read interval | 1 s |
| Dock AX timeout | 0.25 s |
| Dock margin | 8 px |

### 5.6 State machine (cursor)

```
VISIBLE ──activate()──▶ HIDDEN
HIDDEN ──NORMAL MODE (⌥ / menu bar / menu / own menu, !drawing, !interactKeepsHand)──▶ VISIBLE
VISIBLE ──condition ends──▶ HIDDEN (reassert cadence)
HIDDEN ──deactivate()──▶ VISIBLE (show hideCount times, counter balanced)
```

## 6. AppDelegate

### 6.1 Start sequence (`applicationDidFinishLaunching`)

1. `NSApp.mainMenu = editingMenu()` — app menu (Close ⌘W, Quit
   ⌘Q) + Edit menu (Undo/Redo/Cut/Copy/Paste/Select All); needed
   for shortcut recording in the settings.
2. `HandAsset.preloadThumbnails` for all styles.
3. Log the launch path + `AXIsProcessTrusted()`.
4. `CursorHider.enableBackgroundHiding()` (see §5.3).
5. Wire the callbacks: `overlay.onActiveChanged → updateIcon`;
   `overlay.onSoundChanged → refreshMenu`;
   `overlay.extraPassThrough → [statusItem-button-window-frame]`;
   `overlay.onNeedsPermission → welcome.show()`;
   `welcome.onTryIt → overlay.activate()`.
6. `enableLaunchAtLoginOnFirstRun()` (§6.5).
7. `updater.start()`.
8. `setupStatusItem()` (§6.2).
9. `setupSettings()` (shortcut apply with rollback; while
   recording, the global hotkeys are unregistered).
10. `registerHotKeys()` (toggle + clear, §6.4).
11. Show the welcome window when `!WelcomeWindow.shownKey`
    **or** `!AXIsProcessTrusted()`.

`applicationWillTerminate`: `overlay.deactivate()`.

### 6.2 Menubar icon

- `NSStatusItem` with `variableLength`; icon **18 × 18 px**,
  template (dark-mode capable): `menubar_on` / `menubar_off`,
  fallback SF symbols `hand.point.up.left` respectively
  `hand.point.up.left.fill`.
- **Left click → `overlay.toggle()`**; right click **or**
  Ctrl+click → menu.
- Icon + tooltip are updated on every activity change
  (`updateIcon`).

### 6.3 Menu

| Entry | Action |
|---|---|
| "Allow Accessibility…" | hidden when `AXIsProcessTrusted()`; → welcome window |
| "Turn Pointer On/Off" + shortcut display | `overlay.toggle()` |
| "Clear Drawing" + shortcut display | `overlay.clearInk()` |
| "Tap Sound" | checkable; sound per style |
| Separator | |
| "Settings…" (⌘,) | `overlay.exit()` + settings window |
| "Check for Updates…" | only when available; `overlay.exit()` + updater |
| Separator | |
| "Quit TinyHand" (⌘Q) | `overlay.deactivate()` + `NSApp.terminate` |

- `menuWillOpen` → `overlay.suspendInput(true)`,
  `menuDidClose` → `overlay.suspendInput(false)` (the tap is fully
  deactivated while the own menu is open; see §2.5).
- `refreshMenu()` before every open (titles, shortcut displays,
  sound check, permission visibility).

### 6.4 Global hotkeys

- `HotKeyCenter` (Carbon event registry): **toggle shortcut** →
  `overlay.toggle()`, **clear shortcut** → `overlay.clearInk()`.
- Registration is **atomic**: both or none; on failure the old
  shortcuts are restored.
- Settings recording: `onRecording` → hotkeys deregistered, then
  re-registered afterwards.
- Esc (`kVK_Escape`, no modifiers) is registered by the
  OverlayController (only active && no open menu, §1.4).

### 6.5 First run and single-instance

- **Single-instance: not present in the visible files** — no
  single-instance check (no `NSWorkspace`/`runningApplications`
  guard). For the Windows port this must be added explicitly (see
  §8).
- First-run flags (UserDefaults): `firstRunHintShown` (overlay
  hint), `loginItemSetUp` (launch at login, **only** if the app is
  installed in `/Applications/` or `~/Applications/`; sets
  `Preferences.launchAtLogin = true`), `WelcomeWindow.shownKey`.
- Permission model: `AXIsProcessTrusted()` — **no automatic TCC
  prompt**; the welcome window offers a "Try it" button;
  `checkPermission()` in the tick polls **every 1 s**: once the app
  is trusted, the tap is installed **live** and the toolbar
  permanence indicator is removed.

### 6.6 Constants (AppDelegate)

| Constant | Value |
|---|---|
| Menubar icon | 18 × 18 px, template |
| Permission polling | 1 s |
| Launch-at-login flag | `loginItemSetUp` (only in /Applications) |
| Welcome trigger | `!shownKey` or `!AXIsProcessTrusted()` |

## 8. Windows mapping

| macOS mechanism | Win32 equivalent | Notes / deviations |
|---|---|---|
| Borderless, transparent, focus-free overlay window (custom NSWindow subclass) | `HWND` with `WS_POPUP \| WS_EX_LAYERED \| WS_EX_TOPMOST \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE` | no taskbar entry, no activation; transparency via per-pixel alpha (layered window) or own rendering |
| Window level `screenSaver + 2` (≈1002) | `WS_EX_TOPMOST` + periodic `SetWindowPos(hwnd, 0, 0, 0, 0, SWP_NOMOVE \| SWP_NOSIZE \| SWP_NOACTIVATE, HWND_TOPMOST)` | Win32 has no free Z levels; "above everything" = Z-order reassert in the tick (120/20 Hz); the menu bar is handled on Windows via pass-through logic |
| `canBecomeKey`/`canBecomeMain = false` | `WS_EX_NOACTIVATE` | the window is never the foreground window |
| `ignoresMouseEvents` (per-tick toggle, dock) | toggle `WS_EX_TRANSPARENT` via `SetWindowLongPtr(GWL_EXSTYLE, …)` | hit-test pass-through; replicate exactly the `catchMouse` behaviour (§1.1) |
| `collectionBehavior` (Spaces/fullscreen) | no equivalent | Windows has no Spaces; ignore |
| `CGEventTap` (`.cgSessionEventTap`, `.headInsertEventTap`, `.defaultTap`; 9 mouse types; swallow + rewrite) | `SetWindowsHookEx(WH_MOUSE_LL, …)` on a dedicated thread with its own message loop | LL hook: swallow = return `1` instead of `CallNextHookEx`; the callback runs on the installing thread → 1:1 mapping of the dedicated tap thread; the hook callback must stay lean (like here: only O(1) work, dispatch UI work asynchronously) |
| Swallow clicks (L/R/O down + up) | in the hook: `WM_LBUTTONDOWN/UP`, `WM_RBUTTONDOWN/UP`, `WM_XBUTTONDOWN/UP` (other = XButton 1/2) → return `1` | direct counterpart |
| Drag → `mouseMoved` rewrite | **not possible with `WH_MOUSE_LL`** (events cannot be type-rewritten, only blocked or passed through) | Approximation: swallow `WM_LBUTTONDOWN` anyway (tiny tap) → the app gets no click start; the physical movement still produces `WM_MOUSEMOVE` (the button state is in `wParam`). Consequence: the app sees movement **with** the button pressed instead of pure movement — acceptable for most apps; strict equivalence would require in-process hooks (no user-level equivalent) |
| ⌥ "real click" (flag strip + pass-through) | in the hook check `GetKeyState(VK_MENU)` (respectively the configurable interact key) → `CallNextHookEx` | **flag strip not possible** → the app sees Alt held (e.g. word-jumping in text fields). Document or accept the deviation; deeper rewriting = no user-level equivalent |
| Pass-through regions (menu bar, menus, toolbar, status item) | in the hook: `GetCursorPos()` + region logic — menu bar: frame of the foreground app (`GetForegroundWindow()` + title area + `SM_CYMENU`); open menus: `GetGUIThreadInfo(fgThreadID).hwndActiveMenu`; toolbar/status: `GetWindowRect` | the macOS menu bar (global, top, ≥ 24 px) has no exact counterpart on Windows (per-app menu bar in the window); a per-app approximation is needed |
| Menu detection (`CGWindowListCopyWindowInfo`, `popUpMenuWindow` level) | `EnumWindows` for `WS_POPUP` windows of class `#32768` (context menus) + `GetGUIThreadInfo().hwndActiveMenu` | for the pass-through rects of open menus |
| Status-item frame (`extraPassThrough`) | taskbar/tray region: `FindWindow("Shell_TrayWnd")` + `GetWindowRect` | let tray icon clicks pass through |
| `CGDisplayHideCursor`/`CGDisplayShowCursor` (display counter) | transparent standard cursors via `SetSystemCursor`, restored with `SPI_SETCURSORS` | `ShowCursor` has a per-thread counter and cannot hide cursors supplied by other foreground apps; v0.12 replaces the system shapes for the active session |
| "SetsCursorInBackground" (private CGS API) | covered by the system cursor replacement | the standard Windows cursor stays transparent when another app owns mouse input |
| Cursor seed change (`CGSCurrentCursorSeed`) | no public API | substitute: a reassert timer (1 s / 30 ms) suffices; optionally a `GetCursorInfo` query, but no seed |
| Dock area (AX, 1 s, 8-px margin) | `FindWindow("Shell_TrayWnd")` + `GetWindowRect`; auto-hide handling (taskbar visibility/position) | keep the 8-px margin |
| NSEvent global/local monitors (wake) | the `WH_MOUSE_LL` hook itself is the wake source (every event → wake the 120-Hz loop) | no separate monitors needed |
| `tapDisabledByTimeout` (20) | LL hooks are not auto-deactivated | Windows may remove a hook for sluggish callbacks (task manager); keep the callback lean; optionally a `GetModuleHandle`-based re-install on `WH_MOUSE_LL` errors |
| `AXIsProcessTrusted` (TCC) | no permission for `WH_MOUSE_LL` (user scope, no admin) | the welcome/permission screen is skipped; the 1-s permission polling becomes superfluous |
| `ProcessInfo.beginActivity(.latencyCritical)` | `SetThreadPriority(THREAD_PRIORITY_TIME_CRITICAL)` on the hook/timer thread; `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED)` against sleep | QoS `.userInteractive` → `THREAD_PRIORITY_ABOVE_NORMAL` |
| Dedicated tap thread + CFRunLoop | dedicated thread with its own message loop (`GetMessage` loop) in which the hook is installed | LL hook callbacks are delivered on the installing thread |
| Tick loop 120/20 Hz (RunLoop timer) | dedicated timer thread or a `WaitForMultipleObjects` loop with `timeBeginPeriod(1)`; `SetTimer` (from ~1 ms) | 120 Hz needs sub-8-ms resolution → `timeBeginPeriod(1)` |
| `UserDefaults` | registry `HKCU\Software\TinyHands\…` or a JSON file | change notification like `Preferences.changed` implemented manually |
| Menubar icon (`NSStatusItem`) | `Shell_NotifyIcon` (taskbar tray) over a message-only window (`HWND_MESSAGE`); `WM_LBUTTONUP` → toggle, `WM_RBUTTONUP` → `TrackPopupMenu` | left/right click semantics transfer directly; icon update via `NIM_MODIFY` |
| Global hotkeys (`HotKeyCenter`/Carbon) | `RegisterHotKey` / `UnregisterHotKey` (user32) | direct equivalent (toggle + clear + Esc); atomic registration + rollback transfer 1:1 |
| Esc hotkey (`kVK_Escape`, no modifiers, only active && no menu) | `RegisterHotKey(VK_ESCAPE, 0, …)` only while active; deregister while a menu is open (via `hwndActiveMenu` check or a running `TrackPopupMenu`) | a global Esc without modifiers can collide with apps — same caveat as on macOS |
| Launch at login (only in /Applications) | registry Run key `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` + install-directory check | first-run flags analogously in the registry |
| Single-instance | **not present on macOS — must be added**: named mutex (`CreateMutexW("Local\TinyHands…")`) | on `ERROR_ALREADY_EXISTS` → exit (or signal the existing instance) |
| Rendering (CALayer: ink + ArmView + laser) | GDI+ or Direct2D in the layered window (`UpdateLayeredWindow` per frame) or a Direct2D child HWND with a flip-model swap chain | D2D is more efficient than GDI+ for 120 Hz; layered window with a 32-bit alpha buffer |
| Ink fade (CABasicAnimation opacity) | alpha animation in the render loop (the tick loop already runs 120/20 Hz) | fade = `max(0.5, fadeSeconds)` delay + 0.6 s; stroke removal after delay + duration |
| Rasterisation freeze (`shouldRasterize`) | per-stroke bitmap cache (render the finished stroke once into a DIB/texture) | same performance goal: no vector re-rendering |
| `runClickTest` (dev timing harness) | not port-mandatory | test utility; if needed, analogously via synthetic events in the hook thread |
