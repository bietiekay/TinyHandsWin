//! Settings-dialog rework verifier (NOT part of the shipped app).
//!
//! `settingsverify.exe open`
//!   Double-clicks the tray icon (env TRAY_X/TRAY_Y, default 1744/24) so the
//!   app opens the settings window, then waits for it to become visible and
//!   prints its screen rect.
//!
//! `settingsverify.exe tab <n>`
//!   Finds the open settings window + its SysTabControl32 child and applies
//!   `TCM_SETCURSEL(n)`. The app polls `TCM_GETCURSEL` each tick and
//!   re-applies per-tab control visibility. Prints the before/after cursel.
//!
//! `settingsverify.exe esc`
//!   Sends a bare Esc. With the pointer active, the app's keyboard hook
//!   swallows it and posts WM_APP_ESC_EXIT (clear ink + deactivate) — the
//!   reliable way to turn the pointer off when the hand overlaps the tray
//!   icon (topmost overlay eats tray clicks on this host).
//!
//! `settingsverify.exe rec`
//!   Finds the toggle "Record: …" button (its text lacks "alt" while the
//!   clear button's has it), clicks it to start the recorder, sends the
//!   chord from env CHORD (e.g. "ctrl,alt,h"), and dumps every child's text
//!   as evidence.
//!
//! Coordinates: this host ignores the coordinate embedded in button events,
//! so we move with a pure `MOUSEEVENTF_MOVE`, verify with `GetCursorPos`,
//! then click in place (see the trayhotkey/clickat probes).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::{TCM_GETCURSEL, TCM_SETCURSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetCursorPos, GetWindowRect, IsWindowVisible,
    SendMessageW,
};

const WM_GETTEXT: u32 = 13;
const WM_GETTEXTLENGTH: u32 = 14;

static FOUND: AtomicUsize = AtomicUsize::new(0);

fn out(msg: &str) {
    println!("{msg}");
}

fn move_and_click(x: i32, y: i32) {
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
        out(&format!("WARNING: cursor at ({},{}) — target ({x},{y})", p.x, p.y));
    }
    let click = |down: bool| {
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
        let _ = SendInput(&[click(true)], std::mem::size_of::<INPUT>() as i32);
        let _ = SendInput(&[click(false)], std::mem::size_of::<INPUT>() as i32);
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
    if n > 0 && String::from_utf16_lossy(&buf[..end]) == "TinyHandsSettings" {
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

fn wait_visible(hwnd: HWND, ms: u64) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    loop {
        let vis = unsafe { IsWindowVisible(hwnd) };
        if vis == BOOL(1) {
            return true;
        }
        if std::time::Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Enumerate all children; return (hwnd, class, text) rows.
fn children_rows(hwnd: HWND) -> Vec<(isize, String, String)> {
    let rows: Mutex<Vec<(isize, String, String)>> = Mutex::new(Vec::new());
    // SAFETY: callback only stores into the mutex Vec (no re-lock inside).
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let out = l.0 as *mut Mutex<Vec<(isize, String, String)>>;
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        let class = String::from_utf16_lossy(&buf[..end]);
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
        let guard = unsafe { (*out).lock() };
        if let Ok(mut v) = guard {
            v.push((h.0 as isize, class, text));
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(cb), LPARAM(&rows as *const _ as isize));
    }
    rows.into_inner().expect("poisoned")
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let tray_x: i32 = std::env::var("TRAY_X").ok().and_then(|s| s.parse().ok()).unwrap_or(1744);
    let tray_y: i32 = std::env::var("TRAY_Y").ok().and_then(|s| s.parse().ok()).unwrap_or(24);

    if arg == "open" {
        // Dismiss any stray tray menu first (Esc is a no-op otherwise).
        key(0x1B, false);
        key(0x1B, true);
        std::thread::sleep(Duration::from_millis(200));

        out(&format!("double-clicking tray at ({tray_x},{tray_y})"));
        move_and_click(tray_x, tray_y);
        std::thread::sleep(Duration::from_millis(90));
        move_and_click(tray_x, tray_y);
        std::thread::sleep(Duration::from_millis(1500));

        let sw = find_settings_window();
        if sw.0.is_null() {
            out("FATAL: no TinyHandsSettings window");
            return;
        }
        if !wait_visible(sw, 3000) {
            out("FATAL: settings window still hidden after double-click");
            return;
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(sw, &mut r) };
        out(&format!(
            "settings window {:08x} visible rect=({},{},{},{}),{}x{}",
            sw.0 as usize,
            r.left,
            r.top,
            r.right,
            r.bottom,
            r.right - r.left,
            r.bottom - r.top
        ));
    } else if arg == "esc" {
        // See the module docs: bare Esc → keyboard hook → WM_APP_ESC_EXIT.
        key(0x1B, false);
        std::thread::sleep(Duration::from_millis(60));
        key(0x1B, true);
        out("esc sent");
    } else if arg == "rec" {
        let target = std::env::var("TARGET").unwrap_or_else(|_| "toggle".to_string());
        let sw = find_settings_window();
        if sw.0.is_null() {
            out("FATAL: no TinyHandsSettings window");
            return;
        }
        let rows = children_rows(sw);
        let mut pick: Option<(isize, String)> = None;
        for (h, c, t) in &rows {
            if c != "Button" || !t.starts_with("Record: ") {
                continue;
            }
            let has_alt = t.to_lowercase().contains("alt");
            let is_target = if target == "clear" {
                has_alt
            } else {
                !has_alt
            };
            if is_target {
                pick = Some((*h, t.clone()));
            }
        }
        let (btn, btn_text) = match pick {
            Some(v) => v,
            None => {
                out(&format!(
                    "FATAL: no toggle Record button (buttons: {:?})",
                    rows
                        .iter()
                        .filter(|(_, c, _)| c == "Button")
                        .map(|(_, _, t)| t.clone())
                        .collect::<Vec<_>>()
                ));
                return;
            }
        };
        out(&format!("toggle recorder button: {btn_text:?}"));
        let btn_hwnd = HWND(btn as *mut core::ffi::c_void);
        let mut br = RECT::default();
        let _ = unsafe { GetWindowRect(btn_hwnd, &mut br) };
        let bcx = (br.left + br.right) / 2;
        let bcy = (br.top + br.bottom) / 2;
        out(&format!("clicking recorder at ({bcx},{bcy})"));
        move_and_click(bcx, bcy);
        std::thread::sleep(Duration::from_millis(400));

        let chord = std::env::var("CHORD").unwrap_or_else(|_| "ctrl,alt,h".to_string());
        let toks: Vec<&str> = chord.split(',').map(str::trim).collect();
        let main_tok = match toks.last() {
            Some(t) => *t,
            None => {
                out("FATAL: CHORD needs a main key");
                return;
            }
        };
        let main_vk = match main_tok.chars().next().unwrap() {
            c if c.is_ascii_alphabetic() => c.to_ascii_uppercase() as u16,
            c if c.is_ascii_digit() => c as u16,
            'F' => 0x70 + main_tok[1..].parse::<u16>().unwrap_or(0),
            _ => {
                out("FATAL: unsupported main key");
                return;
            }
        };
        let mut mods: Vec<u16> = Vec::new();
        for t in &toks {
            match *t {
                "ctrl" => mods.push(0x11),
                "alt" => mods.push(0x12),
                "win" => mods.push(0x5B),
                "shift" => mods.push(0x1A),
                _ => {}
            }
        }
        out(&format!("sending chord {chord}"));
        for vk in mods.iter().chain(std::iter::once(&main_vk)) {
            key(*vk, false);
            std::thread::sleep(Duration::from_millis(40));
        }
        key(main_vk, true);
        std::thread::sleep(Duration::from_millis(40));
        for vk in mods.iter().rev() {
            key(*vk, true);
            std::thread::sleep(Duration::from_millis(40));
        }
        std::thread::sleep(Duration::from_millis(1200));
        out("--- child texts after recording ---");
        for (_, c, t) in children_rows(sw) {
            if !t.is_empty() {
                out(&format!("  [{c}] {t:?}"));
            }
        }
    } else if arg == "tab" {
        let idx: i32 = std::env::args()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let sw = find_settings_window();
        if sw.0.is_null() {
            out("FATAL: no TinyHandsSettings window");
            return;
        }
        let tab = children_rows(sw)
            .iter()
            .find(|(_, c, _)| c == "SysTabControl32")
            .map(|(h, _, _)| *h);
        let tab = match tab {
            Some(t) => t,
            None => {
                out("FATAL: no SysTabControl32 child");
                return;
            }
        };
        let tab_hwnd = HWND(tab as *mut core::ffi::c_void);
        let before = unsafe { SendMessageW(tab_hwnd, TCM_GETCURSEL, None, None) }.0;
        let _ = unsafe { SendMessageW(tab_hwnd, TCM_SETCURSEL, Some(WPARAM(idx as usize)), None) };
        let after = unsafe { SendMessageW(tab_hwnd, TCM_GETCURSEL, None, None) }.0;
        out(&format!("tab cursel {before} → {after} (requested {idx})"));
    } else {
        out("usage: settingsverify.exe open | tab <n> | esc | rec");
    }
}
