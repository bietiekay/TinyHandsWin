//! Tab-text strategy matrix (NOT part of the shipped app).
//!
//! The app's tab inserts use the classic 5-field `TCITEMW` with
//! `cch_text_max = 0` → labels render blank (probe screenshots) and
//! read back empty. Inserting with `cch > 0` CRASHES this session's
//! comctl32 (settingsprobe2 died with an AV on the first cch>0
//! insert). So: which API path stores tab text at all?
//!
//! Each mode runs in its OWN process (crash isolation) with its own
//! window position, one tab item per tab control; the window TITLE
//! names the mode. A single screenshot after launch captures every
//! SURVIVING window; crashed modes simply have no window.
//!
//! - A: classic insert cch=0, then TCM_SETITEMW (classic struct, cch=len)
//! - B: classic insert cch=0, then TCM_SETITEMW (crate 7-field TCITEMW)
//! - C: insert with the crate 7-field TCITEMW directly (cch=len)
//! - D: classic insert with cch=len (isolate the cch>0 crash)
//! - E: classic insert cch=0 (baseline — expected: survives, blank)
//!
//! Run: `MODE=A cargo run --release --bin settingsprobe3` (etc.)
//! Env: `PROBE_SECS` = hold time (default 60).

use std::ptr;
use std::time::{Duration, Instant};

use windows::core::{PWSTR, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, INITCOMMONCONTROLSEX_ICC, InitCommonControlsEx,
    TCM_INSERTITEMW, TCM_SETITEMW, TAB_CONTROL_ITEM_STATE, TCIF_TEXT,
    TCITEMW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetWindowRect, MSG, PeekMessageW,
    PM_REMOVE, RegisterClassW, SendMessageW, ShowWindow, SW_SHOWNORMAL, TranslateMessage,
    WS_CHILD, WS_OVERLAPPED, WS_VISIBLE, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

const TCIF_TEXT_CLASSIC: u32 = 1;
const TCW: i32 = 460;
const TH: i32 = 120;

#[repr(C)]
#[derive(Default)]
struct TcItemWClassic {
    mask: u32,
    i_image: i32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_item_data: i32,
}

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

fn insert_classic(tab: HWND, idx: u32, text: &str, cch: i32) {
    let mut t = wide(text);
    let item = TcItemWClassic {
        mask: TCIF_TEXT_CLASSIC,
        psz_text: t.as_mut_ptr(),
        cch_text_max: cch,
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

fn setitem_classic(tab: HWND, idx: u32, text: &str, cch: i32) {
    let mut t = wide(text);
    let item = TcItemWClassic {
        mask: TCIF_TEXT_CLASSIC,
        psz_text: t.as_mut_ptr(),
        cch_text_max: cch,
        ..Default::default()
    };
    unsafe {
        let _ = SendMessageW(
            tab,
            TCM_SETITEMW,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

/// Insert (or set) one item with the crate's 7-field `TCITEMW`.
fn item_crate(tab: HWND, msg: u32, idx: u32, text: &str, cch: i32) {
    let mut t = wide(text);
    let item = TCITEMW {
        mask: TCIF_TEXT,
        dwState: TAB_CONTROL_ITEM_STATE(0),
        dwStateMask: TAB_CONTROL_ITEM_STATE(0),
        pszText: PWSTR(t.as_mut_ptr()),
        cchTextMax: cch,
        iImage: 0,
        lParam: LPARAM(0),
    };
    unsafe {
        let _ = SendMessageW(
            tab,
            msg,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

fn main() {
    let mode = std::env::var("MODE").unwrap_or_else(|_| "E".into());
    let hold_secs: u64 = std::env::var("PROBE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);

    let (x, y, title) = match mode.as_str() {
        "A" => (60i32, 200i32, "probe3 A: cch=0 + SETITEMW classic"),
        "B" => (600i32, 200i32, "probe3 B: cch=0 + SETITEMW crate"),
        "C" => (60i32, 500i32, "probe3 C: insert crate TCITEMW cch=len"),
        "D" => (600i32, 500i32, "probe3 D: classic insert cch=len"),
        _ => (60i32, 800i32, "probe3 E: classic insert cch=0 (baseline)"),
    };
    println!("MODE {mode} starting");

    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: INITCOMMONCONTROLSEX_ICC(ICC_TAB_CLASSES.0),
    };
    unsafe {
        let _ = InitCommonControlsEx(std::ptr::addr_of!(icc));
    }

    let instance = unsafe { GetModuleHandleW(PCWSTR(ptr::null())) }.unwrap();
    let instance = HINSTANCE(instance.0);
    let class = wide("Probe3Window");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(wnd_proc);
    wc.hInstance = instance;
    wc.lpszClassName = PCWSTR(class.as_ptr());
    unsafe {
        let atom = RegisterClassW(std::ptr::addr_of!(wc));
        if atom == 0 {
            eprintln!("MODE {mode}: RegisterClassW failed");
            std::process::exit(2);
        }
    }
    println!("MODE {mode}: class registered");

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(wide(title).as_ptr()),
            WS_OVERLAPPED,
            x,
            y,
            TCW,
            TH,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .unwrap_or_else(|e| {
        eprintln!("MODE {mode}: CreateWindowExW failed: {e:?}");
        std::process::exit(3);
    });

    let tab = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("SysTabControl32").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x1004),
            8,
            6,
            TCW - 16,
            32,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .unwrap_or_else(|e| {
        eprintln!("MODE {mode}: tab CreateWindowExW failed: {e:?}");
        std::process::exit(4);
    });
    println!("MODE {mode}: tab created, inserting…");

    match mode.as_str() {
        "A" => {
            insert_classic(tab, 0, "A", 0);
            setitem_classic(tab, 0, "A", 1);
        }
        "B" => {
            insert_classic(tab, 0, "B", 0);
            item_crate(tab, TCM_SETITEMW, 0, "B", 1);
        }
        "C" => {
            item_crate(tab, TCM_INSERTITEMW, 0, "C", 1);
        }
        "D" => {
            insert_classic(tab, 0, "D", 1);
        }
        _ => {
            insert_classic(tab, 0, "E", 0);
        }
    }
    println!("MODE {mode}: insert done, showing window");

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    }
    pump(400);

    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    println!(
        "MODE {mode} ALIVE: rect=({},{},{},{}),{}x{}",
        r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top
    );
    pump(hold_secs * 1000);
    println!("MODE {mode} done");
}
