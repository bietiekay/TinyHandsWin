//! Multi-chord hotkey pipeline probe (NOT part of the shipped app).
//!
//! Registers several distinct chords (none held by the live app) in this
//! process, sends each via SendInput, and reports which ones produce
//! WM_HOTKEY — isolating whether this host generates hotkey messages for
//! SendInput chords with the Shift modifier at all.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_SHIFT, RegisterHotKey, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, HWND_MESSAGE, MSG, PeekMessageW, PM_REMOVE,
    RegisterClassW, TranslateMessage, WM_HOTKEY, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

static GOT: AtomicU32 = AtomicU32::new(0);
static LAST_ID: AtomicU32 = AtomicU32::new(0);

extern "system" fn proc(_hwnd: HWND, msg: u32, w: WPARAM, _l: LPARAM) -> LRESULT {
    if msg == WM_HOTKEY {
        LAST_ID.store(w.0 as u32, Ordering::SeqCst);
        GOT.fetch_add(1, Ordering::SeqCst);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(_hwnd, msg, w, _l) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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
    std::thread::sleep(Duration::from_millis(40));
}

fn pump_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms as u64);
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
}

/// Send `mods` (ctrl/alt/shift flags) + main key down/up, return true if
/// WM_HOTKEY for `id` arrived within `ms`.
fn try_chord(label: &str, mods: u32, main_vk: u16, id: i32, ms: u64) -> bool {
    GOT.store(0, Ordering::SeqCst);
    if mods & MOD_CONTROL.0 != 0 {
        key(0x11, false);
    }
    if mods & MOD_ALT.0 != 0 {
        key(0x12, false);
    }
    if mods & MOD_SHIFT.0 != 0 {
        key(0x1A, false);
    }
    key(main_vk, false);
    key(main_vk, true);
    if mods & MOD_SHIFT.0 != 0 {
        key(0x1A, true);
    }
    if mods & MOD_ALT.0 != 0 {
        key(0x12, true);
    }
    if mods & MOD_CONTROL.0 != 0 {
        key(0x11, true);
    }
    pump_ms(ms);
    let hit = GOT.load(Ordering::SeqCst) > 0 && LAST_ID.load(Ordering::SeqCst) == id as u32;
    println!(
        "{label}: sent, WM_HOTKEY={hit} (count={} last_id={})",
        GOT.load(Ordering::SeqCst),
        LAST_ID.load(Ordering::SeqCst)
    );
    hit
}

fn main() {
    let module = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }.expect("module handle");
    let instance = HINSTANCE(module.0);
    let class = wide("HotkeyProbe2Class");
    let title = wide("HotkeyProbe2");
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

    // Register three chords the live app does NOT hold.
    let regs: Vec<(&str, i32, u32, u16)> = vec![
        ("Ctrl+Alt+Z  (id 91)", 91, MOD_CONTROL.0 | MOD_ALT.0, 0x5A),
        ("Ctrl+Shift+Z (id 92)", 92, MOD_CONTROL.0 | MOD_SHIFT.0, 0x5A),
        ("Ctrl+Alt+Shift+Z (id 93)", 93, MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0, 0x5A),
    ];
    for (label, id, mods, vk) in &regs {
        let r = unsafe {
            RegisterHotKey(Some(hwnd), *id, HOT_KEY_MODIFIERS(*mods), *vk as u32)
        };
        match &r {
            Ok(()) => println!("register {label}: ok"),
            Err(_) => {
                let e = unsafe { GetLastError() };
                println!("register {label}: FAILED last_error={} — skipping", e.0);
            }
        }
    }
    pump_ms(200); // let registrations settle

    // Fire each; the earlier SendInput of the chord also leaves all
    // modifiers released, so each test starts clean.
    let r1 = try_chord("fire Ctrl+Alt+Z", MOD_CONTROL.0 | MOD_ALT.0, 0x5A, 91, 600);
    pump_ms(300);
    let r2 = try_chord("fire Ctrl+Shift+Z", MOD_CONTROL.0 | MOD_SHIFT.0, 0x5A, 92, 600);
    pump_ms(300);
    let r3 = try_chord(
        "fire Ctrl+Alt+Shift+Z",
        MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0,
        0x5A,
        93,
        600,
    );
    println!(
        "summary: alt={r1} shift={r2} alt+shift={r3}"
    );
}
