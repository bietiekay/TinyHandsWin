//! Hotkey ownership + delivery probe (NOT part of the shipped app).
//!
//! 1. Tries to `RegisterHotKey` the app's current toggle chord
//!    (Ctrl+Shift+Y, id 77) in this process:
//!    - fails with 1409 → the live app still owns the chord;
//!    - succeeds → the app is NOT holding it (registration lost).
//! 2. If this process owns it, sends the chord via SendInput and pumps
//!    for a second, reporting whether WM_HOTKEY(77) actually arrives —
//!    validating the host's SendInput→WM_HOTKEY pipeline for this chord.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    MOD_CONTROL, MOD_SHIFT, RegisterHotKey, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, HWND_MESSAGE, MSG, PeekMessageW,
    PM_REMOVE, RegisterClassW, TranslateMessage, WM_HOTKEY, WINDOW_EX_STYLE, WINDOW_STYLE,
    WNDCLASSW,
};

static GOT_HOTKEY: AtomicU32 = AtomicU32::new(0);

extern "system" fn proc(_hwnd: HWND, msg: u32, w: WPARAM, _l: LPARAM) -> LRESULT {
    if msg == WM_HOTKEY && w.0 as i32 == 77 {
        GOT_HOTKEY.fetch_add(1, Ordering::SeqCst);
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
    let class = wide("HotkeyProbeClass");
    let title = wide("HotkeyProbe");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = instance;
    wc.lpszClassName = PCWSTR(class.as_ptr());
    let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
    assert!(atom != 0, "RegisterClassW failed");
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
    .expect("CreateWindowExW failed");

    let r = unsafe {
        RegisterHotKey(
            Some(hwnd),
            77,
            windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS(
                (MOD_CONTROL.0 | MOD_SHIFT.0) as _,
            ),
            0x59, // VK_Y
        )
    };
    match &r {
        Ok(()) => println!("register Ctrl+Shift+Y (id 77): OK — probe owns the chord"),
        Err(_) => {
            let e = unsafe { GetLastError() };
            println!(
                "register Ctrl+Shift+Y (id 77): FAILED last_error={} (1409 = already registered by another app/thread)",
                e.0
            );
            return;
        }
    }

    // Send the chord: Ctrl down, Shift down, Y down, Y up, Shift up, Ctrl up.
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
        unsafe { SendInput(&[inp], std::mem::size_of::<INPUT>() as i32) }
    };
    key(0x11, false);
    std::thread::sleep(Duration::from_millis(40));
    key(0x1A, false);
    std::thread::sleep(Duration::from_millis(40));
    key(0x59, false);
    std::thread::sleep(Duration::from_millis(40));
    key(0x59, true);
    std::thread::sleep(Duration::from_millis(40));
    key(0x1A, true);
    std::thread::sleep(Duration::from_millis(40));
    key(0x11, true);
    println!("chord sent; pumping for 1500 ms…");

    let end = Instant::now() + Duration::from_millis(1500);
    let mut m = MSG::default();
    while Instant::now() < end {
        while unsafe { PeekMessageW(std::ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.into() {
            unsafe {
                let _ = TranslateMessage(std::ptr::addr_of!(m));
                DispatchMessageW(std::ptr::addr_of!(m));
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    println!(
        "WM_HOTKEY(77) received: {}",
        GOT_HOTKEY.load(Ordering::SeqCst)
    );
}
