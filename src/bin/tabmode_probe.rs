//! One-shot capability probe for the settings-window tab control
//! (NOT part of the shipped app).
//!
//! Determines empirically, in this display session:
//!
//! 1. Which `TCM_*` message values this comctl32 honors (windows-rs
//!    0.61.3 crate constants vs. documented 0x0400-base values) —
//!    via `TCM_INSERTITEMW` / `TCM_GETITEMCOUNT` / `TCM_SETCURSEL` /
//!    `TCM_GETCURSEL`.
//! 2. What notification value a tab selection change delivers to the
//!    parent: observed in the parent's WndProc for (a) a programmatic
//!    `TCM_SETCURSEL` and (b) a real mouse click (SendInput) on the
//!    second tab. Every WM_COMMAND / WM_APP message on the owner is
//!    logged; a self-posted WM_APP proves the WndProc is attached.
//!
//! The `TCITEMW` layout is the classic 5-field one (`mask`, `iImage`,
//! `pszText`, `cchTextMax`, `iItemData`); with `mask = TCIF_TEXT`
//! only the text field is read.
//!
//! Findings (this session, 2026-11-13):
//! - The crate's `TCM_*` constants (0x1300 base) are honored:
//!   insert → count=2, setcur/getcur round-trip. The documented
//!   0x0400-base values do nothing.
//! - `TCN_SELCHANGE` (or any WM_COMMAND) is NOT delivered to the
//!   parent — neither for a programmatic `TCM_SETCURSEL` nor for a
//!   real mouse click — so the settings window polls
//!   `TCM_GETCURSEL` instead.
//! - A real click (SendInput, `MOUSEEVENTF_VIRTUALDESK` + owner
//!   activation via `SetForegroundWindow`) switches the selection.
//! - The tab window needs `WS_CHILD | WS_VISIBLE`;
//!   `WindowFromPoint` confirms the OS routes the click to the tab.
//! - `TCM_HITTEST` (4877) crashes in this session's windowing layer
//!   and is not used by the app.
//!
//! Run: `cargo run --release --bin tabmode_probe`

use std::mem;
use std::ptr;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TCM_GETITEMRECT,
    TCM_GETITEMCOUNT, TCM_GETCURSEL, TCM_INSERTITEMW, TCM_SETCURSEL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, DestroyWindow, GetParent,
    GetSystemMetrics, GetWindowRect, MSG, PeekMessageW, PM_REMOVE, PostMessageW,
    RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNORMAL,
    TranslateMessage, WindowFromPoint, WS_CHILD, WS_OVERLAPPED, WS_VISIBLE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};

const WM_APP: u32 = 0x8000;

// Classic TCITEMW (comctl32.h): the v5/v6-compatible prefix.
#[repr(C)]
#[derive(Default)]
struct TcItemW {
    mask: u32,
    i_image: i32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_item_data: i32,
}

const TCIF_TEXT: u32 = 1;

// Candidate A — documented 0x0400-base scheme (for comparison only).
const A_INSERT: u32 = 0x040B; // TCM_SETITEM | TCIF_TEXT | 1
const A_COUNT: u32 = 0x0404;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn log(msg: &str) {
    eprintln!("{msg}");
}

use std::sync::atomic::{AtomicUsize, Ordering};

// SAFETY: trivial window proc; logs every message on the owner window
// (diagnostic: proves the proc is attached and the pump delivers).
static LOGGED: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn tab_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if LOGGED.fetch_add(1, Ordering::SeqCst) < 300 {
        log(&format!(
            "tabproc hwnd={:#x} msg={:#x} w={:#010x} l={:#x} (notif={:#06x}, low16l={:#x})",
            hwnd.0 as usize,
            msg,
            w.0,
            l.0,
            (w.0 >> 16) & 0xFFFF,
            l.0 & 0xFFFF
        ));
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn insert_item(tab: HWND, msg: u32, index: u32, text: &str) {
    let mut t = wide(text);
    let mut item = TcItemW::default();
    item.mask = TCIF_TEXT;
    item.psz_text = t.as_mut_ptr();
    unsafe {
        let _ = SendMessageW(
            tab,
            msg,
            Some(WPARAM(index as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

fn query(tab: HWND, msg: u32) -> i32 {
    unsafe { SendMessageW(tab, msg, None, None) }.0 as i32
}

fn pump(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        let mut m = MSG::default();
        if unsafe { PeekMessageW(ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.into() {
            unsafe {
                let _ = TranslateMessage(std::ptr::addr_of!(m));
                let _ = DispatchMessageW(std::ptr::addr_of!(m));
            }
        } else {
            std::thread::sleep(Duration::from_millis(16));
        }
    }
}

fn mouse_input(flags: u32, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwExtraInfo: 0,
                time: 0,
                dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS(flags),
            },
        },
    }
}

fn main() -> Result<(), std::io::Error> {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES,
        };
        let _ = InitCommonControlsEx(ptr::addr_of!(icc));

        let instance = match GetModuleHandleW(PCWSTR(ptr::null())) {
            Ok(m) => HINSTANCE(m.0),
            Err(_) => HINSTANCE(ptr::null_mut()),
        };
        let class = wide("TabProbeOwner");
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(tab_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        if RegisterClassW(ptr::addr_of!(wc)) == 0 {
            log("tabprobe: RegisterClassW failed");
            return Ok(());
        }
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(wide("tab probe").as_ptr()),
            WS_OVERLAPPED,
            100,
            100,
            360,
            140,
            None,
            None,
            Some(instance),
            None,
        )?;

        let tclass = wide("SysTabControl32");
        let tab = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(tclass.as_ptr()),
            PCWSTR(ptr::null()),
            // TCS_TABS (0) | TCS_FOCUSONBUTTONDOWN (0x1004)
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x1004),
            0,
            0,
            320,
            100,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        log(&format!("tabprobe: tab handle: {:#x}", tab.0 as usize));
        log(&format!(
            "tabprobe: GetParent(tab)={:#x} owner={:#x}",
            GetParent(tab).map_or(0, |p| p.0 as usize),
            owner.0 as usize
        ));

        // Control test: self-posted WM_APP proves the WndProc is
        // attached and the pump delivers.
        let _ = PostMessageW(Some(owner), WM_APP, WPARAM(0), LPARAM(0));
        pump(200);

        // ---- Part 1: item messages -----------------------------------
        // Candidate A insert + count (documented 0x0400-base values).
        insert_item(tab, A_INSERT, 0, "A");
        log(&format!(
            "tabprobe: A: insert(0x040B) -> count(0x0404)={} count(crate)={}",
            query(tab, A_COUNT),
            query(tab, TCM_GETITEMCOUNT)
        ));

        // Candidate B: crate constants — items 0 and 1.
        insert_item(tab, TCM_INSERTITEMW, 0, "One");
        insert_item(tab, TCM_INSERTITEMW, 1, "Two");
        log(&format!(
            "tabprobe: B: insert x2(crate) -> count={}",
            query(tab, TCM_GETITEMCOUNT)
        ));

        // Programmatic selection: does TCM_SETCURSEL notify the parent?
        log("tabprobe: --- setcur(1) notification test ---");
        let _ = SendMessageW(tab, TCM_SETCURSEL, Some(WPARAM(1)), None);
        pump(300);
        log(&format!(
            "tabprobe: after setcur(1): getcur={}",
            query(tab, TCM_GETCURSEL)
        ));
        let _ = SendMessageW(tab, TCM_SETCURSEL, Some(WPARAM(0)), None);
        pump(300);
        log(&format!(
            "tabprobe: after setcur(0): getcur={}",
            query(tab, TCM_GETCURSEL)
        ));

        // ---- Part 2: real click on tab "Two" --------------------------
        let _ = ShowWindow(owner, SW_SHOWNORMAL);
        pump(700);

        let mut rect = RECT::default();
        let _ = SendMessageW(
            tab,
            TCM_GETITEMRECT,
            Some(WPARAM(1)),
            Some(LPARAM(ptr::addr_of_mut!(rect) as isize)),
        );
        log(&format!(
            "tabprobe: item1 rect=({},{},{},{})",
            rect.left, rect.top, rect.right, rect.bottom
        ));
        // Exact screen coords: the tab control's own window rect plus the
        // client-relative item center (no border guessing).
        let mut trect = RECT::default();
        let _ = GetWindowRect(tab, &mut trect);
        let (cx, cy) = (
            (rect.left + rect.right) / 2 + trect.left,
            (rect.top + rect.bottom) / 2 + trect.top,
        );
        log(&format!(
            "tabprobe: tab rect=({},{},{},{}) item center screen=({cx},{cy})",
            trect.left, trect.top, trect.right, trect.bottom
        ));
        // Who does the OS think is at the click point?
        let hit = WindowFromPoint(POINT { x: cx, y: cy });
        log(&format!(
            "tabprobe: WindowFromPoint({cx},{cy}) = {:#x} (tab={:#x} owner={:#x})",
            hit.0 as usize,
            tab.0 as usize,
            owner.0 as usize
        ));
        // NOTE: TCM_HITTEST (4877) crashes in this session's windowing
        // layer — it is not supported there, so the probe does not use
        // it. WindowFromPoint already proves the point sits on the tab.
        // Activate the owner before the click.
        let _ = SetForegroundWindow(owner);
        pump(150);
        let to_abs = |v: i32, origin: i32, span: i32| -> i32 {
            ((v - origin).saturating_mul(65535) / span).clamp(0, 65535)
        };
        let (ax, ay) = (
            to_abs(cx, GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN)),
            to_abs(cy, GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)),
        );
        SendInput(
            &[mouse_input(
                (MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK).0,
                ax,
                ay,
            )],
            std::mem::size_of::<INPUT>() as i32,
        );
        pump(200);
        SendInput(
            &[mouse_input(MOUSEEVENTF_LEFTDOWN.0, 0, 0)],
            std::mem::size_of::<INPUT>() as i32,
        );
        pump(120);
        SendInput(
            &[mouse_input(MOUSEEVENTF_LEFTUP.0, 0, 0)],
            std::mem::size_of::<INPUT>() as i32,
        );

        // Pump and observe the notification for ~1 s.
        pump(1000);
        log(&format!(
            "tabprobe: after click: getcur={} (expect 1 if the click hit tab Two)",
            query(tab, TCM_GETCURSEL)
        ));

        let _ = DestroyWindow(tab);
        let _ = DestroyWindow(owner);
    }
    Ok(())
}
