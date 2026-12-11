//! Application core — the Windows counterpart of `OverlayController.swift`
//! and `AppDelegate.swift` from the reference app.
//!
//! Owns the state machine:
//!
//! ```text
//! OFF ──toggle──▶ ON-IDLE
//!                  │ button down (swallowed by the hook)
//!                  ▼
//!                PRESS ──drag ≥ 4 pt──▶ DRAWING
//!                  │  mouse up                │ mouse up
//!                  ▼                          ▼
//!              ON-IDLE ◀──────────────────────┘
//!   interact key (Alt) held → INTERACT: real click passes through,
//!   system cursor visible, hand hidden.
//!   "Interact taps" mode (v0.9, `Prefs::interact_taps`): the role is
//!   inverted — no key held = real click passthrough, key held = hand
//!   tap (swallowed).
//!   Esc / tray / menu → exit() = clear ink + deactivate.
//! ```
//!
//! The tick loop is driven by [`App::pump`] (self-paced: 8 ms ≈120 Hz
//! while busy, 50 ms ≈20 Hz while idle, matching the reference pace).
//! Each tick: pace + passthrough regions → cursor management → aim →
//! press/draw state machine → toolbar auto-hide → render (only when
//! something changed).
//!
//! Window-proc messages are routed through a static [`QUEUE`] (no raw
//! `App` pointer is shared with the WndProc), so the loop and the
//! window procedure never alias the same `&mut App`.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
    ERROR_ALREADY_EXISTS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_LBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowRect,
    GetWindowThreadProcessId, PeekMessageW, RegisterClassW, ShowCursor,
    TranslateMessage, WNDCLASSW, WINDOW_EX_STYLE, WS_POPUP, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, GUITHREADINFO,
    PM_REMOVE, WM_HOTKEY, MSG,
};

use crate::armview::{ArmView, LaserPose, Pose};
use crate::custom_hands;
use crate::discovery;
use crate::gdiplus::HandImage;
use crate::hotkeys;
use crate::capture::CaptureOverlay;
use crate::hook::{self, HookShared, WM_APP_ESC_EXIT, WM_APP_LIST_WHEEL};
use crate::login;
use crate::ink::Ink;
use crate::log;
use crate::measure::HandMetrics;
use crate::overlay::Overlay;
use crate::paths;
use crate::prefs::Prefs;
use crate::rcache::RenderCache;
use crate::render::{self, FrameState};
use crate::settings::{Settings, SettingsChange, SettingsState};
use crate::sound;
use crate::styles;
use crate::toolbar::{Toolbar, ToolAction, ToolbarState};
use crate::tray::{Tray, TrayAction, TrayState};
use crate::types::{self, Pt, Rect};
use crate::wizard::Wizard;

/// Single-instance mutex name. The macOS reference has no single-instance
/// guard; the Windows port adds one (documented deviation, docs/PORTING.md).
const SINGLE_INSTANCE_MUTEX: &str = "Local\\TinyHandsWin.Instance";
const PACE_BUSY_MS: u32 = 8;
const PACE_IDLE_MS: u32 = 50;
/// Reference: toolbar reveal after activation.
const REVEAL_ON_ACTIVATE_SECS: f64 = 3.0;
/// Reference: first-run hint stays 10 s.
const HINT_SECS: f64 = 10.0;
/// Reference: guard window after an interact (real) click release.
const INTERACT_GUARD_SECS: f64 = 2.0;
/// Z-order re-assert cadence while active.
const Z_ASSERT_SECS: f64 = 0.25;

const MAIN_CLASS: &str = "TinyHandsWinMain";
/// Legacy wake-up for the settings-change drain (the settings window
/// changed a value). The tick loop now polls the settings queue
/// directly each pump iteration (see `pump`), so this message is a
/// fast path only. `WM_USER` range — see `WM_APP_ESC_EXIT` in hook.rs
/// for why the `WM_APP` range is avoided (PostMessageW rejects it
/// here).
pub const WM_APP_SETTINGS_CHANGE: u32 = 0x0402;

/// Mode of the application instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
    /// Full app: tray, settings, hotkeys, first-run hint.
    Normal,
    /// Test harness: overlay + hook + toolbar only (used by `--e2e-test`).
    Test,
}

/// One decoded hand asset (image + measured geometry).
struct HandAsset {
    image: HandImage,
    metrics: HandMetrics,
}

/// A window-proc message routed to the tick loop.
#[derive(Debug, Clone, Copy)]
struct QueueMsg {
    msg: u32,
    w: usize,
}

/// Static message queue: the WndProc pushes, the tick loop drains.
static QUEUE: Mutex<Vec<QueueMsg>> = Mutex::new(Vec::new());

unsafe extern "system" fn main_wnd_proc(
    _hwnd: HWND,
    msg: u32,
    w: WPARAM,
    _l: LPARAM,
) -> LRESULT {
    match msg {
        WM_HOTKEY | WM_APP_ESC_EXIT | WM_APP_SETTINGS_CHANGE | WM_APP_LIST_WHEEL => {
            if let Ok(mut q) = QUEUE.lock() {
                q.push(QueueMsg { msg, w: w.0 as usize });
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(_hwnd, msg, w, _l) },
    }
}

/// The screen rect the overlay covers (virtual screen, v1).
fn virtual_screen_rect() -> Rect {
    let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    Rect::new(x, y, w, h)
}

/// Taskbar rect for pass-through (reference: Dock area).
///
/// `FindWindowW(lpClassName, lpWindowName)`: the taskbar is looked up
/// by its CLASS name `Shell_TrayWnd` with an empty title. (Earlier
/// versions passed the name as the second argument with a null class —
/// which only matches window titles — so the lookup always failed and
/// the taskbar was never a passthrough region: with the pointer on,
/// the mouse hook swallowed every taskbar click, tray icon included.)
fn taskbar_rect() -> Option<Rect> {
    let cls = windows::core::w!("Shell_TrayWnd");
    let hwnd = unsafe { FindWindowW(cls, PCWSTR(std::ptr::null())) }.ok()?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, std::ptr::addr_of_mut!(r)) }.ok()?;
    Some(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
}

/// Currently open system menu rect (any application), if any.
///
/// `GUITHREADINFO.hwndMenuOwner` is non-null only while the thread
/// owns an open menu; `hwndActive`/`hwndFocus` are set for virtually
/// every foreground app and must not be used for this check (a phantom
/// "menu" would turn the whole foreground window into a passthrough
/// region).
fn open_menu_rect() -> Option<Rect> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return None;
    }
    let thread_id = unsafe { GetWindowThreadProcessId(fg, None) };
    let mut info = GUITHREADINFO::default();
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if unsafe { GetGUIThreadInfo(thread_id, std::ptr::addr_of_mut!(info)) }.is_err() {
        return None;
    }
    let menu = info.hwndMenuOwner;
    if menu.is_invalid() {
        return None;
    }
    let mut r = RECT::default();
    if unsafe { GetWindowRect(menu, std::ptr::addr_of_mut!(r)) }.is_err() {
        return None;
    }
    Some(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
}

/// Pure `ShowCursor` counter transition: hide (returns `Some(true)`)
/// when the count is zero and the cursor should be hidden, re-show
/// (returns `Some(false)`) when the count is non-zero and the cursor
/// should be back; `None` when the counter must not move.
fn cursor_counter_transition(count: i32, want_hidden: bool) -> Option<bool> {
    if want_hidden && count == 0 {
        Some(true)
    } else if !want_hidden && count > 0 {
        Some(false)
    } else {
        None
    }
}

/// Pure "should the system cursor be hidden while the pointer is
/// active" decision. Reference `interactKeepsHand` (NORMAL MODE in
/// `docs/analysis-mac-reference.md` §2.9): NORMAL MODE — the state
/// where the native cursor is visible — is only active while
/// `!drawing && !interactKeepsHand`. With the setting on, the hand
/// therefore replaces the system cursor in every state: real-click
/// passthrough, passthrough regions (taskbar / toolbar / open menus)
/// and the 2 s post-interact guard included. With it off, the cursor
/// shows for real clicks, passthrough regions and the guard window.
fn cursor_want_hidden(
    keeps_hand: bool,
    real_cursor: bool,
    over_passthrough: bool,
    guard_clear: bool,
) -> bool {
    keeps_hand || (!real_cursor && !over_passthrough && guard_clear)
}

/// The active overlay renderer: the GDI+ layered window (default) or the
/// modern D3D11/Direct2D flip-swap-chain capture mode. Both expose the
/// same window contract (hwnd / show / reassert / render), so the app
/// dispatches on this and a render-mode switch is an in-place rebuild
/// (the ink lives in the app, not the renderer).
enum Renderer {
    Gdi(Overlay),
    Capture(CaptureOverlay),
}

impl Renderer {
    fn reassert_topmost(&self) -> io::Result<()> {
        match self {
            Renderer::Gdi(o) => o.reassert_topmost(),
            Renderer::Capture(c) => c.reassert_topmost(),
        }
    }

    fn show(&self) -> io::Result<()> {
        match self {
            Renderer::Gdi(o) => o.show(),
            Renderer::Capture(c) => c.show(),
        }
    }

    fn hwnd(&self) -> HWND {
        match self {
            Renderer::Gdi(o) => o.hwnd(),
            Renderer::Capture(c) => c.hwnd(),
        }
    }

    /// Render one frame: the GDI+ mode draws through the frame-buffer
    /// closure; the capture mode drives its own D2D device context.
    /// The shared render cache (stroke paths, constant pens and
    /// brushes) lives on the `App` so both renderers use the same
    /// entries.
    fn render(&mut self, frame: &FrameState, cache: &mut RenderCache) -> io::Result<()> {
        match self {
            Renderer::Gdi(o) => o.render_frame(|g, fb| render::draw_frame(g, frame, cache, fb)),
            Renderer::Capture(c) => c.render_frame(frame, cache),
        }
    }
}

pub struct App {
    mode: AppMode,
    // Declared BEFORE `gdip` on purpose: struct fields drop in
    // declaration order, and `HandImage::drop` calls GdipDisposeImage,
    // which must run while GDI+ is still up (dropping `gdip` calls
    // GdiplusShutdown; a GDI+ call afterwards is an access violation).
    // `render_cache` and `renderer` hold GDI+ objects as well (cached
    // paths/brushes/bitmaps, the persistent per-DC graphics), so they
    // are declared before `gdip` too.
    assets: HashMap<String, HandAsset>,
    render_cache: RenderCache,
    renderer: Option<Renderer>,
    gdip: GdiPlus,
    prefs: Prefs,
    main_hwnd: HWND,
    hook_shared: Arc<HookShared>,
    hook_installed: bool,
    toolbar: Option<Toolbar>,
    tray: Option<Tray>,
    settings: Option<Settings>,
    /// First-start "Getting started" wizard (Normal mode only); shown
    /// once on the first start (gated by `Prefs::flags.welcome_shown`)
    /// and re-openable via the tray menu / settings button.
    wizard: Option<Wizard>,
    arm: ArmView,
    ink: Ink,
    // state
    active: bool,
    held: bool,
    press_is_real: bool,
    down_point: Option<Pt>,
    interact: bool,
    pointer_hidden: bool,
    reveal_until: f64,
    guard_cursor_until: f64,
    last_pose: Option<Pose>,
    last_laser: Option<LaserPose>,
    needs_render: bool,
    /// Log the first `UpdateLayeredWindow`/present failure per activation
    /// (steady-state failures must not spam the log).
    present_err_logged: bool,
    /// Last shortcut (de)registration failure message, shown in the
    /// settings Hotkeys card (`None` while healthy).
    shortcut_error: Option<String>,
    quit: bool,
    cursor_hide_count: i32,
    last_z_assert_at: f64,
    last_cursor: Option<Pt>,
    last_move_at: f64,
    started: Instant,
}

use crate::gdiplus::{self, GdiPlus};

impl App {
    /// Create the app. In `Normal` mode also creates the tray icon, the
    /// settings window and registers the global hotkeys; `Test` mode
    /// only creates the hidden message window (the e2e harness drives
    /// everything else).
    pub fn new(mode: AppMode) -> io::Result<App> {
        log::log(&format!(
            "launch: v{} {:?} (pid {})",
            env!("CARGO_PKG_VERSION"),
            mode,
            std::process::id()
        ));
        let gdip = gdiplus::init()?;

        // Auto-discover extra hand assets in the assets folder (every
        // `hand_<id>.png` beyond the built-ins) before the settings
        // load, so `Prefs::validate` accepts a saved style that is a
        // discovered id. GDI+ must be up (HandImage::load).
        let assets_dir = paths::assets_dir();
        let built_in_ids = std::collections::HashSet::from_iter(
            styles::STYLES.iter().map(|s| s.id.to_string()),
        );
        let (found_hands, found_errors) =
            discovery::discover(&assets_dir, &built_in_ids);
        log::log(&format!(
            "assets discovery: {} valid hand(s), {} invalid file(s) in {}",
            found_hands.len(),
            found_errors.len(),
            assets_dir.display()
        ));
        discovery::register(found_hands, found_errors);

        let prefs = Prefs::load();

        // Startup asset diagnostic (makes "no hand rendering" reports
        // diagnosable): log the resolved assets dir and whether the
        // default hand asset is present. A missing file here is the
        // usual reason the hand stays invisible (see `asset()`).
        match styles::asset_name(&prefs.pointer_style) {
            Some(name) => {
                let p = paths::asset_path(&name);
                log::log(&format!(
                    "assets dir: {} — default {} present: {}",
                    assets_dir.display(),
                    name,
                    p.is_file()
                ));
            }
            None => log::log(&format!(
                "assets dir: {} — default style {:?} is custom (no built-in asset)",
                assets_dir.display(),
                prefs.pointer_style
            )),
        }

        // Register the main window class + hidden message window.
        let instance = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("GetModuleHandleW: {e:?}")))?;
        let hinstance = HINSTANCE(instance.0);
        let class_name = windows::core::HSTRING::from(MAIN_CLASS);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(main_wnd_proc);
        wc.hInstance = hinstance;
        wc.lpszClassName = PCWSTR(class_name.as_ptr());
        unsafe {
            RegisterClassW(std::ptr::addr_of!(wc));
        }

        let win_name = windows::core::w!("TinyHandsWin (hidden)");
        let main_hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                win_name,
                WS_POPUP,
                0, 0, 0, 0,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("CreateWindowExW: {e:?}")))?;

        // Hook shared state; the hook thread is installed on activate().
        let hook_shared = Arc::new(HookShared::new());
        hook_shared.main_hwnd.store(main_hwnd.0 as isize, Ordering::SeqCst);

        let style_id = prefs.pointer_style.clone();
        let screen = virtual_screen_rect();
        let mut app = App {
            mode,
            assets: HashMap::new(),
            render_cache: RenderCache::new(),
            renderer: None,
            gdip,
            prefs,
            main_hwnd,
            hook_shared,
            hook_installed: false,
            toolbar: None,
            tray: None,
            settings: None,
            wizard: None,
            arm: ArmView::new(&style_id, None),
            ink: Ink::new(
                styles::resolve_ink(&style_id, &style_id),
                styles::ink_width_for(screen.h as f32),
            ),
            active: false,
            held: false,
            press_is_real: false,
            down_point: None,
            interact: false,
            pointer_hidden: false,
            reveal_until: 0.0,
            guard_cursor_until: 0.0,
            last_pose: None,
            last_laser: None,
            needs_render: false,
            present_err_logged: false,
            shortcut_error: None,
            quit: false,
            cursor_hide_count: 0,
            last_z_assert_at: 0.0,
            last_cursor: None,
            last_move_at: 0.0,
            started: Instant::now(),
        };

        if matches!(mode, AppMode::Normal) {
            // The app struct must be fully constructed before any of
            // these can create windows that post to the main hwnd.
            app.tray = Some(Tray::create(app.main_hwnd)?);
            if let Some(t) = app.tray.as_mut() {
                t.update(&TrayState { active: false });
            }
            app.settings = Some(Settings::create(
                &app.gdip,
                screen,
                &app.settings_state(),
            )?);
            app.wizard = Some(Wizard::create(screen)?);
            hotkeys::register(app.main_hwnd, &app.prefs.toggle_shortcut, &app.prefs.clear_shortcut);
            // Install the input hooks at startup, not just on first
            // activation: the wheel capture for open settings dropdown
            // lists must work even in a session where the pointer has
            // never been activated. While `active` is false the hooks
            // idle (every decision is gated on the active state or on
            // a published region), so this changes no behaviour before
            // the first activation.
            match hook::install(app.hook_shared.clone()) {
                Ok(()) => app.hook_installed = true,
                Err(e) => log::log(&format!("input hooks not installed at startup: {e}")),
            }
            // Launch-at-login reconciliation: the app owns the Run-key
            // value, so a moved exe is repaired on the next launch
            // (stored ON rewrites a missing entry, stored OFF removes a
            // stale one).
            if login::is_enabled() != app.prefs.launch_at_login {
                match login::set_enabled(app.prefs.launch_at_login) {
                    Ok(()) => log::log(&format!(
                        "launch at login reconciled: {}",
                        if app.prefs.launch_at_login { "on" } else { "off" }
                    )),
                    Err(e) => log::log(&format!("launch at login reconciliation failed: {e}")),
                }
            }
        }
        Ok(app)
    }

    /// Run until the user quits (Normal mode). `pump` chunks keep the
    /// loop responsive to quit messages.
    pub fn run(&mut self) -> io::Result<()> {
        // First start: show the getting-started wizard once (reference
        // welcome sheet). It stays re-openable later via the tray menu
        // ("Help / Getting started") or Settings → General.
        if matches!(self.mode, AppMode::Normal) && !self.prefs.flags.welcome_shown {
            if let Some(w) = self.wizard.as_mut() {
                w.open();
                log::log("first start: opening the getting-started wizard");
            }
        }
        while !self.quit {
            self.pump(0.5);
        }
        self.shutdown();
        Ok(())
    }

    /// Process window messages + run ticks for up to `seconds`.
    /// Used by the e2e harness (manual pump) and by [`Self::run`].
    pub fn pump(&mut self, seconds: f64) {
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < end && !self.quit {
            // Drain pending window messages (routes to QUEUE via WndProc).
            let mut m = MSG::default();
            while unsafe {
                PeekMessageW(std::ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE)
            }
            .into()
            {
                unsafe {
                    let _ = TranslateMessage(std::ptr::addr_of!(m));
                    DispatchMessageW(std::ptr::addr_of!(m));
                }
            }
            self.pump_messages();
            // The settings window queues changes (and the tab control
            // needs its selection polled — `TCN_SELCHANGE` is not
            // delivered in this session) but posts no wake-up
            // message, so poll it every tick — same pattern as the
            // wizard's `poll_closed` above. (The `WM_APP_SETTINGS_CHANGE`
            // arm in `pump_messages` stays as a fast path.)
            self.drain_settings();
            self.pump_tray();
            self.tick();
            // Capture mode renders continuously (its window IS the
            // background), so it keeps the busy tick rate while active.
            let pace = if self.is_busy()
                || matches!(self.renderer.as_ref(), Some(Renderer::Capture(_)))
            {
                PACE_BUSY_MS
            } else {
                PACE_IDLE_MS
            };
            std::thread::sleep(Duration::from_millis(pace as u64));
        }
    }

    /// Drain the message queue into App state.
    fn pump_messages(&mut self) {
        // Wizard closed (WM_CLOSE / Done): the app marks the first-start
        // welcome as shown exactly once and persists it.
        if let Some(w) = self.wizard.as_mut() {
            if w.poll_closed() {
                if !self.prefs.flags.welcome_shown {
                    self.prefs.flags.welcome_shown = true;
                    let _ = self.prefs.save();
                    log::log("welcome shown: getting-started wizard closed");
                }
            }
        }
        let mut msgs: Vec<QueueMsg> = Vec::new();
        if let Ok(mut q) = QUEUE.lock() {
            msgs = q.drain(..).collect();
        }
        for m in msgs {
            match m.msg {
                WM_HOTKEY => {
                    let id = m.w as i32;
                    if id == hotkeys::HOTKEY_TOGGLE {
                        self.toggle();
                    } else if id == hotkeys::HOTKEY_CLEAR {
                        self.clear_ink();
                    }
                }
                WM_APP_ESC_EXIT => {
                    self.exit_pointer();
                }
                WM_APP_SETTINGS_CHANGE => {
                    self.drain_settings();
                }
                WM_APP_LIST_WHEEL => {
                    // Wheel captured over an open settings dropdown
                    // list (the host's `ComboLBox` has no scrollbar —
                    // see hook.rs).
                    if let Some(s) = self.settings.as_mut() {
                        s.apply_list_wheel(m.w as i32);
                    }
                }
                _ => {}
            }
        }
    }

    /// One tick of the state machine (see module docs).
    fn tick(&mut self) {
        let now = self.started.elapsed().as_secs_f64();
        let Some(cursor) = types::cursor_pos() else { return };
        if self.last_cursor != Some(cursor) {
            self.last_cursor = Some(cursor);
            self.last_move_at = now;
        }

        // 1. Publish passthrough regions to the hook.
        let mut pass = Vec::new();
        if let Some(r) = taskbar_rect() {
            pass.push(r);
        }
        if let Some(r) = open_menu_rect() {
            pass.push(r);
        }
        if let Some(t) = self.toolbar.as_ref() {
            if let Some(f) = t.frame() {
                pass.push(f);
            }
        }
        let over_passthrough = pass.iter().any(|r| r.contains_pt(&cursor));
        self.hook_shared.set_passthrough(pass);
        // Toolbar clicks are captured by the hook (the OS hit-test for
        // the layered panel is unreliable in some environments) and
        // dispatched here (step 6b).
        self.hook_shared.set_toolbar_region(
            self.toolbar.as_ref().and_then(|t| t.frame()),
        );
        // The open settings dropdown list is wheel-scrollable (the
        // host's `ComboLBox` has no scrollbar): publish its rect as
        // the hook's wheel-capture region (`None` while no list is
        // open).
        self.hook_shared
            .set_list_rect(self.settings.as_ref().and_then(|s| s.open_list_rect()));

        if !self.active {
            return;
        }

        // 2. Interact key (real click) state. In "interact taps" mode
        //    (v0.9) the role is inverted: no key held = real click
        //    passthrough, key held = hand tap. v0.9.3: a draw-key-held
        //    press is also no longer a real click — the hook swallows it
        //    and the hand must draw ink instead (matches the hook's
        //    taps-mode swallow decision). With "tap + passthrough" on,
        //    the passthrough click additionally runs the tap branch
        //    below, so the hand taps (animation + sound) while the
        //    click still reaches the OS (the hook does not swallow it).
        self.interact = self.interact_key_down();
        let real_click = if self.prefs.interact_taps {
            if self.prefs.interact_taps_passthrough {
                false
            } else {
                !self.interact && !self.draw_key_down()
            }
        } else {
            self.interact
        };

        // 3. Cursor management (hide the system cursor while the
        //    pointer owns the input; show it for real click /
        //    passthrough — unless `interact_keeps_hand` keeps the hand
        //    as the pointer instead, reference `interactKeepsHand`:
        //    with it set the hand replaces the system cursor in EVERY
        //    state — passthrough regions and the post-interact guard
        //    included, see `cursor_want_hidden`).
        let real_cursor = real_click && !self.prefs.interact_keeps_hand;
        let want_hidden = cursor_want_hidden(
            self.prefs.interact_keeps_hand,
            real_cursor,
            over_passthrough,
            self.now_guard_clear(now),
        );
        self.manage_cursor(want_hidden);
        // v0.9.1: the hand/laser is always rendered and tracking while
        // the pointer is active — it is no longer dropped for a real
        // click, so only the system cursor toggles there (the hand
        // stays visible and follows the cursor).
        self.pointer_hidden = false;

        // 4. Aim (hand or laser): always tracks the cursor while the
        //    pointer is active, regardless of the interact key state.
        let screen = virtual_screen_rect();
        let size = styles::clamp_pointer_size(self.prefs.pointer_size);
        if styles::by_id(&self.prefs.pointer_style).map(|s| s.laser).unwrap_or(false) {
            if let Some(l) = self.arm.aim_laser(cursor, screen.h as f32, size) {
                self.last_laser = Some(l);
                self.needs_render = true;
            }
        } else if let Some(p) = self.arm.aim_hand(cursor, screen.w as f32, screen.h as f32, size) {
            self.last_pose = Some(p);
            self.needs_render = true;
        }

        // 5. Press / draw state machine. The hook's pressed bitmask is
        // authoritative for swallowed presses (an LL hook returning 1
        // removes the event before the async key state is recorded —
        // GetAsyncKeyState reports them as not down); OR with the
        // async state also covers a press made before activate().
        let btn_down = self
            .hook_shared
            .pressed
            .load(Ordering::SeqCst)
            != 0
            || types::mouse_button_down(VK_LBUTTON.0)
                || types::mouse_button_down(VK_RBUTTON.0)
                || types::mouse_button_down(VK_XBUTTON1.0)
                || types::mouse_button_down(VK_XBUTTON2.0);
        if real_click {
            // Real click passes through; no tap, no draw.
            if self.held && !btn_down {
                // interact release → guard window (reference).
                self.guard_cursor_until = now + INTERACT_GUARD_SECS;
            }
            self.held = false;
            self.press_is_real = false;
            self.down_point = None;
            self.arm.release();
        } else {
            if btn_down && !self.held {
                self.held = true;
                self.press_is_real = over_passthrough;
                self.down_point = Some(cursor);
                self.arm.press();
                self.needs_render = true;
                if !self.press_is_real {
                    self.maybe_tap_sound();
                }
            }
            if self.held {
                if btn_down {
                    // v0.3: ink only while the draw-key modifier is
                    // held; plain clicks are default behaviour
                    // (tiny tap / passthrough) otherwise.
                    if !self.press_is_real && self.draw_key_down() {
                        let drawing = self.ink.is_drawing();
                        if !drawing {
                            if let Some(dp) = self.down_point {
                                if cursor.dist(&dp) >= crate::ink::DRAW_START_DRAG_PT {
                                    self.ink.begin(dp);
                                }
                            }
                        }
                        if self.ink.is_drawing() {
                            self.ink.extend(cursor);
                            self.needs_render = true;
                        }
                    }
                } else {
                    // Release.
                    if self.ink.is_drawing() {
                        self.ink.end(self.prefs.fade_seconds, now);
                        self.needs_render = true;
                    }
                    self.held = false;
                    self.press_is_real = false;
                    self.down_point = None;
                    self.arm.release();
                }
            }
        }

        // 6. Toolbar auto-hide + click actions.
        let drawing = self.ink.is_drawing();
        let reveal = self.reveal_until;
        let tool_action = match self.toolbar.as_mut() {
            Some(t) => t.tick(&cursor, drawing, reveal, now),
            None => None,
        };
        if let Some(action) = tool_action {
            self.handle_tool_action(action);
        }
        // 6b. Hook-captured toolbar click (step 1 publishes the region,
        // the hook swallows the click): hit-test it here and dispatch
        // the same action as the panel WndProc would.
        if let Some(pt) = self.hook_shared.take_toolbar_click() {
            let action = self
                .toolbar
                .as_ref()
                .and_then(|t| t.hit_screen(&pt));
            if let Some(action) = action {
                self.handle_tool_action(action);
            }
        }

        // 7. Ink fade bookkeeping.
        if self.ink.prune(now) {
            self.needs_render = true;
        }

        // 8. Z-order re-assert.
        if now - self.last_z_assert_at >= Z_ASSERT_SECS {
            self.last_z_assert_at = now;
            if let Some(r) = self.renderer.as_ref() {
                let _ = r.reassert_topmost();
            }
            if let Some(t) = self.toolbar.as_ref() {
                t.reassert_topmost();
            }
            if let Some(w) = self.wizard.as_ref() {
                w.reassert_topmost();
            }
        }

        // 9. Render only when something changed — except in capture
        //    mode, where the window itself IS the background (an opaque
        //    flip window): skipping a tick would freeze the hand and
        //    the live desktop beneath it, so it re-renders on every
        //    tick (the desktop capture inside is refreshed on its own
        //    cadence, see capture::BG_REFRESH_SECS).
        let capture_mode =
            matches!(self.renderer.as_ref(), Some(Renderer::Capture(_)));
        if self.needs_render || capture_mode {
            self.render_frame(now);
            self.needs_render = false;
        }
    }

    fn render_frame(&mut self, now: f64) {
        let Some(renderer) = self.renderer.as_mut() else { return };
        let ink = &self.ink;
        let pointer_hidden = self.pointer_hidden;
        let pose = self.last_pose;
        let laser = self.last_laser;
        let show_shadow = self.prefs.show_shadow;
        let style = self.prefs.pointer_style.clone();
        let (hand_image, hand_metrics) = match self.assets.get(&style) {
            Some(a) => (Some(&a.image), Some(&a.metrics)),
            None => (None, None),
        };
        let frame = FrameState {
            ink,
            now,
            pointer_hidden,
            pose,
            hand_image,
            hand_metrics,
            laser,
            show_shadow,
        };
        if let Err(e) = renderer.render(&frame, &mut self.render_cache) {
            if !self.present_err_logged {
                log::log(&format!("present failed: {e}"));
                self.present_err_logged = true;
            }
        }
    }

    fn is_busy(&self) -> bool {
        self.ink.is_drawing() || self.arm.is_settling() || self.held
    }

    fn now_guard_clear(&self, now: f64) -> bool {
        now >= self.guard_cursor_until
    }

    /// Hide/show the system cursor with a balanced count.
    // Windows counts `ShowCursor` calls (unlike macOS, visibility is
    // reference-counted per thread), so a hide/show pair is enough —
    // no steady-state re-assert is needed.
    fn manage_cursor(&mut self, want_hidden: bool) {
        let Some(hide) = cursor_counter_transition(self.cursor_hide_count, want_hidden) else {
            return;
        };
        unsafe {
            let _ = ShowCursor(!hide);
        }
        self.cursor_hide_count = if hide { 1 } else { 0 };
        // `ShowCursor` is a global reference count: a force-killed run
        // (taskkill, crash) never runs the balanced `ShowCursor(true)`,
        // leaving the cursor hidden system-wide. The marker records
        // that we hold the count, so the next start can self-heal.
        let marker = paths::cursor_hidden_marker();
        if hide {
            if let Some(dir) = marker.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::write(&marker, "1\n").is_err() {
                log::log("cursor: failed to write the cursor-hidden marker");
            }
        } else {
            let _ = std::fs::remove_file(&marker);
        }
        log::log(if hide { "cursor hidden" } else { "cursor shown" });
    }

    fn maybe_tap_sound(&self) {
        let enabled = if self.prefs.pointer_style == "laser" {
            self.prefs.sound_laser
        } else {
            self.prefs.sound_hands
        };
        if enabled {
            sound::play(&self.prefs.sound_choice);
        }
    }

    /// Poll the tray icon (left-click toggle after the double-click
    /// window, double-click settings, right-click menu).
    fn pump_tray(&mut self) {
        let poll = match self.tray.as_mut() {
            Some(t) => t.poll(),
            None => return,
        };
        if poll.right_click {
            // Suspend input suppression while our menu is open
            // (reference `suspendInput`).
            log::log("tray poll: right-click — dispatching menu");
            let (active, snd) = (self.active, self.sound_on());
            self.hook_shared.suspended.store(true, Ordering::SeqCst);
            let action = self.tray.as_mut().and_then(|t| t.show_menu(active, snd));
            self.hook_shared.suspended.store(false, Ordering::SeqCst);
            if let Some(a) = action {
                self.handle_tray_action(a);
            }
        } else if poll.open_settings {
            // Double-click on the icon: the same flow as the
            // "Settings…" menu item (deactivate the pointer, open
            // the settings window).
            log::log("tray poll: double-click — opening settings");
            self.handle_tray_action(TrayAction::Settings);
        } else if poll.toggle {
            log::log("tray poll: single left-click — toggling pointer");
            self.toggle();
        }
    }

    // ---- State accessors (used by the e2e harness) -------------------

    /// True while the pointer is active.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// True while this run holds the system cursor hidden (the
    /// `ShowCursor` hide count is non-zero) — the state-level accessor
    /// for the e2e cursor step.
    pub fn cursor_hidden(&self) -> bool {
        self.cursor_hide_count > 0
    }

    /// True while a (swallowed) button press is held.
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Total ink strokes (frozen + the active one while drawing).
    pub fn stroke_count(&self) -> usize {
        self.ink.stroke_count() + if self.ink.is_drawing() { 1 } else { 0 }
    }

    /// The current pointer style id.
    pub fn current_style(&self) -> &str {
        &self.prefs.pointer_style
    }

    /// Laser dot centre while the laser style is visible.
    pub fn laser_center(&self) -> Option<Pt> {
        if self.pointer_hidden {
            None
        } else {
            self.last_laser.map(|l| Pt::new(l.x, l.y))
        }
    }

    /// Whether the toolbar panel is currently revealed.
    pub fn toolbar_revealed(&self) -> bool {
        self.toolbar.as_ref().map_or(false, |t| t.is_revealed())
    }

    /// Screen centre of the toolbar's laser button (if visible).
    pub fn toolbar_laser_center(&self) -> Option<Pt> {
        self.toolbar.as_ref().and_then(|t| t.button_center(styles::LASER_ID))
    }

    fn shutdown(&mut self) {
        self.deactivate();
        hotkeys::unregister(self.main_hwnd);
        unsafe {
            let _ = DestroyWindow(self.main_hwnd);
        }
    }
}

impl App {
    /// Build the renderer for the configured `prefs.render_mode`:
    /// "overlay" → GDI+ layered window (default), "capture" → the
    /// D3D11/D2D flip-swap-chain renderer (`src/capture.rs`).
    fn create_renderer(&self, screen: Rect) -> io::Result<Renderer> {
        match self.prefs.render_mode.as_str() {
            "capture" => Ok(Renderer::Capture(CaptureOverlay::create(screen)?)),
            _ => Ok(Renderer::Gdi(Overlay::create(screen)?)),
        }
    }

    /// Switch the rendering mode live (settings combo). Replaces the
    /// active renderer in place — the ink and pose state stay, so this
    /// is NOT deactivate/activate.
    pub fn set_render_mode(&mut self, mode: &str) {
        self.prefs.render_mode = mode.to_string();
        self.prefs.validate();
        let _ = self.prefs.save();
        if self.active {
            if let Err(e) = self.rebuild_renderer() {
                log::log(&format!("render mode rebuild failed: {e}"));
            }
        }
        log::log(&format!("render mode → {}", self.prefs.render_mode));
    }

    fn rebuild_renderer(&mut self) -> io::Result<()> {
        let screen = virtual_screen_rect();
        let fresh = self.create_renderer(screen)?;
        self.renderer = Some(fresh);
        if let Some(r) = self.renderer.as_ref() {
            r.show()?;
        }
        self.needs_render = true;
        Ok(())
    }

    /// Turn the pointer on: install the hook, create + show the overlay
    /// and toolbar, reset the ink, reveal the toolbar (10 s hint on
    /// first run in Normal mode).
    pub fn activate(&mut self) -> io::Result<()> {
        if self.active {
            return Ok(());
        }
        // Install the hook thread once (it idles while `active` is false).
        if !self.hook_installed {
            hook::install(self.hook_shared.clone())?;
            self.hook_installed = true;
        }
        self.hook_shared.active.store(true, Ordering::SeqCst);
        self.update_interact_hook();

        let screen = virtual_screen_rect();
        self.renderer = Some(self.create_renderer(screen)?);
        self.ink.set_width(styles::ink_width_for(screen.h as f32));
        self.ink.set_color(styles::resolve_ink(
            &self.prefs.ink_choice,
            &self.prefs.pointer_style,
        ));
        // Reset arm pose tracking for a fresh activation.
        let style = self.prefs.pointer_style.clone();
        let metrics = self.asset(&style).map(|a| a.metrics);
        self.arm.set_style(&style, metrics);
        self.last_pose = None;
        self.last_laser = None;
        self.present_err_logged = false;

        // Toolbar (v0.9.3: only when enabled in the settings; the
        // default is on, so behaviour is unchanged unless the user
        // disabled it).
        if self.prefs.toolbar_enabled {
            self.toolbar = Some(Toolbar::create(&self.gdip, screen, &self.toolbar_state())?);
        }

        let now = self.started.elapsed().as_secs_f64();
        let hint_label = self.interact_label();
        if let Some(r) = self.renderer.as_ref() {
            r.show()?;
        }
        if let Some(t) = self.toolbar.as_mut() {
            t.show();
            t.set_reveal_until(now, REVEAL_ON_ACTIVATE_SECS);
            if matches!(self.mode, AppMode::Normal) && !self.prefs.flags.first_run_hint_shown {
                t.show_hint(now, &hint_label);
                self.reveal_until = now + HINT_SECS;
                self.prefs.flags.first_run_hint_shown = true;
                let _ = self.prefs.save();
            }
        }
        self.active = true;
        self.needs_render = true;
        self.tray_update();
        log::log("pointer activated");
        Ok(())
    }

    /// Turn the pointer off: drop the overlay + toolbar, clear ink,
    /// re-show the system cursor.
    pub fn deactivate(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.hook_shared.active.store(false, Ordering::SeqCst);
        self.held = false;
        self.press_is_real = false;
        self.down_point = None;
        self.interact = false;
        self.ink.clear();
        self.arm.release();
        self.last_pose = None;
        self.last_laser = None;
        self.reveal_until = 0.0;
        if let Some(t) = self.toolbar.as_mut() {
            t.hide();
        }
        self.toolbar = None;
        self.renderer = None;
        self.manage_cursor(false);
        self.tray_update();
        log::log("pointer deactivated");
    }

    /// Toggle the pointer on/off (tray left-click, Ctrl+Alt+H).
    pub fn toggle(&mut self) {
        if self.active {
            self.deactivate();
        } else {
            if let Err(e) = self.activate() {
                log::log(&format!("activate failed: {e}"));
            }
        }
    }

    /// Esc / "Quit pointer" from the tray: clear ink + deactivate.
    pub fn exit_pointer(&mut self) {
        self.ink.clear();
        self.deactivate();
    }

    /// Ctrl+Alt+X / tray "Clear Drawing": drop all ink, stay active.
    pub fn clear_ink(&mut self) {
        if !self.active {
            return;
        }
        self.ink.clear();
        self.needs_render = true;
    }

    /// Switch the pointer style (toolbar button, settings combo).
    pub fn set_style(&mut self, id: &str) {
        if !(styles::known(id) || custom_hands::exists(id) || discovery::is_registered(id))
            || id == self.prefs.pointer_style.as_str()
        {
            return;
        }
        self.prefs.pointer_style = id.to_string();
        let _ = self.prefs.save();
        let metrics = self.asset(id).map(|a| a.metrics);
        self.arm.set_style(id, metrics);
        self.ink
            .set_color(styles::resolve_ink(&self.prefs.ink_choice, id));
        self.last_pose = None;
        self.last_laser = None;
        self.sync_chrome();
        self.needs_render = true;
        log::log(&format!("style → {id}"));
    }

    /// The interact key's VK code published to the hook (0 when the
    /// interact key is "off") — for the e2e harness to synthesize the
    /// interact click (`send_key` + `SendInput` update
    /// `GetAsyncKeyState`, so the hook sees it).
    pub fn interact_vk(&self) -> i32 {
        self.hook_shared.interact_vk.load(Ordering::SeqCst) as i32
    }

    /// Toggle "interact taps" mode (v0.9) and republish it to the hook
    /// so the click-through/tap decision flips immediately. The hook
    /// reads the flag per event, so a live toggle must not wait for the
    /// next `activate()`. Also exposed for the e2e harness.
    pub fn set_interact_taps(&mut self, on: bool) {
        self.prefs.interact_taps = on;
        let _ = self.prefs.save();
        self.update_interact_hook();
        log::log(&format!(
            "interact taps mode → {}",
            if on { "on" } else { "off" }
        ));
    }

    /// Toggle "tap + passthrough" (v0.9.3, only meaningful with
    /// `interact_taps` on): in `interact_taps` mode the passthrough
    /// click additionally triggers the hand tap (animation + sound) —
    /// the click still reaches the OS. The decision lives in the tick
    /// (read from prefs per tick), so no hook republishing is needed.
    pub fn set_interact_taps_passthrough(&mut self, on: bool) {
        self.prefs.interact_taps_passthrough = on;
        let _ = self.prefs.save();
        log::log(&format!(
            "interact taps passthrough → {}",
            if on { "on" } else { "off" }
        ));
    }

    /// Toggle the toolbar (v0.9.3). Enabling creates + reveals the
    /// toolbar panel live (same create/show/reveal sequence as
    /// `activate()`); disabling drops it (the panels' `Drop` impls
    /// destroy the windows). While the pointer is inactive only the
    /// pref is saved — the next `activate()` creates the toolbar,
    /// gated on `toolbar_enabled`.
    pub fn set_toolbar_enabled(&mut self, on: bool) {
        self.prefs.toolbar_enabled = on;
        let _ = self.prefs.save();
        if on {
            if self.active && self.toolbar.is_none() {
                let screen = virtual_screen_rect();
                let state = self.toolbar_state();
                match Toolbar::create(&self.gdip, screen, &state) {
                    Ok(mut t) => {
                        let now = self.started.elapsed().as_secs_f64();
                        t.show();
                        t.set_reveal_until(now, REVEAL_ON_ACTIVATE_SECS);
                        self.toolbar = Some(t);
                        log::log("toolbar created (settings toggle)");
                    }
                    Err(e) => log::log(&format!("toolbar create failed: {e}")),
                }
            }
        } else if self.toolbar.is_some() {
            self.toolbar = None;
            log::log("toolbar disabled (settings toggle)");
        }
        self.sync_chrome();
        self.needs_render = true;
    }

    /// The draw-key VK code from prefs (0 when the draw key is "none",
    /// i.e. drawing disabled) — for the e2e harness to hold the key
    /// while dragging.
    pub fn draw_vk(&self) -> i32 {
        match self.prefs.draw_key.as_str() {
            "shift" => 0x10,
            "ctrl" => 0x11,
            "win" => 0x5B,
            _ => 0,
        }
    }

    /// The overlay window handle (None while the pointer is inactive)
    /// — for the e2e harness to re-assert the overlay-above-background
    /// z-order (both topmost; an environmental topmost window may
    /// have been raised above in the meantime).
    pub fn overlay_hwnd(&self) -> Option<HWND> {
        self.renderer.as_ref().map(|r| r.hwnd())
    }

    /// The app's hidden main window handle — for the e2e harness to
    /// register/unregister the global hotkeys itself (Test mode does
    /// not; the harness drives everything).
    pub fn main_hwnd(&self) -> HWND {
        self.main_hwnd
    }

    /// The configured overlay rendering mode ("overlay" | "capture") —
    /// accessor for the test harnesses (save/restore around a run).
    pub fn render_mode(&self) -> &str {
        &self.prefs.render_mode
    }

    /// Force a fresh render + present — for the e2e harness after a
    /// z-order re-assert (the two-step background-above-then-overlay-below
    /// move can blank the layered surface; a fresh present repopulates it,
    /// while the app's own periodic single-topmost re-assert never does).
    ///
    /// In capture mode this renders synchronously and waits until DWM
    /// composited the new frame: the flip window's content only becomes
    /// visible at the next vsync, so a screen capture right after an
    /// async present would see the previous composition. The GDI+ mode
    /// keeps the old flag-only behaviour — its `UpdateLayeredWindow`
    /// present is visible by the time the harness's next pump drains
    /// the queue.
    pub fn force_render(&mut self) {
        let Some(renderer) = self.renderer.as_mut() else {
            self.needs_render = true;
            return;
        };
        let ink = &self.ink;
        let pointer_hidden = self.pointer_hidden;
        let pose = self.last_pose;
        let laser = self.last_laser;
        let show_shadow = self.prefs.show_shadow;
        let style = self.prefs.pointer_style.clone();
        let (hand_image, hand_metrics) = match self.assets.get(&style) {
            Some(a) => (Some(&a.image), Some(&a.metrics)),
            None => (None, None),
        };
        let now = self.started.elapsed().as_secs_f64();
        let frame = FrameState {
            ink,
            now,
            pointer_hidden,
            pose,
            laser,
            show_shadow,
            hand_image,
            hand_metrics,
        };
        match renderer {
            // Capture mode: synchronous render — background refresh +
            // present + wait for the DWM composition, so a screen
            // capture right after sees a fresh, visible frame.
            Renderer::Capture(c) => {
                if let Err(e) = c.render_frame_sync(&frame, &mut self.render_cache) {
                    if !self.present_err_logged {
                        log::log(&format!("capture force-render failed: {e}"));
                        self.present_err_logged = true;
                    }
                }
            }
            // GDI+ mode: the next pump renders (the layered surface is
            // updated in place, visible by the time the harness's next
            // pump drains the queue).
            Renderer::Gdi(_) => self.needs_render = true,
        }
    }

    /// The interact key from prefs, currently held?
    fn interact_key_down(&self) -> bool {
        let vk = self.hook_shared.interact_vk.load(Ordering::SeqCst);
        if vk == 0 {
            return false;
        }
        if self.hook_shared.interact_is_win.load(Ordering::SeqCst) {
            // VK_LWIN / VK_RWIN
            types::key_down(0x5B) || types::key_down(0x5C)
        } else {
            types::key_down(vk as u16)
        }
    }

    /// The draw-key modifier from prefs, currently held? Drawing only
    /// happens while it is held (v0.3); "none" disables drawing.
    fn draw_key_down(&self) -> bool {
        match self.prefs.draw_key.as_str() {
            "shift" => types::key_down(0x10),
            "ctrl" => types::key_down(0x11),
            "win" => types::key_down(0x5B) || types::key_down(0x5C),
            _ => false,
        }
    }

    /// Publish the interact key (VK_MENU/VK_LWIN/VK_CONTROL/0), the
    /// "interact taps" mode flag and the draw key to the hook (v0.9.3:
    /// the draw key is needed for the taps-mode swallow decision — a
    /// draw-key-held press must be swallowed so the drag creates ink
    /// instead of leaking as a real drag).
    fn update_interact_hook(&self) {
        let (vk, is_win) = match self.prefs.interact_key.as_str() {
            "alt" => (0x12, false),
            "win" => (0x5B, true),
            "ctrl" => (0x11, false),
            _ => (0, false),
        };
        self.hook_shared.interact_vk.store(vk, Ordering::SeqCst);
        self.hook_shared.interact_is_win.store(is_win, Ordering::SeqCst);
        self.hook_shared
            .interact_taps
            .store(self.prefs.interact_taps, Ordering::SeqCst);
        let (draw_vk, draw_is_win) = match self.prefs.draw_key.as_str() {
            "shift" => (0x10, false),
            "ctrl" => (0x11, false),
            "win" => (0x5B, true),
            _ => (0, false),
        };
        self.hook_shared.draw_vk.store(draw_vk, Ordering::SeqCst);
        self.hook_shared.draw_is_win.store(draw_is_win, Ordering::SeqCst);
    }

    /// Label for the hint text ("Alt", "Win", "Ctrl" or "" when off).
    fn interact_label(&self) -> String {
        match self.prefs.interact_key.as_str() {
            "alt" => "Alt".into(),
            "win" => "Win".into(),
            "ctrl" => "Ctrl".into(),
            _ => String::new(),
        }
    }

    fn tray_update(&mut self) {
        if let Some(t) = self.tray.as_mut() {
            t.update(&TrayState { active: self.active });
        }
    }

    fn sound_on(&self) -> bool {
        if self.prefs.pointer_style == "laser" {
            self.prefs.sound_laser
        } else {
            self.prefs.sound_hands
        }
    }

    fn toolbar_state(&self) -> ToolbarState {
        ToolbarState {
            pinned: self.prefs.pinned_styles.clone(),
            current: self.prefs.pointer_style.clone(),
            ink_color: styles::resolve_ink(&self.prefs.ink_choice, &self.prefs.pointer_style),
            sound_on: self.sound_on(),
            show_ink_button: self.prefs.show_ink_button,
        }
    }

    fn settings_state(&self) -> SettingsState {
        // Built-ins first, then the custom hands (reference order).
        let customs = custom_hands::list();
        let mut style_ids: Vec<String> =
            styles::STYLES.iter().map(|s| s.id.to_string()).collect();
        let mut style_titles: Vec<String> =
            styles::STYLES.iter().map(|s| s.title.to_string()).collect();
        for c in &customs {
            style_ids.push(c.id.clone());
            style_titles.push(c.name.clone());
        }
        // Discovered assets-folder hands last (auto-discovery).
        for d in discovery::list() {
            style_ids.push(d.id.clone());
            style_titles.push(d.title.clone());
        }
        SettingsState {
            style_ids,
            style_titles,
            current_style: self.prefs.pointer_style.clone(),
            pointer_size: self.prefs.pointer_size,
            show_shadow: self.prefs.show_shadow,
            show_ink_button: self.prefs.show_ink_button,
            fade_seconds: self.prefs.fade_seconds,
            ink_choice: self.prefs.ink_choice.clone(),
            sound_choice: self.prefs.sound_choice.clone(),
            sound_hands: self.prefs.sound_hands,
            sound_laser: self.prefs.sound_laser,
            interact_key: self.prefs.interact_key.clone(),
            interact_keeps_hand: self.prefs.interact_keeps_hand,
            interact_taps: self.prefs.interact_taps,
            interact_taps_passthrough: self.prefs.interact_taps_passthrough,
            draw_key: self.prefs.draw_key.clone(),
            launch_at_login: self.prefs.launch_at_login,
            render_mode: self.prefs.render_mode.clone(),
            toolbar_enabled: self.prefs.toolbar_enabled,
            toggle_label: hotkeys::display_label(&self.prefs.toggle_shortcut),
            clear_label: hotkeys::display_label(&self.prefs.clear_shortcut),
            shortcut_error: self.shortcut_error.clone(),
            pinned: self.prefs.pinned_styles.clone(),
            custom_styles: customs
                .iter()
                .map(|c| (c.id.clone(), c.name.clone()))
                .collect(),
            discovery_errors: discovery::error_lines(),
        }
    }

    /// Toolbar click actions.
    fn handle_tool_action(&mut self, action: ToolAction) {
        let now = self.started.elapsed().as_secs_f64();
        match action {
            ToolAction::PickStyle(id) => self.set_style(&id),
            ToolAction::InkTray => {
                if let Some(t) = self.toolbar.as_mut() {
                    if t.ink_tray_open() {
                        t.close_ink_tray();
                    } else {
                        t.open_ink_tray();
                    }
                }
                self.reveal_until = now + REVEAL_ON_ACTIVATE_SECS;
            }
            ToolAction::Sound => {
                if self.prefs.pointer_style == "laser" {
                    self.prefs.sound_laser = !self.prefs.sound_laser;
                } else {
                    self.prefs.sound_hands = !self.prefs.sound_hands;
                }
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            ToolAction::Exit => self.exit_pointer(),
            ToolAction::InkSwatch(choice) => self.apply_ink_choice(&choice),
        }
    }

    /// Tray context-menu actions.
    pub fn handle_tray_action(&mut self, action: TrayAction) {
        match action {
            TrayAction::Toggle => self.toggle(),
            TrayAction::Clear => self.clear_ink(),
            TrayAction::Sound => {
                if self.prefs.pointer_style == "laser" {
                    self.prefs.sound_laser = !self.prefs.sound_laser;
                } else {
                    self.prefs.sound_hands = !self.prefs.sound_hands;
                }
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            TrayAction::Settings => {
                // Reference: opening settings deactivates the pointer.
                self.exit_pointer();
                self.sync_chrome();
                if let Some(s) = self.settings.as_mut() {
                    s.open();
                }
            }
            TrayAction::Help => {
                // Same flow as Settings: the pointer yields to the window.
                self.exit_pointer();
                self.sync_chrome();
                if let Some(w) = self.wizard.as_mut() {
                    w.open();
                }
            }
            TrayAction::Quit => self.quit = true,
        }
    }

    /// Drain queued settings-window changes and apply them.
    fn drain_settings(&mut self) {
        let changes = self
            .settings
            .as_mut()
            .map(|s| s.poll_changes())
            .unwrap_or_default();
        for change in changes {
            self.apply_settings_change(change);
        }
    }

    fn apply_settings_change(&mut self, change: SettingsChange) {
        match change {
            SettingsChange::Style(id) => self.set_style(&id),
            SettingsChange::PointerSize(sz) => {
                self.prefs.pointer_size = styles::clamp_pointer_size(sz);
                let _ = self.prefs.save();
                self.last_pose = None;
                self.last_laser = None;
                self.needs_render = true;
            }
            SettingsChange::ShowShadow(b) => {
                self.prefs.show_shadow = b;
                let _ = self.prefs.save();
                self.needs_render = true;
            }
            SettingsChange::FadeSeconds(s) => {
                self.prefs.fade_seconds = s;
                let _ = self.prefs.save();
            }
            SettingsChange::InkChoice(c) => self.apply_ink_choice(&c),
            SettingsChange::RenderMode(m) => self.set_render_mode(&m),
            SettingsChange::OpenHelp => {
                // The settings window already deactivated the pointer when
                // it was opened, so the wizard can be shown directly.
                if let Some(w) = self.wizard.as_mut() {
                    w.open();
                }
            }
            SettingsChange::SoundChoice(c) => {
                self.prefs.sound_choice = c;
                self.prefs.validate();
                let _ = self.prefs.save();
            }
            SettingsChange::SoundHands(b) => {
                self.prefs.sound_hands = b;
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            SettingsChange::SoundLaser(b) => {
                self.prefs.sound_laser = b;
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            SettingsChange::InteractKey(k) => {
                self.prefs.interact_key = k;
                self.prefs.validate();
                let _ = self.prefs.save();
                self.update_interact_hook();
                self.sync_chrome();
            }
            SettingsChange::ShowInkButton(b) => {
                self.prefs.show_ink_button = b;
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            SettingsChange::InteractKeepsHand(b) => {
                self.prefs.interact_keeps_hand = b;
                let _ = self.prefs.save();
            }
            SettingsChange::InteractTaps(b) => {
                self.set_interact_taps(b);
            }
            SettingsChange::InteractTapsPassthrough(b) => {
                self.set_interact_taps_passthrough(b);
            }
            SettingsChange::ToolbarEnabled(b) => {
                self.set_toolbar_enabled(b);
            }
            SettingsChange::DrawKey(k) => {
                self.prefs.draw_key = k;
                self.prefs.validate();
                let _ = self.prefs.save();
            }
            SettingsChange::LaunchAtLogin(b) => {
                self.prefs.launch_at_login = b;
                match login::set_enabled(b) {
                    Ok(()) => {
                        log::log(&format!(
                            "launch at login: {}",
                            if b { "on" } else { "off" }
                        ));
                    }
                    Err(e) => {
                        // Revert the toggle (the registry state wins).
                        self.prefs.launch_at_login = !b;
                        log::log(&format!("launch at login failed: {e}"));
                    }
                }
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            SettingsChange::ToggleShortcut(tokens) => {
                self.reassign_shortcut(tokens, true);
            }
            SettingsChange::ClearShortcut(tokens) => {
                self.reassign_shortcut(tokens, false);
            }
            SettingsChange::PinReset => {
                // Reference resetToolbar: back to the default pinning.
                self.prefs.pinned_styles = styles::DEFAULT_PINNED
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            SettingsChange::PinToggled(id) => {
                let mut pinned = self.prefs.pinned_styles.clone();
                if let Some(pos) = pinned.iter().position(|p| p == &id) {
                    pinned.remove(pos);
                } else if pinned.len() < styles::MAX_PINNED {
                    // Insert before the trailing laser (reference
                    // saveDraft: new hands join at the end, but the
                    // laser stays last).
                    let at = if pinned.last() == Some(&"laser".to_string()) {
                        pinned.len() - 1
                    } else {
                        pinned.len()
                    };
                    pinned.insert(at, id.clone());
                }
                self.prefs.pinned_styles = pinned;
                if self.prefs.pinned_styles.is_empty() {
                    // Reference: an empty toolbar reverts to the
                    // default pinning.
                    self.prefs.validate();
                }
                let _ = self.prefs.save();
                self.sync_chrome();
            }
            SettingsChange::CustomHandAdded { id, .. } => {
                // The PNG + hands.json entry were written by
                // `custom_hands::add` in the settings window; wire the
                // prefs (reference saveDraft: pin if room, make it the
                // current style).
                if !self.prefs.pinned_styles.contains(&id)
                    && self.prefs.pinned_styles.len() < styles::MAX_PINNED
                {
                    let at = if self.prefs.pinned_styles.last() == Some(&"laser".to_string()) {
                        self.prefs.pinned_styles.len() - 1
                    } else {
                        self.prefs.pinned_styles.len()
                    };
                    self.prefs.pinned_styles.insert(at, id.clone());
                }
                self.prefs.pointer_style = id.clone();
                let _ = self.prefs.save();
                self.set_style(&id);
            }
            SettingsChange::CustomHandRemove(id) => {
                if let Err(e) = custom_hands::remove(&id) {
                    log::log(&format!("custom hand remove failed: {e}"));
                }
                self.assets.remove(&id);
                if self.prefs.pointer_style == id {
                    // Reference removeHand: current → lavender.
                    self.set_style(styles::DEFAULT_STYLE);
                }
                self.prefs
                    .pinned_styles
                    .retain(|p| p != &id);
                if self.prefs.pinned_styles.is_empty() {
                    self.prefs.validate();
                }
                let _ = self.prefs.save();
                self.needs_render = true;
                self.sync_chrome();
            }
            SettingsChange::Reset => {
                self.prefs.reset();
                let _ = self.prefs.save();
                // The reset restores the default shortcuts — re-register
                // them (and drop any stale shortcut error).
                hotkeys::unregister(self.main_hwnd);
                let _ = hotkeys::register(
                    self.main_hwnd,
                    &self.prefs.toggle_shortcut,
                    &self.prefs.clear_shortcut,
                );
                self.shortcut_error = None;
                self.ink
                    .set_color(styles::resolve_ink(&self.prefs.ink_choice, &self.prefs.pointer_style));
                self.ink
                    .set_width(styles::ink_width_for(virtual_screen_rect().h as f32));
                let style = self.prefs.pointer_style.clone();
                let metrics = self.asset(&style).map(|a| a.metrics);
                self.arm.set_style(&style, metrics);
                self.last_pose = None;
                self.last_laser = None;
                self.sync_chrome();
                self.update_interact_hook();
                self.needs_render = true;
            }
            SettingsChange::Close => {
                if let Some(s) = self.settings.as_mut() {
                    s.close();
                }
            }
        }
    }

    /// (Re)register one of the two shortcuts (reference shortcut
    /// pickers): both-or-none, rollback to the previous pair on
    /// failure, with a user-visible error message either way.
    fn reassign_shortcut(&mut self, tokens: Vec<String>, for_toggle: bool) {
        // Validate before touching the registry (RegisterHotKey would
        // fail the same way, but with a misleading "in use" error).
        if hotkeys::mods_for(&tokens) == 0 || hotkeys::vk_for(&tokens).is_none() {
            self.shortcut_error = Some(
                "Use at least one modifier (Ctrl, Alt, Win or Shift) plus a letter, digit or F1–F12 key."
                    .to_string(),
            );
            self.sync_chrome();
            return;
        }
        let old_toggle = self.prefs.toggle_shortcut.clone();
        let old_clear = self.prefs.clear_shortcut.clone();
        let new_toggle = if for_toggle {
            tokens.clone()
        } else {
            old_toggle.clone()
        };
        let new_clear = if for_toggle {
            old_clear.clone()
        } else {
            tokens.clone()
        };
        hotkeys::unregister(self.main_hwnd);
        let (t_ok, c_ok) = hotkeys::register(self.main_hwnd, &new_toggle, &new_clear);
        if t_ok && c_ok {
            self.prefs.toggle_shortcut = new_toggle;
            self.prefs.clear_shortcut = new_clear;
            let _ = self.prefs.save();
            self.shortcut_error = None;
            log::log(&format!(
                "shortcut updated: toggle={} clear={}",
                hotkeys::display_label(&self.prefs.toggle_shortcut),
                hotkeys::display_label(&self.prefs.clear_shortcut)
            ));
        } else {
            // Rollback (both-or-none, reference HotKeyCenter).
            hotkeys::unregister(self.main_hwnd);
            let _ = hotkeys::register(self.main_hwnd, &old_toggle, &old_clear);
            self.shortcut_error =
                Some("That shortcut is already in use by another app. Try another.".to_string());
            log::log("shortcut registration failed; rolled back");
        }
        self.sync_chrome();
    }

    fn apply_ink_choice(&mut self, choice: &str) {
        self.prefs.ink_choice = choice.to_string();
        self.prefs.validate();
        let _ = self.prefs.save();
        self.ink
            .set_color(styles::resolve_ink(&self.prefs.ink_choice, &self.prefs.pointer_style));
        self.sync_chrome();
        self.needs_render = true;
    }

    /// Refresh the toolbar + settings window from the current prefs.
    fn sync_chrome(&mut self) {
        let tb = self.toolbar_state();
        let st = self.settings_state();
        if let Some(t) = self.toolbar.as_mut() {
            t.set_state(&tb);
        }
        if let Some(s) = self.settings.as_mut() {
            s.update_state(&st);
        }
    }

    /// Lazily load + cache the hand asset for a style. Built-ins come
    /// from `assets/`, custom hands from the hands dir
    /// (`custom-<id>.png`, same 1024×1536 canvas geometry).
    fn asset(&mut self, id: &str) -> Option<&HandAsset> {
        if !self.assets.contains_key(id) {
            // Built-ins from `assets/`, custom hands from the hands
            // dir, discovered hands (assets `hand_*.png` beyond the
            // built-ins) from their assets path.
            let path: Option<std::path::PathBuf> = if let Some(name) = styles::asset_name(id) {
                Some(paths::asset_path(&name))
            } else if styles::is_custom(id) {
                Some(custom_hands::hand_path(id))
            } else if let Some(p) = discovery::path_for(id) {
                Some(p)
            } else {
                None
            };
            match &path {
                Some(p) => {
                    let display = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| id.to_string());
                    log::log(&format!("asset loading: id={id} path={}", p.display()));
                    match HandImage::load(p) {
                        Ok(img) => {
                            match img.alpha_channel() {
                                Ok(alpha) => {
                                    let (w, h) = img.size();
                                    match crate::measure::measure_alpha(&alpha, w, h) {
                                        Some(metrics) => {
                                            log::log(&format!("asset ok: id={id} ({w}x{h})"));
                                            self.assets.insert(
                                                id.to_string(),
                                                HandAsset { image: img, metrics },
                                            );
                                        }
                                        None => {
                                            log::log(&format!("asset unmeasurable: {display}"))
                                        }
                                    }
                                }
                                Err(e) => log::log(&format!(
                                    "alpha extraction failed: {display} ({e})"
                                )),
                            }
                        }
                        Err(e) => log::log(&format!("asset load failed: {display} ({e})")),
                    }
                }
                None => log::log(&format!(
                    "asset: no path for id={id} (asset_name={}, is_custom={})",
                    styles::asset_name(id).is_some(),
                    styles::is_custom(id)
                )),
            }
        }
        self.assets.get(id)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Safety net: make sure windows + cursor are released even if
        // `run`/`shutdown` never completed (e.g. early return in tests).
        self.deactivate();
        unsafe {
            if !self.main_hwnd.is_invalid() {
                let _ = DestroyWindow(self.main_hwnd);
            }
        }
    }
}

/// Re-show a system cursor a killed run left hidden. `ShowCursor` is a
/// global reference count shared across all apps: a force-killed run
/// (taskkill, crash) never runs the balanced `ShowCursor(true)`, and
/// the cursor stays hidden system-wide. The cursor-hidden marker
/// (written by `manage_cursor` on the unbalanced hide, removed on the
/// balanced re-show) proves this app held the count, so exactly one
/// `ShowCursor(true)` restores the balance without touching other
/// apps' hides.
fn self_heal_cursor() {
    let marker = paths::cursor_hidden_marker();
    if marker.exists() {
        let _ = unsafe { ShowCursor(true) };
        let _ = std::fs::remove_file(&marker);
        log::log("cursor self-heal: previous run ended with the cursor hidden; re-shown");
    }
}

/// Run the normal (full) app: single-instance guard + `App::Normal`.
pub fn run_normal() -> io::Result<()> {
    // Single instance (documented Windows addition).
    let name = windows::core::HSTRING::from(SINGLE_INSTANCE_MUTEX);
    unsafe {
        let _ = CreateMutexW(None, false, PCWSTR(name.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            log::log("already running; exiting");
            return Ok(());
        }
    }
    self_heal_cursor();
    let mut app = App::new(AppMode::Normal)?;
    app.run()
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};

    use super::*;

    #[test]
    fn taskbar_rect_uses_the_class_lookup() {
        // Regression (v0.4): the lookup used to pass `Shell_TrayWnd`
        // as the window *title* with a null class, so it never matched
        // (the taskbar's title is empty) and the taskbar never became a
        // passthrough region — with the pointer on, the mouse hook
        // swallowed every taskbar click, tray icon included.
        let cls = windows::core::w!("Shell_TrayWnd");
        let expected = taskbar_rect()
            .expect("taskbar_rect must find the taskbar by class name");
        let hwnd = unsafe { FindWindowW(cls, PCWSTR(std::ptr::null())) }
            .expect("Shell_TrayWnd exists in the test session");
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd, std::ptr::addr_of_mut!(r)) }
            .expect("GetWindowRect on the taskbar");
        assert_eq!(expected.x, r.left);
        assert_eq!(expected.y, r.top);
        assert_eq!(expected.w, r.right - r.left);
        assert_eq!(expected.h, r.bottom - r.top);
        assert!(expected.contains_pt(&Pt::new(
            ((r.left + r.right) / 2) as f32,
            ((r.top + r.bottom) / 2) as f32
        )));
    }

    #[test]
    fn cursor_counter_transition_balances_show_cursor() {
        // The ShowCursor global counter must never be double-decremented
        // or double-incremented (v0.4 cursor hide/show).
        assert_eq!(cursor_counter_transition(0, true), Some(true));
        assert_eq!(cursor_counter_transition(1, true), None);
        assert_eq!(cursor_counter_transition(1, false), Some(false));
        assert_eq!(cursor_counter_transition(0, false), None);
    }

    #[test]
    fn cursor_want_hidden_follows_reference_interact_keeps_hand() {
        // Setting on: the hand replaces the system cursor in every
        // state — passthrough regions and the guard included (the
        // v0.10.2 fix: NORMAL MODE is gated by !interactKeepsHand in
        // the reference, so nothing may re-show the native cursor).
        assert!(cursor_want_hidden(true, false, false, true));
        assert!(cursor_want_hidden(true, false, true, true));
        assert!(cursor_want_hidden(true, true, true, false));
        // Setting off: real click / passthrough / guard show the cursor.
        assert!(!cursor_want_hidden(false, true, false, true));
        assert!(!cursor_want_hidden(false, false, true, true));
        assert!(!cursor_want_hidden(false, false, false, false));
        assert!(cursor_want_hidden(false, false, false, true));
    }
}
