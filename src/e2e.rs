//! `--e2e-test` — the end-to-end harness, the Windows counterpart of
//! the reference `E2ETest.swift`.
//!
//! Runs the real app in `AppMode::Test` (no tray, no settings window,
//! no first-run hint, no hotkeys) on the main thread with a manual
//! message pump (reference `pump(seconds)`), while input is
//! synthesized with `SendInput`:
//!
//! 1. **Tap install** — `activate()` installs the hooks; expected
//!    installed = true.
//! 2. **Press** — mouse move to the start point (screen centre − 150
//!    px), left button down → `held = true`.
//! 3. **Drag** — the draw key held (v0.3: ink requires the configured
//!    draw-key modifier), 40 synthetic `leftMouseDragged` equivalents
//!    along a sine path (`x += 6k`, `y += 30·sin(k/6)`), each followed
//!    by a short pump → after release: `drawing = true` before
//!    release, `strokes = 1` after (one ink stroke for the whole
//!    drag). With the draw key set to "none" (drawing disabled) the
//!    same drag is expected to produce 0 strokes.
//! 4. **Release** — left button up at start + 240 px.
//! 5. **No draw without the key** (v0.3) — down + drag WITHOUT the
//!    draw key held → no NEW stroke (the count may only drop: the
//!    pre-existing stroke's fade can complete inside this step when
//!    host tick latency stretches it past the fade delay; plain
//!    clicks are default behaviour anyway: tiny tap / passthrough,
//!    never ink).
//! 6. **Scroll passthrough** — 5 synthetic wheel ticks; the catcher
//!    window (borderless 520×360, centred, counting `WM_MOUSEWHEEL`)
//!    must receive **5** (scroll always reaches the app, like the
//!    reference).
//! 7. **Plain click** — down+up without movement; the catcher must
//!    count **0** new button-downs (the hook swallows clicks) and the
//!    stroke count must not increase (the 4 pt drag threshold must
//!    not create a stroke; a pre-existing stroke may fade out during
//!    the step, as documented for [5]).
//! 8. **Background keeps rendering under the overlay** — the
//!    background window (topmost, created BEFORE `activate()`, so the
//!    overlay stays above it; 400×300 in the screen's right half)
//!    flips red/green on a 500 ms `WM_TIMER` while the hand is shown:
//!    the tick counter must advance between two `BitBlt` screen
//!    captures (the real screen keeps actively rendering under the
//!    overlay), a majority of a hand-free band must show one of the
//!    window's two own colours through the transparent overlay
//!    (separate drawing layer composited over the windows), and the
//!    hand zone (where the hand at the bg centre overlaps the window)
//!    must contain hand pixels on top of the bg colour. The
//!    overlay-above-bg z-order is re-asserted right before the
//!    measurement (an environmental topmost window may have been
//!    raised above both in the meantime) and the capture retries
//!    (re-assert + forced render + re-capture, up to five times) when
//!    the environment has disturbed the layering again; the two-step
//!    z-order move itself can blank the overlay's layered surface, so
//!    a forced render repopulates it before each capture.
//! 9. **Click-through** — the same bg window counts the button-downs
//!    it actually receives: a plain click is swallowed by the hook
//!    (tiny tap, **0** new downs — the overlay never intercepts input
//!    itself) while an interact-key-modified click (the configured
//!    interact key held, synthesized via `SendInput`) must pass
//!    through the `WS_EX_TRANSPARENT` overlay down to the window
//!    below it (**exactly 1** new down).
//! 10. **Toolbar laser click** — click the toolbar's laser button
//!     centre (the revealed toolbar frame is a passthrough region):
//!     the style becomes `laser` and the catcher counts **0** leaked
//!     clicks.
//! 11. **Hotkey toggle** (v0.3) — Test mode registers no hotkeys; the
//!     harness registers the default pair on the app's main window
//!     itself (mirroring the Normal-mode `App::new` path) and
//!     synthesizes the Ctrl+Alt+H chord with `SendInput` → the
//!     pointer toggles OFF; a second chord toggles it back ON; the
//!     harness unregisters afterwards. (The keyboard hook only
//!     swallows Esc, so the chord reaches the system hotkey while
//!     the pointer is active.)
//! 12. **Cursor hide** — while the pointer is active, the standard
//!     Windows arrow renders no pixels, including over other apps.
//! 13. **Esc** — synthetic `VK_ESCAPE` down+up → `active = false` and
//!     the standard Windows arrow renders pixels again.
//! 14. **Interact taps mode (v0.9) + v0.9.3 refinements** — the pointer
//!     is re-activated and `interact_taps` is turned on: the
//!     click-through contract of step 9 is inverted — a plain click must
//!     now pass through the overlay (**exactly 1** new down on the bg
//!     window) while an interact-key-modified click is swallowed for the
//!     hand tap (**0** new downs). v0.9.3 additions: (14b) a
//!     draw-key-only drag must stay swallowed (**0** new downs) and
//!     create exactly one ink stroke (the Issue-1 regression: in taps
//!     mode the tick used to treat a draw-key press as a real click);
//!     (14c) with `interact_taps_passthrough` on, the plain click still
//!     reaches the bg window (**exactly 1** new down) while the hand
//!     still taps (`is_held()` during the press). Both flags are reset
//!     afterwards.
//! 15. **Getting-started wizard (v0.9.1)** — a standalone wizard
//!     instance (Test mode creates no app wizard) is opened on the
//!     virtual screen. Regression for the v0.9.0 layout defect (bottom
//!     chrome below the visible client area, buttons unreachable): the
//!     Back/Next/Done + counter rects must sit inside the window's
//!     client rect in screen coordinates, and physical clicks at the
//!     button centres must walk the pages (Next → 2, Next → 3, Back →
//!     2) with Next hidden / Done visible on the last page; Done closes
//!     the wizard (closed flag + window hidden). The app is deactivated
//!     first, so the hooks do not swallow the clicks.
//! 16. **Toolbar enable/disable (v0.9.3)** — `toolbar_enabled` (default
//!     on) is the master switch for the bottom toolbar: after
//!     re-activation the revealed panel must be visible; toggling it
//!     off drops the panel live (`toolbar_revealed()` false); toggling
//!     it back on recreates + reveals it again. The default (on) is
//!     restored.
//!
//! Every step prints a labelled assertion result (reference style);
//! the exit code is 0 when all expectations hold, 1 otherwise.
//! Cleanup: `deactivate()`, restore the previous style, destroy the
//! catcher and the background window, move the mouse back.

use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Once;

use windows::core::{BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, BI_RGB, BeginPaint, ClientToScreen, CreateCompatibleDC, CreateDIBSection,
    CreateSolidBrush, DeleteDC, DeleteObject, DIB_RGB_COLORS, EndPaint, FillRect,
    GetDC, HGDIOBJ, InvalidateRect, PAINTSTRUCT, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOUSE_EVENT_FLAGS, MOUSEINPUT, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, SendInput, VIRTUAL_KEY, VK_CONTROL,
    VK_ESCAPE, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumChildWindows,
    GET_WINDOW_CMD, GetClientRect, GetSystemMetrics, GetWindow, GetWindowRect,
    HWND_TOPMOST, IsWindowVisible, RegisterClassW, SendMessageW, SetTimer,
    SetWindowPos, ShowWindow,
    SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOACTIVATE, SW_SHOWNOACTIVATE, WNDCLASSW, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_PAINT, WM_TIMER, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::{App, AppMode};
use crate::hook;
use crate::hotkeys;
use crate::types::{Pt, Rect};
use crate::wizard::Wizard;

/// Catcher window class (registered once per process).
const CATCHER_CLASS: &str = "TinyHandsWinE2eCatcher";
const CATCHER_W: i32 = 520;
const CATCHER_H: i32 = 360;

static CATCHER_DOWN: AtomicI32 = AtomicI32::new(0);
static CATCHER_WHEEL: AtomicI32 = AtomicI32::new(0);
static CATCHER_CLASS_ONCE: Once = Once::new();

/// Total left-button-down events the catcher window has received.
pub fn catcher_downs() -> i32 {
    CATCHER_DOWN.load(Ordering::SeqCst)
}

/// Total mouse-wheel events the catcher window has received.
pub fn catcher_wheels() -> i32 {
    CATCHER_WHEEL.load(Ordering::SeqCst)
}

/// Catcher window procedure: counts button-downs and wheel ticks.
unsafe extern "system" fn catcher_wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            CATCHER_DOWN.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            CATCHER_WHEEL.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        // A plain counting window: no background erase, no painting.
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Module handle of the current process (window creation).
fn module_instance() -> Result<HINSTANCE, String> {
    let handle =
        unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
            .map_err(|e| format!("GetModuleHandleW: {e:?}"))?;
    Ok(HINSTANCE(handle.0))
}

/// Create + show the borderless catcher at origin (x, y): topmost tool
/// window that never steals focus (the overlay above it is click-through,
/// so it is the real input target at the screen centre).
fn catcher_create(x: i32, y: i32) -> Result<HWND, String> {
    // Register the window class once per process (static guard).
    CATCHER_CLASS_ONCE.call_once(|| unsafe {
        let class = HSTRING::from(CATCHER_CLASS);
        let instance = module_instance().unwrap_or_default();
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(catcher_wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let _ = RegisterClassW(std::ptr::addr_of!(wc));
    });
    let instance = module_instance()?;
    let class = HSTRING::from(CATCHER_CLASS);
    let name = HSTRING::from("TinyHandsWin (e2e catcher)");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            PCWSTR(class.as_ptr()),
            PCWSTR(name.as_ptr()),
            WS_POPUP,
            x,
            y,
            CATCHER_W,
            CATCHER_H,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .map_err(|e| format!("catcher CreateWindowExW: {e:?}"))?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(hwnd)
}

/// Background "actual screen" window class (registered once per
/// process).  The e2e counterpart of a live desktop app: a topmost
/// window created BEFORE `activate()` — so it sits in the topmost
/// band below the overlay (created later) — that keeps flipping
/// red/green on a `WM_TIMER`, counts the left-button-down events it
/// actually receives (click-through evidence) and publishes its tick
/// counter (still rendering under the overlay evidence).
const BG_CLASS: &str = "TinyHandsWinE2eBg";
/// Background window width — `pub` for the capture-test positioning.
pub const BG_W: i32 = 400;
/// Background window height — `pub` for the capture-test positioning.
pub const BG_H: i32 = 300;
/// Distance of the background window from the right screen edge.
pub const BG_RIGHT_MARGIN: i32 = 120;
const BG_FLIP_MS: u32 = 500;

/// BGR colour pairs of the background window's two states.
pub const BG_RED: (u8, u8, u8) = (0, 0, 255);
pub const BG_GREEN: (u8, u8, u8) = (0, 200, 0);

static BG_TICKS: AtomicI32 = AtomicI32::new(0);
static BG_DOWN: AtomicI32 = AtomicI32::new(0);
static BG_COLOR_STATE: AtomicI32 = AtomicI32::new(0);
static BG_CLASS_ONCE: Once = Once::new();

/// Total background-window timer ticks so far (active rendering).
pub fn bg_ticks() -> i32 {
    BG_TICKS.load(Ordering::SeqCst)
}

/// Total left-button-down events the background window received.
pub fn bg_downs() -> i32 {
    BG_DOWN.load(Ordering::SeqCst)
}

/// Background window procedure: timer flip + repaint, click counting.
unsafe extern "system" fn bg_wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            BG_TICKS.fetch_add(1, Ordering::SeqCst);
            BG_COLOR_STATE.fetch_add(1, Ordering::SeqCst);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            BG_DOWN.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_PAINT => {
            // Win32 COLORREF is 0x00BBGGRR: red = 0x000000FF,
            // green (0,200,0) = 0x00C80000.
            let color = if BG_COLOR_STATE.load(Ordering::SeqCst) % 2 == 0 {
                COLORREF(0x0000_00FF)
            } else {
                COLORREF(0x00C8_0000)
            };
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, std::ptr::addr_of_mut!(ps));
            let brush = CreateSolidBrush(color);
            let rect = RECT {
                left: 0,
                top: 0,
                right: BG_W,
                bottom: BG_H,
            };
            let _ = FillRect(hdc, std::ptr::addr_of!(rect), brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let _ = EndPaint(hwnd, std::ptr::addr_of!(ps));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Create + show the background window at (x, y): a topmost tool
/// window that never steals focus.  Created before `activate()` so
/// the overlay (created later, also topmost) stays above it — the
/// window then models live desktop content under the overlay.
pub fn bg_create(x: i32, y: i32) -> Result<HWND, String> {
    BG_CLASS_ONCE.call_once(|| unsafe {
        let class = HSTRING::from(BG_CLASS);
        let instance = module_instance().unwrap_or_default();
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(bg_wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let _ = RegisterClassW(std::ptr::addr_of!(wc));
    });
    let instance = module_instance()?;
    let class = HSTRING::from(BG_CLASS);
    let name = HSTRING::from("TinyHandsWin (e2e background)");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            PCWSTR(class.as_ptr()),
            PCWSTR(name.as_ptr()),
            WS_POPUP,
            x,
            y,
            BG_W,
            BG_H,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .map_err(|e| format!("bg CreateWindowExW: {e:?}"))?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetTimer(Some(hwnd), 1, BG_FLIP_MS, None);
    }
    Ok(hwnd)
}

/// Capture the primary screen into a top-down 32bpp BGRx buffer
/// (`(width, height, pixels)`), the e2e counterpart of the probe's
/// `--capture` mode without the BMP wrapper.
pub fn capture_screen() -> Option<(i32, i32, Vec<u8>)> {
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let scr = GetDC(None);
        let mem = CreateCompatibleDC(Some(scr));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize =
            std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = sw;
        bmi.bmiHeader.biHeight = -sh; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let hbm = match CreateDIBSection(
            Some(scr),
            ptr::addr_of!(bmi),
            DIB_RGB_COLORS,
            ptr::addr_of_mut!(bits),
            None,
            0,
        ) {
            Ok(h) => h,
            Err(_) => return None,
        };
        let _ = SelectObject(mem, HGDIOBJ(hbm.0));
        let ok = BitBlt(mem, 0, 0, sw, sh, Some(scr), 0, 0, SRCCOPY).is_ok();
        let len = (sw * sh * 4) as usize;
        let mut data = vec![0u8; len];
        if ok && !bits.is_null() {
            ptr::copy_nonoverlapping(bits as *const u8, data.as_mut_ptr(), len);
        }
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, scr);
        if !ok {
            return None;
        }
        Some((sw, sh, data))
    }
}

/// BGR sample at (x, y) in a top-down 32bpp buffer of width `w`.
pub fn sample_bgr(data: &[u8], w: i32, x: i32, y: i32) -> (u8, u8, u8) {
    let i = ((y * w + x) * 4) as usize;
    (data[i], data[i + 1], data[i + 2])
}

/// Re-assert the deterministic z-order for the overlay-architecture
/// steps: the overlay at the top of the topmost band, the bg window
/// directly below it.  The construction order (bg created before the
/// overlay) already puts the bg below the overlay, but an
/// environmental topmost window (tab previews, automation overlays)
/// may have been raised above both in the meantime; the two
/// SetWindowPos calls restore the exact layering the steps assert.
///
/// The overlay is raised FIRST and the bg sunk second (not the
/// reverse): in the capture-mode test session `SetWindowPos` on the
/// flip swap-chain window does not move it within the topmost band
/// (the capture test's Z-order probe showed the overlay pinned below
/// the bg no matter which insert-after value raised it), so raising
/// the bg first would leave it on top when the overlay's move is
/// ineffective.  Sinking the bg — a plain window that always moves —
/// directly below the overlay achieves the asserted layering in both
/// sessions.
pub fn reassert_bg_below_overlay(bg: HWND, overlay: Option<HWND>) {
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if let Some(ov) = overlay {
            let _ = SetWindowPos(ov, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(bg, Some(ov), 0, 0, 0, 0, flags);
        } else {
            let _ = SetWindowPos(bg, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
    }
}

/// True when the overlay sits directly above the bg window in the
/// Z order (the exact layering the architecture steps assert).  An
/// environmental topmost window that rose above both fails this —
/// in which case the re-assert + retry below restores the layering.
pub fn overlay_directly_above(bg: HWND, overlay: Option<HWND>) -> bool {
    match overlay {
        Some(ov) => {
            // GW_CWPREV = the window directly below the overlay.
            let below = unsafe { GetWindow(ov, GET_WINDOW_CMD(2)).ok() };
            below == Some(bg)
        }
        None => false,
    }
}

/// True when the BGR sample `c` is within `tol` of the target colour.
pub fn close_bgr(c: (u8, u8, u8), t: (u8, u8, u8), tol: i32) -> bool {
    (c.0 as i32 - t.0 as i32).abs() <= tol
        && (c.1 as i32 - t.1 as i32).abs() <= tol
        && (c.2 as i32 - t.2 as i32).abs() <= tol
}

/// Virtual screen rect as (x, y, w, h) in screen coordinates.
pub fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn send_input(input: INPUT) {
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn mouse_event_input(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Synthesize a mouse move to virtual-screen coordinates (x, y).
pub fn send_mouse_move(x: f32, y: f32) {
    let (vsx, vsy, vw, vh) = virtual_screen();
    // Absolute coordinates normalised to [0, 65535] relative to the
    // virtual-screen origin (matches the brief's x·65535/vw when the
    // origin is (0,0), and stays correct with monitors left of it).
    let dx = ((x as f64 - vsx as f64) * 65535.0 / vw as f64).round() as i32;
    let dy = ((y as f64 - vsy as f64) * 65535.0 / vh as f64).round() as i32;
    send_input(mouse_event_input(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        dx,
        dy,
        0,
    ));
}

pub fn send_mouse_down() {
    send_input(mouse_event_input(MOUSEEVENTF_LEFTDOWN, 0, 0, 0));
}

pub fn send_mouse_up() {
    send_input(mouse_event_input(MOUSEEVENTF_LEFTUP, 0, 0, 0));
}

/// Synthesize one wheel tick (positive delta = scroll up).
fn send_wheel(delta: i32) {
    send_input(mouse_event_input(MOUSEEVENTF_WHEEL, 0, 0, delta as u32));
}

/// Synthesize a key press / release by virtual key code.
pub fn send_key(vk: VIRTUAL_KEY, down: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_input(input);
}

/// "OK" / "FAIL" suffix for a step line.
pub fn ok_label(ok: bool) -> &'static str {
    if ok { "OK" } else { "FAIL" }
}

// `WM_GETTEXT` / `WM_GETTEXTLENGTH` are not bound in this crate version
// (documented winuser.h values, same pattern as settingsverify.rs).
const WM_GETTEXT_MSG: u32 = 13;
const WM_GETTEXTLEN_MSG: u32 = 14;

/// All child controls of `hwnd` as (text, screen rect, visible) —
/// for the wizard layout/click-path verification (step 15).
fn wizard_child_rows(hwnd: HWND) -> Vec<(String, RECT, bool)> {
    let rows: std::sync::Mutex<Vec<(String, RECT, bool)>> = std::sync::Mutex::new(Vec::new());
    // SAFETY: callback only stores into the mutex Vec (no re-lock inside).
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let out = l.0 as *const std::sync::Mutex<Vec<(String, RECT, bool)>>;
        let len = unsafe { SendMessageW(h, WM_GETTEXTLEN_MSG, None, None) }.0 as i32;
        let mut text = String::new();
        if len > 0 {
            let mut tb = vec![0u16; len as usize + 1];
            unsafe {
                let _ = SendMessageW(
                    h,
                    WM_GETTEXT_MSG,
                    Some(WPARAM(tb.len())),
                    Some(LPARAM(tb.as_mut_ptr() as isize)),
                );
            }
            text = String::from_utf16_lossy(&tb[..(len as usize).min(tb.len())]);
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, std::ptr::addr_of_mut!(r)) };
        let vis = unsafe { IsWindowVisible(h) } == BOOL(1);
        if let Ok(mut v) = unsafe { &*out }.lock() {
            v.push((text, r, vis));
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(cb), LPARAM(&rows as *const _ as isize));
    }
    rows.into_inner().expect("poisoned")
}

/// The client rect of `hwnd` in screen coordinates (None on failure).
fn client_rect_in_screen(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT::default();
    if unsafe { GetClientRect(hwnd, std::ptr::addr_of_mut!(r)) }.is_err() {
        return None;
    }
    let mut p = POINT::default();
    if unsafe { ClientToScreen(hwnd, std::ptr::addr_of_mut!(p)) } != BOOL(1) {
        return None;
    }
    Some((p.x, p.y, p.x + r.right - r.left, p.y + r.bottom - r.top))
}

/// Centre-click a screen-coordinate rect with synthesized input
/// (wizard buttons, step 15).
fn click_center(r: RECT) {
    send_mouse_move(((r.left + r.right) / 2) as f32, ((r.top + r.bottom) / 2) as f32);
    send_mouse_down();
    send_mouse_up();
}

/// The wizard's "Page N of M" counter text from a child-rows snapshot.
fn counter_text(rows: &[(String, RECT, bool)]) -> String {
    rows.iter()
        .find(|(t, _, _)| t.starts_with("Page "))
        .map(|(t, _, _)| t.clone())
        .unwrap_or_default()
}

/// Run the E2E harness; returns the process exit code (0 = pass).
pub fn run() -> i32 {
    let mut app = match App::new(AppMode::Test) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("e2e: App::new(Test) failed: {e}");
            return 1;
        }
    };

    let prev_style = app.current_style().to_string();
    let (vsx, vsy, vw, vh) = virtual_screen();
    if vw <= 0 || vh <= 0 {
        eprintln!("e2e: virtual screen metrics unavailable");
        return 1;
    }
    let center = Pt::new(vsx as f32 + vw as f32 / 2.0, vsy as f32 + vh as f32 / 2.0);
    let start = Pt::new(center.x - 150.0, center.y - 150.0);

    let mut passed = 0;
    let mut catcher_hwnd = Option::<HWND>::None;
    let mut bg_hwnd = Option::<HWND>::None;

    // Background "actual screen" window: created BEFORE activate() so
    // it stays in the topmost band below the overlay (the overlay is
    // created later and is also topmost — the later topmost window
    // ends up above). It keeps flipping red/green on a 500 ms timer
    // and counts the left-clicks that actually reach it, proving that
    // the real screen renders under the overlay and that clicks pass
    // through it.
    let bg_x = vsx + vw - BG_W - BG_RIGHT_MARGIN;
    let bg_y = vsy + (vh - BG_H) / 2;
    let bg_center = Pt::new(
        bg_x as f32 + BG_W as f32 / 2.0,
        bg_y as f32 + BG_H as f32 / 2.0,
    );
    match bg_create(bg_x, bg_y) {
        Ok(hwnd) => bg_hwnd = Some(hwnd),
        Err(e) => println!("[setup bg] {e}"),
    }

    // The step bodies are wrapped so a panic anywhere still lets the
    // cleanup below run (simple flags + sequential code, no early
    // returns; the harness prints what it prints).
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // ---- [1 tap install] ------------------------------------------
        let mut ok1 = false;
        match app.activate() {
            Ok(()) => {
                // activate() spawns the hook thread and returns; give it
                // a beat to finish installing both hooks.
                let mut installed = hook::is_installed();
                let mut waited = 0.0f64;
                while !installed && waited < 2.0 {
                    app.pump(0.1);
                    waited += 0.1;
                    installed = hook::is_installed();
                }
                ok1 = installed && app.is_active();
                println!(
                    "[1 tap install] installed={} active={} {}",
                    installed,
                    app.is_active(),
                    ok_label(ok1)
                );
                // Catcher: centred on the virtual screen, created AFTER
                // activate() so it sits above the overlay in Z-order.
                if catcher_hwnd.is_none() {
                    let cx = vsx + (vw - CATCHER_W) / 2;
                    let cy = vsy + (vh - CATCHER_H) / 2;
                    match catcher_create(cx, cy) {
                        Ok(hwnd) => catcher_hwnd = Some(hwnd),
                        Err(e) => println!("[setup catcher] {e}"),
                    }
                }
            }
            Err(e) => {
                println!("[1 tap install] activate error: {e} FAIL");
            }
        }
        passed += ok1 as i32;

        // ---- [2 press] --------------------------------------------------
        send_mouse_move(start.x, start.y);
        app.pump(0.15);
        send_mouse_down();
        app.pump(0.2);
        let held2 = app.is_held();
        println!("[2 press] held={} {}", held2, ok_label(held2));
        passed += held2 as i32;

        // ---- [3 drag] ----------------------------------------------------
        // v0.3: ink requires the configured draw-key modifier (default
        // Shift) held; `SendInput` updates `GetAsyncKeyState`, which
        // `draw_key_down()` reads on each tick. "none" disables
        // drawing entirely (the same drag must then yield 0 strokes).
        let dvk = app.draw_vk();
        if dvk != 0 {
            send_key(VIRTUAL_KEY(dvk as u16), true);
            app.pump(0.15);
        }
        for k in 1..=40 {
            let t = Pt::new(
                start.x + 6.0 * k as f32,
                start.y + 30.0 * (k as f64 / 6.0).sin() as f32,
            );
            send_mouse_move(t.x, t.y);
            app.pump(0.05);
        }
        app.pump(0.1);
        let held3 = app.is_held();
        let strokes3 = app.stroke_count();
        let ok3 = held3 && strokes3 == if dvk != 0 { 1 } else { 0 };
        println!(
            "[3 drag] draw_vk={dvk:#04x} held={} strokes={} {}",
            held3,
            strokes3,
            ok_label(ok3)
        );
        passed += ok3 as i32;

        // ---- [4 release] ---------------------------------------------------
        send_mouse_move(start.x + 240.0, start.y);
        app.pump(0.1);
        if dvk != 0 {
            send_key(VIRTUAL_KEY(dvk as u16), false);
        }
        send_mouse_up();
        app.pump(0.2);
        let held4 = app.is_held();
        let strokes4 = app.stroke_count();
        let ok4 = !held4 && strokes4 == strokes3;
        println!(
            "[4 release] held={} strokes={} {}",
            held4,
            strokes4,
            ok_label(ok4)
        );
        passed += ok4 as i32;

        // ---- [5 no draw without the key] ------------------------------------
        // v0.3: without the draw key held the press is default behaviour
        // (swallowed tiny tap / passthrough) — no new ink, even while
        // dragging far past the 4 pt threshold.
        if dvk != 0 {
            send_mouse_move(start.x, start.y);
            app.pump(0.1);
            let strokes5a = app.stroke_count();
            send_mouse_down();
            app.pump(0.15);
            for k in 1..=20 {
                let t = Pt::new(
                    start.x + 6.0 * k as f32,
                    start.y + 20.0 * (k as f64 / 5.0).sin() as f32,
                );
                send_mouse_move(t.x, t.y);
                app.pump(0.05);
            }
            send_mouse_up();
            app.pump(0.2);
            let strokes5 = app.stroke_count();
            // Contract: no NEW ink without the draw key. The count may
            // drop: a pre-existing stroke's fade (delay + 0.6 s) can
            // complete inside this step when the host's tick latency
            // stretches it past the fade delay (display-session
            // condition — each pump tick can take well over its nominal
            // 50 ms, so this drag's real-time span exceeds 3.6 s). A
            // created stroke would raise the count above the pre-drag
            // value and is caught by `<=`.
            let ok5 = strokes5 <= strokes5a;
            println!(
                "[5 no draw w/o key] strokes before={} after={} {}",
                strokes5a,
                strokes5,
                ok_label(ok5)
            );
            passed += ok5 as i32;
        } else {
            // Draw key "none" (drawing disabled): the no-key drag above
            // already proved it — the step is satisfied by step 3's
            // 0-stroke result, which ok3 asserted.
            println!("[5 no draw w/o key] draw key is none; covered by [3] OK");
            passed += 1;
        }

        // ---- [6 scroll passthrough] ---------------------------------------
        send_mouse_move(center.x, center.y);
        app.pump(0.15);
        let wheels0 = catcher_wheels();
        for _ in 0..5 {
            send_wheel(120);
            app.pump(0.1);
        }
        app.pump(0.1);
        let got6 = catcher_wheels() - wheels0;
        let ok6 = got6 == 5;
        println!("[6 scroll] wheel ticks to catcher: {got6}/5 {}", ok_label(ok6));
        passed += ok6 as i32;

        // ---- [7 plain click] ------------------------------------------------
        let downs0 = catcher_downs();
        let strokes7a = app.stroke_count();
        send_mouse_down();
        app.pump(0.1);
        send_mouse_up();
        app.pump(0.1);
        let down_leak7 = catcher_downs() - downs0;
        let strokes7 = app.stroke_count();
        // The count may only DROP: the pre-existing stroke's fade
        // (delay + 0.6 s) can complete inside this step when the host's
        // tick latency stretches it past the fade delay (same
        // condition as [5]). The 4 pt drag threshold must not create a
        // stroke — a created one would raise the count.
        let ok7 = down_leak7 == 0 && strokes7 <= strokes7a;
        println!(
            "[7 plain click] leaked down events: {down_leak7}, strokes: {strokes7} {}",
            ok_label(ok7)
        );
        passed += ok7 as i32;

        // ---- [8 background keeps rendering under the overlay] ---------------
        // The bg window sits in the topmost band BELOW the overlay. While
        // the hand is shown over it: its tick counter must advance between
        // two screen captures (the real screen keeps rendering), a
        // majority of a hand-free band must show the window's own colour
        // through the transparent overlay (drawing happens in the
        // overlay's separate space, composited over the windows), and the
        // hand zone must contain hand pixels on top of the bg colour.
        // The z-order is re-asserted first, because an environmental
        // topmost window (tab previews, automation overlays) may have
        // been raised above both windows in the meantime.  The
        // two-step z-order move can blank the overlay's layered
        // surface, so the hand move (new pose → render) plus the
        // forced render repopulate it with a fresh present before
        // the capture; the capture itself retries (re-assert +
        // force-render + re-capture) when the environment has
        // disturbed the layering again.
        if let Some(bg) = bg_hwnd {
            reassert_bg_below_overlay(bg, app.overlay_hwnd());
            app.force_render();
        }
        send_mouse_move(bg_center.x, bg_center.y);
        app.pump(0.4);
        // An environmental topmost window may still cover the band
        // right after the re-assert (it can rise above both windows
        // again within the same second): restore the layering, add a
        // fresh present and re-capture until the expected architecture
        // is visible — up to five attempts.
        let t8 = bg_ticks();
        let mut ok8 = false;
        let mut corner8 = String::from("n/a");
        let mut hand_px: i32 = 0;
        for _attempt in 0..5 {
            // One of the window's two own colours (the solid-fill
            // repaint; the overlay composes it unaltered where it is
            // fully transparent).
            let is_bg = |c: (u8, u8, u8)| {
                close_bgr(c, BG_RED, 60) || close_bgr(c, BG_GREEN, 60)
            };
            if let Some((sw, sh, cap)) = capture_screen() {
                // Hand-free band in the top-left of the bg window
                // (away from the cursor at bg_center): a majority of
                // the sampled pixels must show the window's own colour
                // through the transparent overlay (separate drawing
                // layer composited over the windows).
                let bx0 = (bg_x + 20).max(0);
                let bx1 = (bg_x + 200).min(sw);
                let by0 = (bg_y + 20).max(0);
                let by1 = (bg_y + 120).min(sh);
                let mut bg_like = 0;
                let mut band = 0;
                for y in by0..by1 {
                    for x in bx0..bx1 {
                        band += 1;
                        if is_bg(sample_bgr(&cap, sw, x, y)) {
                            bg_like += 1;
                        }
                    }
                }
                let band_pct = if band > 0 { bg_like * 100 / band } else { 0 };
                let corner = sample_bgr(&cap, sw, bg_x + 50, bg_y + 60);
                corner8 = format!(
                    "band_bg_pct={} corner=BGR({},{},{})",
                    band_pct, corner.0, corner.1, corner.2
                );
                if band_pct >= 50 {
                    // The hand at bg_center extends to the right and
                    // below the cursor; count non-bg pixels where hand
                    // and window overlap.
                    let x0 = bg_center.x as i32;
                    let x1 = (bg_x + BG_W).min(sw);
                    let y0 = (bg_center.y as i32 - 10).max(0);
                    let y1 = (bg_y + BG_H).min(sh);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            if !is_bg(sample_bgr(&cap, sw, x, y)) {
                                hand_px += 1;
                            }
                        }
                    }
                    if hand_px > 500 {
                        ok8 = true;
                        break;
                    }
                }
            }
            // The expected layering was not visible: restore it,
            // repopulate the overlay surface, and wait a beat for the
            // environmental window to drop away before re-capturing.
            if let Some(bg) = bg_hwnd {
                reassert_bg_below_overlay(bg, app.overlay_hwnd());
                app.force_render();
            }
            app.pump(0.3);
        }
        // Let the bg window repaint at least once (500 ms period).
        app.pump(0.7);
        let ticks_delta = bg_ticks() - t8;
        let z_ok8 = match bg_hwnd {
            Some(bg) => overlay_directly_above(bg, app.overlay_hwnd()),
            None => false,
        };
        ok8 = ok8 && ticks_delta > 0;
        println!(
            "[8 bg rendering] ticks_delta={ticks_delta} {corner8} hand_px={hand_px} z_ok={z_ok8} {}",
            ok_label(ok8)
        );
        passed += ok8 as i32;

        // ---- [9 click-through] ------------------------------------------------
        // Same bg window counts the button-downs that actually reach it.
        // Plain click: swallowed by the hook as a tiny tap → 0 new downs
        // (the overlay never intercepts input itself). Interact-key click
        // (the configured interact key held, synthesized with SendInput,
        // which updates GetAsyncKeyState that the hook reads): passed
        // through the WS_EX_TRANSPARENT overlay to the window below →
        // exactly 1 new down.
        send_mouse_move(bg_center.x, bg_center.y);
        app.pump(0.1);
        // Keep the exact layering (bg just below the overlay) so the
        // interact click hit-tests to the bg window below the overlay.
        // The two-step z-order move can blank the overlay's layered
        // surface; the forced render repopulates it (no visual
        // expectation here — the clicks do the work).  Retry until the
        // verified layering holds (an environmental topmost window may
        // have risen above both again).
        if let Some(bg) = bg_hwnd {
            for _ in 0..3 {
                reassert_bg_below_overlay(bg, app.overlay_hwnd());
                app.force_render();
                if overlay_directly_above(bg, app.overlay_hwnd()) {
                    break;
                }
                app.pump(0.1);
            }
        }
        app.pump(0.1);
        let d0 = bg_downs();
        send_mouse_down();
        app.pump(0.1);
        send_mouse_up();
        app.pump(0.15);
        let plain_leak = bg_downs() - d0;
        let vk = app.interact_vk();
        let interact_pass = if vk != 0 {
            send_key(VIRTUAL_KEY(vk as u16), true);
            app.pump(0.15);
            let d1 = bg_downs();
            send_mouse_down();
            app.pump(0.1);
            send_mouse_up();
            app.pump(0.1);
            send_key(VIRTUAL_KEY(vk as u16), false);
            app.pump(0.15);
            bg_downs() - d1
        } else {
            // Interact key disabled in settings: only the swallow half
            // of the click-through contract is verifiable.
            0
        };
        let ok9 = plain_leak == 0 && (vk == 0 || interact_pass == 1);
        println!(
            "[9 click-through] plain leak={plain_leak}, interact pass={interact_pass} (vk={vk}) {}",
            ok_label(ok9)
        );
        passed += ok9 as i32;

        // ---- [10 toolbar laser click] ----------------------------------------
        let mut laser_pt = app.toolbar_laser_center();
        if laser_pt.is_none() {
            // The 3 s reveal window may already be ticking away.
            app.pump(0.2);
            laser_pt = app.toolbar_laser_center();
        }
        if laser_pt.is_none() {
            // The reveal window has expired: move near the toolbar
            // (screen bottom − ~40 px) so the auto-hide "near" rule
            // re-reveals it, then re-query.
            let near = Pt::new(center.x, vsy as f32 + vh as f32 - 40.0);
            send_mouse_move(near.x, near.y);
            app.pump(0.3);
            laser_pt = app.toolbar_laser_center();
        }
        match laser_pt {
            Some(p) => {
                let downs10a = catcher_downs();
                send_mouse_move(p.x, p.y);
                app.pump(0.15);
                send_mouse_down();
                app.pump(0.1);
                send_mouse_up();
                app.pump(0.15);
                let style10 = app.current_style().to_string();
                let down_leak10 = catcher_downs() - downs10a;
                let ok10 = style10 == "laser" && down_leak10 == 0;
                println!(
                    "[10 laser click] style={style10} leaked down events: {down_leak10} revealed={} {}",
                    app.toolbar_revealed(),
                    ok_label(ok10)
                );
                passed += ok10 as i32;
            }
            None => println!("[10 laser click] toolbar laser button not found FAIL"),
        }

        // ---- [11 hotkey toggle] -------------------------------------------------
        // v0.3: the hand is tied to the shortcuts as well. Test mode
        // registers no hotkeys (the harness drives everything), so
        // register the default pair on the app's main window itself —
        // mirroring the Normal-mode App::new path — then synthesize
        // the Ctrl+Alt+H chord: the pointer must toggle OFF (the
        // keyboard hook only swallows Esc, so the chord reaches the
        // system hotkey while the pointer is active), and a second
        // chord toggles it back ON. Unregister afterwards.
        let toggle = vec!["ctrl".to_string(), "alt".to_string(), "h".to_string()];
        let clear = vec!["ctrl".to_string(), "alt".to_string(), "x".to_string()];
        let (reg_t, _reg_c) = hotkeys::register(app.main_hwnd(), &toggle, &clear);
        let mut off11 = false;
        let mut on11 = false;
        if reg_t {
            let chord = |down: bool, app: &mut App| {
                send_key(VK_CONTROL, down);
                app.pump(0.05);
                send_key(VK_MENU, down);
                app.pump(0.05);
                send_key(VIRTUAL_KEY(0x48), down); // VK_H
                app.pump(0.2);
                send_key(VIRTUAL_KEY(0x48), !down);
                app.pump(0.05);
                send_key(VK_MENU, !down);
                app.pump(0.05);
                send_key(VK_CONTROL, !down);
                app.pump(0.2);
            };
            chord(true, &mut app);
            off11 = !app.is_active();
            if off11 {
                chord(true, &mut app);
                on11 = app.is_active();
            }
        }
        hotkeys::unregister(app.main_hwnd());
        let ok11 = reg_t && off11 && on11;
        println!(
            "[11 hotkey toggle] registered={} off={} on={} {}",
            reg_t, off11, on11, ok_label(ok11)
        );
        passed += ok11 as i32;

        // ---- [12 cursor hide] -------------------------------------------------
        // Verify the actual Windows arrow bitmap, not just app state.
        // The transparency must apply across other applications too.
        send_mouse_move(center.x, center.y);
        app.pump(0.5);
        let draws12 = crate::system_cursor::normal_cursor_draws_pixels();
        let hidden12 = app.cursor_hidden() && matches!(draws12, Ok(false));
        println!("[12 cursor hide] hidden={} arrow_draws={draws12:?} {}", app.cursor_hidden(), ok_label(hidden12));
        passed += hidden12 as i32;

        // ---- [13 esc] ---------------------------------------------------------
        send_key(VK_ESCAPE, true);
        app.pump(0.1);
        send_key(VK_ESCAPE, false);
        app.pump(0.3);
        let active13 = app.is_active();
        let cursor13 = app.cursor_hidden();
        let draws13 = crate::system_cursor::normal_cursor_draws_pixels();
        let ok13 = !active13 && !cursor13 && matches!(draws13, Ok(true));
        println!(
            "[13 esc] active={active13} cursor re-shown={} arrow_draws={draws13:?} {}",
            !cursor13,
            ok_label(ok13)
        );
        passed += ok13 as i32;

        // ---- [14 interact taps mode (v0.9) + v0.9.3 refinements] ------------
        // With `interact_taps` on the click-through contract of step 9 is
        // inverted: a plain click must pass through (1 new down) while an
        // interact-key-modified click is swallowed for the hand tap (0 new
        // downs). v0.9.3 additions: (14b) a draw-key-only drag must stay
        // swallowed (0 new downs) and create exactly one ink stroke (the
        // Issue-1 regression: the tick used to treat a draw-key press as a
        // real click in taps mode); (14c) with `interact_taps_passthrough`
        // on, the plain click still reaches the bg window (1 new down)
        // while the hand still taps. Step 13 turned the pointer off, so
        // re-activate first; the bg window from step 9 is still alive.
        app.activate().expect("re-activate for interact-taps step");
        app.set_interact_taps(true);
        app.pump(0.2);
        let vk = app.interact_vk();
        let dvk = app.draw_vk();
        let mut taps_plain = 0i32;
        let mut taps_key = 0i32;
        let mut taps_draw_leak = 0i32;
        let mut taps_draw_strokes = 0usize;
        let mut taps_pt_leak = 0i32;
        let mut taps_pt_held = false;
        if vk != 0 {
            send_mouse_move(bg_center.x, bg_center.y);
            if let Some(bg) = bg_hwnd {
                for _ in 0..3 {
                    reassert_bg_below_overlay(bg, app.overlay_hwnd());
                    app.force_render();
                    if overlay_directly_above(bg, app.overlay_hwnd()) {
                        break;
                    }
                    app.pump(0.1);
                }
            }
            app.pump(0.1);
            // Plain click: with taps mode on it passes through.
            let d0 = bg_downs();
            send_mouse_down();
            app.pump(0.1);
            send_mouse_up();
            app.pump(0.15);
            taps_plain = bg_downs() - d0;
            // Interact-key click: swallowed → hand tap, nothing below.
            send_key(VIRTUAL_KEY(vk as u16), true);
            app.pump(0.15);
            let d1 = bg_downs();
            send_mouse_down();
            app.pump(0.1);
            send_mouse_up();
            app.pump(0.1);
            send_key(VIRTUAL_KEY(vk as u16), false);
            app.pump(0.15);
            taps_key = bg_downs() - d1;
            // (14b) v0.9.3 / Issue 1 regression: draw key held (no
            // interact key) → the press is swallowed (0 leaks) and the
            // hand creates ink. `clear_ink()` first so the stroke count
            // is a clean 0→1.
            if dvk != 0 {
                app.clear_ink();
                app.pump(0.1);
                let d2 = bg_downs();
                send_key(VIRTUAL_KEY(dvk as u16), true);
                app.pump(0.15);
                send_mouse_down();
                app.pump(0.1);
                for k in 1..=20 {
                    let t = Pt::new(
                        bg_center.x + 6.0 * k as f32,
                        bg_center.y + 20.0 * (k as f64 / 5.0).sin() as f32,
                    );
                    send_mouse_move(t.x, t.y);
                    app.pump(0.05);
                }
                app.pump(0.1);
                taps_draw_strokes = app.stroke_count();
                send_mouse_up();
                app.pump(0.15);
                send_key(VIRTUAL_KEY(dvk as u16), false);
                app.pump(0.1);
                taps_draw_leak = bg_downs() - d2;
            }
            // (14c) v0.9.3 / Issue 5: "tap + passthrough" on → the plain
            // click reaches the OS (1 new down) and the hand still taps
            // (held during the press).
            app.set_interact_taps_passthrough(true);
            app.pump(0.15);
            let d3 = bg_downs();
            send_mouse_down();
            app.pump(0.15);
            taps_pt_held = app.is_held();
            send_mouse_up();
            app.pump(0.15);
            taps_pt_leak = bg_downs() - d3;
            // Restore the default (reference) behaviour.
            app.set_interact_taps_passthrough(false);
            app.set_interact_taps(false);
        }
        let ok14 = vk == 0
            || (taps_plain == 1
                && taps_key == 0
                && (dvk == 0 || (taps_draw_leak == 0 && taps_draw_strokes == 1))
                && taps_pt_leak == 1
                && taps_pt_held);
        println!(
            "[14 interact taps] plain leak={taps_plain}, key-held leak={taps_key}, draw leak={taps_draw_leak} strokes={taps_draw_strokes}, tap+passthrough leak={taps_pt_leak} held={taps_pt_held} (vk={vk}) {}",
            ok_label(ok14)
        );
        passed += ok14 as i32;

        // ---- [15 getting-started wizard (v0.9.1)] ---------------------------
        // v0.9.0 regression: the bottom chrome (counter + Back/Next/Done)
        // was positioned with absolute coordinates that sat below the
        // visible client area — the buttons were invisible and unclickable.
        // Proven here: (a) the Back/Next/Done + counter rects sit inside
        // the wizard's client rect (screen coords), (b) physical clicks
        // at the button centres walk the pages (Next → 2, Next → 3,
        // Back → 2), (c) Next is hidden and Done visible on the last page,
        // and Done closes the wizard. The app is deactivated first, so
        // the hook does not swallow the clicks (the overlay is destroyed
        // on deactivation; it was fully click-through anyway).
        app.deactivate();
        app.pump(0.2);
        let mut wizard_ok: Option<bool> = None;
        let wiz_labels = crate::wizard::WizardLabels {
            toggle: "Ctrl+Alt+H".into(),
            clear: "Ctrl+Alt+X".into(),
            interact: "Ctrl".into(),
            draw: "Shift".into(),
            interact_on: true,
            draw_on: true,
        };
        match Wizard::create(Rect::new(vsx, vsy, vw, vh), &wiz_labels) {
            Ok(mut wiz) => {
                wiz.open();
                app.pump(0.3);
                let wh = wiz.hwnd();
                let rows = wizard_child_rows(wh);
                let client = client_rect_in_screen(wh);
                // (a) Geometry: every visible chrome control's rect is
                // fully inside the client rect.
                let mut geo = client.is_some();
                if let Some((cx, cy, cx2, cy2)) = client {
                    for (text, r, vis) in &rows {
                        let chrome = *vis
                            && (text == "Back"
                                || text == "Next"
                                || text == "Done"
                                || text.starts_with("Page "));
                        if chrome
                            && !(r.left >= cx
                                && r.top >= cy
                                && r.right <= cx2
                                && r.bottom <= cy2)
                        {
                            geo = false;
                        }
                    }
                }
                let rect_of = |rows: &[(String, RECT, bool)], t: &str| -> Option<RECT> {
                    rows.iter().find(|(tx, _, _)| tx == t).map(|(_, r, _)| *r)
                };
                // Page 1: counter reads "Page 1 of 3", Next visible,
                // Done hidden.
                let p1 = counter_text(&rows) == "Page 1 of 3";
                let next_vis1 = rows.iter().any(|(t, _, v)| t == "Next" && *v);
                let done_vis1 = rows.iter().any(|(t, _, v)| t == "Done" && *v);
                // (b) Click path: Next → page 2.
                if let Some(r) = rect_of(&rows, "Next") {
                    click_center(r);
                }
                app.pump(0.3);
                let rows2 = wizard_child_rows(wh);
                let p2 = counter_text(&rows2) == "Page 2 of 3";
                // Next → page 3.
                if let Some(r) = rect_of(&rows2, "Next") {
                    click_center(r);
                }
                app.pump(0.3);
                let rows3 = wizard_child_rows(wh);
                let p3 = counter_text(&rows3) == "Page 3 of 3";
                let next_vis3 = rows3.iter().any(|(t, _, v)| t == "Next" && *v);
                let done_vis3 = rows3.iter().any(|(t, _, v)| t == "Done" && *v);
                // Back → page 2 (Back's click path).
                if let Some(r) = rect_of(&rows3, "Back") {
                    click_center(r);
                }
                app.pump(0.3);
                let rows4 = wizard_child_rows(wh);
                let p2_back = counter_text(&rows4) == "Page 2 of 3";
                // Next → page 3, then Done → wizard closes.
                if let Some(r) = rect_of(&rows4, "Next") {
                    click_center(r);
                }
                app.pump(0.3);
                let rows5 = wizard_child_rows(wh);
                if let Some(r) = rect_of(&rows5, "Done") {
                    click_center(r);
                }
                app.pump(0.5);
                // (c) Closed flag drained and the window is hidden.
                let closed = wiz.poll_closed();
                let hidden = unsafe { IsWindowVisible(wh) } == BOOL(0);
                let ok15 = geo && p1 && next_vis1 && !done_vis1
                    && p2 && p3 && !next_vis3 && done_vis3
                    && p2_back && closed && hidden;
                wizard_ok = Some(ok15);
                println!(
                    "[15 wizard] geo={} p1={} next1={} done1_absent={} p2={} p3={} next3_absent={} done3={} back2={} done_closed={} hidden={} {}",
                    geo,
                    p1,
                    next_vis1,
                    !done_vis1,
                    p2,
                    p3,
                    !next_vis3,
                    done_vis3,
                    p2_back,
                    closed,
                    hidden,
                    ok_label(ok15)
                );
                // wiz drops here: DestroyWindow + static registry cleared.
            }
            Err(e) => {
                println!("[15 wizard] create failed: {e} {}", ok_label(false));
            }
        }
        passed += wizard_ok.unwrap_or(false) as i32;

        // ---- [16 toolbar enable/disable (v0.9.3)] --------------------------
        // `toolbar_enabled` (default on) is the master switch for the
        // bottom toolbar: with it on, activation creates + reveals the
        // panel; toggling it off while active drops the panel live;
        // toggling it back on recreates + reveals it. Step 15 left the
        // pointer deactivated, so re-activate first (default pref on →
        // activate() creates the toolbar).
        app.activate().expect("re-activate for toolbar-toggle step");
        app.pump(0.3);
        let tb_on1 = app.toolbar_revealed();
        app.set_toolbar_enabled(false);
        app.pump(0.1);
        let tb_off = app.toolbar_revealed();
        app.set_toolbar_enabled(true);
        app.pump(0.3);
        let tb_on2 = app.toolbar_revealed();
        let ok16 = tb_on1 && !tb_off && tb_on2;
        println!(
            "[16 toolbar toggle] on={} off_absent={} re_on={} {}",
            tb_on1,
            !tb_off,
            tb_on2,
            ok_label(ok16)
        );
        passed += ok16 as i32;
    }))
    .is_err();

    if panicked {
        eprintln!("e2e: a step panicked; cleanup still runs");
    }

    // ---- Cleanup (always) --------------------------------------------------------
    app.deactivate();
    if app.current_style() != prev_style {
        app.set_style(&prev_style);
    }
    if let Some(hwnd) = catcher_hwnd {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    if let Some(hwnd) = bg_hwnd {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    send_mouse_move(center.x, center.y);

    println!("e2e: {passed}/16 pass");
    if passed == 16 {
        0
    } else {
        1
    }
}
