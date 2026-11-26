# TinyHand macOS reference — analysis report for the Windows port

Analysed: `Toolbar.swift` (511 lines), `PointerStyle.swift` (343),
`HandMaker.swift` (394), `AppKitHelpers.swift` (46), `E2ETest.swift`
(151), `RenderTest.swift` (69) — plus, for verification:
`ArmView.swift`, `OverlayController.swift`, `Preferences.swift`,
`Ink.swift`, `InputTap.swift`, `main.swift`, asset directory (36 ×
`hand_*.png`).

## 1. Toolbar (`Toolbar.swift`)

### 1.1 Window / panel structure
Three borderless `NSPanel`s (all: `canBecomeKey/Main=false`,
`nonactivating`, `isFloatingPanel`, `hidesOnDeactivate=false`,
alpha fade, `hasShadow`):

| Panel | Initial size | Background | Radius |
|---|---|---|---|
| Main panel | 300×56 px (→ `stack.fittingSize`) | `darkGlass(16)` | 16 px |
| Ink tray | 200×40 px (→ fitting size) | `darkGlass(14)` | 14 px |
| Hint (`ignoresMouseEvents`) | 300×36 px (→ fitting size) | `darkGlass(12)` | 12 px |

All: `level = screenSaver+1`, `collectionBehavior = [canJoinAllSpaces,
stationary, ignoresCycle, fullScreenAuxiliary]`. Buttons: an
`NSButton` subclass with `acceptsFirstMouse → true` (click without
panel activation).

### 1.2 UI structure and order (left → right)
Horizontal `NSStackView`, **spacing 6 px**, **insets 8/10/8/10**
(top/left/bottom/right):

1. **Style buttons** in `Preferences.pinnedStyles` order (the
   current style is appended if not pinned). Each **40×40 px**,
   `cornerRadius 10`, image = 64×64 thumbnail (laser: synthetic red
   dot icon, see §6). Tooltip + accessibility label =
   `style.title` (e.g. "Lavender toy").
2. **Divider**: 1×24 px, white alpha 0.18.
3. **Ink button**: 40×40, tooltip "Ink colour", image = drawn
   64×64 colour dot. Hideable via `Preferences.showInkButton`
   (default true); when hidden the tray closes and the panel is
   re-positioned via `resizeKeepingCenter` (centre = (midX, minY)).
4. **Sound button**: 40×40, SF Symbol `speaker.wave.2.fill`
   (pointSize 15, medium), tint white 0.85, tooltip "Tap sound".
5. **Exit button**: 40×40, SF Symbol `xmark`, tooltip "Exit  (Esc)"
   (two spaces).
6. **Permission button** (hidden by default): height **32 px**,
   radius 10, background `systemOrange` alpha 0.9, icon
   `exclamationmark.triangle.fill` leading black, text "  Allow
   clicks & drawing  " `systemFont 12 semibold` black, tooltip
   "TinyHand needs Accessibility permission to intercept clicks
   and draw".

**Position**: horizontally centred (`screen.frame.midX −
width/2`), vertical `screen.visibleFrame.minY + 14` → **14 px above
the bottom edge of the visible area** (above the Dock). Screen
change: release, `revealUntil = +1.5 s`, ink cleared, re-position.

### 1.3 Ink tray
9 swatches (30×30, radius 15), spacing 2, insets (5,6,5,6): match
(rainbow dot icon), red, orange, yellow, green, blue, purple,
white, black. Selection highlight white 0.2. Opens **8 px above the
panel top**, centred over the ink button; fade 0.12 s; closes after
selection. `Toolbar.frame` for pass-through = `panel ∪ tray` while
open.

### 1.4 Hint
12 px above the panel top, centred; spacing 14, insets (9,16,9,16);
keys `12.5 semibold` white, rest 12.5 white 0.7; fade-in 0.2 s /
out 0.3 s. First run (key `firstRunHintShown`): "Click to tap",
"Drag to draw", optionally "Hold ⌥ to click for real", "Esc to
exit" — visible for 10 s.

### 1.5 Behaviour
- **Pick hand**: `OverlayController.pick` → `ArmView.setStyle`,
  save `PointerStyle.saved`, `toolbar.select` (rebuild + highlight
  **white 0.18**), sound sync.
- **Laser dot**: identical; sound pref = `laserSound` (default
  **false**) instead of `handSound` (default true).
- **Mute**: toggles `soundOn`; icon → `speaker.slash.fill`, tint
  white 0.45; tooltip dynamic: "Tap sound on — click to mute" /
  "Tap sound off — click to unmute".
- **Exit**: `clearInk()` + `deactivate()` (tap off, window out,
  toolbar out, Esc deregistered, real cursor in).
- **Permission**: `exit()` + `onNeedsPermission` (opens the
  Accessibility settings).
- Rebuild on `Preferences.changed` and `CustomHands.changed`.

### 1.6 Auto-hide logic (`OverlayController.updateZones`, per tick)
```
revealed = !drawing && (near || now < revealUntil || needsPermission)
```
- `near` = toolbar frame **±80 px horizontal** ∪ region **90 px
  above** ∪ **10 px below**.
- `revealUntil`: +3 s after activate, +10 s first-run hint, +1.5 s
  screen change.
- `needsPermission` (tap not installed) → permanently visible.
- **While drawing (`ink.isDrawing`) always hidden.**
- Revealed: `ignoresMouseEvents=false`, alpha→1 in 0.15 s. Hidden:
  alpha→0 in 0.35 s, `ignoresMouseEvents=true`; `hide()`
  additionally sets `revealed=false`, closes tray+hint, `orderOut`.

### 1.7 Events the toolbar itself swallows
`inputTap.passThroughRects` = menu bar, open menus (CGWindowList
popUpMenu level), **only while `revealed`** additionally the
(unioned) toolbar frame. Mouse down/up/dragged in these rects:
**passed through unchanged** → they reach the AppKit panel, neither
the hand nor the app underneath. (Press in the menu bar →
`menuOpeningUntil = +1 s`.)
Not revealed: the panel ignores the mouse entirely, the tap
catches everything (down/up → `nil`, drag → `mouseMoved`).
Interact key: the event is passed through without the modifier, the
hand stays.
Scroll/key events (except the Esc hotkey) always go to the app.

## 2. PointerStyle (`PointerStyle.swift`) + rendering

### 2.1 Full style list (36 built-ins + laser)
Format: `id (RawValue)` — Name — Ink. Asset = `hand_<id>.png` (all
36 present).
`Ink.purple = sRGB(0.53, 0.33, 0.95) = #8754F2`,
`Ink.red = sRGB(1.0, 0.16, 0.12) = #FF281E`.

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
| + | `laser` | Laser dot | #FF281E (no asset) | | + | `custom-xxxxxxxx` | Name from hands.json | Ink from hands.json |

### 2.2 Categorisation
No explicit category field; three groups: **Built-in** (static
table above), **Custom** (`CustomHands.all` from `hands.json`,
id prefix `custom-`), **Laser** (special-cased,
`assetName = nil`). `allCases = builtIn + custom + [laser]`.
The first 5 built-ins (lavender/glove/coral/plush/robot) + laser
are `defaultPinned` — that is the only "grouping".

### 2.3 Default + persistence
- Default style: **`lavender`** (`PointerStyle.saved` fallback).
- Persistence: UserDefaults `pointerStyle`; legacy mapping
  `dot` → laser, `sunny` → coral.
- `defaultPinned = [lavender, glove, coral, plush, robot, laser]`;
  `Preferences.maxPinned = 8`.
- `title`: laser → "Laser dot"; custom → name; built-in → table
  title.
- `inkColor`: laser → `Ink.red`; custom → `Ink.hex(hands.json
  ink)`; built-in → table, fallback `Ink.purple`.

### 2.4 HandAsset: loading and measurement
Loading search (first hit wins): `CustomHands.directory/<name>.png`
→ bundle resource `<name>.png` → `exeDir/<name>.png` →
`exeDir/assets/<name>.png` → CWD `assets/<name>.png`.
Cache: **LRU, max 2 assets** + separate thumbnail cache
(asynchronous preloading on a utility queue).

`measure(image)` — alpha profiling, threshold **alpha > 128**:
- `top` = first non-empty row; `searchEnd = top + 0.45·h`;
  `maxW` = max. pixel count in `[top, searchEnd)`.
- `fist` = first row after `top` with `count > 0.6·maxW`.
- `wrist` = first row after `fist` with `count < 0.35·maxW`.
- `rodW` = `count` at `wrist + h/50`; `lastRow` = last non-empty
  row.
- `handle` = first row from `wrist + h/33` with `count > 1.8·rodW`;
  `rodEnd = handle ?? lastRow`.
- Normalised (÷ h respectively ÷ w): `handTop = max(0, top −
  0.004·h)/h`, `tip = top/h`, `wrist`, `rodEnd`; `tipX` = row
  centre at `top + h/200`, `rodX` = row centre at
  `(wrist+rodEnd)/2`; `handMinX/handMaxX` over `[top, wrist)`;
  `aspect = w/h`.

### 2.5 How a style is rendered (`ArmView`)
One PNG yields two CALayers with `contentsGravity=.resize`,
`contentsScale = backingScaleFactor` (default 2),
`shadowOpacity` base 0.38:
- `handLayer.contentsRect = (0, 1−wrist, 1, wrist−handTop)` → the
  hand part of the PNG.
- `rodLayer.contentsRect = (0, 1−rodEnd, 1, rodEnd−wrist)` → the
  stick part.
- `group.anchorPoint = (rodX, 0)` → rotation around the stick axis.

Pose per `aim(cursor)` (view height = screen height):
- **Grip point above the screen**: `grip = (gripX, −0.12·H)`;
  `targetX = clamp(cursor.x + 0.30·W, 0.15·W, 1.05·W)`;
  smoothing `gripX += (targetX−gripX)·0.08`.
- **Hand length**: `handPts = pointerSize·H·(1 − 0.06·press)`
  (`pointerSize` default **0.13**, range 0.08…0.20).
- Scale `s = handPts/(wrist−handTop)`; `widthPts = s·aspect`;
  `handTipPts = (wrist−tip)·s`; `tipOffX = (tipX−rodX)·widthPts`.
- **Stick length**: `rodLen = max(0.05·H, √(reach² − tipOffX²) −
  handTipPts)`, `reach = |cursor − grip|`.
- **Rotation**: `aimAngle = atan2(cursor−grip)`;
  `tipAngle = atan2(rodLen + handTipPts, tipOffX)`;
  `rotation = aimAngle − tipAngle`.
- **Lift/shadow**: `lift = 0.06·H·(1 − 0.8·press)`; offset =
  `(lift·0.6, −lift)` rotated by `−rotation`; radius
  `max(1, lift·0.35) + 5·press`; opacity
  `showShadow ? 0.26 + 0.02·press : 0`.
- Pose quantisation (×100 rounded): no render while the pose is
  unchanged.
- **Display image**: pre-scaled to multiples of **64 px** matching
  the remaining height (full height if ≥ 90 %); recomputed only
  when the height changes.
- **Laser style**: red dot `r = max(4, H·0.0038·handLenFrac/0.13)·(1+0.2·press)`,
  core `0.45·r` colour sRGB(1, 0.86, 0.82, 0.95), glow: shadow
  `Ink.red`, opacity 1, radius `r·(2.2+press)`, offset 0, at the
  cursor.
- **Ink (drawing)**: stroke width `max(3, 0.0055·H)`; starts only
  after **4 px** of movement; points < 1.5 px apart are dropped;
  CAShapeLayer, round cap/join, black shadow opacity 0.18, radius
  1.5, offset (1, −1.5). On `end()` freeze: bounding box +
  padding, `shouldRasterize` with backing scale; fade-out
  **0.6 s easeIn** after `max(0.5, fadeSeconds)` (default
  **3 s**); `fadeSeconds ≤ 0` → the stroke stays permanent.
- Ink colour: `Preferences.inkChoice.resolved(for: style)` —
  "Match the pointer" → `style.inkColor`, otherwise the fixed
  colour (see §6).
- `pointerHidden`: the hand group is hidden for the laser style;
  the dot layer is hidden for all others (switches with
  `normalCursor`/menus).

## 3. HandMaker (`HandMaker.swift`)

Purpose: from a user-supplied cartoon-hand image (generated via AI
prompt, template in `HandMaker.prompt`) produce a **valid
pointer PNG** (hand + stick on a 1024×1536 canvas) and extract the
dominant **ink colour**.

### 3.1 Pipeline `make(from url)`
`CGImageSource` load → `read` (alpha required, ≥ 64×64) → `check`
(7 rules) → `compose` (canvas + stick) → `ink` (colour
extraction). Result: `(CGImage, ink UInt32 0xRRGGBB)`. `write()`
saves the PNG atomically.

### 3.2 Validation rules (exact thresholds)
1. **Transparency**: `alphaInfo ∈ {none, noneSkipFirst,
   noneSkipLast}` → reject ("Save it as a PNG with
   transparency"). Edge: 1-px frame around the image, alpha > 32
   counted; share of solid edge pixels **> 2 %** → reject
   ("Background isn't transparent / hand touches the edge").
2. **Minimum size**: w ≥ 64 and h ≥ 64 (the error message says
   "at least 512 pixels tall" — inconsistency in the reference!).
3. **Single object**: downsampled grid (step
   `max(1, min(w,h)/256)`, alpha > 128), 4-connected
   flood-fill components; biggest component **< 97 %** of all
   solid cells → reject ("more than one thing in it").
4. **Non-empty**: the bounding box (alpha > 128) must exist.
5. **Upright**: aspect `bh/bw` must lie in **1.05…2.8**.
6. **Size**: bbox height **≥ 50 %** of image height ("Crop it
   closer").
7. **Single finger on top**: band `max(2, bh·8/100)` px below
   bbox top; finger span **≤ 40 %** of bbox width.
8. **Flat wrist/cuff at the bottom**: span of the bottom
   `max(2, bh·4/100)` rows **≥ 20 %** of bbox width.
9. **No shadow/glow**: sampling step 2; pixels with alpha
   20–199 = "soft", must be **< 8 %** of all alpha > 20 pixels.

### 3.3 Compose (1024×1536 canvas)
- `handTop = 150`, `handHeight = 560`; `scale = min(560/bh,
  700/bw)` (max. hand width 700 px).
- The hand is placed so that the **wrist centre point sits at
  x = 512** (canvas centre); `originTop = 150 − minY·scale`.
- **Stick**: width `clamp(54, 76, bw·scale·0.18)`; from
  `handBottom − 30` (30 px overlap under the hand) down to
  `y = 1462` (near the canvas bottom); corner radius `rodW/2`;
  horizontal gradient `#000000 → #121214 → #3A3A3E → #121214 →
  #000000`, stops 0 / 0.22 / 0.45 / 0.75 / 1.

### 3.4 Ink extraction
Sampling step 3, only alpha > 200, **un-premultiply**
(`r = rgba[i]/a`); 5×5×5 colour buckets; score = `n · (0.25 +
sat) · (1 if 0.12 < lum < 0.85 else 0.15)`, `lum = 0.3r +
0.59g + 0.11b`, `sat = (hi−lo)/hi`. Start-best: purple (0.53,
0.33, 0.95). Post selection: if `hi−lo < 0.08` (gray) → fixed
gray (0.42, 0.45, 0.5); if `hi > 0.82` → scaled down to 0.82.
Result `0xRRGGBB`.

### 3.5 Custom hand management (`CustomHands`)
- Directory: env `TH_HANDS_DIR` or
  `~/Library/Application Support/TinyHand/Hands`.
- `hands.json`: `[{id, name, ink}]`, atomic write, notification
  `TinyHandCustomHandsChanged`.
- `add(image, ink, name)`: id = `custom-` + UUID-8-hex, PNG
  written, name trimmed, empty → "My hand N", otherwise max.
  **16 characters**.
- `remove(style)`: PNG + JSON entry removed, asset cache cleared.
- `suggestedName`: file name without extension, `_`/`-` →
  spaces, first 2 words, max. 16 characters, rejection of the
  prefix "chatgpt image" → fallback "My hand N".

## 4. AppKitHelpers (`AppKitHelpers.swift`, 46 lines)
- `NSView.removeFocusRings()`: recursively
  `focusRingType = .none` (no focus rings in the UI; called on
  panel backgrounds).
- `NSVisualEffectView.darkGlass(radius)`: material `.hudWindow`,
  blending `.behindWindow`, state `.active`, appearance
  `.vibrantDark`, corner-mask radius, plus a tint layer **white
  0.07 / alpha 0.62** with a 1-px border **white 0.12** (= the
  "dark glass" look of the toolbar panels; machine colour
  equivalents in §6).
- `roundCorners(radius)`: NSImage mask (2r+1 square, black
  rounded-rect), `capInsets = radius`, `resizingMode = .stretch`.

## 5. E2ETest + RenderTest

### 5.1 Invocation (`main.swift` dispatch)
- `tinyhand --e2e-test` → `E2ETest.run()` (exit 0).
- `tinyhand --render-test <outPath>` → `RenderTest.run(outPath)`
  (default `/tmp/armtest.png`).
- Further CLI helpers (relevant for the Windows test strategy):
  `--toolbar-test [out]` (+ `--hint`, `--ink`,
  `--needs-permission`) → PNG snapshots of the toolbar;
  `--make-hand <in> <out>` → HandMaker CLI (`ok %06X` /
  `rejected: …` / `failed: …`, exit 0/1); `--click-test` →
  `OverlayController().runClickTest()` (timing benchmarks for
  tick/tap callbacks); `--ax-status [out]` → accessibility/trust
  diagnosis; `--settings-test`, `--welcome-test` → window
  snapshots.

### 5.2 E2ETest — sequence and expected values
Setup: `NSApplication` accessory + `finishLaunching`; catcher
window (borderless, **520×360**, centred, level `.statusBar`)
with a `CatcherView` counting `mouseDown` (clicks) and
`scrollWheel` (scrolls); `CGEventSource(.hidSystemState)`;
`pump(seconds)` = manual run loop with 5 ms event slices;
`post(type, p)` = CG events on `.cghidEventTap` (HID level); start
point = screen centre − 150 px x (CG coordinates, y flipped over
primaryH by the code itself).

Sequence (all values via `print`, no test-framework assertions):
1. `PointerStyle.saved = .lavender`;
   `OverlayController().activate()` → "tap installed: <bool>"
   (expected: true).
2. `mouseMoved` → start, pump 0.2 s, `state("before press")`
   prints the mouse position, HID button state and `debugState`
   (`held=… downPoint=… drawing=… strokes=…`).
3. `leftMouseDown` → pump 0.1 s, `state("pressed")`.
4. **40× `leftMouseDragged`** along a sine path (`x += 6k`,
   `y += 30·sin(k/6)`), each followed by pump 0.016 s →
   `state("dragged")` (expected: `drawing=yes`, `strokes=1` —
   one ink stroke for the whole drag).
5. `leftMouseUp` at start + 240 px → pump 0.2 s,
   `state("released")`.
6. **5× scroll ticks** (`scrollWheelEvent2`, line units,
   wheel1=−2, each pump 0.03 s) → prints "scroll ticks … that
   reached the app (of 5)" (expected: **5** — scroll always
   reaches the app, also over the overlay).
7. **Plain click** (down+up without movement, pump
   0.05/0.2 s) → `state("plain click")` + "plain click added
   strokes:" (expected: **0** — the 4-px drag threshold must not
   create a stroke).
8. **Toolbar laser click**: `overlay.toolbarButtonCenter(.laser)`
   (screen centre of the laser button, y flipped over primaryH) →
   `mouseMoved`, pump 0.2 s, down, up, pump 0.4 s → prints "style
   after clicking the toolbar's laser button:" (expected:
   **`laser`**) and "clicks that leaked to the catcher window:"
   (expected: **0** — the toolbar's pass-through rect keeps the
   click away from the app).
9. **Stall test**: `overlay.resetTapWait()`; a detached thread
   posts 3 clicks (400 ms held each, 30 ms pause) while the main
   thread **freezes for 2 s**; afterwards: `CGGetEventTapList` →
   tap latency (avg/max µs) of the own tap,
   `overlay.tapMaxWaitMs` (longest wait of a click until the tap
   callback) and "clicks that leaked during the stall:"
   (expected: **0** — events are cached, not lost).
10. **Esc**: CG key event `virtualKey 0x35` down+up → "active
    after Esc:" (expected: **false** — the hotkey ends the
    overlay).
11. Cleanup: `deactivate()`, restore the style, catcher out, mouse
    moved back.

Character: **print-based** (human/CI reads the labels), requires
the Accessibility permission; checks end-to-end: tap
installation, press/drag/release, ink stroke counting, scroll
passthrough, click passthrough to the app window, toolbar click
isolation, event delivery with a frozen main thread, Esc
deactivation.

### 5.3 RenderTest — flow
`run(outPath)`: panel size **420×560** per style;
`styles = PointerStyle.allCases` (36 built-ins + laser [+
custom]); canvas `420·count × 560` (DeviceRGB, premultiplied).
Per style i:
- background sRGB(0.93, 0.94, 0.92) filled;
- `ArmView(frame: 420×560)`, `setStyle(style)`;
- with env `TH_RESTING`: `press()` + `held = true` (otherwise
  resting pose);
- **ink ellipse**: 60 steps of a full circle around centre
  `(target.x+40, target.y−8) = (230, 372)` with radii 40/32 px,
  `begin` at the first point (width `inkWidth`), `extend` further,
  at the end `extend(to: target)` (`target = (190, 380)`); with
  `TH_RESTING` instead `ink.clear()`;
- `aim(cursor: target)`, then `view.layer?.render(in: ctx)`
  (CALayer → CGContext);
- **marker**: 6×6 px yellow ellipse (sRGB 0.95/0.8/0.1) at
  `target` — except for the laser style or env `TH_NO_MARKER`;
- `saveGState`/`restoreGState` per panel.

Output: PNG to `outPath`, print "rendered <outPath> WxH". Exit
codes: 3 (no CGContext), 4 (no image), 5 (no PNG data).

Purpose: **visual regression** — all styles in identical pose
(pressed, with ink loop, cursor on target) side by side in one
strip; used for comparing hand position/stick length/rotation/ink
colour across all styles.

## 6. Constants (full list)

### 6.1 Toolbar
| Constant | Value |
|---|---|
| Button size (style/ink/sound/exit) | 40×40 px, corner radius 10 |
| Swatch size (ink tray) | 30×30 px, corner radius 15 |
| Permission button | height 32 px, radius 10, orange alpha 0.9 (`#FF9500` base), text 12 semibold |
| Stack spacing / insets (main panel) | 6 px / (8, 10, 8, 10) |
| Tray spacing / insets | 2 px / (5, 6, 5, 6) |
| Hint spacing / insets | 14 px / (9, 16, 9, 16) |
| Panel sizes (initial) | 300×56 (main), 200×40 (tray), 300×36 (hint) |
| Position | horizontally centred; 14 px above `visibleFrame.minY` (screen bottom) |
| Glass tint | white 0.07 / alpha 0.62 → `#9E121212`; border 1 px white 0.12 → `#1FFFFFFF` |
| Radii | 16 (main), 14 (tray), 12 (hint) |
| Divider | 1×24 px, white 0.18 (`#2EFFFFFF`) |
| Active highlight | white 0.18 (`#2EFFFFFF`); swatch selection white 0.2 (`#33FFFFFF`) |
| SF symbols | pointSize 15 medium; tint on 0.85 (`#D9FFFFFF`) / off 0.45 (`#73FFFFFF`) |
| Fades | show 0.15 s, hide 0.35 s, tray 0.12 s, hint in 0.2 s / out 0.3 s |
| Auto-hide | proximity ±80 px h / +90 px top / +10 px bottom; reveal 3 s / 10 s (hint) / 1.5 s (screen) |
| Ink dot icon | 64×64, r=13, shadow r=14.5 offset(−1.5, −2.5) alpha 0.35, highlight white 0.35 (0.7r × 0.5r) |
| Laser icon | glow red 0.55→0 (inset 14), dot r=7, core 6 px sRGB(1, 0.86, 0.82, 0.95) |
| Fonts | permission 12 semibold; hint 12.5 semibold/regular; otherwise SF symbols 15 |

### 6.2 Rendering / ArmView
| Constant | Value |
|---|---|
| `pointerSize` | default 0.13, range 0.08…0.20 (share of screen height) |
| Grip | `gripLeanFrac 0.30`, `gripDepthFrac 0.12` (above screen top), `gripFollow 0.08` |
| Stick | `minRodFrac 0.05` (minimum length × screen height) |
| Lift | `liftFrac 0.06` × (1 − 0.8·press) |
| Press scaling | hand length ×(1 − 0.06·press); press relaxation factor 0.18 per tick |
| Shadow | opacity 0.26 + 0.02·press; radius max(1, lift·0.35) + 5·press; offset (lift·0.6, −lift) rotated −rotation; base 0.38 |
| Laser | r = max(4, H·0.0038·sizeFrac/0.13)·(1 + 0.2·press); core 0.45r; glow r·(2.2+press) |
| Pose quantisation | 1/100 (×100 rounded), unchanged → no render |
| Display image step | 64 px; full height from ≥ 90 % |
| Ink | width max(3, 0.0055·H); drag threshold 4 px; point dedup 1.5 px; shadow 0.18/1.5/offset(1,−1.5); fade 0.6 s easeIn after max(0.5, fadeSeconds), fadeSeconds default 3 |
| Tick rates | busy 120 Hz (1/120 s), idle 20 Hz (1/20 s), idle after 0.5 s stillness |

### 6.3 Colours (hex)
| Colour | Hex | Usage |
|---|---|---|
| Ink.purple | #8754F2 | default ink, lavender/glove/holo/fuzzy/lowpoly/knit |
| Ink.red | #FF281E | coral, space, laser, laser glow |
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
| #000000/#121214/#3A3A3E | – | stick gradient (stops 0/0.22/0.45/0.75/1) |
| sRGB(1, 0.86, 0.82, 0.95) = #FFDBD1@0.95 | – | laser core |
| #9E121212 / #1FFFFFFF | – | glass tint / border |
| #2EFFFFFF / #33FFFFFF | – | highlights |
| #EDEFEA | – | RenderTest panel background |
| #FFCC19 | – | RenderTest marker |
| #292929 (white 0.16) | – | snapshot background |
| #F2F2F2 (white 0.95) | – | E2E catcher background |

### 6.4 Persistence keys & defaults (UserDefaults)
| Key | Default |
|---|---|
| `pointerStyle` | lavender (legacy: dot→laser, sunny→coral) |
| `pinnedStyles` | [lavender, glove, coral, plush, robot, laser]; max 8 |
| `pointerSize` | 0.13 (range 0.08…0.20) |
| `showShadow` | true |
| `fadeSeconds` | 3 (≤0 → permanent) |
| `sound.hands` / `sound.laser` | true / false |
| `tapSound` | thock (options: boop, click, pop, squeak, thock, wood) |
| `interactKey` | option (option/command/control/off) |
| `interactKeepsHand` | false |
| `inkChoice` | match (else red/orange/yellow/green/blue/purple/white/black) |
| `showInkButton` | true |
| `firstRunHintShown` | false |
| `shortcut.toggle` / `shortcut.clear` | ⌃⌥H / ⌃⌥X |

## 7. Windows mapping

### 7.1 Toolbar → Win32/Direct2D
- **Window**: top-level `WS_POPUP` with
  `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW |
  WS_EX_NOACTIVATE` (no taskbar entry, no activation — equivalent
  to `nonactivating` + `acceptsFirstMouse`). "Above everything"
  via `SetWindowPos(HWND_TOPMOST)`; for fullscreen overreach if
  needed the DWM `DWMWA_EXTENDED_FRAME_BOUNDS`/composition trick,
  for v1 TOPMOST suffices.
- **Rendering**: one `D2D1_HwndRenderTarget` (transparent
  background, `D2D1_WINDOW_BACKGROUND_TRANSPARENT`). The glass
  look as a D2D1 fill: #9E121212 on a rounded-rect path (radius
  16/14/12), 1-px #1FFFFFFF border. (Windows 11 option:
  `DWMWA_SYSTEMBACKDROP_TYPE` Acrylic under the D2D1 raster —
  fallback: static tint.)
- **Buttons**: no native controls; a self-drawn strip (40×40,
  radius 10, spacing 6, insets 8/10), hit-testing in
  `WM_LBUTTONDOWN`/`WM_MOUSEMOVE`; hover/selection = white-0.18
  overlay (D2D1 rounded rect). Tooltips via `TrackMouseEvent` +
  own tooltip panel or `ToolTipControl`.
- **Thumbnails**: PNG via WIC (`IWICBitmapDecoder`) →
  `ID2D1Bitmap`; 128/64-px crops like `HandAsset.thumbnail`.
- **Auto-hide**: identical formula `revealed = !drawing &&
  (near || now < revealUntil || needsPermission)`; proximity
  ±80/90/10 px; revealing per 8-ms `WM_TIMER` (busy) — fade via
  `SetLayeredWindowAttributes` alpha 0↔255 (150/350 ms) or
  D2D1 transparency animation. Position: work-area centre
  horizontal, 14 px above the
  `SystemParametersInfo(SPI_GETWORKAREA)` bottom edge.
- **Ink tray/hint**: further layered popup windows (8 or 12 px
  above the toolbar top, centred; hint without input:
  `WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE`).
- **Pass-through**: the low-level mouse hook (`WH_MOUSE_LL`) must
  know the `passThroughRects` (menu bar via
  `GetSystemMetrics(SM_CYCAPTION)`/taskbar rect, open popups via
  `EnumWindows`, toolbar frame only while revealed): inside →
  the hook returns `CALL_NEXT_hookProc` without a hand action;
  this part is nothing AppKit-specific, the logic is carried over
  1:1.

### 7.2 Styles/assets
- **Asset format: PNG (RGBA 8-bit, transparent), the identical 37
  files** (`hand_<id>.png` + laser without asset). The reference
  already loads from `exeDir/assets/` — Windows uses exactly that
  directory next to the EXE. (WIC decodes PNG natively; no other
  format needed, no DDS/BMP.)
- **Measurement** (`HandAsset.measure`): 1:1 portable — WIC to
  Bgra32, same alpha profiles (threshold >128, fist >0.6·maxW,
  wrist <0.35·maxW, handle >1.8·rodW, bands 8 %/4 %, aspect
  1.05–2.8, bbox ≥50 %, finger ≤40 %, bottom ≥20 %, soft <8 %,
  edge ≤2 %, component ≥97 %, min 64×64). Normal coordinates
  (y-down) directly on the WIC pixel matrix — the Mac `CGImage`
  system is already pixel-based here.
- **Ink extraction** (HandMaker): identical bucket procedure on
  WIC Bgra32 (note BGR order, un-premultiply `r = B[i]/a`),
  score/clamp rules as §3.4.
- **Custom hands**: `%APPDATA%\TinyHands\Hands\` (+ `hands.json`,
  schema `[{id, name, ink}]` unchanged) and the `TH_HANDS_DIR`
  override kept.

### 7.3 ArmView → Direct2D
- `ID2D1HwndRenderTarget` in the overlay window (borderless
  topmost, work-area sized, `WS_EX_TRANSPARENT` for all
  non-toolbar areas).
- **Hand + stick from one bitmap**: two `DrawImage` calls with
  `srcRect` (from the normalised `contentsRect` values), transform
  = `Translate(grip) · Rotate(rotation, around anchor (rodX, 0)) ·
  Scale(s)` as `D2D1_MATRIX_3X2_F`. Pose formulas (grip/lean/follow/
  rod/tip/rotation/lift) unchanged — they are
  render-agnostic.
- **Shadow**: D2D1 `GaussianBlur` effect on a dark bitmap copy,
  offset (lift·0.6, −lift) rotated, radius/opacity as §6.2; or
  GDI+ shadow for performance problems.
- **Laser**: filled ellipse + radial glow (GaussianBlur or
  radial gradient), core #FFDBD1@0.95, at the cursor.
- **Ink**: D2D1 `ID2D1Path` with the same midpoint-quadratic
  smoothing algorithm, round caps/joins, width max(3, 0.0055·H),
  4-px/1.5-px thresholds; on end → freeze into an offscreen
  bitmap, fade 0.6 s ease-in after fadeSeconds (timer-driven),
  `fadeSeconds ≤ 0` → persistent.
- **Tick rates** as on macOS: busy 8 ms / idle 50 ms, idle after
  0.5 s stillness.

### 7.4 Tests on Windows
- **RenderTest**: offscreen `ID2D1RenderTarget` (420×560 panel per
  style, identical layout: background #EDEFEA, pressed pose, ink
  ellipse around (230,372), marker #FFCC19 at (190,380) except
  laser), WIC PNG encoding to `outPath`;
  `TH_RESTING`/`TH_NO_MARKER` env flags kept; exit codes 3/4/5 for
  context/bitmap/PNG errors. Serves as visual comparison as on
  macOS (optional: pixel-hash assertion for CI).
- **E2ETest**: `SendInput` (MOUSEEVENTF_ABSOLUTE) instead of
  CGEvent; catcher window 520×360 counting
  `WM_LBUTTONDOWN`/`WM_MOUSEWHEEL`. Test sequence 1:1: activate →
  move → press → 40× drag (sine path) → release → 5× scroll
  (expectation 5) → plain click (expectation 0 strokes) → laser
  toolbar click (expectation style `laser`, 0 leaks in the
  catcher) → stall test (3 clicks at 2-s UI freeze; expectation 0
  leaks + measurable hook wait; on Windows instead of
  `CGGetEventTapList` a self-measurement: timestamp before
  `SendInput` vs. hook delivery) → Esc (VK_ESCAPE, expectation
  `isActive == false`). For CI: assertions with exit code 0/1
  (CTest or plain `assert` + console print instead of print-only).
- **Toolbar snapshot**: `PrintWindow(PW_RENDERFULLCONTENT)` or
  offscreen D2D1 render → PNG (equivalent to `--toolbar-test`
  with `--hint`/`--ink`).
- **Make-hand CLI**: `--make-hand <in> <out>` via WIC decode →
  same validation/compose → WIC PNG encode; output `ok %06X` /
  `rejected: …`, exit 0/1 (like the reference).

**Summary**: everything in the UI geometry, auto-hide formula,
pass-through logic, measurement rules and test sequences is 1:1
transferable; the AppKit/Core-Graphics layer is replaced by
Win32 layered windows + Direct2D, the assets stay unchanged
PNG files.
