//! Empirical test of the host's `PostMessageW` WM_APP-range rejection
//! (NOT part of the shipped app). Posts `0x8001` (WM_APP+1, the
//! classic tray-callback code) and `0x0403` (WM_USER range) to its own
//! message-only window and reports which ones the WndProc actually
//! receives. The shell delivers tray callbacks the same way
//! (`Shell_NotifyIconW` posts `uCallbackMessage` via `PostMessageW`),
//! so this explains whether a `0x8001` tray callback can ever arrive.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, HWND_MESSAGE, MSG, PeekMessageW, PM_REMOVE,
    PostMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

static GOT_8001: AtomicU32 = AtomicU32::new(0);
static GOT_0403: AtomicU32 = AtomicU32::new(0);

extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == 0x8001 {
        GOT_8001.fetch_add(1, Ordering::SeqCst);
        return LRESULT(0);
    }
    if msg == 0x0403 {
        GOT_0403.fetch_add(1, Ordering::SeqCst);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    let module = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }.expect("module handle");
    let instance = HINSTANCE(module.0);
    let class = wide("WmAppTestClass");
    let title = wide("WmAppTest");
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

    // Post both codes from the owning thread and record the results.
    // (windows-rs wraps `PostMessageW` in `Result`; the crate's
    // `GetLastError` is a `WIN32_ERROR`, printed via its code.)
    let r1 = unsafe { PostMessageW(Some(hwnd), 0x8001, WPARAM(0), LPARAM(0)) };
    let e1 = unsafe { GetLastError() };
    let r2 = unsafe { PostMessageW(Some(hwnd), 0x0403, WPARAM(0), LPARAM(0)) };
    let e2 = unsafe { GetLastError() };
    println!(
        "post 0x8001 (WM_APP+1)  -> ok={} last_error={}",
        r1.is_ok(),
        e1.0
    );
    println!(
        "post 0x0403 (WM_USER)  -> ok={} last_error={}",
        r2.is_ok(),
        e2.0
    );

    // Pump for half a second, then report what the WndProc received.
    let end = Instant::now() + Duration::from_millis(500);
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
        "received: 0x8001={}  0x0403={}",
        GOT_8001.load(Ordering::SeqCst),
        GOT_0403.load(Ordering::SeqCst)
    );
}
