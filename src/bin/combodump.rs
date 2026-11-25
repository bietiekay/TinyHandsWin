//! Live combo-box ground-truth dump for the running app's settings
//! window (NOT part of the shipped app). For every `ComboBox` child it
//! prints control id, window style, `CB_GETCOUNT`, `CB_GETCURSEL` and
//! `CB_GETLBTEXT` for every item; for every `ListBox` child it prints
//! `LB_GETCOUNT`, `LB_GETCURSEL` and `LB_GETTEXT` per item. This is the
//! diagnostic for the "dropdowns show only one item" defect:
//! count==1 means population is broken, count==N with one visible row
//! means the dropdown popup render/interaction is broken.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    RGBQUAD, SRCCOPY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MOUSE_EVENT_FLAGS, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, BringWindowToTop, CB_ADDSTRING, CB_GETCOUNT, CB_GETCURSEL,
    CB_GETDROPPEDWIDTH,
    CB_GETITEMHEIGHT, CB_GETLBTEXT, CB_RESETCONTENT, CB_SETCURSEL, CB_SHOWDROPDOWN,
    CB_SETDROPPEDWIDTH, EnumChildWindows, EnumWindows, GetClassNameW, GetParent,
    GetWindow, GetWindowLongW, GetWindowRect, IsWindowVisible, LB_GETCOUNT, LB_GETCURSEL,
    LB_GETITEMRECT, LB_GETTEXT, LB_GETTOPINDEX, LB_SETTOPINDEX, MoveWindow, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, WindowFromPoint, GWL_EXSTYLE, GWL_ID,
    GWL_STYLE, GW_OWNER, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, WM_MOUSEWHEEL,
};

static FOUND: AtomicUsize = AtomicUsize::new(0);

fn out(msg: &str) {
    println!("{msg}");
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// SAFETY: reads only the class name.
extern "system" fn find_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    let end = (n as usize).min(buf.len());
    if n > 0 && String::from_utf16_lossy(&buf[..end]) == "TinyHandsSettings" {
        FOUND.store(hwnd.0 as usize, Ordering::Relaxed);
    }
    BOOL(1)
}

fn name_of(id: i32) -> String {
    match id {
        101 => "pointer style".to_string(),
        104 => "ink colour".to_string(),
        105 => "fade".to_string(),
        106 => "sound".to_string(),
        109 => "interact key".to_string(),
        116 => "pin list".to_string(),
        117 => "hands list".to_string(),
        121 => "render mode".to_string(),
        123 => "draw key".to_string(),
        _ => format!("id {id}"),
    }
}

/// Read a string item at `idx` via a string-get message (CB_GETLBTEXT /
/// LB_GETTEXT): wParam = index, lParam = buffer.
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

/// Find the open dropdown list for `combo`: the visible top-level
/// `ComboLBox` aligned with the combo's left edge at or below its bottom.
/// Returns the handle plus the screen rect.
/// Screen → normalized absolute coordinates for `MOUSEEVENTF_ABSOLUTE`
/// (primary desktop is 1920x1080 on this host).
fn nx(x: i32) -> i32 {
    x * 65535 / 1919
}
fn ny(y: i32) -> i32 {
    y * 65535 / 1079
}

fn find_open_list(combo: HWND) -> Option<(HWND, i32, i32, i32, i32)> {
    let mut cr = RECT::default();
    let _ = unsafe { GetWindowRect(combo, &mut cr) };
    let found: Mutex<Option<(isize, i32, i32, i32, i32)>> = Mutex::new(None);
    let mut guard = found.lock().expect("poisoned");
    // SAFETY: the guard is held for the whole synchronous EnumWindows call.
    unsafe extern "system" fn list_cb(h: HWND, l: LPARAM) -> BOOL {
        let f = &mut *(l.0 as *mut Option<(isize, i32, i32, i32, i32)>);
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        if String::from_utf16_lossy(&buf[..end]) != "ComboLBox" {
            return BOOL(1);
        }
        if unsafe { IsWindowVisible(h) } != BOOL(1) {
            return BOOL(1);
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        *f = Some((h.0 as isize, r.left, r.top, r.right, r.bottom));
        BOOL(0)
    }
    let slot: *mut Option<(isize, i32, i32, i32, i32)> =
        &mut *guard as *mut Option<(isize, i32, i32, i32, i32)>;
    unsafe {
        let _ = EnumWindows(Some(list_cb), LPARAM(slot as isize));
    }
    let raw = std::mem::take(&mut *guard);
    raw.and_then(|(h, l, t, r, b)| {
        if l == cr.left && t >= cr.bottom {
            Some((HWND(h as *mut core::ffi::c_void), l, t, r, b))
        } else {
            None
        }
    })
}

fn report_lists(label: &str, combo: HWND) {
    let mut cr = RECT::default();
    let _ = unsafe { GetWindowRect(combo, &mut cr) };
    let lists = visible_lists();
    if lists.is_empty() {
        out(&format!("{label}: no visible ComboLBox"));
        return;
    }
    for (class, l, t, r, b, owner) in &lists {
        let marker = if *l == cr.left && r - *l == cr.right - cr.left {
            " <-- matches combo"
        } else {
            ""
        };
        out(&format!(
            "{label}: [{class}] rect=({l},{t},{r},{b}),{}x{} owner={owner:x}{marker}",
            r - *l,
            b - *t
        ));
    }
    let below = lists.iter().any(|(_, _, t, _, _, _)| *t >= cr.bottom);
    out(&format!("{label}: list-below-combo={below}"));
}

/// Open the dropdown, wait for the popup, report its geometry, close it.
fn open_measure(label: &str, combo: HWND) {
    unsafe {
        let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    report_lists(label, combo);
    unsafe {
        let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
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
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(sw, &mut r) };
    out(&format!(
        "settings window {:08x} visible={} rect=({},{},{},{}),{}x{}",
        sw.0 as usize,
        unsafe { IsWindowVisible(sw) } == BOOL(1),
        r.left,
        r.top,
        r.right,
        r.bottom,
        r.right - r.left,
        r.bottom - r.top
    ));

    // Collect (hwnd, class, control-id) rows first.
    static ROWS: Mutex<Vec<(isize, String, i32)>> = Mutex::new(Vec::new());
    let mut guard = ROWS.lock().expect("poisoned");
    // SAFETY: callback only appends to the guard-held Vec (no re-lock inside).
    unsafe extern "system" fn row_cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(isize, String, i32)>);
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        let class = String::from_utf16_lossy(&buf[..end]);
        let id = unsafe { GetWindowLongW(h, GWL_ID) };
        v.push((h.0 as isize, class, id));
        BOOL(1)
    }
    let slot: *mut Vec<(isize, String, i32)> = &mut *guard as *mut Vec<(isize, String, i32)>;
    unsafe {
        let _ = EnumChildWindows(Some(sw), Some(row_cb), LPARAM(slot as isize));
    }
    let rows = std::mem::take(&mut *guard);

    // `open <id> [secs]`: open one combo's dropdown so the host can be
    // screenshotted (evidence that the app's own dropdown renders or
    // not), then close it again.
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `listinspect <id> [hold_secs]`: inspect an open dropdown list on
    // the live app — window styles (layered/transparent?), client
    // origin, LB_GETITEMRECT for rows across the full height, and
    // WindowFromPoint down the middle of the list (which window
    // actually receives a click at each y).
    if args.first().map(|s| s.as_str()) == Some("listinspect") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let hold: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                out(&format!("listinspect: combo {:08x} id={id}", *h));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                std::thread::sleep(std::time::Duration::from_millis(1200));
                match find_open_list(combo) {
                    Some((list, l, t, r, b)) => {
                        let style = unsafe { GetWindowLongW(list, GWL_STYLE) };
                        let exstyle = unsafe { GetWindowLongW(list, GWL_EXSTYLE) };
                        let owner = unsafe { GetWindow(list, GW_OWNER) }
                            .map(|w| w.0 as usize)
                            .unwrap_or(0);
                        out(&format!(
                            "listinspect: list {:08x} rect=({l},{t},{r},{b}),{}x{} style={style:08x} ex={exstyle:08x} owner={owner:08x}",
                            list.0 as usize, r - l, b - t
                        ));
                        for idx in [0i32, 3, 7, 8, 10, 20, 34] {
                            let mut r2 = RECT::default();
                            let ok = unsafe {
                                SendMessageW(
                                    list,
                                    LB_GETITEMRECT,
                                    Some(WPARAM(idx as usize)),
                                    Some(LPARAM(
                                        std::ptr::addr_of_mut!(r2) as isize,
                                    )),
                                )
                            };
                            out(&format!(
                                "listinspect: row{idx}: ok={} client=({}, {}, {}, {})",
                                ok.0 as i32,
                                r2.left,
                                r2.top,
                                r2.right,
                                r2.bottom
                            ));
                        }
                        let cx = (l + r) / 2;
                        for dy in [16i32, 100, 281, 400, 550] {
                            let p = POINT { x: cx, y: t + dy };
                            let w = unsafe { WindowFromPoint(p) };
                            let mut buf = vec![0u16; 64];
                            let mut cls = String::new();
                            let w_usize = w.0 as usize;
                            if !w.is_invalid() {
                                let n = unsafe { GetClassNameW(w, &mut buf[..]) };
                                let end = (n as usize).min(buf.len());
                                cls = String::from_utf16_lossy(&buf[..end]);
                            }
                            let is_list = w_usize == (list.0 as usize);
                            out(&format!(
                                "listinspect: hit ({cx},{}) -> {:08x} [{}] is_list={}",
                                t + dy, w_usize, cls, is_list
                            ));
                        }
                        out(&format!("listinspect: held {hold} s"));
                        std::thread::sleep(std::time::Duration::from_secs(hold));
                    }
                    None => out("listinspect: no visible ComboLBox aligned with the combo"),
                }
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("listinspect: no ComboBox with id={id}")),
        }
        return;
    }
    // `wheeltest <id> [turns] [hold_secs]`: end-to-end verification of
    // wheel scrolling on the live app. Opens the dropdown, waits for
    // the app's geometry repair and hook-rect publish, moves the cursor
    // over the list, sends `turns` real wheel-down events (delta -120
    // each) via SendInput, and reports whether LB_GETTOPINDEX advanced
    // (the host's list ignores WM_MOUSEWHEEL, so the app's LL hook
    // must capture the events and scroll the list itself).
    if args.first().map(|s| s.as_str()) == Some("wheeltest") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let turns: i32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3);
        let hold: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(6);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                out(&format!("wheeltest: combo {:08x} id={id}", *h));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                // Give the app a few ticks to size the list and publish
                // its rect to the hook (~150 ms per pump on this host).
                std::thread::sleep(std::time::Duration::from_millis(1500));
                match find_open_list(combo) {
                    Some((list, l, t, r, b)) => {
                        let count =
                            unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0 as i32;
                        let top0 =
                            unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
                        out(&format!(
                            "wheeltest: list {:08x} rect=({l},{t},{r},{b}),{}x{} count={count} top={top0}",
                            list.0 as usize, r - l, b - t
                        ));
                        // Move the cursor to the list center (pure move
                        // event; ABSOLUTE button events do not move the
                        // cursor on this host — see clickat.rs).
                        let cx = (l + r) / 2;
                        let cy = (t + b) / 2;
                        let nx = cx * 65535 / 1919;
                        let ny = cy * 65535 / 1079;
                        let mv = INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: nx,
                                    dy: ny,
                                    mouseData: 0,
                                    dwExtraInfo: 0,
                                    time: 0,
                                    dwFlags: MOUSE_EVENT_FLAGS(
                                        MOUSEEVENTF_ABSOLUTE.0
                                            | MOUSEEVENTF_VIRTUALDESK.0
                                            | MOUSEEVENTF_MOVE.0,
                                    ),
                                },
                            },
                        };
                        unsafe {
                            let n = SendInput(&[mv], std::mem::size_of::<INPUT>() as i32);
                            out(&format!("wheeltest: move sent={n}"));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        let mut p = POINT::default();
                        let _ = unsafe { GetCursorPos(&mut p) };
                        out(&format!(
                            "wheeltest: cursor at ({},{}), list center is ({cx},{cy})",
                            p.x, p.y
                        ));
                        // `turns` wheel-down events, delta -120 each
                        // (high word of mouseData, `MAKEWHEELRESULT`).
                        let wheel = INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: 0,
                                    dy: 0,
                                    mouseData: 0xFF80_0000,
                                    dwExtraInfo: 0,
                                    time: 0,
                                    dwFlags: MOUSE_EVENT_FLAGS(MOUSEEVENTF_WHEEL.0),
                                },
                            },
                        };
                        unsafe {
                            for _ in 0..turns.max(0) {
                                let _ = SendInput(
                                    std::slice::from_ref(&wheel),
                                    std::mem::size_of::<INPUT>() as i32,
                                );
                                std::thread::sleep(std::time::Duration::from_millis(250));
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                        let top1 =
                            unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
                        out(&format!(
                            "wheeltest: after {turns} wheel-down: top={top1} (was {top0})"
                        ));
                        out(&format!("wheeltest: held {hold} s"));
                        std::thread::sleep(std::time::Duration::from_secs(hold));
                    }
                    None => out("wheeltest: no visible ComboLBox aligned with the combo"),
                }
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("wheeltest: no ComboBox with id={id}")),
        }
        return;
    }
    // `snap <id> <out.bmp> [turns] [hold_secs]`: in-process screen
    // capture of the open dropdown list. Opens the list, lets the
    // app's repair settle, optionally sends `turns` wheel-down events,
    // then BitBlts the list's screen rect into a 24-bit BMP from THIS
    // process — no external screenshot process can steal foreground
    // and close the list mid-capture.
    if args.first().map(|s| s.as_str()) == Some("snap") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let out_path = args.get(2).cloned().unwrap_or_default();
        let turns: i32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
        let hold: u64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(2);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                out(&format!("snap: combo {:08x} id={id}", *h));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                std::thread::sleep(std::time::Duration::from_millis(1500));
                match find_open_list(combo) {
                    Some((list, l, t, r, b)) => {
                        let w = r - l;
                        let hgt = b - t;
                        let top0 =
                            unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
                        out(&format!(
                            "snap: list {:08x} rect=({l},{t},{r},{b}),{}x{} top={top0}",
                            list.0 as usize, w, hgt
                        ));
                        if turns > 0 {
                            // Cursor to list center, then `turns`
                            // wheel-down events (the app's hook routes
                            // them to LB_SETTOPINDEX).
                            let cx = (l + r) / 2;
                            let cy = (t + b) / 2;
                            let mv = INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 {
                                    mi: MOUSEINPUT {
                                        dx: nx(cx),
                                        dy: ny(cy),
                                        mouseData: 0,
                                        dwExtraInfo: 0,
                                        time: 0,
                                        dwFlags: MOUSE_EVENT_FLAGS(
                                            MOUSEEVENTF_ABSOLUTE.0
                                                | MOUSEEVENTF_VIRTUALDESK.0
                                                | MOUSEEVENTF_MOVE.0,
                                        ),
                                    },
                                },
                            };
                            unsafe {
                                let _ = SendInput(
                                    &[mv],
                                    std::mem::size_of::<INPUT>() as i32,
                                );
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            let wheel = INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 {
                                    mi: MOUSEINPUT {
                                        dx: 0,
                                        dy: 0,
                                        mouseData: 0xFF80_0000,
                                        dwExtraInfo: 0,
                                        time: 0,
                                        dwFlags: MOUSE_EVENT_FLAGS(MOUSEEVENTF_WHEEL.0),
                                    },
                                },
                            };
                            unsafe {
                                for _ in 0..turns {
                                    let _ = SendInput(
                                        std::slice::from_ref(&wheel),
                                        std::mem::size_of::<INPUT>() as i32,
                                    );
                                    std::thread::sleep(std::time::Duration::from_millis(250));
                                }
                            }
                            std::thread::sleep(std::time::Duration::from_millis(500));
                        }
                        let top1 =
                            unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
                        // In-process GDI capture of the screen rect.
                        let mut buf = vec![0u8; (w * hgt * 3) as usize];
                        let got = unsafe {
                            let screen = GetDC(None);
                            let mem = CreateCompatibleDC(Some(screen));
                            let bmp = CreateCompatibleBitmap(screen, w, hgt);
                            SelectObject(mem, bmp.into());
                            let _ = BitBlt(
                                mem, 0, 0, w, hgt,
                                Some(screen), l, t, SRCCOPY,
                            );
                            let mut bmi = BITMAPINFO {
                                bmiHeader: BITMAPINFOHEADER {
                                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                    biWidth: w,
                                    biHeight: -hgt, // top-down
                                    biPlanes: 1,
                                    biBitCount: 24,
                                    biCompression: BI_RGB.0,
                                    ..Default::default()
                                },
                                bmiColors: [RGBQUAD::default(); 1],
                            };
                            let got = GetDIBits(
                                mem,
                                bmp,
                                0,
                                hgt as u32,
                                Some(buf.as_mut_ptr().cast()),
                                &mut bmi,
                                DIB_RGB_COLORS,
                            );
                            let _ = DeleteDC(mem);
                            let _ = ReleaseDC(None, screen);
                            got
                        };
                        out(&format!(
                            "snap: top before={top0} after={top1} gotlines={got}"
                        ));
                        if got == hgt && !out_path.is_empty() {
                            // BMP file: header + bottom-up rows.
                            let row = ((w * 3) as usize + 3) & !3;
                            let data_len = row * hgt as usize;
                            let mut f = std::io::Cursor::new(Vec::with_capacity(
                                54 + data_len,
                            ));
                            f.write_all(b"BM").unwrap();
                            let fsize = (54 + data_len) as u32;
                            f.write_all(&fsize.to_le_bytes()).unwrap();
                            f.write_all(&[0u8; 4]).unwrap();
                            f.write_all(&54u32.to_le_bytes()).unwrap();
                            f.write_all(&40u32.to_le_bytes()).unwrap();
                            f.write_all(&w.to_le_bytes()).unwrap();
                            f.write_all(&hgt.to_le_bytes()).unwrap();
                            f.write_all(&1u16.to_le_bytes()).unwrap();
                            f.write_all(&24u16.to_le_bytes()).unwrap();
                            f.write_all(&0u32.to_le_bytes()).unwrap(); // BI_RGB
                            f.write_all(&0u32.to_le_bytes()).unwrap();
                            f.write_all(&[0i32; 4][..].iter().flat_map(|v| v.to_le_bytes())
                                .collect::<Vec<u8>>()[..16])
                                .unwrap();
                            let wu = w as usize;
                            for y in (0..hgt as usize).rev() {
                                f.write_all(&buf[y * wu * 3..(y + 1) * wu * 3]).unwrap();
                                f.write_all(&vec![0u8; row - wu * 3]).unwrap();
                            }
                            match std::fs::write(&out_path, f.into_inner()) {
                                Ok(_) => out(&format!("snap: wrote {out_path}")),
                                Err(e) => out(&format!("snap: write failed: {e}")),
                            }
                        }
                        out(&format!("snap: held {hold} s"));
                        std::thread::sleep(std::time::Duration::from_secs(hold));
                    }
                    None => out("snap: no visible ComboLBox aligned with the combo"),
                }
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("snap: no ComboBox with id={id}")),
        }
        return;
    }
    // `clickrow <id> <row> [settle_ms]`: open the list, let the app's
    // repair settle, then SendInput-click the center of `row` (pure
    // move first — this host ignores coordinates on button events —
    // then in-place down/up). Reports cursel/top/list-visibility
    // before and after. Verifies that clicks on deep rows (beyond the
    // host's native 8-row window) select.
    if args.first().map(|s| s.as_str()) == Some("clickrow") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let row: i32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
        let settle: u64 =
            args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1500);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                out(&format!("clickrow: combo {:08x} id={id}", *h));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                std::thread::sleep(std::time::Duration::from_millis(settle));
                match find_open_list(combo) {
                    Some((list, l, t, r, b)) => {
                        let count =
                            unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0 as i32;
                        let top =
                            unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
                        out(&format!(
                            "clickrow: list {:08x} rect=({l},{t},{r},{b}),{}x{} count={count} top={top}",
                            list.0 as usize, r - l, b - t
                        ));
                        if row < 0 || row >= count {
                            out(&format!("clickrow: row {row} out of range (count={count})"));
                        } else {
                            let mut ir = RECT::default();
                            let ok = unsafe {
                                SendMessageW(
                                    list,
                                    LB_GETITEMRECT,
                                    Some(WPARAM(row as usize)),
                                    Some(LPARAM(std::ptr::addr_of_mut!(ir) as isize)),
                                )
                            };
                            out(&format!(
                                "clickrow: row{row} rect ok={} client=({}, {}, {}, {})",
                                ok.0 as i32, ir.left, ir.top, ir.right, ir.bottom
                            ));
                            let cx = l + (ir.left + ir.right) / 2;
                            let cy = t + (ir.top + ir.bottom) / 2;
                            let mk = |flags: u32, dx: i32, dy: i32| INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 {
                                    mi: MOUSEINPUT {
                                        dx,
                                        dy,
                                        mouseData: 0,
                                        dwExtraInfo: 0,
                                        time: 0,
                                        dwFlags: MOUSE_EVENT_FLAGS(flags),
                                    },
                                },
                            };
                            unsafe {
                                let n = SendInput(
                                    &[mk(
                                        MOUSEEVENTF_ABSOLUTE.0
                                            | MOUSEEVENTF_VIRTUALDESK.0
                                            | MOUSEEVENTF_MOVE.0,
                                        nx(cx),
                                        ny(cy),
                                    )],
                                    std::mem::size_of::<INPUT>() as i32,
                                );
                                out(&format!("clickrow: move sent={n}"));
                            }
                            std::thread::sleep(std::time::Duration::from_millis(50));
                            let mut p = POINT::default();
                            let _ = unsafe { GetCursorPos(&mut p) };
                            out(&format!(
                                "clickrow: cursor at ({},{}), target ({cx},{cy})",
                                p.x, p.y
                            ));
                            unsafe {
                                let d = SendInput(
                                    &[mk(MOUSEEVENTF_LEFTDOWN.0, 0, 0)],
                                    std::mem::size_of::<INPUT>() as i32,
                                );
                                std::thread::sleep(std::time::Duration::from_millis(80));
                                let u = SendInput(
                                    &[mk(MOUSEEVENTF_LEFTUP.0, 0, 0)],
                                    std::mem::size_of::<INPUT>() as i32,
                                );
                                out(&format!("clickrow: down={d} up={u}"));
                            }
                            std::thread::sleep(std::time::Duration::from_millis(400));
                            let cursel =
                                unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0 as i32;
                            let top2 =
                                unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
                            let vis = unsafe { IsWindowVisible(list) } == BOOL(1);
                            out(&format!(
                                "clickrow: after: cursel={cursel} top={top2} list_visible={vis}"
                            ));
                        }
                    }
                    None => out("clickrow: no visible ComboLBox aligned with the combo"),
                }
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("clickrow: no ComboBox with id={id}")),
        }
        return;
    }
    // `scrolltest <id> [hold_secs]`: scroll-capability diagnosis of the
    // open dropdown list. Reports the ComboLBox window styles (is
    // WS_VSCROLL set?), its child structure, LB_GETTOPINDEX, then tries
    // LB_SETTOPINDEX and WM_MOUSEWHEEL and reports whether the top index
    // moved. This decides which scroll mechanism the app-side fix can
    // use (the host's list is only 8 rows tall; the 38-item combos need
    // a working scroll path).
    if args.first().map(|s| s.as_str()) == Some("scrolltest") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let hold: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                out(&format!("scrolltest: combo {:08x} id={id}", *h));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                std::thread::sleep(std::time::Duration::from_millis(400));
                match find_open_list(combo) {
                    Some((list, l, t, r, b)) => {
                        let style = unsafe { GetWindowLongW(list, GWL_STYLE) };
                        let exstyle = unsafe { GetWindowLongW(list, GWL_EXSTYLE) };
                        let vs = (style & 0x200000) != 0;
                        out(&format!(
                            "scrolltest: list {:08x} rect=({l},{t},{r},{b}),{}x{} style={style:08x} ex={exstyle:08x} WS_VSCROLL={vs}",
                            list.0 as usize, r - l, b - t
                        ));
                        // Child structure (the list may wrap a ListBox).
                        let kids: Mutex<Vec<(String, isize)>> = Mutex::new(Vec::new());
                        let mut kg = kids.lock().expect("poisoned");
                        // SAFETY: guard held for the synchronous call.
                        unsafe extern "system" fn kid_cb(h: HWND, l: LPARAM) -> BOOL {
                            let v = &mut *(l.0 as *mut Vec<(String, isize)>);
                            let mut buf = vec![0u16; 64];
                            let n = unsafe { GetClassNameW(h, &mut buf[..]) };
                            let end = (n as usize).min(buf.len());
                            v.push((
                                String::from_utf16_lossy(&buf[..end]),
                                h.0 as isize,
                            ));
                            BOOL(1)
                        }
                        let kslot: *mut Vec<(String, isize)> =
                            &mut *kg as *mut Vec<(String, isize)>;
                        unsafe {
                            let _ =
                                EnumChildWindows(Some(list), Some(kid_cb), LPARAM(kslot as isize));
                        }
                        let kid_rows = std::mem::take(&mut *kg);
                        if kid_rows.is_empty() {
                            out("scrolltest: list has no children (it IS the list)");
                        }
                        for (class, kh) in &kid_rows {
                            out(&format!("scrolltest: child [{class}] {:08x}", *kh as usize));
                        }
                        let probes: Vec<HWND> = std::iter::once(list)
                            .chain(kid_rows.iter().map(|(_, kh)| {
                                HWND(*kh as *mut core::ffi::c_void)
                            }))
                            .collect();
                        for (n, p) in probes.iter().enumerate() {
                            let pcount =
                                unsafe { SendMessageW(*p, LB_GETCOUNT, None, None) }.0 as i32;
                            let ptop =
                                unsafe { SendMessageW(*p, LB_GETTOPINDEX, None, None) }.0 as i32;
                            let pcursel =
                                unsafe { SendMessageW(*p, LB_GETCURSEL, None, None) }.0 as i32;
                            out(&format!(
                                "scrolltest: target{n} count={pcount} top={ptop} cursel={pcursel}",
                            ));
                            // Candidate 1: LB_SETTOPINDEX(3)
                            unsafe {
                                let _ = SendMessageW(*p, LB_SETTOPINDEX, Some(WPARAM(3)), None);
                            }
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            let top_after_set =
                                unsafe { SendMessageW(*p, LB_GETTOPINDEX, None, None) }.0 as i32;
                            out(&format!(
                                "scrolltest: target{n} LB_SETTOPINDEX(3) -> top={top_after_set}",
                            ));
                            // Candidate 2: WM_MOUSEWHEEL (delta -120 = down)
                            let mut lr = RECT::default();
                            let _ = unsafe { GetWindowRect(*p, &mut lr) };
                            let mx = (lr.left + lr.right) / 2;
                            let my = (lr.top + lr.bottom) / 2;
                            let delta = (-120i16) as u16 as u32;
                            let lp = (mx as i32 | ((my as i32) << 16)) as isize;
                            unsafe {
                                let _ = SendMessageW(
                                    *p,
                                    WM_MOUSEWHEEL,
                                    Some(WPARAM(delta as usize)),
                                    Some(LPARAM(lp)),
                                );
                            }
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            let top_after_wheel =
                                unsafe { SendMessageW(*p, LB_GETTOPINDEX, None, None) }.0 as i32;
                            out(&format!(
                                "scrolltest: target{n} WM_MOUSEWHEEL(-120) -> top={top_after_wheel}",
                            ));
                        }
                        out(&format!("scrolltest: held {hold} s"));
                        std::thread::sleep(std::time::Duration::from_secs(hold));
                    }
                    None => out("scrolltest: no visible ComboLBox aligned with the combo"),
                }
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("scrolltest: no ComboBox with id={id}")),
        }
        return;
    }
    // `fix <id> [hold_secs]`: geometry-refresh bisection on the live app
    // combo: applies one candidate refresh per step and measures the
    // visible ComboLBox after each (broken fingerprint: a 2px-tall list
    // right below the combo bottom). A recovered height (~8+ rows)
    // identifies the refresh as the app-side fix.
    if args.first().map(|s| s.as_str()) == Some("fix") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let hold: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(6);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                let mut cr = RECT::default();
                let _ = unsafe { GetWindowRect(combo, &mut cr) };
                let cw = cr.right - cr.left;
                let ch = cr.bottom - cr.top;
                let item_h =
                    unsafe { SendMessageW(combo, CB_GETITEMHEIGHT, Some(WPARAM(0)), None) }
                        .0 as i32;
                let dropped_w =
                    unsafe { SendMessageW(combo, CB_GETDROPPEDWIDTH, None, None) }.0 as i32;
                let count = unsafe { SendMessageW(combo, CB_GETCOUNT, None, None) }.0 as i32;
                let cursel =
                    unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0 as i32;
                out(&format!(
                    "fix: combo {:08x} id={id} rect=({},{},{},{}),{}x{} item_h={item_h} dropped_w={dropped_w} count={count} cursel={cursel}",
                    *h, cr.left, cr.top, cr.right, cr.bottom, cw, ch
                ));
                // Pre-read item strings (needed for the rebuild step).
                let items: Vec<String> = (0..count.max(0))
                    .map(|i| get_string(combo, CB_GETLBTEXT, i as u32, 256))
                    .collect();
                let sel = cursel.max(0) as usize;

                open_measure("step0 baseline ", combo);

                // step 1: no-op MoveWindow on the combo (forces re-layout).
                unsafe {
                    let _ = MoveWindow(combo, cr.left, cr.top, cw, ch, true);
                }
                open_measure("step1 move-same  ", combo);

                // step 2: assert the dropped width explicitly.
                unsafe {
                    let _ = SendMessageW(combo, CB_SETDROPPEDWIDTH, Some(WPARAM(cw as usize)), None);
                }
                open_measure("step2 drop-width ", combo);

                // step 3: re-assert the current selection.
                unsafe {
                    let _ = SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(sel)), None);
                }
                open_measure("step3 reselect   ", combo);

                // step 4: full rebuild (CB_RESETCONTENT + re-add + select),
                // exactly what settings.rs::rebuild_combo does.
                unsafe {
                    let _ = SendMessageW(combo, CB_RESETCONTENT, None, None);
                    for t in &items {
                        let tw = wide(t);
                        let _ =
                            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(tw.as_ptr() as isize)));
                    }
                    let _ = SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(sel)), None);
                }
                open_measure("step4 rebuild    ", combo);

                // step 5: re-show the parent (settings window).
                let parent = unsafe { GetParent(combo) }.unwrap_or(HWND(std::ptr::null_mut()));
                if !parent.is_invalid() {
                    unsafe {
                        let _ = ShowWindow(parent, SW_SHOWNOACTIVATE);
                    }
                    open_measure("step5 parent-show", combo);
                }

                // step 6: no-op SetWindowPos on the parent (geometry update).
                if !parent.is_invalid() {
                    let mut pr = RECT::default();
                    let _ = unsafe { GetWindowRect(parent, &mut pr) };
                    unsafe {
                        let _ = SetWindowPos(
                            parent,
                            None,
                            pr.left,
                            pr.top,
                            pr.right - pr.left,
                            pr.bottom - pr.top,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                    open_measure("step6 parent-pos ", combo);
                }

                // step 7: combo moved one pixel down and back (forces the
                // control to re-derive the dropdown geometry).
                unsafe {
                    let _ = MoveWindow(combo, cr.left, cr.top + 1, cw, ch, true);
                }
                open_measure("step7 move-down  ", combo);
                unsafe {
                    let _ = MoveWindow(combo, cr.left, cr.top, cw, ch, true);
                }

                // Hold the last-open state for a screenshot if a recovery
                // is visible, then close.
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                out(&format!(
                    "fix: final open — list geometry below, held {hold} s (capture now)"
                ));
                std::thread::sleep(std::time::Duration::from_millis(300));
                report_lists("final         ", combo);
                std::thread::sleep(std::time::Duration::from_secs(hold));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("fix: no ComboBox with id={id}")),
        }
        return;
    }
    if args.first().map(|s| s.as_str()) == Some("open") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
        // Optional 4th arg "1": activate the settings window first
        // (SetForegroundWindow + BringWindowToTop) before opening the
        // dropdown — tests the window-activation hypothesis.
        let activate = args.get(3).map(|s| s == "1").unwrap_or(false);
        if activate {
            let fg = unsafe { SetForegroundWindow(sw) };
            let _ = unsafe { BringWindowToTop(sw) };
            out(&format!("activate: SetForegroundWindow -> {fg:?}"));
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let hwnd = HWND(*h as *mut core::ffi::c_void);
                let mut cr = RECT::default();
                let _ = unsafe { GetWindowRect(hwnd, &mut cr) };
                let opened =
                    unsafe { SendMessageW(hwnd, CB_SHOWDROPDOWN, Some(WPARAM(1)), None) }
                        .0 as i32;
                out(&format!(
                    "open: combo {:08x} id={id} rect=({},{},{},{}),{}x{} CB_SHOWDROPDOWN -> {opened}",
                    *h, cr.left, cr.top, cr.right, cr.bottom,
                    cr.right - cr.left, cr.bottom - cr.top
                ));
                // Inspect the combo's child windows while the dropdown is
                // open (the popup list is a "ComboLBox" child for
                // CBS_DROPDOWNLIST): existence, rect, visibility.
                std::thread::sleep(std::time::Duration::from_millis(300));
                let children: Mutex<Vec<(String, i32, i32, i32, i32, bool)>> =
                    Mutex::new(Vec::new());
                let mut cguard = children.lock().unwrap();
                // SAFETY: the guard is held for the whole synchronous
                // EnumChildWindows call; the callback only appends.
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
                let cslot: *mut Vec<(String, i32, i32, i32, i32, bool)> =
                    &mut *cguard as *mut Vec<(String, i32, i32, i32, i32, bool)>;
                unsafe {
                    let _ = EnumChildWindows(
                        Some(hwnd),
                        Some(child_cb),
                        LPARAM(cslot as isize),
                    );
                }
                for (class, l, t, r, b, vis) in &*cguard {
                    out(&format!(
                        "open: combo child: [{class}] rect=({l},{t},{r},{b}) visible={vis}"
                    ));
                }
                drop(cguard);
                // The dropdown list is a top-level popup window owned by
                // the combo (not a child): inventory every top-level
                // window (class, rect, visibility, owner) and hit-test
                // the point where the first list row should be.
                let top: Mutex<Vec<(String, i32, i32, i32, i32, bool, usize)>> =
                    Mutex::new(Vec::new());
                let mut tguard = top.lock().unwrap();
                // SAFETY: the guard is held for the whole synchronous
                // EnumWindows call; the callback only appends.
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
                let tslot: *mut Vec<(String, i32, i32, i32, i32, bool, usize)> =
                    &mut *tguard as *mut Vec<(String, i32, i32, i32, i32, bool, usize)>;
                unsafe {
                    let _ = EnumWindows(Some(top_cb), LPARAM(tslot as isize));
                }
                for (class, l, t, r, b, vis, owner) in &*tguard {
                    out(&format!(
                        "open: top-level: [{class}] rect=({l},{t},{r},{b}) visible={vis} owner={owner:x}"
                    ));
                }
                drop(tguard);
                let hx = cr.left + 40;
                let hy = cr.bottom + 40;
                let hit = unsafe { WindowFromPoint(POINT { x: hx, y: hy }) };
                out(&format!("open: hit-test at ({hx},{hy}) -> {:08x}", hit.0 as usize));
                std::thread::sleep(std::time::Duration::from_secs(secs));
                unsafe {
                    let _ = SendMessageW(hwnd, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("open: no ComboBox with id={id}")),
        }
        return;
    }

    // `resizelist <id> [height] [secs]`: open the combo's dropdown, find the
    // visible ComboLBox aligned with the combo, MoveWindow it to a full-size
    // rect below the combo and re-measure. Tests whether the list window's
    // own geometry can be fixed externally (app-side fix candidate:
    // reposition the ComboLBox on CBN_DROPDOWN).
    if args.first().map(|s| s.as_str()) == Some("resizelist") {
        let id: i32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        let height: i32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(170);
        let secs: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10);
        let target = rows.iter().find(|(_, c, i)| c == "ComboBox" && *i == id);
        match target {
            Some((h, _, _)) => {
                let combo = HWND(*h as *mut core::ffi::c_void);
                let mut cr = RECT::default();
                let _ = unsafe { GetWindowRect(combo, &mut cr) };
                out(&format!(
                    "resizelist: combo {:08x} id={id} rect=({},{},{},{}),{}x{}",
                    *h, cr.left, cr.top, cr.right, cr.bottom,
                    cr.right - cr.left, cr.bottom - cr.top
                ));
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
                }
                std::thread::sleep(std::time::Duration::from_millis(400));
                match find_open_list(combo) {
                    Some((list, l, t, r, b)) => {
                        out(&format!(
                            "resizelist: before ComboLBox {:08x} rect=({l},{t},{r},{b}),{}x{}",
                            list.0 as usize, r - l, b - t
                        ));
                        let moved = unsafe {
                            MoveWindow(list, cr.left, cr.bottom, cr.right - cr.left, height, true)
                        };
                        out(&format!(
                            "resizelist: MoveWindow(list, {}, {}, {}, {}) -> {:?}",
                            cr.left, cr.bottom, cr.right - cr.left, height, moved
                        ));
                        std::thread::sleep(std::time::Duration::from_millis(400));
                        match find_open_list(combo) {
                            Some((_, l2, t2, r2, b2)) => out(&format!(
                                "resizelist: after  ComboLBox rect=({l2},{t2},{r2},{b2}),{}x{}",
                                r2 - l2, b2 - t2
                            )),
                            None => out("resizelist: after — list no longer visible"),
                        }
                        let hx = cr.left + 40;
                        let hy = cr.bottom + 40;
                        let hit = unsafe { WindowFromPoint(POINT { x: hx, y: hy }) };
                        out(&format!(
                            "resizelist: hit-test at ({hx},{hy}) -> {:08x} (list={:08x})",
                            hit.0 as usize, list.0 as usize
                        ));
                        out(&format!("resizelist: held {secs} s — capture now"));
                        std::thread::sleep(std::time::Duration::from_secs(secs));
                    }
                    None => out("resizelist: no visible ComboLBox aligned with the combo"),
                }
                unsafe {
                    let _ = SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(0)), None);
                }
            }
            None => out(&format!("resizelist: no ComboBox with id={id}")),
        }
        return;
    }

    for (h, class, id) in &rows {
        if *class != "ComboBox" && *class != "ListBox" {
            continue;
        }
        let hwnd = HWND(*h as *mut core::ffi::c_void);
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        let mut cr = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut cr) };
        out(&format!(
            "== {} {:08x} [{}] id={} style={style:08x} rect=({},{},{},{}),{}x{}",
            *class,
            *h,
            name_of(*id),
            id,
            cr.left,
            cr.top,
            cr.right,
            cr.bottom,
            cr.right - cr.left,
            cr.bottom - cr.top
        ));
        if *class == "ComboBox" {
            let count = unsafe { SendMessageW(hwnd, CB_GETCOUNT, None, None) }.0 as i32;
            let cursel = unsafe { SendMessageW(hwnd, CB_GETCURSEL, None, None) }.0 as i32;
            out(&format!("   count={count} cursel={cursel}"));
            for i in 0..count {
                let text = get_string(hwnd, CB_GETLBTEXT, i as u32, 256);
                out(&format!("   [{i}] {text:?}"));
            }
        } else {
            let count = unsafe { SendMessageW(hwnd, LB_GETCOUNT, None, None) }.0 as i32;
            let cursel = unsafe { SendMessageW(hwnd, LB_GETCURSEL, None, None) }.0 as i32;
            out(&format!("   count={count} cursel={cursel}"));
            for i in 0..count {
                let text = get_string(hwnd, LB_GETTEXT, i as u32, 256);
                out(&format!("   [{i}] {text:?}"));
            }
        }
    }
    out("done");
}
