//! Final visual proof for the tab-text fix (NOT part of the shipped app).
//!
//! The probe3 matrix proved at process level that the crate 7-field
//! `TCITEMW` insert survives (mode C) while the classic-struct cch>0
//! variants crash (A, D) — but its windows sat in the occluded left
//! screen region, so the screenshots were useless. This probe places
//! TWO tab controls in the known-good, unoccluded region at
//! (730,325) — the same spot the settings dialog itself opens:
//!
//! - Tab control 1 (top): 7 items inserted with the crate 7-field
//!   `TCITEMW` (`cchTextMax = len`) — the proposed fix.
//! - Tab control 2 (bottom): 7 items inserted exactly like the app
//!   does today (classic 5-field struct, `cch = 0`) — the baseline.
//!
//! One screen capture settles it visually: top tabs show labels,
//! bottom tabs stay blank.
//!
//! Run: `cargo run --release --bin settingsprobe4`
//! Env: `PROBE_SECS` = hold time (default 120).

use std::ptr;
use std::time::{Duration, Instant};

use windows::core::{PWSTR, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, INITCOMMONCONTROLSEX_ICC, InitCommonControlsEx,
    TCM_INSERTITEMW, TAB_CONTROL_ITEM_STATE, TCIF_TEXT, TCITEMW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetWindowRect, MSG, PeekMessageW,
    PM_REMOVE, RegisterClassW, SendMessageW, ShowWindow, SW_SHOWNORMAL, TranslateMessage,
    WS_CHILD, WS_OVERLAPPED, WS_VISIBLE, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

const TCIF_TEXT_CLASSIC: u32 = 1;

#[repr(C)]
#[derive(Default)]
struct TcItemWClassic {
    mask: u32,
    i_image: i32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_item_data: i32,
}

const LABELS: [&str; 7] = [
    "Pointer", "Ink", "Sound", "Hotkeys", "Toolbar", "Hands", "General",
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// SAFETY: trivial window proc; forwards everything.
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn pump(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        let mut m = MSG::default();
        if unsafe { PeekMessageW(ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.into() {
            unsafe {
                let _ = TranslateMessage(ptr::addr_of!(m));
                let _ = DispatchMessageW(ptr::addr_of!(m));
            }
        } else {
            std::thread::sleep(Duration::from_millis(16));
        }
    }
}

/// Insert one item with the crate 7-field `TCITEMW` (the proposed fix).
fn insert_crate(tab: HWND, idx: u32, text: &str) {
    let mut t = wide(text);
    let item = TCITEMW {
        mask: TCIF_TEXT,
        dwState: TAB_CONTROL_ITEM_STATE(0),
        dwStateMask: TAB_CONTROL_ITEM_STATE(0),
        pszText: PWSTR(t.as_mut_ptr()),
        cchTextMax: text.len() as i32,
        iImage: 0,
        lParam: LPARAM(0),
    };
    unsafe {
        let _ = SendMessageW(
            tab,
            TCM_INSERTITEMW,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

/// Insert one item the way the app does today (classic, cch = 0).
fn insert_classic(tab: HWND, idx: u32, text: &str) {
    let mut t = wide(text);
    let item = TcItemWClassic {
        mask: TCIF_TEXT_CLASSIC,
        psz_text: t.as_mut_ptr(),
        cch_text_max: 0,
        ..Default::default()
    };
    unsafe {
        let _ = SendMessageW(
            tab,
            TCM_INSERTITEMW,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

fn main() {
    let hold_secs: u64 = std::env::var("PROBE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(120);

    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: INITCOMMONCONTROLSEX_ICC(ICC_TAB_CLASSES.0),
    };
    unsafe {
        let _ = InitCommonControlsEx(std::ptr::addr_of!(icc));
    }

    let instance = unsafe { GetModuleHandleW(PCWSTR(ptr::null())) }.unwrap();
    let instance = HINSTANCE(instance.0);
    let class = wide("Probe4Window");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(wnd_proc);
    wc.hInstance = instance;
    wc.lpszClassName = PCWSTR(class.as_ptr());
    unsafe {
        let atom = RegisterClassW(std::ptr::addr_of!(wc));
        assert!(atom != 0, "RegisterClassW failed");
    }

    // Known-good unoccluded region (same spot as the settings dialog).
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(wide("probe4: crate-insert top, classic cch=0 bottom").as_ptr()),
            WS_OVERLAPPED,
            730,
            325,
            440,
            150,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .expect("CreateWindowExW (probe4)");

    let tab1 = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("SysTabControl32").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x1004),
            8,
            6,
            424,
            32,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .expect("tab1");

    let tab2 = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("SysTabControl32").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x1004),
            8,
            48,
            424,
            32,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .expect("tab2");

    for (i, label) in LABELS.iter().enumerate() {
        insert_crate(tab1, i as u32, label);
        insert_classic(tab2, i as u32, label);
    }

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    }
    pump(600);

    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    println!(
        "RECT4: {} {} {} {}",
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top
    );
    println!("HOLD4: {hold_secs} s…");
    pump(hold_secs * 1000);
    println!("probe4 done");
}
