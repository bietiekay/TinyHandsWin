//! Hotkey registration probe (NOT part of the shipped app).
//!
//! Replicates e2e step 11 in isolation: create a hidden WS_POPUP window the
//! way `App::new` does, then `RegisterHotKey` the app's default chords
//! (Ctrl+Alt+H / Ctrl+Alt+X) and report success or the Win32 error code.
//! (1409 = ERROR_HOTKEY_ALREADY_REGISTERED → another app owns the chord.)
//! If registration succeeds, fires the chord via SendInput and reports
//! whether WM_HOTKEY arrives at the window.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, RegisterHotKey, SendInput, UnregisterHotKey,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, MSG, PeekMessageW, PM_REMOVE,
    RegisterClassW, TranslateMessage, WM_HOTKEY, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

static GOT: AtomicU32 = AtomicU32::new(0);

extern "system" fn proc(_hwnd: HWND, msg: u32, w: WPARAM, _l: LPARAM) -> LRESULT {
    if msg == WM_HOTKEY {
        GOT.fetch_add(1, Ordering::SeqCst);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(_hwnd, msg, w, _l) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    let module = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }.expect("module handle");
    let instance = HINSTANCE(module.0);
    let class = wide("HotkeyRegProbeClass");
    let title = wide("HotkeyRegProbe (hidden)");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = instance;
    wc.lpszClassName = PCWSTR(class.as_ptr());
    let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
    assert!(atom != 0, "RegisterClassW failed");
    // Same window shape as app.rs `main_hwnd`: hidden WS_POPUP.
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
            None,
            None,
            Some(instance),
            None,
        )
    }
    .expect("CreateWindowExW failed");

    let mods = (MOD_CONTROL.0 | MOD_ALT.0) as u32;
    for (label, id, vk) in [("Ctrl+Alt+H (id 1)", 1i32, 0x48u32), ("Ctrl+Alt+X (id 2)", 2, 0x58)] {
        let r = unsafe { RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(mods), vk) };
        match &r {
            Ok(()) => println!("register {label}: OK"),
            Err(_) => {
                let e = unsafe { GetLastError() };
                println!(
                    "register {label}: FAILED last_error={} (1409=chord taken, 87=bad param, 1408/1409 hotkey range)",
                    e.0
                );
                if e.0 != 1409 {
                    unsafe { UnregisterHotKey(Some(hwnd), id) };
                }
            }
        }
    }

    // Fire Ctrl+Alt+H and see if WM_HOTKEY arrives.
    let key = |vk: u16, up: bool| {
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
        unsafe { SendInput(&[inp], std::mem::size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(40));
    };
    key(0x11, false);
    key(0x12, false);
    key(0x48, false);
    key(0x48, true);
    key(0x12, true);
    key(0x11, true);
    println!("chord Ctrl+Alt+H sent; pumping 1500 ms…");
    let end = Instant::now() + Duration::from_millis(1500);
    let mut m = MSG::default();
    while Instant::now() < end {
        while unsafe { PeekMessageW(std::ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.into() {
            unsafe {
                let _ = TranslateMessage(std::ptr::addr_of!(m));
                let _ = DispatchMessageW(std::ptr::addr_of!(m));
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("WM_HOTKEY received: {}", GOT.load(Ordering::SeqCst));
}
