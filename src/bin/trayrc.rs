//! Simulate a left/right click at a tray icon (screen coords) and report
//! whether the app's context menu window (#32768) appears, its rect and
//! the owning process id.
//!
//! Usage:
//!   trayrc <x> <y> <r|l|m> [--click-item | --last-item]
//!     r = right button (default), l = left button, m = move only
//!     --click-item (right mode only): once the menu window is visible,
//!     left-click its first item (menu top-centre) to exercise the
//!     selection path.
//!     --last-item (right mode only): left-click the last menu item
//!     (bottom-centre, e.g. "Quit") instead.
//!   trayrc k <vk>
//!     Send one key down+up with virtual-key code `<vk>` (default 27 =
//!     Esc) to close popups / flyouts between probes.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEINPUT,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible,
};
use windows::core::BOOL;

static MENU_RECT: Mutex<Option<RECT>> = Mutex::new(None);
static MENU_PID: AtomicU32 = AtomicU32::new(0);
static MENU_FOUND: AtomicBool = AtomicBool::new(false);

/// Find the first visible `#32768` menu window; record rect + owner pid.
unsafe extern "system" fn enum_menu(hwnd: HWND, _l: LPARAM) -> BOOL {
    if MENU_FOUND.load(Ordering::SeqCst) {
        return BOOL(0);
    }
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf[..]);
    if n > 0 {
        let name = String::from_utf16_lossy(&buf[..n as usize]);
        if name == "#32768" && IsWindowVisible(hwnd).as_bool() {
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() {
                *MENU_RECT.lock().unwrap() = Some(r);
                let mut pid: u32 = 0;
                let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
                MENU_PID.store(pid, Ordering::SeqCst);
                MENU_FOUND.store(true, Ordering::SeqCst);
                return BOOL(0);
            }
        }
    }
    BOOL(1)
}

fn press(flags: MOUSE_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

/// One key down+up (the default Esc closes stray flyouts / popups).
fn press_key(vk: i32) {
    let vk = VIRTUAL_KEY(vk as u16);
    tinyhands_win::e2e::send_key(vk, true);
    std::thread::sleep(std::time::Duration::from_millis(80));
    tinyhands_win::e2e::send_key(vk, false);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("k") {
        let vk = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(27);
        press_key(vk);
        println!("sent key down+up vk={}", vk);
        return;
    }
    let x = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1763.0);
    let y = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(24.0);
    let mode = args.get(3).map(|s| s.as_str()).unwrap_or("r");
    let right = mode == "r";
    let move_only = mode == "m";
    let click_item = args.iter().any(|a| a == "--click-item");
    let last_item = args.iter().any(|a| a == "--last-item");
    let sleep =
        |ms: u64| std::thread::sleep(std::time::Duration::from_millis(ms));

    tinyhands_win::e2e::send_mouse_move(x, y);
    sleep(300);
    if move_only {
        println!("moved cursor to ({},{}); no click sent", x, y);
        return;
    }
    if right {
        press(MOUSEEVENTF_RIGHTDOWN);
        sleep(120);
        press(MOUSEEVENTF_RIGHTUP);
    } else {
        press(MOUSEEVENTF_LEFTDOWN);
        sleep(120);
        press(MOUSEEVENTF_LEFTUP);
    }
    let mut found = false;
    for _ in 0..20 {
        unsafe {
            let _ = EnumWindows(Some(enum_menu), LPARAM(0));
        }
        if MENU_FOUND.load(Ordering::SeqCst) {
            found = true;
            break;
        }
        sleep(250);
    }
    if right {
        println!(
            "right-click at ({},{}): menu visible={} owner_pid={}",
            x,
            y,
            found,
            MENU_PID.load(Ordering::SeqCst)
        );
        if let Some(r) = *MENU_RECT.lock().unwrap() {
            println!(
                "menu rect=({},{},{},{})",
                r.left, r.top, r.right, r.bottom
            );
        }
        if found && (click_item || last_item) {
            let r = MENU_RECT.lock().unwrap().clone().unwrap();
            let cx = (r.left + r.right) / 2;
            let cy = if last_item { r.bottom - 14 } else { r.top + 20 };
            sleep(200);
            tinyhands_win::e2e::send_mouse_move(cx as f32, cy as f32);
            sleep(200);
            press(MOUSEEVENTF_LEFTDOWN);
            sleep(120);
            press(MOUSEEVENTF_LEFTUP);
            println!(
                "clicked {} menu item at ({},{})",
                if last_item { "last" } else { "first" },
                cx,
                cy
            );
        }
    } else {
        println!("left-click sent at ({},{})", x, y);
    }
}
