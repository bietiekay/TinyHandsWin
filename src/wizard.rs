//! The first-start "Getting started" wizard — the Windows counterpart
//! of the macOS reference's welcome sheet: a classic fixed-size
//! top-level window (560×460, no resize/maximize, plain `Button`/
//! `Static` controls, no GDI+) with three pages that explain the tool.
//!
//! Pages:
//!
//! 1. **What TinyHands is** — the hand-on-a-stick follows the cursor;
//!    a click becomes a swallowed "tiny tap" with a press animation
//!    and sound; the pointer is switched from the toolbar, the tray
//!    icon or the default shortcut (Ctrl+Alt+H); the toolbar
//!    auto-hides.
//! 2. **How to use it** — tap = swallowed click + sound;
//!    hold-and-drag draws ink (clear with the clear shortcut / tray
//!    menu); the interact key (default Alt) held while clicking passes
//!    a real click through (the system cursor appears, the hand stays
//!    visible); the optional "Interact taps" mode inverts both roles;
//!    everything is adjustable in Settings.
//! 3. **Where to go from here** — the seven settings tabs, toolbar
//!    pinning + custom hands, the render mode, and that this wizard
//!    can be re-opened from the tray icon menu
//!    ("Help / Getting started") or Settings → General.
//!
//! Layout: the bottom chrome (page counter + Back / Next / Done) is
//! positioned relative to the client rect (`GetClientRect`), so it
//! stays inside the visible client area regardless of non-client
//! metrics (the v0.9.0 absolute positions sat below the client area
//! and the buttons were unreachable). Back is disabled on page one;
//! Next is hidden on the last page, where Done appears instead. Each
//! page owns a list of its statics, shown/hidden with
//! `SW_SHOWNOACTIVATE`/`SW_HIDE` when the page changes. A page
//! counter static ("Page 1 of 3") is re-typed on every change.
//!
//! The window mirrors the `Settings` API: `create` / `open` /
//! `close` / `is_open` plus `reassert_topmost` (the app re-asserts it
//! in the tick Z-order block while it is open) and `poll_closed`
//! (drains the static closed-flag queue that the WndProc sets on
//! `WM_CLOSE` / Done — the app then marks
//! `Prefs::flags.welcome_shown` on the first completion).
//!
//! Window class is registered lazily via a `Once` guard; the child
//! handles live in a process-wide static registry because the WndProc
//! has no `self` (same pattern as `settings.rs`).

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Once;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
    HMENU, HWND_TOPMOST, RegisterClassW, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOACTIVATE, WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WNDCLASSW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
};

use crate::types::Rect;

const CLASS_NAME: &str = "TinyHandsWizard";
const WINDOW_TITLE: &str = "TinyHands — Getting started";
const WIN_W: i32 = 560;
const WIN_H: i32 = 460;

const PAGE_COUNT: usize = 3;
/// Max statics on one page; per-page lists are padded to this.
const PAGE_MAX_CONTROLS: usize = 2;

// Control ids (the CreateWindowExW `hmenu` parameter doubles as the
// control id for child windows).
const ID_BACK: u16 = 201;
const ID_NEXT: u16 = 202;
const ID_DONE: u16 = 203;

const SS_LEFT: u32 = 0;
const WM_COMMAND: u32 = 0x0111;

/// Current page (0-based); owned by the WndProc, read by `open`.
static PAGE: AtomicI32 = AtomicI32::new(0);
/// Set by the WndProc on WM_CLOSE / Done; drained by `poll_closed`.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// All child control handles (the WndProc has no `self`).
#[derive(Clone)]
struct ChildRegistry {
    page_controls: [[isize; PAGE_MAX_CONTROLS]; PAGE_COUNT],
    page_counts: [i32; PAGE_COUNT],
    counter_static: isize,
    back_btn: isize,
    next_btn: isize,
    done_btn: isize,
}

/// The live child controls (registered in `create`, cleared in `Drop`).
static REGISTRY: std::sync::Mutex<Option<ChildRegistry>> =
    std::sync::Mutex::new(None);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hinstance() -> std::io::Result<HINSTANCE> {
    unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .map(|m| HINSTANCE(m.0))
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("GetModuleHandleW failed: {e:?}"),
            )
        })
}

/// Register the wizard window class once per process.
fn ensure_class() -> std::io::Result<()> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let instance = hinstance().expect("module handle for the running process");
        let class = wide(CLASS_NAME);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wizard_wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
        if atom == 0 {
            panic!("RegisterClassW failed for {CLASS_NAME}");
        }
    });
    Ok(())
}

/// Create one child control (id via the `hmenu` parameter).
fn create_child(
    parent: HWND,
    class: &str,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    instance: HINSTANCE,
) -> std::io::Result<HWND> {
    let wc = wide(class);
    let tc = wide(text);
    let id_menu = HMENU(id as usize as *mut _);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wc.as_ptr()),
            PCWSTR(tc.as_ptr()),
            style,
            x,
            y,
            w,
            h,
            Some(parent),
            Some(id_menu),
            Some(instance),
            None,
        )
    }
    .map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("CreateWindowExW ({class}) failed: {e:?}"),
        )
    })?;
    Ok(hwnd)
}

fn set_text(control: HWND, text: &str) {
    let tw = wide(text);
    let _ = unsafe { SetWindowTextW(control, PCWSTR(tw.as_ptr())) };
}

/// Show the statics of page `page`, hide all the others, update the
/// counter and the Back/Next enabled state.
fn apply_page(page: i32) {
    let reg = match REGISTRY.lock() {
        Ok(r) => r.clone(),
        Err(_) => return,
    };
    let Some(reg) = reg else { return };
    for (i, list) in reg.page_controls.iter().enumerate() {
        let show = (i as i32) == page;
        for &h in list.iter().take(reg.page_counts[i] as usize) {
            if h == 0 {
                continue;
            }
            let _ = unsafe {
                ShowWindow(
                    HWND(h as *mut core::ffi::c_void),
                    if show { SW_SHOWNOACTIVATE } else { SW_HIDE },
                )
            };
        }
    }
    let counter = HWND(reg.counter_static as *mut core::ffi::c_void);
    set_text(counter, &format!("Page {} of {}", page + 1, PAGE_COUNT));
    let back = HWND(reg.back_btn as *mut core::ffi::c_void);
    let next = HWND(reg.next_btn as *mut core::ffi::c_void);
    let done = HWND(reg.done_btn as *mut core::ffi::c_void);
    let _ = unsafe { EnableWindow(back, page > 0) };
    // Wizard navigation: Next is hidden on the last page, where Done
    // appears instead (Done is only reachable on the final page).
    let last = page == PAGE_COUNT as i32 - 1;
    let _ = unsafe {
        ShowWindow(next, if last { SW_HIDE } else { SW_SHOWNOACTIVATE })
    };
    let _ = unsafe {
        ShowWindow(done, if last { SW_SHOWNOACTIVATE } else { SW_HIDE })
    };
}

/// WndProc of the wizard window: page navigation on the shared
/// buttons; WM_CLOSE and Done hide (the window stays alive — the app
/// may reopen it) and flag the closed event.
unsafe extern "system" fn wizard_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        CLOSED.store(true, Ordering::SeqCst);
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        return LRESULT(0);
    }
    if msg == WM_COMMAND {
        // WM_COMMAND: wParam = (notification << 16) | control_id,
        // lParam = HWND of the control — the id lives in wParam.
        let control_id = (w.0 & 0xFFFF) as u16;
        if ((w.0 >> 16) & 0xFFFF) as u32 == BN_CLICKED {
            match control_id {
                ID_BACK => {
                    let page = PAGE.load(Ordering::SeqCst);
                    if page > 0 {
                        PAGE.store(page - 1, Ordering::SeqCst);
                        apply_page(page - 1);
                    }
                }
                ID_NEXT => {
                    let page = PAGE.load(Ordering::SeqCst);
                    if page < PAGE_COUNT as i32 - 1 {
                        PAGE.store(page + 1, Ordering::SeqCst);
                        apply_page(page + 1);
                    }
                }
                ID_DONE => {
                    CLOSED.store(true, Ordering::SeqCst);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                _ => {}
            }
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// The getting-started wizard (created once per app run, hidden until
/// `open`).
pub struct Wizard {
    hwnd: HWND,
    _screen: Rect,
    open: bool,
    _counter_static: HWND,
    _back_btn: HWND,
    _next_btn: HWND,
    _done_btn: HWND,
}

impl Wizard {
    /// Create the wizard window (hidden) centered on the virtual
    /// screen. No GDI+ is used — plain Button/Static controls.
    pub fn create(screen: Rect) -> std::io::Result<Wizard> {
        ensure_class()?;
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let title = wide(WINDOW_TITLE);
        // Center on the virtual screen (same origin convention as the
        // settings window: `screen` is the virtual-screen rect).
        let x = screen.x + (screen.w - WIN_W) / 2;
        let y = screen.y + (screen.h - WIN_H) / 2;
        // Fixed-size dialog: caption + close button only — no
        // resize/maximize, because the child controls use absolute
        // positions (a resizable window would break the layout).
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_CAPTION | WS_SYSMENU,
                x,
                y,
                WIN_W,
                WIN_H,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("CreateWindowExW (wizard) failed: {e:?}"),
            )
        })?;
        // Bottom chrome relative to the real client rect: the v0.9.0
        // absolute coordinates (buttons at y=420 in a 460 px window)
        // sat below the visible client area and were unreachable.
        let mut rc = RECT::default();
        unsafe { GetClientRect(hwnd, std::ptr::addr_of_mut!(rc)) }.map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("GetClientRect (wizard) failed: {e:?}"),
            )
        })?;
        let cw = rc.right - rc.left;
        let ch = rc.bottom - rc.top;
        let btn_y = ch - 48; // 28 px button + 20 px bottom margin
        let counter_y = btn_y - 30;
        let body_h = counter_y - 12 - 52;
        let text_w = cw - 48;
        let next_x = (cw - 90) / 2;

        // ---- Page 1: What TinyHands is --------------------------------
        let p1_title = create_child(
            hwnd, "Static", "What TinyHands is",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, 18, text_w, 24, 0, instance,
        )?;
        let p1_body = create_child(
            hwnd, "Static",
            "TinyHands puts a small hand on a stick that follows your\n\
             cursor across every application.\n\n\
             By default a click becomes a \"tiny tap\": the hand swallows\n\
             the click with a press animation and a sound, so the app\n\
             underneath does not receive it. Hold the interact key\n\
             (default Alt) while clicking to send a real click instead.\n\n\
             Turn the pointer on or off from the bottom toolbar, the\n\
             tray icon, or the default shortcut Ctrl+Alt+H. The toolbar\n\
             auto-hides after a few seconds and comes back when you\n\
             move the mouse to the bottom edge.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, 52, text_w, body_h, 0, instance,
        )?;

        // ---- Page 2: How to use it ------------------------------------
        let p2_title = create_child(
            hwnd, "Static", "How to use it",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, 18, text_w, 24, 0, instance,
        )?;
        let p2_body = create_child(
            hwnd, "Static",
            "Tap: click anywhere — the hand swallows the click and\n\
             plays the tap sound.\n\n\
             Draw: hold the draw key (default Shift) and drag — the\n\
             hand draws ink. Clear it with the clear shortcut\n\
             (default Ctrl+Alt+X) or the tray menu.\n\n\
             Real click: hold the interact key (default Alt) while\n\
             clicking — the click reaches the app underneath and the\n\
             system cursor appears. The hand stays visible either way.\n\n\
             Prefer the other way around? Enable \"Invert: click passes\n\
             through, hold key to tap\" on the Hotkeys tab of Settings.\n\n\
             Style, size, ink, sound and shortcuts are all adjustable\n\
             in the Settings window.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, 52, text_w, body_h, 0, instance,
        )?;

        // ---- Page 3: Where to go from here ----------------------------
        let p3_title = create_child(
            hwnd, "Static", "Where to go from here",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, 18, text_w, 24, 0, instance,
        )?;
        let p3_body = create_child(
            hwnd, "Static",
            "Settings has seven tabs: Pointer, Ink, Sound, Hotkeys,\n\
             Toolbar, Hands and General.\n\n\
             Pin styles to the toolbar, make your own hands from a\n\
             PNG image, and choose the render mode (GDI+ overlay or\n\
             the modern D3D11/D2D capture renderer) — all in Settings.\n\n\
             Re-open this guide any time from the tray icon menu:\n\
             \"Help / Getting started\" — or from Settings, General,\n\
             \"Getting started…\".\n\n\
             Close and enjoy: turn the pointer on with Ctrl+Alt+H.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, 52, text_w, body_h, 0, instance,
        )?;

        // ---- Shared chrome (all pages) --------------------------------
        let counter = create_child(
            hwnd, "Static", "Page 1 of 3",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            24, counter_y, 160, 16, 0, instance,
        )?;
        let back = create_child(
            hwnd, "Button", "Back",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            24, btn_y, 90, 28, ID_BACK, instance,
        )?;
        let next = create_child(
            hwnd, "Button", "Next",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            next_x, btn_y, 90, 28, ID_NEXT, instance,
        )?;
        let done = create_child(
            hwnd, "Button", "Done",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            cw - 24 - 90, btn_y, 90, 28, ID_DONE, instance,
        )?;

        // Register the live controls for the WndProc.
        if let Ok(mut reg) = REGISTRY.lock() {
            *reg = Some(ChildRegistry {
                page_controls: [
                    [p1_title.0 as isize, p1_body.0 as isize],
                    [p2_title.0 as isize, p2_body.0 as isize],
                    [p3_title.0 as isize, p3_body.0 as isize],
                ],
                page_counts: [2, 2, 2],
                counter_static: counter.0 as isize,
                back_btn: back.0 as isize,
                next_btn: next.0 as isize,
                done_btn: done.0 as isize,
            });
        }

        // Start on page 0: page 1 shown, the others hidden, Back
        // disabled, Next enabled.
        PAGE.store(0, Ordering::SeqCst);
        apply_page(0);
        // Back is created enabled — disable it while page 0 is shown.
        let _ = unsafe { EnableWindow(back, false) };
        let _ = unsafe { SetFocus(Some(hwnd)) };
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };

        Ok(Wizard {
            hwnd,
            _screen: screen,
            open: false,
            _counter_static: counter,
            _back_btn: back,
            _next_btn: next,
            _done_btn: done,
        })
    }

    /// Show the wizard from page one (topmost, activated).
    pub fn open(&mut self) {
        self.open = true;
        PAGE.store(0, Ordering::SeqCst);
        apply_page(0);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The wizard's window handle — for the e2e harness to enumerate
    /// the child controls and verify the layout / click path.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Keep the wizard above the overlay while it is open (the app
    /// calls this in the tick Z-order re-assert block).
    pub fn reassert_topmost(&self) {
        if !self.open {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Drain the closed-flag queue (set by WM_CLOSE / Done).
    pub fn poll_closed(&mut self) -> bool {
        let was_closed = CLOSED.swap(false, Ordering::SeqCst);
        if was_closed {
            self.open = false;
        }
        was_closed
    }
}

impl Drop for Wizard {
    fn drop(&mut self) {
        if let Ok(mut reg) = REGISTRY.lock() {
            *reg = None;
        }
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}
