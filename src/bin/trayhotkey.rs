//! Live end-to-end shortcut-configuration probe (NOT part of the
//! shipped app).
//!
//! Verifies the reworked settings dialog in the REAL app:
//!
//! 1. Double-clicks the TinyHands tray icon (session-fixed coords,
//!    verified by tray screenshot) → the app opens the settings
//!    window.
//! 2. Finds the settings window by class, then the `SysTabControl32`
//!    child; `TCM_SETCURSEL(3)` selects the Hotkeys tab (the app
//!    polls `TCM_GETCURSEL` and re-applies the per-tab visibility).
//! 3. Finds the "Record: …" toggle button by text, left-clicks its
//!    center → the recorder starts.
//! 4. Sends a Ctrl+Shift+Y chord via SendInput.
//! 5. Re-reads every child's text: the button must now say
//!    "Record: Ctrl+Shift+Y" (the app drained the change,
//!    re-registered the hotkey and updated the window).
//!
//! Run with the app already started: `cargo run --release --bin trayhotkey`
//! Env: `TRAY_X`/`TRAY_Y` = tray icon position (default 1795/21).

use std::time::Duration;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, INPUT, INPUT_0, INPUT_KEYBOARD,
    INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput,
    VIRTUAL_KEY,
};
use windows::Win32::UI::Controls::{TCM_GETCURSEL, TCM_SETCURSEL};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetCursorPos, GetWindowRect, IsWindowVisible,
    SendMessageW,
};

const WM_GETTEXT: u32 = 13;
const WM_GETTEXTLENGTH: u32 = 14;

use std::sync::atomic::{AtomicUsize, Ordering};

static FOUND: AtomicUsize = AtomicUsize::new(0);

fn nul_take(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn out(msg: &str) {
    println!("{msg}");
}

fn mouse_click(x: i32, y: i32) {
    // This host ignores the coordinates embedded in button events
    // (empirical: `movetest.rs`) — only a pure `MOUSEEVENTF_MOVE`
    // event moves the cursor. So: move, verify, then click in place.
    let nx = x * 65535 / 1919;
    let ny = y * 65535 / 1079;
    let mv = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwExtraInfo: 0,
                time: 0,
                dwFlags: MOUSE_EVENT_FLAGS(
                    MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0 | MOUSEEVENTF_MOVE.0,
                ),
            },
        },
    };
    let n = unsafe { SendInput(&[mv], std::mem::size_of::<INPUT>() as i32) };
    if n != 1 {
        out(&format!("FATAL: SendInput move returned {n}"));
        std::process::exit(1);
    }
    std::thread::sleep(Duration::from_millis(50));
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    if p.x != x || p.y != y {
        out(&format!(
            "WARNING: cursor at ({},{}) — target was ({x},{y})",
            p.x, p.y
        ));
    }
    let mk = |down: bool| {
        let flag = if down {
            MOUSEEVENTF_LEFTDOWN.0
        } else {
            MOUSEEVENTF_LEFTUP.0
        };
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwExtraInfo: 0,
                    time: 0,
                    dwFlags: MOUSE_EVENT_FLAGS(flag),
                },
            },
        }
    };
    unsafe {
        let _ = SendInput(&[mk(true)], std::mem::size_of::<INPUT>() as i32);
        let _ = SendInput(&[mk(false)], std::mem::size_of::<INPUT>() as i32);
    }
}

fn key(vk: u16, up: bool) {
    let flags = if up { KEYEVENTF_KEYUP.0 } else { 0 };
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(flags),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
    }
}

// SAFETY: reads only the class name.
extern "system" fn find_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    let end = (n as usize).min(buf.len());
    if n > 0 && nul_take(&buf[..end]) == "TinyHandsSettings" {
        FOUND.store(hwnd.0 as usize, Ordering::Relaxed);
    }
    BOOL(1)
}

fn find_settings_window() -> HWND {
    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(0));
    }
    HWND(FOUND.load(Ordering::Relaxed) as *mut core::ffi::c_void)
}

/// Enumerate children; return (hwnd, class, text) rows.
fn children(hwnd: HWND) -> Vec<(HWND, String, String)> {
    static ROWS: std::sync::Mutex<Vec<(usize, String, String)>> =
        std::sync::Mutex::new(Vec::new());
    let mut guard = ROWS.lock().expect("poisoned");
    guard.clear();
    // SAFETY: rows are collected into the Vec `guard` owns; the guard
    // stays held for the whole enumeration (the callback never locks
    // ROWS again).
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let out = l.0 as *mut Vec<(usize, String, String)>;
        let v = &mut *out;
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        let class = if n > 0 {
            String::from_utf16_lossy(&buf[..end])
        } else {
            String::new()
        };
        let len = unsafe { SendMessageW(h, WM_GETTEXTLENGTH, None, None) }.0 as i32;
        let mut text = String::new();
        if len > 0 {
            let mut tb = vec![0u16; len as usize + 1];
            unsafe {
                let _ = SendMessageW(
                    h,
                    WM_GETTEXT,
                    Some(WPARAM(tb.len())),
                    Some(LPARAM(tb.as_mut_ptr() as isize)),
                );
            }
            text = String::from_utf16_lossy(&tb);
        }
        v.push((h.0 as usize, class, text));
        BOOL(1)
    }
    let slot: *mut Vec<(usize, String, String)> = guard.as_mut();
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(cb), LPARAM(slot as isize));
    }
    guard
        .iter()
        .map(|(h, c, t)| (HWND(*h as *mut core::ffi::c_void), c.clone(), t.clone()))
        .collect()
}

fn main() {
    let tray_x: i32 = std::env::var("TRAY_X").ok().and_then(|s| s.parse().ok()).unwrap_or(1795);
    let tray_y: i32 = std::env::var("TRAY_Y").ok().and_then(|s| s.parse().ok()).unwrap_or(24);

    out(&format!("=== trayhotkey probe === tray icon ~({tray_x},{tray_y})"));

    // 0. Dismiss any leftover tray menu (Esc is a no-op otherwise;
    //    the pointer is off by default, so no in-app handler fires).
    key(0x1B, false);
    key(0x1B, true);
    std::thread::sleep(Duration::from_millis(300));

    // 1. Double-click the tray icon (the app opens settings on a
    //    double-click; a single click would only toggle the pointer).
    //    Retry once in case the first pair was swallowed.
    mouse_click(tray_x, tray_y);
    std::thread::sleep(Duration::from_millis(90));
    mouse_click(tray_x, tray_y);
    out("double-click sent; waiting for the settings window…");
    std::thread::sleep(Duration::from_millis(1500));

    let mut sw = find_settings_window();
    if sw.0.is_null() {
        out("no settings window yet — retrying the double-click");
        mouse_click(tray_x, tray_y);
        std::thread::sleep(Duration::from_millis(90));
        mouse_click(tray_x, tray_y);
        std::thread::sleep(Duration::from_millis(1500));
        sw = find_settings_window();
    }
    if sw.0.is_null() {
        out("FATAL: no TinyHandsSettings window found");
        return;
    }
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(sw, &mut r) };
    out(&format!("settings window {:08x} rect=({},{},{},{}),{}x{}",
        sw.0 as usize, r.left, r.top, r.right, r.bottom,
        r.right - r.left, r.bottom - r.top));

    // 2. Switch to the Hotkeys tab (index 3). `TCM_GETITEMRECT`
    //    returns zeros in this session, but `TCM_SETCURSEL` is
    //    honored — and the app polls `TCM_GETCURSEL` and re-applies
    //    per-tab visibility on change, so the controls follow.
    let kids = children(sw);
    let tab = kids.iter().find(|(_, c, _)| c == "SysTabControl32").map(|(h, _, _)| *h);
    let tab = match tab {
        Some(t) => t,
        None => {
            out("FATAL: no SysTabControl32 child");
            return;
        }
    };
    let before = unsafe { SendMessageW(tab, TCM_GETCURSEL, None, None) }.0;
    let _ = unsafe { SendMessageW(tab, TCM_SETCURSEL, Some(WPARAM(3)), None) };
    let after = unsafe { SendMessageW(tab, TCM_GETCURSEL, None, None) }.0;
    out(&format!("tab cursel {before} → {after}"));
    std::thread::sleep(Duration::from_millis(700));

    // 3. Find the visible toggle "Record: …" button and click it.
    let kids = children(sw);
    let mut rec: Option<(HWND, String)> = None;
    for (h, c, t) in &kids {
        if c == "Button" && t.trim_end_matches('\0').starts_with("Record: ") {
            let vis = unsafe { IsWindowVisible(*h) } == BOOL(1);
            if vis {
                rec = Some((*h, t.clone()));
                break;
            }
        }
    }
    let (rec_btn, rec_text) = match rec {
        Some(v) => v,
        None => {
            out(&format!(
                "FATAL: no visible 'Record: …' button (buttons: {:?})",
                kids.iter().filter(|(_, c, _)| c == "Button")
                    .map(|(_, _, t)| t.as_str()).collect::<Vec<_>>()
            ));
            return;
        }
    };
    out(&format!("found recorder button: {rec_text:?}"));
    let mut br = RECT::default();
    let _ = unsafe { GetWindowRect(rec_btn, &mut br) };
    let bcx = (br.left + br.right) / 2;
    let bcy = (br.top + br.bottom) / 2;
    out(&format!("clicking recorder at ({bcx},{bcy})"));
    mouse_click(bcx, bcy);
    std::thread::sleep(Duration::from_millis(500));

    // 4. Send the chord Ctrl+Shift+Y (downs, then ups).
    out("sending chord Ctrl+Shift+Y");
    key(0x11, false); // Ctrl down
    std::thread::sleep(Duration::from_millis(40));
    key(0x10, false); // Shift down
    std::thread::sleep(Duration::from_millis(40));
    key(0x59, false); // Y down
    std::thread::sleep(Duration::from_millis(40));
    key(0x59, true);  // Y up
    std::thread::sleep(Duration::from_millis(40));
    key(0x10, true);  // Shift up
    std::thread::sleep(Duration::from_millis(40));
    key(0x11, true);  // Ctrl up
    std::thread::sleep(Duration::from_millis(1500));

    // 5. Re-read all child texts.
    out("--- child texts after recording ---");
    for (h, c, t) in &children(sw) {
        if !t.is_empty() {
            out(&format!("  {:08x} [{}] {t:?}", h.0 as usize, c));
        }
    }
    out("probe done");
}
