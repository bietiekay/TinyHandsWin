//! Low-level input hooks — the Windows counterpart of `InputTap.swift`.
//!
//! A dedicated hook thread owns two hooks:
//!
//! - `WH_MOUSE_LL`: while the pointer is active and not suspended,
//!   swallows L/R/X button **down+up** events that are outside the
//!   passthrough regions and not modified by the interact key — or, when
//!   `interact_taps` mode is on, the exact opposite (the bare click
//!   passes through; the interact-key-held click is swallowed for the
//!   hand tap). In `interact_taps` mode the draw key additionally always
//!   claims the press (v0.9.3): a draw-key drag must create ink, not
//!   leak as a real drag. `interact_taps_passthrough` does not change the
//!   hook decision — it only makes the app's tick play the tap
//!   (animation + sound) for the passthrough click as well. Everything
//!   else (mouse moves, wheel/scroll, non-button messages) passes through
//!   untouched — except: while the pointer is *inactive* and the cursor is
//!   over a published open settings dropdown list, wheel events are
//!   captured and routed to the main thread (`WM_APP_LIST_WHEEL`), because
//!   the `ComboLBox` of this display session has no scrollbar and ignores
//!   `WM_MOUSEWHEEL` (probe: `src/bin/combodump.rs` `scrolltest`). An
//!   interact-key-modified click passes through as a real click
//!   (documented deviation: the modifier is *not* stripped —
//!   Windows `WH_MOUSE_LL` cannot rewrite event data, see
//!   docs/PORTING.md).
//! - `WH_KEYBOARD_LL`: while the pointer is active, not suspended, and no
//!   menu is open system-wide, swallows `VK_ESCAPE` key-down and posts
//!   `WM_APP_ESC_EXIT` to the main window (the reference Esc behaviour:
//!   clear everything and turn the pointer off).
//!
//! The callbacks must stay O(1) and fast (Windows removes hooks that do
//! not return within ~300 ms): only shared-state checks and
//! `PostMessageW`; all UI work happens on the main thread.
//!
//! Shared state with the main thread is `HookShared` (atomics + one
//! mutex for the passthrough rectangles). The main thread republishes
//! the current passthrough regions every tick.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LWIN, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetGUIThreadInfo,
    GetMessageW, GetWindowThreadProcessId, GUITHREADINFO, KBDLLHOOKSTRUCT,
    MSLLHOOKSTRUCT, MSG, PostMessageW, SetWindowsHookExW, TranslateMessage,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use crate::log;
use crate::types::{Pt, Rect};

/// App→hook shared state (see module docs).
pub struct HookShared {
    /// Pointer active (hooks enforce the swallow logic).
    pub active: AtomicBool,
    /// True while one of our own menus is open → pass everything through
    /// (reference `suspendInput`).
    pub suspended: AtomicBool,
    /// Virtual key of the interact key, or 0 when "off".
    pub interact_vk: AtomicU32,
    /// True when the interact key is the Win key (hook checks both
    /// `VK_LWIN` and `VK_RWIN`).
    pub interact_is_win: AtomicBool,
    /// "Interact taps" mode (v0.9): when true, the interact key's role
    /// is inverted — a bare click passes through as a real click and
    /// holding the interact key makes the hand tap (swallowed).
    pub interact_taps: AtomicBool,
    /// Virtual key of the draw key, or 0 when "none" (drawing disabled).
    /// The hook needs it only for the `interact_taps` swallow decision
    /// (v0.9.3): a draw-key-held press must stay swallowed so the drag
    /// creates ink instead of leaking as a real drag.
    pub draw_vk: AtomicU32,
    /// True when the draw key is the Win key (hook checks both
    /// `VK_LWIN` and `VK_RWIN`).
    pub draw_is_win: AtomicBool,
    /// Current passthrough regions (taskbar, revealed toolbar, open
    /// menus). Written by the main thread, read by the hook.
    passthrough: Mutex<Vec<Rect>>,
    /// Main message window (receives `WM_APP_ESC_EXIT`).
    pub main_hwnd: AtomicIsize,
    /// Physical mouse-button state observed by the hook (bitmask
    /// [`ButtonMask`]). A button down that this hook swallows never
    /// reaches the input queue, so `GetAsyncKeyState` does not report
    /// it — the main thread must use this bitmask (OR-ed with the
    /// async state) for its press state machine.
    pub pressed: AtomicU32,
    /// The revealed toolbar's on-screen frame (union of the main panel
    /// and the open ink tray). A left-click inside it is *captured* by
    /// the hook (not passed to the OS) and dispatched by the main
    /// thread — the OS hit-test is unreliable for our layered panel in
    /// some environments (a covering topmost window can win it).
    toolbar_region: Mutex<Option<Rect>>,
    /// A left-click captured inside [`Self::toolbar_region`] (screen
    /// coords): set by the hook, consumed by the main thread's tick.
    toolbar_click: Mutex<Option<Pt>>,
    /// Screen rect of the settings dropdown list currently open
    /// (published by the main thread per tick; `None` while no list is
    /// open). Wheel events over this rect are captured and routed to
    /// [`WM_APP_LIST_WHEEL`].
    list_rect: Mutex<Option<Rect>>,
}

impl HookShared {
    pub fn new() -> Self {
        HookShared {
            active: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            interact_vk: AtomicU32::new(0),
            interact_is_win: AtomicBool::new(false),
            interact_taps: AtomicBool::new(false),
            draw_vk: AtomicU32::new(0),
            draw_is_win: AtomicBool::new(false),
            passthrough: Mutex::new(Vec::new()),
            main_hwnd: AtomicIsize::new(0),
            pressed: AtomicU32::new(0),
            toolbar_region: Mutex::new(None),
            toolbar_click: Mutex::new(None),
            list_rect: Mutex::new(None),
        }
    }

    /// Replace the passthrough regions (called by the main thread per tick).
    pub fn set_passthrough(&self, rects: Vec<Rect>) {
        if let Ok(mut g) = self.passthrough.lock() {
            *g = rects;
        }
    }

    /// Current passthrough regions (hook-side snapshot).
    pub fn passthrough(&self) -> Vec<Rect> {
        self.passthrough.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Replace the toolbar click-capture region (main-thread, per tick;
    /// `None` while the toolbar is hidden).
    pub fn set_toolbar_region(&self, r: Option<Rect>) {
        if let Ok(mut g) = self.toolbar_region.lock() {
            *g = r;
        }
    }

    /// The toolbar click-capture region (hook-side snapshot).
    pub fn toolbar_region(&self) -> Option<Rect> {
        self.toolbar_region.lock().map(|g| *g).ok().flatten()
    }

    /// Record a captured toolbar left-click (hook-side).
    pub fn set_toolbar_click(&self, p: Pt) {
        if let Ok(mut g) = self.toolbar_click.lock() {
            *g = Some(p);
        }
    }

    /// Consume the captured toolbar left-click (main thread).
    pub fn take_toolbar_click(&self) -> Option<Pt> {
        self.toolbar_click.lock().ok().and_then(|mut g| g.take())
    }

    /// Replace the open dropdown list's wheel-capture rect (main
    /// thread, per tick; `None` while no dropdown list is open).
    pub fn set_list_rect(&self, r: Option<Rect>) {
        if let Ok(mut g) = self.list_rect.lock() {
            *g = r;
        }
    }

    /// The open dropdown list's wheel-capture rect (hook-side
    /// snapshot).
    pub fn list_rect(&self) -> Option<Rect> {
        self.list_rect.lock().map(|g| *g).ok().flatten()
    }
}

impl Default for HookShared {
    fn default() -> Self {
        Self::new()
    }
}

/// Message posted to the main window when Esc is swallowed.
///
/// Deliberately in the `WM_USER` range (0x0400+), **not** the `WM_APP`
/// range (0x8000+): empirically on this host `PostMessageW` rejects
/// `0x8000–0xBFFF` codes with `E_INVALIDARG` (87) — verified by posting
/// both ranges from the owning thread (see docs/PORTING.md).
pub const WM_APP_ESC_EXIT: u32 = 0x0401;

/// Message posted to the main window when a wheel event is captured
/// over an open settings dropdown list: the host's `ComboLBox` has no
/// scrollbar and ignores `WM_MOUSEWHEEL` (probe: `src/bin/combodump.rs`
/// `scrolltest`), so the main thread scrolls the list itself
/// (`LB_SETTOPINDEX`). wParam carries the wheel delta (±120 per notch).
/// Same `WM_USER`-range rationale as [`WM_APP_ESC_EXIT`].
pub const WM_APP_LIST_WHEEL: u32 = 0x0403;

/// Button bits of [`HookShared::pressed`] (L=1, R=2, X1=4, X2=8).
pub const BTN_L: u32 = 0b0001;
pub const BTN_R: u32 = 0b0010;
pub const BTN_X1: u32 = 0b0100;
pub const BTN_X2: u32 = 0b1000;

/// True once the hook thread installed both hooks (e2e "tap installed").
pub fn is_installed() -> bool {
    INSTALLED.load(Ordering::SeqCst)
}

/// The `Arc` shared with the hook thread; published once by [`install`].
static SHARED: OnceLock<Arc<HookShared>> = OnceLock::new();

/// Mouse-hook state: set when we swallow a button down, consumed by the
/// matching up (see the contract in [`install`]).
static SWALLOWING: AtomicBool = AtomicBool::new(false);

/// True while the configured interact key is physically held.
///
/// SAFETY: `GetAsyncKeyState` is a stateless query; a plain virtual key
/// code is a valid argument.
fn interact_key_held(s: &HookShared) -> bool {
    let vk = s.interact_vk.load(Ordering::SeqCst);
    if vk == 0 {
        return false;
    }
    if s.interact_is_win.load(Ordering::SeqCst) {
        key_state(VK_LWIN.0 as i32) || key_state(VK_RWIN.0 as i32)
    } else {
        key_state(vk as i32)
    }
}

/// `GetAsyncKeyState` high bit (the key is currently down).
fn key_state(vk: i32) -> bool {
    let state = unsafe { GetAsyncKeyState(vk) };
    state as u16 & 0x8000 != 0
}

/// True while the configured draw-key modifier is physically held
/// (0 = "none" → never; Win → both L- and R-Win).
fn draw_key_held(s: &HookShared) -> bool {
    let vk = s.draw_vk.load(Ordering::SeqCst);
    if vk == 0 {
        return false;
    }
    if s.draw_is_win.load(Ordering::SeqCst) {
        key_state(VK_LWIN.0 as i32) || key_state(VK_RWIN.0 as i32)
    } else {
        key_state(vk as i32)
    }
}

/// True while any application has an open menu (mirrors
/// `open_menu_rect()` in `app.rs`, used only as a boolean here).
///
/// Checks `GUITHREADINFO.hwndMenuOwner` — non-null only while the
/// thread owns an open menu. (`hwndActive`/`hwndFocus` are set for
/// virtually every foreground app and would block Esc swallowing
/// permanently.)
fn menu_open_system_wide() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return false;
    }
    let thread_id = unsafe { GetWindowThreadProcessId(fg, None) };
    let mut info = GUITHREADINFO::default();
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if unsafe { GetGUIThreadInfo(thread_id, std::ptr::addr_of_mut!(info)) }
        .is_err()
    {
        return false;
    }
    !info.hwndMenuOwner.is_invalid()
}

/// `WH_MOUSE_LL` callback (runs on the hook thread; O(1)).
///
/// Swallows an L/R/X button down when the pointer is active, not
/// suspended, the interact key is not held, and the position is outside
/// every passthrough rectangle; the matching up is swallowed while
/// [`SWALLOWING`] is set. Everything else passes through.
unsafe extern "system" fn mouse_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        if let Some(s) = SHARED.get() {
            let sll = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let msg = wparam.0 as u32;
            let is_down =
                matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_XBUTTONDOWN);
            let is_up =
                matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_XBUTTONUP);
            // Track the physical button state regardless of whether the
            // event is swallowed: the main thread derives its press
            // state machine from this, because a swallowed down never
            // reaches the input queue (GetAsyncKeyState would miss it).
            // The matching up is always seen by the hook, so the bits
            // stay balanced.
            match msg {
                WM_LBUTTONDOWN => {
                    s.pressed.fetch_or(BTN_L, Ordering::SeqCst);
                }
                WM_LBUTTONUP => {
                    s.pressed.fetch_and(!BTN_L, Ordering::SeqCst);
                }
                WM_RBUTTONDOWN => {
                    s.pressed.fetch_or(BTN_R, Ordering::SeqCst);
                }
                WM_RBUTTONUP => {
                    s.pressed.fetch_and(!BTN_R, Ordering::SeqCst);
                }
                WM_XBUTTONDOWN => {
                    // The XBUTTON identifier (1 / 2) is in the high
                    // word of wparam for low-level mouse hooks.
                    if (wparam.0 as u32) >> 16 == 1 {
                        s.pressed.fetch_or(BTN_X1, Ordering::SeqCst);
                    } else {
                        s.pressed.fetch_or(BTN_X2, Ordering::SeqCst);
                    }
                }
                WM_XBUTTONUP => {
                    if (wparam.0 as u32) >> 16 == 1 {
                        s.pressed.fetch_and(!BTN_X1, Ordering::SeqCst);
                    } else {
                        s.pressed.fetch_and(!BTN_X2, Ordering::SeqCst);
                    }
                }
                _ => {}
            }
            // Wheel over the open settings dropdown list: the host's
            // `ComboLBox` has no scrollbar and ignores `WM_MOUSEWHEEL`
            // (probe: combodump `scrolltest`), so the event is captured
            // and routed to the main thread, which scrolls the list
            // with `LB_SETTOPINDEX`. For low-level hooks the wheel
            // position in `sll.pt` is already in screen coordinates.
            if msg == WM_MOUSEWHEEL {
                let pt = Pt::new(sll.pt.x as f32, sll.pt.y as f32);
                if let Some(r) = s.list_rect() {
                    let over = r.contains_pt(&pt);
                    // This host's LL hook reports the wheel delta in the
                    // high word of `MSLLHOOKSTRUCT.mouseData` (wparam
                    // carries the message itself), and negative deltas
                    // lose their magnitude — a -120 notch arrives as
                    // 0x8000 (sign only), positive deltas arrive exact
                    // (probe: `src/bin/wheelprobe.rs`). Normalize sign-
                    // only downs to one standard notch.
                    let raw = (sll.mouseData >> 16) as i16 as i32;
                    let delta = if raw < 0 { -120 } else { raw };
                    // Diagnostic (this rect exists only while a
                    // settings dropdown list is open, so this line is
                    // rare): the log is the only evidence channel.
                    log::log(&format!(
                        "hook wheel: wparam={:08x} mouseData={:08x} pt=({}, {}) rect={:?} over={} delta={delta}",
                        wparam.0 as u32, sll.mouseData, sll.pt.x, sll.pt.y, r, over,
                    ));
                    if over {
                        let hwnd = HWND(s.main_hwnd.load(Ordering::SeqCst)
                            as *mut std::ffi::c_void);
                        if !hwnd.is_invalid() {
                            let _ = PostMessageW(
                                Some(hwnd),
                                WM_APP_LIST_WHEEL,
                                WPARAM(delta as usize),
                                LPARAM(0),
                            );
                            return LRESULT(1);
                        }
                    }
                }
            }
            if is_down {
                // In "interact taps" mode (v0.9) the interact key's role is
                // inverted: a bare click is a real click (passes through)
                // and only a key-held click is swallowed for the hand tap.
                // v0.9.3: in taps mode the draw key additionally always
                // claims the press, so a draw-key drag creates ink instead
                // of leaking as a real drag (draw + interact held → draw
                // wins). "Tap + passthrough" (v0.9.3) does not change this
                // hook decision — it only makes the app's tick play the
                // tap (animation + sound) for passthrough clicks too.
                // With the mode off the decision is the reference default
                // (key-held click passes through, bare click is swallowed).
                let actionable = if s.interact_taps.load(Ordering::SeqCst) {
                    let draw = draw_key_held(s);
                    s.active.load(Ordering::SeqCst)
                        && !s.suspended.load(Ordering::SeqCst)
                        && (draw || interact_key_held(s))
                } else {
                    s.active.load(Ordering::SeqCst)
                        && !s.suspended.load(Ordering::SeqCst)
                        && !interact_key_held(s)
                };
                // Right-downs are rare: log the full decision so the
                // log file is the only channel for the user's machine
                // (diagnoses "tray right-click dead with pointer on").
                if msg == WM_RBUTTONDOWN {
                    let pass = s.passthrough();
                    let log_pt = Pt::new(sll.pt.x as f32, sll.pt.y as f32);
                    let in_pass = pass.iter().any(|r| r.contains_pt(&log_pt));
                    let verdict = if actionable && !in_pass {
                        "swallow"
                    } else {
                        "pass"
                    };
                    log::log(&format!(
                        "hook right-down: pt=({}, {}) active={} suspended={} interact={} passthrough={:?} -> {}",
                        sll.pt.x, sll.pt.y,
                        s.active.load(Ordering::SeqCst),
                        s.suspended.load(Ordering::SeqCst),
                        interact_key_held(s),
                        pass,
                        verdict
                    ));
                }
                if actionable {
                    let pt = Pt::new(sll.pt.x as f32, sll.pt.y as f32);
                    // A left-click inside the revealed toolbar is
                    // captured instead of passed to the OS: the
                    // hit-test for the layered panel cannot be trusted
                    // (an environmental topmost window can win it), so
                    // the main thread dispatches the click itself
                    // (`Toolbar::hit_screen`).
                    if msg == WM_LBUTTONDOWN {
                        if let Some(r) = s.toolbar_region() {
                            if r.contains_pt(&pt) {
                                s.set_toolbar_click(pt);
                                SWALLOWING.store(true, Ordering::SeqCst);
                                return LRESULT(1);
                            }
                        }
                    }
                    let pass = s.passthrough();
                    let in_passthrough = pass.iter().any(|r| r.contains_pt(&pt));
                    if !in_passthrough {
                        SWALLOWING.store(true, Ordering::SeqCst);
                        return LRESULT(1);
                    }
                }
                // A down we do not swallow (passthrough / interact /
                // inactive) resets the swallowing state: the matching up
                // of a real press must pass through.
                SWALLOWING.store(false, Ordering::SeqCst);
            } else if is_up {
                if SWALLOWING.load(Ordering::SeqCst) {
                    SWALLOWING.store(false, Ordering::SeqCst);
                    // A swallowed down releases with a swallowed up, even
                    // when state changed mid-press (e.g. the cursor moved
                    // into the taskbar).
                    if s.active.load(Ordering::SeqCst)
                        && !s.suspended.load(Ordering::SeqCst)
                    {
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// `WH_KEYBOARD_LL` callback (runs on the hook thread; O(1)).
///
/// Swallows `VK_ESCAPE` key-down while the pointer is active, not
/// suspended, and no menu is open system-wide, posting
/// [`WM_APP_ESC_EXIT`] to the main window.
unsafe extern "system" fn keyboard_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_KEYDOWN {
        if let Some(s) = SHARED.get() {
            let kbd = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            if kbd.vkCode == VK_ESCAPE.0 as u32
                && s.active.load(Ordering::SeqCst)
                && !s.suspended.load(Ordering::SeqCst)
                && !menu_open_system_wide()
            {
                let hwnd = HWND(s.main_hwnd.load(Ordering::SeqCst)
                    as *mut std::ffi::c_void);
                if !hwnd.is_invalid() {
                    let _ =
                        PostMessageW(Some(hwnd), WM_APP_ESC_EXIT, WPARAM(0), LPARAM(0));
                }
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Spawn the hook thread and install both hooks. `shared.main_hwnd` must
/// already be set. The thread runs its own message loop (the LL hook
/// callbacks are delivered on the installing thread).
///
/// Contract (implemented per module docs):
/// - mouse hook: default mode swallows L/R/X down+up only when
///   `active && !suspended && !interact_held && !in_passthrough(position)`;
///   `interact_taps` mode inverts it (bare click passes, interact-held
///   click swallows) and additionally always swallows a draw-key-held
///   press (v0.9.3, so a draw-key drag creates ink).
///   `interact_taps_passthrough` does not change the hook — it only
///   affects the app's tick (tap + sound for passthrough clicks).
///   Return 1 to swallow, else `CallNextHookEx`.
/// - keyboard hook: swallow `VK_ESCAPE` key-down only when
///   `active && !suspended && !menu_open_system_wide()`; post
///   `WM_APP_ESC_EXIT` to `main_hwnd`.
/// - set `INSTALLED` true after both `SetWindowsHookExW` calls succeed.
pub fn install(shared: Arc<HookShared>) -> std::io::Result<()> {
    SHARED
        .set(shared)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "input hooks already installed",
            )
        })?;
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("TinyHandsWin hooks".to_string())
        .spawn(move || hook_thread(tx))
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("hook thread: {e}"))
        })?;
    // Wait until the thread reports the install result (LL hooks are
    // installed synchronously; this blocks only for a few milliseconds).
    match rx.recv() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::Other,
            "hook thread exited before reporting",
        )),
    }
}

/// Runs on the hook thread: install both hooks, report to [`install`],
/// then pump messages until the process exits (LL hook callbacks are
/// delivered to this thread's queue; the hooks are intentionally never
/// unhooked on the normal path — the process ends with them).
fn hook_thread(tx: mpsc::Sender<io::Result<()>>) {
    let installed = unsafe {
        match (
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0),
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0),
        ) {
            (Ok(_), Ok(_)) => {
                INSTALLED.store(true, Ordering::SeqCst);
                true
            }
            (Err(e), _) | (_, Err(e)) => {
                let _ = tx.send(Err(io::Error::new(
                    io::ErrorKind::Other,
                    format!("SetWindowsHookExW: {e:?}"),
                )));
                false
            }
        }
    };
    if !installed {
        return;
    }
    let _ = tx.send(Ok(()));
    // Message pump: GetMessageW blocks until the next message; the loop
    // runs until the process exits (we never post WM_QUIT).
    let mut msg = MSG::default();
    while unsafe { GetMessageW(std::ptr::addr_of_mut!(msg), None, 0, 0) }.into()
    {
        unsafe {
            let _ = TranslateMessage(std::ptr::addr_of!(msg));
            let _ = DispatchMessageW(std::ptr::addr_of!(msg));
        }
    }
}

static INSTALLED: AtomicBool = AtomicBool::new(false);
