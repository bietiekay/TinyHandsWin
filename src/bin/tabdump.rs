//! Live tab-state dump for the running app's settings window
//! (NOT part of the shipped app). Reads `TCM_GETCURSEL` and the
//! visibility of every child, without touching the app otherwise.

use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::TCM_GETCURSEL;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, IsWindowVisible, SendMessageW,
};

const WM_GETTEXT: u32 = 13;
const WM_GETTEXTLENGTH: u32 = 14;

static FOUND: AtomicUsize = AtomicUsize::new(0);

fn out(msg: &str) {
    println!("{msg}");
}

extern "system" fn find_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    let end = (n as usize).min(buf.len());
    if n > 0 && String::from_utf16_lossy(&buf[..end]) == "TinyHandsSettings" {
        FOUND.store(hwnd.0 as usize, Ordering::Relaxed);
    }
    BOOL(1)
}

fn main() {
    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(0));
    }
    let sw = HWND(FOUND.load(Ordering::Relaxed) as *mut core::ffi::c_void);
    if sw.0.is_null() {
        out("FATAL: no TinyHandsSettings window");
        return;
    }
    let top_vis = unsafe { IsWindowVisible(sw) } == BOOL(1);
    out(&format!("settings window {:08x} top-level visible={top_vis}", sw.0 as usize));

    // Find the tab control.
    static TAB: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn tab_cb(h: HWND, _l: LPARAM) -> BOOL {
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        if n > 0 && String::from_utf16_lossy(&buf[..end]) == "SysTabControl32" {
            TAB.store(h.0 as usize, Ordering::Relaxed);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(Some(sw), Some(tab_cb), LPARAM(0));
    }
    let tab = HWND(TAB.load(Ordering::Relaxed) as *mut core::ffi::c_void);
    let cursel = unsafe { SendMessageW(tab, TCM_GETCURSEL, None, None) }.0 as i32;
    out(&format!("tab control {:08x} cursel={cursel}", tab.0 as usize));

    // Dump children with visibility.
    static ROWS: std::sync::Mutex<Vec<(usize, String, String, bool)>> =
        std::sync::Mutex::new(Vec::new());
    let mut guard = ROWS.lock().expect("poisoned");
    unsafe extern "system" fn row_cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(usize, String, String, bool)>);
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
            text = String::from_utf16_lossy(&tb).trim_end_matches('\0').to_string();
        }
        let vis = unsafe { IsWindowVisible(h) } == BOOL(1);
        v.push((h.0 as usize, class, text, vis));
        BOOL(1)
    }
    let slot: *mut Vec<(usize, String, String, bool)> = guard.as_mut();
    unsafe {
        let _ = EnumChildWindows(Some(sw), Some(row_cb), LPARAM(slot as isize));
    }
    for (h, c, t, vis) in guard.iter() {
        if !t.is_empty() || *c == "SysTabControl32" {
            out(&format!("  {:08x} [{c}] vis={vis} {t:?}", h));
        }
    }
    out("done");
}
