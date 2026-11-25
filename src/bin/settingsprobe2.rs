//! Standalone tab-control / trackbar experiment (NOT part of the
//! shipped app).
//!
//! The settings probe (settingsprobe) showed that the app's 7 tab
//! labels (inserted with `cch_text_max = 0`) are unreadable at
//! message level, and inserting an 8th item into the LIVE app tab
//! control crashes this session's comctl32. This probe isolates the
//! variable on a bare tab control created in the same shape as
//! `settings.rs`:
//!
//! - Items 0-3 are inserted exactly like the app does
//!   (`cch_text_max = 0`, mask = TCIF_TEXT): "Pointer", "Ink",
//!   "Sound", "Hotkeys".
//! - Items 4-6 are inserted with `cch_text_max = strlen` (control
//!   group): "PointerC", "InkC", "SoundC".
//!
//! The screenshot then answers directly: if the *C items render text
//! and the app-pattern items stay blank, `cch = 0` is the root cause
//! of the invisible tab labels.
//!
//! It also runs the trackbar experiment the settings probe flagged
//! (`TBM_SETPOS(100)` then `TBM_GETPOS` == 0 in the live app): same
//! creation style as the app, SETRANGE(50..200), SETPOS(100), then
//! read pos + range back.
//!
//! All tab items are inserted BEFORE the window is shown (the
//! app-creation pattern; live mutation crashed in the settings probe).
//!
//! Run: `cargo run --release --bin settingsprobe2`
//! Env: `PROBE_SECS` = hold time (default 120).

use std::io::Write;
use std::ptr;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, INITCOMMONCONTROLSEX_ICC,
    InitCommonControlsEx, TBM_SETRANGE, TBM_SETPOS, TBS_HORZ, TCM_GETITEMCOUNT,
    TCM_INSERTITEMW, TCM_SETCURSEL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetWindowRect, MSG, PeekMessageW,
    PM_REMOVE, RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow,
    SW_SHOWNORMAL, TranslateMessage, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

const TBM_GETPOS: u32 = 1028; // 0x0404 (not in this crate build)
const TBM_GETRANGE: u32 = 1026; // 0x0402
const TBS_ENABLE: u32 = 1; // settings.rs uses the same (odd) constant
const TCIF_TEXT: u32 = 1;

// Classic `TCITEMW` (comctl32.h) — the v5/v6-compatible 5-field layout,
// byte-identical to the one in `settings.rs`.
#[repr(C)]
#[derive(Default)]
struct TcItemW {
    mask: u32,
    i_image: i32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_item_data: i32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn out(msg: &str) {
    println!("{msg}");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r"C:\Users\xboxl\AppData\Local\Temp\opencode\probe2_out.txt")
    {
        let _ = writeln!(f, "{msg}");
    }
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

fn insert(tab: HWND, idx: u32, text: &str, cch: i32) {
    let mut t = wide(text);
    let item = TcItemW {
        mask: TCIF_TEXT,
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

fn main() {
    let hold_secs: u64 = std::env::var("PROBE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(120);
    let _ = std::fs::File::create(r"C:\Users\xboxl\AppData\Local\Temp\opencode\probe2_out.txt");

    out("=== settingsprobe2 (bare tab + trackbar experiment) ===");

    // InitCommonControlsEx once (same as settings.rs).
    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: INITCOMMONCONTROLSEX_ICC(ICC_BAR_CLASSES.0 | ICC_TAB_CLASSES.0),
    };
    unsafe {
        let _ = InitCommonControlsEx(std::ptr::addr_of!(icc));
    }

    let instance = unsafe { GetModuleHandleW(PCWSTR(ptr::null())) }.unwrap();
    let instance = HINSTANCE(instance.0);
    let class = wide("Probe2Window");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(wnd_proc);
    wc.hInstance = instance;
    wc.lpszClassName = PCWSTR(class.as_ptr());
    unsafe {
        let atom = RegisterClassW(std::ptr::addr_of!(wc));
        assert!(atom != 0, "RegisterClassW failed");
    }

    let x = (1920 - 460) / 2;
    let y = (1080 - 320) / 2;
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(wide("probe2").as_ptr()),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            460,
            320,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .expect("CreateWindowExW (probe2)");

    // Tab control — the exact style/position settings.rs uses.
    let tab = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("SysTabControl32").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x1004),
            8,
            6,
            428,
            34,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .expect("tab control");

    // 4 app-pattern items (cch = 0) + 3 control items (cch = len).
    insert(tab, 0, "Pointer", 0);
    insert(tab, 1, "Ink", 0);
    insert(tab, 2, "Sound", 0);
    insert(tab, 3, "Hotkeys", 0);
    insert(tab, 4, "PointerC", 8);
    insert(tab, 5, "InkC", 4);
    insert(tab, 6, "SoundC", 6);
    unsafe {
        let _ = SendMessageW(tab, TCM_SETCURSEL, Some(WPARAM(0)), None);
    }
    let count =
        unsafe { SendMessageW(tab, TCM_GETITEMCOUNT, None, None) }.0 as i32;
    out(&format!("tab: itemcount={count}"));

    // Trackbar — the exact style settings.rs uses.
    let track = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("msctls_trackbar32").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(TBS_HORZ | TBS_ENABLE),
            28,
            60,
            404,
            44,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .expect("trackbar");
    unsafe {
        let _ = SendMessageW(
            track,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(50 | (200 << 16))),
        );
        let _ = SendMessageW(
            track,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(100)),
        );
    }
    let pos = unsafe { SendMessageW(track, TBM_GETPOS, None, None) }.0 as i32;
    let range = unsafe { SendMessageW(track, TBM_GETRANGE, None, None) };
    let rmin = range.0 as i32 & 0xFFFF;
    let rmax = (range.0 as i32 >> 16) & 0xFFFF;
    out(&format!("trackbar: getpos={pos} range=({rmin}..{rmax})"));

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    pump(800);

    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    let rx = r.left;
    let ry = r.top;
    let rw = r.right - r.left;
    let rh = r.bottom - r.top;
    out(&format!("RECT2: {rx} {ry} {rw} {rh}"));
    out(&format!("HOLD: {hold_secs} s…"));
    pump(hold_secs * 1000);
    out("probe2 done");
}
