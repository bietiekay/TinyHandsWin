//! System tray icon — the Windows counterpart of the reference
//! menu bar `NSStatusItem` (AppDelegate.statusItem):
//! left click = toggle the pointer, right click = context menu.
//!
//! Menu (1:1 with the reference, Windows-adapted):
//!   "Turn Pointer On/Off (Ctrl+Alt+H)"
//!   "Clear Drawing (Ctrl+Alt+X)"
//!   "Tap Sound" (checkable — the tap sound for the current style family)
//!   separator
//!   "Settings…"
//!   "Help / Getting started" (re-opens the first-start wizard)
//!   separator
//!   "Quit TinyHands"
//!
//! Implementation: a message-only window (parent `HWND_MESSAGE`)
//! receives the `Shell_NotifyIconW` callback messages
//! (`uCallbackMessage` = WM_APP + 1 = 0x8001); the module owns the icon
//! (`Shell_NotifyIconW` NIM_ADD / NIM_MODIFY / NIM_DELETE). Icons are
//! built at runtime from the original menu bar PNGs
//! (`assets/menubar_off.png` / `menubar_on.png`), tinted white so the
//! silhouette stays visible on light and dark taskbars alike.
//!
//! The app's main thread pumps the whole thread queue
//! (PeekMessageW(None) → TranslateMessage → DispatchMessageW in
//! `App::pump`), so this message-only window's notifications are
//! dispatched in that loop: the WndProc pushes them into the static
//! [`EVENTS`] queue and `poll()` only drains it (no PeekMessage needed
//! here).
//!
//! The context menu is shown on the main thread via `TrackPopupMenu`
//! with `TPM_RETURNCMD` (the call returns the picked item id
//! synchronously, which is robust for an `HWND_MESSAGE` owner). Before
//! it opens, the calling thread must own the foreground window or the
//! menu can open unresponsive — the classic "menu broken after the
//! pointer was used in another app" state, where that app still owns
//! the foreground: the foreign thread's input is temporarily attached
//! and the tray's anchor window (the app's real top-level main window,
//! passed to `Tray::create`) is asserted foreground; both are
//! restored when the menu closes. While it is open the app suspends
//! input suppression (reference `suspendInput`). The WM_COMMAND path
//! still lands in the message-only window and is captured in
//! [`MENU_RESULT`] as a fallback when the return value is 0.
//!
//! NOTE (windows-rs 0.61.3): the crate's `NIN_SELECT` binding (1024)
//! diverges from the SDK (`shellapi.h`: NIN_SELECT = 0x2000) and
//! `NIN_POPUPMENU` (0x4000) is not bound at all — this module keeps
//! the documented values as local constants. Modern Windows reports
//! the tray callback event as the mouse message that fired
//! (`WM_LBUTTONUP` / `WM_RBUTTONUP` / `WM_CONTEXTMENU`) in `lParam`
//! instead of `NIN_*`, so [`tray_wnd_proc`] accepts both conventions.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetDoubleClickTime, VK_LBUTTON};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NOTIFYICONDATAW, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, HICON,
    HWND_MESSAGE, MF_SEPARATOR,
    MF_STRING, MENU_ITEM_FLAGS, MFS_CHECKED, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
    SetForegroundWindow, TPM_RIGHTBUTTON, TPM_RETURNCMD, TrackPopupMenu, TranslateMessage,
    DispatchMessageW, WNDCLASSW, WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::gdiplus;
use crate::log;
use crate::paths;

/// True when the foreground window belongs to another thread and the
/// menu-opening thread must assert foreground ownership before
/// `TrackPopupMenu` (the documented unresponsive-menu state).
fn needs_foreground_assert(fg: HWND, fg_thread: u32, cur_thread: u32) -> bool {
    !fg.is_invalid() && fg_thread != 0 && fg_thread != cur_thread
}

/// One tray context menu selection.
#[derive(Debug)]
pub enum TrayAction {
    Toggle,
    Clear,
    Sound,
    Settings,
    /// "Help / Getting started" — re-opens the first-start wizard.
    Help,
    Quit,
}

/// The tray state the icon reflects (on/off).
#[derive(Debug, Clone, Copy)]
pub struct TrayState {
    pub active: bool,
}

/// One poll result from the tray window's message queue.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrayPoll {
    /// A left-click on the icon (NIN_SELECT) arrived after the
    /// double-click window elapsed — toggle the pointer.
    pub toggle: bool,
    /// A right-click on the icon arrived — the caller shows the
    /// context menu via `show_menu()` next.
    pub right_click: bool,
    /// Two left-clicks arrived inside the system double-click window —
    /// open the settings window (the caller uses the same action as
    /// the "Settings…" menu item).
    pub open_settings: bool,
}

/// Pending single left-click state for double-click detection
/// (reference: no explicit double-click on macOS; the Windows tray
/// convention — a double-click opens settings, a single click toggles
/// the pointer after the system double-click window has elapsed).
#[derive(Debug, Clone, Copy, Default)]
struct SelectPending {
    pending: bool,
    pending_at: Option<Instant>,
}

/// The system double-click window (`GetDoubleClickTime` in ms; falls
/// back to 500 ms when the value is 0).
fn double_click_window() -> Duration {
    let ms = unsafe { GetDoubleClickTime() };
    if ms == 0 {
        Duration::from_millis(500)
    } else {
        Duration::from_millis(ms as u64)
    }
}

const CLASS_NAME: &str = "TinyHandsTray";
const WINDOW_TITLE: &str = "TinyHandsTray (hidden)";
const ICON_ID: u32 = 1;
/// WM_APP + 1 — the Shell_NotifyIconW callback message.
const WM_TRAY_CALLBACK: u32 = 0x8001;
const WM_COMMAND: u32 = 0x0111;

// Documented shellapi.h values (see the module note on the crate
// binding): NIN_SELECT = 0x2000, NIN_POPUPMENU = 0x4000.
const NIN_SELECT: u32 = 0x2000;
const NIN_POPUPMENU: u32 = 0x4000;
// Modern (Vista+) tray callbacks report the mouse message that fired
// in the callback's lParam instead of NIN_* (documented winuser.h
// values, not bound in windows-rs 0.61.3).
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;

/// Notify-icon event queue (event id + arrival time): the WndProc
/// pushes, `poll()` drains. Timestamps enable double-click detection.
static EVENTS: Mutex<Vec<(u32, Instant)>> = Mutex::new(Vec::new());
/// Item id picked by the last `show_menu` (0 = none).
static MENU_RESULT: AtomicU32 = AtomicU32::new(0);

/// Drain a queue of normalized, timestamped tray events into poll
/// flags. A left click does not toggle immediately: it stays pending
/// for the system double-click window. A second left click inside the
/// window becomes `open_settings` (the pending toggle is dropped);
/// outside the window the pending click toggles and the new click
/// starts its own pending window. A pending click also toggles once
/// its window has elapsed at drain time (right-clicks are immediate).
fn drain_poll_flags(q: &mut Vec<(u32, Instant)>, select: &mut SelectPending, now: Instant) -> TrayPoll {
    let mut toggle = false;
    let mut right_click = false;
    let mut open_settings = false;
    let window = double_click_window();
    for (event, at) in q.drain(..) {
        match event {
            NIN_SELECT => {
                if select.pending {
                    if let Some(pending_at) = select.pending_at {
                        if at - pending_at <= window {
                            // Double-click: the pair opens settings and
                            // the single-click toggle is dropped.
                            open_settings = true;
                            select.pending = false;
                            select.pending_at = None;
                            continue;
                        }
                        // The pending click's window has elapsed: it
                        // toggles now; the new click becomes pending.
                        toggle = true;
                    }
                    select.pending = false;
                    select.pending_at = None;
                }
                select.pending = true;
                select.pending_at = Some(at);
            }
            NIN_POPUPMENU => right_click = true,
            _ => {}
        }
    }
    if select.pending {
        if let Some(pending_at) = select.pending_at {
            if now - pending_at > window {
                toggle = true;
                select.pending = false;
                select.pending_at = None;
            }
        }
    }
    TrayPoll {
        toggle,
        right_click,
        open_settings,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hinstance() -> std::io::Result<HINSTANCE> {
    let m = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("GetModuleHandleW failed: {e:?}"),
            )
        })?;
    Ok(HINSTANCE(m.0))
}

/// Register the message-only window class once per process.
fn ensure_class() -> std::io::Result<()> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let instance = hinstance().expect("module handle for the running process");
        let class = wide(CLASS_NAME);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(tray_wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
        if atom == 0 {
            panic!("RegisterClassW failed for {CLASS_NAME}");
        }
    });
    Ok(())
}

/// Normalize the tray callback event (the `lParam` of the shell
/// callback) to the module's internal event ids.
///
/// Two conventions exist: legacy `NIN_SELECT` / `NIN_POPUPMENU` and the
/// modern delivery where `lParam` is the mouse message that fired
/// (`WM_LBUTTONUP` for a left click, `WM_RBUTTONUP` / `WM_CONTEXTMENU`
/// for a right click / menu key).
fn normalize_tray_event(event: u32) -> Option<u32> {
    match event {
        NIN_SELECT | WM_LBUTTONUP => Some(NIN_SELECT),
        NIN_POPUPMENU | WM_RBUTTONUP | WM_CONTEXTMENU => Some(NIN_POPUPMENU),
        _ => None,
    }
}

/// WndProc of the message-only window: queue the notify-icon events and
/// capture the TrackPopupMenu selection (WM_COMMAND, LOWORD(wparam) =
/// item id).
unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY_CALLBACK {
        // Shell callback layout: wparam = icon id, lparam = event
        // (legacy NIN_* or the firing mouse message — see
        // `normalize_tray_event`).
        let event = (l.0 & 0xFFFF) as u32;
        match normalize_tray_event(event) {
            Some(NIN_SELECT) => log::log("tray cb: left select"),
            Some(NIN_POPUPMENU) => log::log("tray cb: right popup"),
            _ => log::log(&format!(
                "tray cb: event {:04x} not normalized — ignored",
                event
            )),
        }
        if let Some(normalized) = normalize_tray_event(event) {
            if let Ok(mut q) = EVENTS.lock() {
                q.push((normalized, Instant::now()));
            }
        }
        return LRESULT(0);
    }
    if msg == WM_COMMAND {
        // TrackPopupMenu selection fallback: LOWORD(wparam) = item id
        // (the primary path is `TPM_RETURNCMD`'s return value).
        MENU_RESULT.store((w.0 & 0xFFFF) as u32, Ordering::SeqCst);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Fill the 128-wide-char `szTip` with the NUL-terminated tooltip.
fn set_tip(nid: &mut NOTIFYICONDATAW, tip: &str) {
    for (i, c) in wide(tip).iter().enumerate() {
        if i < nid.szTip.len() {
            nid.szTip[i] = *c;
        }
    }
}

/// Build the off/on HICONs from the original menu bar PNGs, tinted
/// white (the assets are black template silhouettes).
fn build_icons() -> std::io::Result<(HICON, HICON)> {
    let off =
        gdiplus::icon_from_png(&paths::asset_path("menubar_off.png"), 16, Some(0xFFFFFF))?;
    let on =
        gdiplus::icon_from_png(&paths::asset_path("menubar_on.png"), 16, Some(0xFFFFFF))?;
    Ok((off, on))
}

/// The tray icon + its message-only window.
pub struct Tray {
    hwnd: HWND,
    /// Real (non-message-only) top-level window used as the popup-menu
    /// owner. `TrackPopupMenu` needs a foreground-capable owner; the
    /// message-only `hwnd` can never satisfy it, which is what made the
    /// menu dead after another app held the foreground.
    anchor: HWND,
    icon_on: HICON,
    icon_off: HICON,
    active: bool,
    menu_open_flag: bool,
    /// Pending single left-click awaiting the double-click window.
    select: SelectPending,
}

impl Tray {
    /// Create the message-only window and add the tray icon
    /// (off-state icon until the first `update`). `anchor` is the app's
    /// real top-level window (the hidden main window), used as the
    /// popup-menu foreground owner; a message-only window can never
    /// become foreground.
    pub fn create(anchor: HWND) -> std::io::Result<Tray> {
        ensure_class()?;
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let title = wide(WINDOW_TITLE);
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("CreateWindowExW (tray) failed: {e:?}"),
            )
        })?;
        let (icon_off, icon_on) = build_icons()?;
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = ICON_ID;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = icon_off;
        set_tip(&mut nid, &format!("TinyHands v{}", env!("CARGO_PKG_VERSION")));
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, std::ptr::addr_of!(nid)) };
        if added.0 == 0 {
            unsafe {
                let _ = DestroyIcon(icon_off);
                let _ = DestroyIcon(icon_on);
                let _ = DestroyWindow(hwnd);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "Shell_NotifyIconW (NIM_ADD) failed",
            ));
        }
        Ok(Tray {
            hwnd,
            anchor,
            icon_on,
            icon_off,
            active: false,
            menu_open_flag: false,
            select: SelectPending::default(),
        })
    }

    /// Swap the icon (on/off) — NIM_MODIFY with the matching PNG-built
    /// HICON and tooltip "TinyHands" / "TinyHands — pointer on".
    pub fn update(&mut self, state: &TrayState) {
        if state.active == self.active {
            return;
        }
        self.active = state.active;
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = ICON_ID;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        // NIF_MESSAGE on NIM_MODIFY makes the shell store `uCallbackMessage`
        // verbatim from this struct. Left at the default 0 (WM_NULL) it
        // silently rewrites the callback registered by NIM_ADD, so every
        // tray click after the first icon swap went to a message nobody
        // handles — the reported "menu dead after the first hand use".
        // Re-state the registered value on every modify.
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = if state.active { self.icon_on } else { self.icon_off };
        let tip = if state.active {
            format!("TinyHands v{} — pointer on", env!("CARGO_PKG_VERSION"))
        } else {
            format!("TinyHands v{}", env!("CARGO_PKG_VERSION"))
        };
        set_tip(&mut nid, &tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, std::ptr::addr_of!(nid)) };
    }

    /// Poll pending notify messages from the tray window's queue. Left
    /// clicks are held for the double-click window (single click
    /// toggles after the window elapsed, double click opens settings).
    pub fn poll(&mut self) -> TrayPoll {
        if let Ok(mut q) = EVENTS.lock() {
            drain_poll_flags(&mut q, &mut self.select, Instant::now())
        } else {
            TrayPoll::default()
        }
    }

    /// Show the context menu at the current cursor position
    /// (main thread only) and return the chosen action, or `None` when
    /// the user dismissed the menu.
    pub fn show_menu(&mut self, active: bool, sound_on: bool) -> Option<TrayAction> {
        let menu_start = Instant::now();
        log::log(&format!(
            "tray menu: opening (active={} sound={})",
            active, sound_on
        ));
        MENU_RESULT.store(0, Ordering::SeqCst);
        let menu = unsafe { CreatePopupMenu() }.ok()?;
        let toggle_title = wide(if active {
            "Turn Pointer Off (Ctrl+Alt+H)"
        } else {
            "Turn Pointer On (Ctrl+Alt+H)"
        });
        let clear_title = wide("Clear Drawing (Ctrl+Alt+X)");
        let sound_title = wide("Tap Sound");
        let settings_title = wide("Settings\u{2026}");
        let help_title = wide("Help / Getting started");
        let quit_title = wide("Quit TinyHands");
        // MFS_CHECKED is typed MENU_ITEM_STATE in this crate version;
        // build the combined flag value from the raw fields (the
        // reference mirrors the live state: "Tap Sound" checked only
        // while enabled).
        let sound_flags = if sound_on {
            MENU_ITEM_FLAGS(MF_STRING.0 | MFS_CHECKED.0)
        } else {
            MF_STRING
        };
        let appended = unsafe {
            AppendMenuW(menu, MF_STRING, 1, PCWSTR(toggle_title.as_ptr())).is_ok()
                && AppendMenuW(menu, MF_STRING, 2, PCWSTR(clear_title.as_ptr())).is_ok()
                && AppendMenuW(menu, sound_flags, 3, PCWSTR(sound_title.as_ptr())).is_ok()
                && AppendMenuW(menu, MF_SEPARATOR, 4, PCWSTR(std::ptr::null())).is_ok()
                && AppendMenuW(menu, MF_STRING, 5, PCWSTR(settings_title.as_ptr())).is_ok()
                && AppendMenuW(menu, MF_STRING, 6, PCWSTR(help_title.as_ptr())).is_ok()
                && AppendMenuW(menu, MF_SEPARATOR, 7, PCWSTR(std::ptr::null())).is_ok()
                && AppendMenuW(menu, MF_STRING, 8, PCWSTR(quit_title.as_ptr())).is_ok()
        };
        if !appended {
            unsafe {
                let _ = DestroyMenu(menu);
            }
            return None;
        }
        let mut pos = POINT::default();
        if unsafe { GetCursorPos(std::ptr::addr_of_mut!(pos)) }.is_err() {
            unsafe {
                let _ = DestroyMenu(menu);
            }
            return None;
        }
        // Foreground assertion (v0.3 menu fix). The popup menu must be
        // opened by the thread that owns the foreground window, or it
        // can open unresponsive — the reported "menu broken after the
        // first use of the hand" state, where the app the pointer was
        // used in still owns the foreground. The message-only tray
        // window can never become foreground, so the anchor (the
        // app's real top-level main window) is asserted instead; the
        // foreign thread's input is attached first so that
        // SetForegroundWindow is permitted for our thread, and both
        // are restored when the menu closes.
        let fg = unsafe { GetForegroundWindow() };
        let fg_thread = if fg.is_invalid() {
            0
        } else {
            unsafe { GetWindowThreadProcessId(fg, None) }
        };
        let cur_thread = unsafe { GetCurrentThreadId() };
        let mut fg_restore: Option<(HWND, u32)> = None;
        if needs_foreground_assert(fg, fg_thread, cur_thread) {
            if unsafe { AttachThreadInput(cur_thread, fg_thread, true) }.as_bool() {
                fg_restore = Some((fg, fg_thread));
            }
            if !unsafe { SetForegroundWindow(self.anchor) }.as_bool() {
                log::log(&format!(
                    "tray menu: foreground assertion failed (previous foreground hwnd {:x}) — the menu may open unresponsive",
                    fg.0 as isize
                ));
            }
        }
        self.menu_open_flag = true;
        // `TPM_RETURNCMD`: the call blocks until dismissal and returns
        // the picked item id (0 = dismissed) — the reliable path for a
        // menu owned by a message-only window.
        let cmd = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pos.x,
                pos.y,
                Some(0),
                self.hwnd,
                None,
            )
        };
        // Drain the thread queue while the menu dismissal is in flight
        // (the selection's WM_COMMAND lands in it), then clear the rest
        // so the app's pump starts clean.
        let mut m = MSG::default();
        while unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000 != 0 {
            if unsafe { PeekMessageW(std::ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.0 != 0 {
                unsafe {
                    let _ = TranslateMessage(std::ptr::addr_of!(m));
                    let _ = DispatchMessageW(std::ptr::addr_of!(m));
                }
            }
        }
        loop {
            if unsafe { PeekMessageW(std::ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.0 == 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(std::ptr::addr_of!(m));
                let _ = DispatchMessageW(std::ptr::addr_of!(m));
            }
        }
        self.menu_open_flag = false;
        if let Some((fg, fg_thread)) = fg_restore {
            unsafe {
                let _ = AttachThreadInput(GetCurrentThreadId(), fg_thread, false);
                let _ = SetForegroundWindow(fg);
            }
        }
        unsafe {
            let _ = DestroyMenu(menu);
        }
        // Menu item ids: 1 toggle, 2 clear, 3 sound, 4 separator,
        // 5 settings, 6 help, 7 separator, 8 quit (separators are
        // never picked). With TPM_RETURNCMD the (int) return value is
        // the picked id, 0 on dismissal; the crate types it BOOL, so
        // read the inner i32.
        let picked = if cmd.0 > 0 {
            cmd.0 as u32
        } else {
            MENU_RESULT.load(Ordering::SeqCst)
        };
        log::log(&format!(
            "tray menu: closed after {} ms, picked={}",
            menu_start.elapsed().as_millis(),
            picked
        ));
        match picked {
            1 => Some(TrayAction::Toggle),
            2 => Some(TrayAction::Clear),
            3 => Some(TrayAction::Sound),
            5 => Some(TrayAction::Settings),
            6 => Some(TrayAction::Help),
            8 => Some(TrayAction::Quit),
            _ => None,
        }
    }

    /// True while the context menu is open (the app uses this to
    /// suspend input suppression, reference `menuWillOpen`).
    pub fn menu_open(&self) -> bool {
        self.menu_open_flag
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = ICON_ID;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, std::ptr::addr_of!(nid));
            let _ = DestroyIcon(self.icon_on);
            let _ = DestroyIcon(self.icon_off);
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drain the process-wide event queue (tests share the static).
    fn drain_events() -> Vec<(u32, Instant)> {
        EVENTS.lock().expect("EVENTS poisoned").drain(..).collect()
    }

    /// The queued event ids, ignoring their arrival timestamps.
    fn event_ids() -> Vec<u32> {
        drain_events().into_iter().map(|(event, _)| event).collect()
    }

    #[test]
    fn legacy_and_modern_callbacks_normalize_to_the_same_events() {
        // Legacy delivery (lParam = NIN_*).
        assert_eq!(normalize_tray_event(NIN_SELECT), Some(NIN_SELECT));
        assert_eq!(normalize_tray_event(NIN_POPUPMENU), Some(NIN_POPUPMENU));
        // Modern delivery (lParam = the firing mouse message).
        assert_eq!(normalize_tray_event(WM_LBUTTONUP), Some(NIN_SELECT));
        assert_eq!(normalize_tray_event(WM_RBUTTONUP), Some(NIN_POPUPMENU));
        assert_eq!(normalize_tray_event(WM_CONTEXTMENU), Some(NIN_POPUPMENU));
        // Unrelated events (e.g. WM_LBUTTONDOWN, WM_MBUTTONDOWN) are
        // ignored, not queued.
        assert_eq!(normalize_tray_event(0x0201), None);
        assert_eq!(normalize_tray_event(0x0207), None);
    }

    #[test]
    fn wnd_proc_queues_the_modern_right_click_event() {
        let _ = drain_events();
        let l = LPARAM(WM_RBUTTONUP as isize);
        let w = WPARAM(ICON_ID as usize);
        unsafe {
            tray_wnd_proc(HWND(std::ptr::null_mut()), WM_TRAY_CALLBACK, w, l);
        }
        assert_eq!(event_ids(), vec![NIN_POPUPMENU]);
    }

    #[test]
    fn wnd_proc_queues_the_modern_left_click_event() {
        let _ = drain_events();
        let l = LPARAM(WM_LBUTTONUP as isize);
        let w = WPARAM(ICON_ID as usize);
        unsafe {
            tray_wnd_proc(HWND(std::ptr::null_mut()), WM_TRAY_CALLBACK, w, l);
        }
        assert_eq!(event_ids(), vec![NIN_SELECT]);
    }

    #[test]
    fn wnd_proc_queues_the_legacy_events_too() {
        let _ = drain_events();
        let w = WPARAM(ICON_ID as usize);
        unsafe {
            tray_wnd_proc(HWND(std::ptr::null_mut()), WM_TRAY_CALLBACK, w, LPARAM(NIN_SELECT as isize));
            tray_wnd_proc(HWND(std::ptr::null_mut()), WM_TRAY_CALLBACK, w, LPARAM(NIN_POPUPMENU as isize));
        }
        assert_eq!(event_ids(), vec![NIN_SELECT, NIN_POPUPMENU]);
    }

    #[test]
    fn foreground_assert_is_needed_only_for_foreign_foreground() {
        let foreign = HWND(1 as *mut _);
        let none = HWND(std::ptr::null_mut());
        // A foreign thread's foreground window requires the assertion.
        assert!(needs_foreground_assert(foreign, 42, 7));
        // Our own foreground (or no foreground) needs no assertion.
        assert!(!needs_foreground_assert(foreign, 7, 7));
        assert!(!needs_foreground_assert(foreign, 0, 7));
        assert!(!needs_foreground_assert(none, 42, 7));
    }

    fn drain(q: &mut Vec<(u32, Instant)>, select: &mut SelectPending, now: Instant) -> TrayPoll {
        drain_poll_flags(q, select, now)
    }

    #[test]
    fn poll_flushes_an_expired_single_click_and_right_click() {
        let now = Instant::now();
        let window = double_click_window();
        let mut q = vec![
            // Old left click (outside the window) + a fresh right click.
            (NIN_SELECT, now - window - Duration::from_millis(200)),
            (NIN_POPUPMENU, now - Duration::from_millis(10)),
        ];
        let mut select = SelectPending::default();
        let poll = drain(&mut q, &mut select, now);
        assert!(poll.toggle, "expired single click must surface as toggle");
        assert!(poll.right_click, "right-click must surface as right_click");
        assert!(!poll.open_settings);
        assert!(q.is_empty());
    }

    #[test]
    fn poll_within_window_holds_the_single_click() {
        let now = Instant::now();
        let window = double_click_window();
        let mut q = vec![(NIN_SELECT, now - Duration::from_millis(100))];
        let mut select = SelectPending::default();
        let poll = drain(&mut q, &mut select, now);
        // Inside the double-click window the toggle is deferred.
        assert!(!poll.toggle);
        assert!(select.pending);
        // After the window elapses the pending click toggles.
        let poll = drain(&mut Vec::new(), &mut select, now + window + Duration::from_millis(100));
        assert!(poll.toggle);
        assert!(!select.pending);
    }

    #[test]
    fn poll_two_clicks_inside_window_open_settings_without_toggle() {
        let now = Instant::now();
        let mut q = vec![
            (NIN_SELECT, now - Duration::from_millis(200)),
            (NIN_SELECT, now - Duration::from_millis(100)),
        ];
        let mut select = SelectPending::default();
        let poll = drain(&mut q, &mut select, now);
        assert!(poll.open_settings, "double-click must open settings");
        assert!(!poll.toggle, "the pending single toggle is dropped");
        assert!(!poll.right_click);
        assert!(!select.pending);
    }

    #[test]
    fn poll_two_slow_clicks_toggle_twice() {
        let now = Instant::now();
        let window = double_click_window();
        // Two clicks farther apart than the double-click window.
        let mut q = vec![
            (NIN_SELECT, now - window - Duration::from_millis(400)),
            (NIN_SELECT, now - Duration::from_millis(100)),
        ];
        let mut select = SelectPending::default();
        let poll = drain(&mut q, &mut select, now);
        assert!(poll.toggle, "the first (expired) click toggles");
        assert!(!poll.open_settings);
        assert!(select.pending, "the second click waits its own window");
        let poll = drain(&mut Vec::new(), &mut select, now + window + Duration::from_millis(100));
        assert!(poll.toggle, "the second click toggles after its window");
        assert!(!select.pending);
    }
}
