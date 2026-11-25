//! Ground-truth probe (NOT part of the shipped app): how does this
//! host's `WH_MOUSE_LL` encode `WM_MOUSEWHEEL`?
//!
//! Installs a `WH_MOUSE_LL`, then a worker thread moves the cursor to
//! the screen center and sends one wheel-down (-120) and one wheel-up
//! (+120) via `SendInput`. The hook prints the raw `wparam` (high/low
//! words) and `MSLLHOOKSTRUCT.mouseData` for each event, which decides
//! where the app's hook reads the wheel delta from.

use std::sync::Mutex;

use windows::Win32::Foundation::LRESULT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, MSLLHOOKSTRUCT, MSG, PeekMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_MOUSEWHEEL, PM_REMOVE,
};

/// Captured wheel events: (wparam, sll.mouseData) per event, in order.
static CAPTURED: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

fn cap() -> std::sync::MutexGuard<'static, Vec<(u32, u32)>> {
    CAPTURED.lock().unwrap_or_else(|p| p.into_inner())
}

unsafe extern "system" fn hook_proc(code: i32, wparam: windows::Win32::Foundation::WPARAM, lparam: windows::Win32::Foundation::LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let sll = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        cap().push((wparam.0 as u32, sll.mouseData));
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn main() {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(700));
        let mk = |dx: i32, dy: i32, data: u32, flags: u32| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data,
                    dwExtraInfo: 0,
                    time: 0,
                    dwFlags: MOUSE_EVENT_FLAGS(flags),
                },
            },
        };
        let mv = mk(
            32767,
            20000,
            0,
            MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0 | MOUSEEVENTF_MOVE.0,
        );
        unsafe {
            let _ = SendInput(&[mv], std::mem::size_of::<INPUT>() as i32);
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        let down = mk(0, 0, 0xFF80_0000, MOUSEEVENTF_WHEEL.0);
        unsafe {
            let _ = SendInput(&[down], std::mem::size_of::<INPUT>() as i32);
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        let up = mk(0, 0, 0x0000_0078, MOUSEEVENTF_WHEEL.0);
        unsafe {
            let _ = SendInput(&[up], std::mem::size_of::<INPUT>() as i32);
        }
    });

    let hk = unsafe {
        SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), None, 0)
    };
    let hk = match hk {
        Ok(h) => h,
        Err(e) => {
            println!("FATAL: SetWindowsHookExW failed: {e}");
            std::process::exit(1);
        }
    };

    let start = std::time::Instant::now();
    let mut n = 0;
    while n < 2 && start.elapsed().as_secs() < 8 {
        let mut m = MSG::default();
        while unsafe {
            PeekMessageW(std::ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE)
        }
        .into()
        {
            unsafe {
                let _ = TranslateMessage(std::ptr::addr_of!(m));
                let _ = DispatchMessageW(std::ptr::addr_of!(m));
            }
        }
        n = cap().len();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let rows = cap().clone();
    if rows.is_empty() {
        println!("NO WHEEL CAPTURED (8 s timeout)");
    }
    for (i, (wp, md)) in rows.iter().enumerate() {
        println!(
            "event{i}: wparam={wp:08x}  sll.mouseData={md:08x}  (md hi as i16 = {}, md lo as i16 = {})",
            (md >> 16) as u16 as i16,
            (md & 0xFFFF) as u16 as i16
        );
    }
    unsafe {
        let _ = UnhookWindowsHookEx(hk);
    }
    std::hint::black_box(());
}
