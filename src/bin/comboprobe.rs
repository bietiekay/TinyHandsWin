//! Standalone combo-box bisection probe (NOT part of the shipped app).
//!
//! Creates a fresh top-level window containing:
//!   * a CBS_DROPDOWNLIST combo populated exactly the way the settings
//!     dialog populates its combos (CB_ADDSTRING per item + CB_SETCURSEL),
//!   * a plain ListBox (LBS_NOTIFY | LBS_HASSTRINGS | WS_VSCROLL) with the
//!     same items, as a rendering control.
//! Then it prints CB_GETCOUNT / CB_GETCURSEL / CB_GETLBTEXT per item,
//! opens the dropdown (CB_SHOWDROPDOWN), reports the visible top-level
//! `ComboLBox` popup rect (the app's broken fingerprint is a 2px-tall
//! list right below the combo) and keeps everything on screen for
//! `HOLD` seconds (default 20) so the host can be screenshotted.
//!
//! Env bisect flags (each mirrors one element of the app's process
//! context around the settings dialog; combine to reproduce, remove to
//! isolate):
//!   HIDDEN_PARENT=1  create the window hidden, create the combo while
//!                     hidden, then show it (app startup sequence).
//!   ICC=1            call InitCommonControlsEx(ICC_BAR_CLASSES |
//!                     ICC_TAB_CLASSES) first, like settings.rs::ensure_init.
//!   TAB=1            add a SysTabControl32 child with 7 tab items +
//!                     TCM_SETCURSEL(0), created before the combo like
//!                     the settings dialog.
//!   EXTRATOP=1       create an extra hidden WS_POPUP top-level window at
//!                     (0,0,0,0), like TinyHandsWinMain.
//!   HOOKS=1          install pass-through WH_MOUSE_LL + WH_KEYBOARD_LL
//!                     hooks just before the pump hold (the app's hooks
//!                     are installed once and never unhooked).
//!   HOLD=<secs>      screenshot hold time (default 20).
//!
//! Interpretation: if the probe combo shows all items while the app's
//! combo shows one, the defect is app-side and the flags isolate the
//! trigger. If the probe also shows an empty/2px list, the host cannot
//! render combo dropdowns in that context.

use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;

use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, GetSysColorBrush};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, INITCOMMONCONTROLSEX_ICC,
    InitCommonControlsEx, TAB_CONTROL_ITEM_STATE, TCIF_TEXT, TCM_INSERTITEMW, TCM_SETCURSEL,
    TCITEMW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CB_ADDSTRING, CB_GETCURSEL, CB_GETLBTEXT, CB_GETCOUNT, CB_SETCURSEL,
    CB_SHOWDROPDOWN, CBS_DROPDOWNLIST, CBS_HASSTRINGS, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, EnumChildWindows, EnumWindows, GetClassNameW, GetWindow, GetWindowRect,
    IsWindowVisible, LB_ADDSTRING, LB_GETCOUNT, LB_SETCURSEL, LBS_HASSTRINGS, LBS_NOTIFY, MSG,
    PEEK_MESSAGE_REMOVE_TYPE, PeekMessageW, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetWindowsHookExW, SetWindowPos, ShowWindow, TranslateMessage, WNDCLASSW, WM_COMMAND,
    WINDOW_EX_STYLE, WINDOW_STYLE, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_TABSTOP,
    WS_VSCROLL, WS_VISIBLE, WH_KEYBOARD_LL, WH_MOUSE_LL, HWND_TOPMOST, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, GW_OWNER,
};

const CLASS: &str = "TinyHandsComboProbe";
const TITLE: &str = "TinyHands Combo Probe";
const EXTRA_CLASS: &str = "TinyHandsExtraTop";
const TAB_LABELS: [&str; 7] = [
    "Pointer", "Ink", "Sound", "Interact", "Advanced", "Hands", "General",
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn env_flag(k: &str) -> bool {
    std::env::var(k).ok().as_deref() == Some("1")
}

// SAFETY: standard WndProc shim; falls back to DefWindowProcW for everything.
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COMMAND {
        println!(
            "WM_COMMAND id={} type={}",
            (l.0 & 0xffff) as u16,
            (l.0 >> 16) as u16
        );
    }
    DefWindowProcW(hwnd, msg, w, l)
}

// SAFETY: pass-through LL hook; only forwards to the next hook, mirroring
// the app's hooks while the pointer is inactive.
unsafe extern "system" fn passthrough_hook(_code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    CallNextHookEx(None, _code, w, l)
}

fn get_string(w: HWND, msg: u32, idx: u32, buf_cap: usize) -> String {
    let mut buf = vec![0u16; buf_cap];
    let n = unsafe {
        SendMessageW(w, msg, Some(WPARAM(idx as usize)), Some(LPARAM(buf.as_mut_ptr() as isize)))
    }
    .0 as i32;
    let take = if n > 0 { (n as usize).min(buf_cap) } else { buf_cap };
    String::from_utf16_lossy(&buf[..take]).trim_end_matches('\0').to_string()
}

/// Enumerate visible top-level `ComboLBox` popup windows (the open
/// dropdown list of a combo). Fingerprint: a healthy list is ~15 rows
/// tall below the combo; the broken one is 2px tall.
fn visible_lists() -> Vec<(String, i32, i32, i32, i32, usize)> {
    let top: Mutex<Vec<(String, i32, i32, i32, i32, bool, usize)>> = Mutex::new(Vec::new());
    let mut guard = top.lock().expect("poisoned");
    // SAFETY: the guard is held for the whole synchronous EnumWindows call.
    unsafe extern "system" fn top_cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(String, i32, i32, i32, i32, bool, usize)>);
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        let class = String::from_utf16_lossy(&buf[..end]);
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        let vis = unsafe { IsWindowVisible(h) } == BOOL(1);
        let owner = unsafe { GetWindow(h, GW_OWNER) }
            .map(|w| w.0 as usize)
            .unwrap_or(0);
        v.push((class, r.left, r.top, r.right, r.bottom, vis, owner));
        BOOL(1)
    }
    let slot: *mut Vec<(String, i32, i32, i32, i32, bool, usize)> =
        &mut *guard as *mut Vec<(String, i32, i32, i32, i32, bool, usize)>;
    unsafe {
        let _ = EnumWindows(Some(top_cb), LPARAM(slot as isize));
    }
    std::mem::take(&mut *guard).into_iter()
        .filter(|(class, _, _, _, _, vis, _)| class == "ComboLBox" && *vis)
        .map(|(class, l, t, r, b, _, owner)| (class, l, t, r, b, owner))
        .collect()
}

fn report_lists(label: &str, combo: HWND) {
    let mut cr = RECT::default();
    let _ = unsafe { GetWindowRect(combo, &mut cr) };
    let lists = visible_lists();
    if lists.is_empty() {
        println!("{label}: no visible ComboLBox");
        return;
    }
    for (class, l, t, r, b, owner) in &lists {
        let marker = if *l == cr.left && r - *l == cr.right - cr.left {
            " <-- matches combo"
        } else {
            ""
        };
        println!(
            "{label}: [{class}] rect=({l},{t},{r},{b}),{}x{} owner={owner:x}{marker}",
            r - *l,
            b - *t
        );
    }
    let below = lists.iter().any(|(_, _, t, _, _, _)| *t >= cr.bottom);
    println!("{label}: list-below-combo={below}");
}

fn main() {
    let hidden_parent = env_flag("HIDDEN_PARENT");
    let icc = env_flag("ICC");
    let tab = env_flag("TAB");
    let extra_top = env_flag("EXTRATOP");
    let hooks = env_flag("HOOKS");
    let hold_s: u64 = std::env::var("HOLD").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
    println!(
        "mode: hidden_parent={hidden_parent} icc={icc} tab={tab} extra_top={extra_top} hooks={hooks} hold={hold_s}s"
    );

    // ICC mode mirrors settings.rs::ensure_init: InitCommonControlsEx
    // (bar + tab classes) before any window is created.
    if icc {
        let init = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: INITCOMMONCONTROLSEX_ICC(ICC_BAR_CLASSES.0 | ICC_TAB_CLASSES.0),
        };
        let ok = unsafe { InitCommonControlsEx(std::ptr::addr_of!(init)) };
        println!("InitCommonControlsEx -> {ok:?}");
    }

    let hmodule = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }.expect("module handle");
    let instance = HINSTANCE(hmodule.0);

    // EXTRATOP mode mirrors TinyHandsWinMain: an extra hidden WS_POPUP
    // top-level window at (0,0,0,0) created before the visible window.
    if extra_top {
        let class = wide(EXTRA_CLASS);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
        assert_ne!(atom, 0, "RegisterClassW (extra) failed");
        let win = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR(wide("probe extra stand-in").as_ptr()),
                WS_POPUP,
                0, 0, 0, 0,
                None,
                None,
                Some(instance),
                None,
            )
        };
        println!("extra hidden top-level window: {win:?}");
    }

    let class = wide(CLASS);
    let title = wide(TITLE);
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(wnd_proc);
    wc.hInstance = instance;
    wc.hbrBackground = unsafe { GetSysColorBrush(COLOR_BTNFACE) };
    wc.lpszClassName = PCWSTR(class.as_ptr());
    let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
    assert_ne!(atom, 0, "RegisterClassW failed");

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            if hidden_parent {
                WS_OVERLAPPEDWINDOW
            } else {
                WS_OVERLAPPEDWINDOW | WS_VISIBLE
            },
            400, 200, 420, 420,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .expect("CreateWindowExW (probe window)");

    // Topmost so the window (and its open dropdown) stays in front of
    // other windows for the evidence screenshot.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    let items = [
        "Lavender Toy",
        "Classic",
        "Retro",
        "Neon",
        "Minimal",
        "Sketch",
        "Bold",
        "Ghost",
    ];

    // TAB mode mirrors the settings dialog: the tab control is created
    // first (top strip) and the combo sits below it.
    let (combo_y, list_y) = if tab { (64, 140) } else { (20, 120) };
    if tab {
        let tab_ctrl = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(wide("SysTabControl32").as_ptr()),
                PCWSTR(wide("").as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x1004),
                8, 6, 404, 34,
                Some(hwnd),
                None,
                Some(instance),
                None,
            )
        }
        .expect("CreateWindowExW (tab)");
        for (idx, label) in TAB_LABELS.iter().enumerate() {
            let mut t = wide(label);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                dwState: TAB_CONTROL_ITEM_STATE(0),
                dwStateMask: TAB_CONTROL_ITEM_STATE(0),
                pszText: PWSTR(t.as_mut_ptr()),
                cchTextMax: label.len() as i32,
                iImage: 0,
                lParam: LPARAM(0),
            };
            unsafe {
                let _ = SendMessageW(
                    tab_ctrl,
                    TCM_INSERTITEMW,
                    Some(WPARAM(idx as usize)),
                    Some(LPARAM(std::ptr::addr_of!(item) as isize)),
                );
            }
        }
        unsafe {
            let _ = SendMessageW(tab_ctrl, TCM_SETCURSEL, Some(WPARAM(0)), None);
        }
        println!("SysTabControl32 created with {} tab items, cursel=0", TAB_LABELS.len());
    }

    let combo = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("ComboBox").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            20, combo_y, 300, 24,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .expect("CreateWindowExW (combo)");

    let listbox = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("ListBox").as_ptr()),
            PCWSTR(wide("").as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL
                | WINDOW_STYLE((LBS_NOTIFY | LBS_HASSTRINGS) as u32),
            20, list_y, 300, 220,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )
    }
    .expect("CreateWindowExW (listbox)");

    // Populate exactly like settings.rs::fill_combo does.
    for t in items {
        let tw = wide(t);
        let added = unsafe {
            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(tw.as_ptr() as isize)))
        }
        .0 as i32;
        let added_lb = unsafe {
            SendMessageW(listbox, LB_ADDSTRING, None, Some(LPARAM(tw.as_ptr() as isize)))
        }
        .0 as i32;
        println!("CB_ADDSTRING {t:?} -> index {added}; LB_ADDSTRING -> index {added_lb}");
    }
    unsafe {
        let _ = SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(3)), None);
        let _ = SendMessageW(listbox, LB_SETCURSEL, Some(WPARAM(3)), None);
    }

    let count = unsafe { SendMessageW(combo, CB_GETCOUNT, None, None) }.0 as i32;
    let cursel = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0 as i32;
    println!("after population: combo count={count} cursel={cursel}");
    for i in 0..count.max(0) {
        let text = get_string(combo, CB_GETLBTEXT, i as u32, 256);
        println!("   [{i}] {text:?}");
    }
    let lb_count = unsafe { SendMessageW(listbox, LB_GETCOUNT, None, None) }.0 as i32;
    println!("listbox count={lb_count}");

    let mut cr = RECT::default();
    let _ = unsafe { GetWindowRect(combo, &mut cr) };
    println!(
        "combo rect=({},{},{},{}),{}x{}",
        cr.left, cr.top, cr.right, cr.bottom, cr.right - cr.left, cr.bottom - cr.top
    );
    let mut lr = RECT::default();
    let _ = unsafe { GetWindowRect(listbox, &mut lr) };
    println!(
        "listbox rect=({},{},{},{}),{}x{}",
        lr.left, lr.top, lr.right, lr.bottom, lr.right - lr.left, lr.bottom - lr.top
    );

    // HIDDEN_PARENT mode mirrors the app's startup sequence: the window
    // (and this combo) was created while the parent was hidden; make it
    // visible now, exactly like `Settings::open()` does.
    if hidden_parent {
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
        let _ = unsafe { SetForegroundWindow(hwnd) };
        sleep(Duration::from_millis(300));
    }

    // HOOKS mode installs the pass-through LL hooks just before the pump
    // hold (LL hooks are delivered to the installing thread's queue, and
    // the main pump starts right after).
    if hooks {
        let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(passthrough_hook), None, 0) };
        let kbd = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(passthrough_hook), None, 0) };
        println!("hooks installed: mouse={mouse:?} kbd={kbd:?}");
    }

    // Open the dropdown so the list part should become visible.
    let opened = unsafe { SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None) }.0 as i32;
    println!("CB_SHOWDROPDOWN -> {opened}");

    // Inspect the combo's child windows (reference; on this host the
    // popup list is a top-level window, so nothing appears here).
    sleep(Duration::from_millis(400));
    static ROWS: Mutex<Vec<(String, i32, i32, i32, i32, bool)>> = Mutex::new(Vec::new());
    let mut guard = ROWS.lock().expect("poisoned");
    // SAFETY: the guard is held for the whole synchronous EnumChildWindows
    // call; `slot` is only read by the callback on the same thread.
    unsafe extern "system" fn child_cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(String, i32, i32, i32, i32, bool)>);
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        let class = String::from_utf16_lossy(&buf[..end]);
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        let vis = unsafe { IsWindowVisible(h) } == BOOL(1);
        v.push((class, r.left, r.top, r.right, r.bottom, vis));
        BOOL(1)
    }
    let slot: *mut Vec<(String, i32, i32, i32, i32, bool)> =
        &mut *guard as *mut Vec<(String, i32, i32, i32, i32, bool)>;
    unsafe {
        let _ = EnumChildWindows(Some(combo), Some(child_cb), LPARAM(slot as isize));
    }
    let rows = std::mem::take(&mut *guard);
    for (class, l, t, r, b, vis) in &rows {
        println!("combo child: [{class}] rect=({l},{t},{r},{b}) visible={vis}");
    }

    // The decisive measurement: the visible top-level ComboLBox rect.
    report_lists("probe list     ", combo);

    // Hold everything on screen for the screenshot, then exit.
    println!("window + open dropdown + listbox stay up {hold_s} s — capture now");
    let end = std::time::Instant::now() + Duration::from_secs(hold_s);
    while std::time::Instant::now() < end {
        let mut msg = MSG::default();
        let has = unsafe { PeekMessageW(&mut msg, None, 0, 0, PEEK_MESSAGE_REMOVE_TYPE(1)) };
        if has != windows::core::BOOL(0) {
            unsafe {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
        }
        sleep(Duration::from_millis(20));
    }

    unsafe {
        let _ = SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(5)), None);
    }
    let count2 = unsafe { SendMessageW(combo, CB_GETCOUNT, None, None) }.0 as i32;
    let cursel2 = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0 as i32;
    println!("final: count={count2} cursel={cursel2}");
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
    }
}
