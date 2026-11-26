//! Live "Make your own…" repro driver (NOT part of the shipped app).
//!
//! `addhandprobe.exe <png-path>`
//!   Finds the (hidden) TinyHandsSettings window, fires the add-hand
//!   button via a posted WM_COMMAND (BN_CLICKED = 0, control id 118 =
//!   ID_ADD_HAND; posted because the handler opens a modal dialog and
//!   a synchronous send would deadlock this probe), waits for the
//!   GetOpenFileName dialog, then drives it with REAL input events
//!   (SendInput): bring to foreground, real mouse click on the
//!   filename edit (control 1148) to focus it, select-all + delete,
//!   type the PNG path (KEYEVENTF_UNICODE, layout-independent) and
//!   press a real Enter. The modern common dialog ignores synthetic
//!   WM_COMMAND IDOK / EN_CHANGE (verified empirically), so only
//!   hardware-level input through the system input queue works.
//!   Fallback: a real mouse click on the OK button. Then watches the
//!   app for 120 s and reports whether it died (crash repro) or
//!   stayed alive, and prints the settings-window Static texts as
//!   evidence.
//!
//! `addhandprobe.exe dump`
//!   Lists every top-level window of the app process with class +
//!   title (used to inspect the dialog while it is open).

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_KEYBOARD, INPUT_MOUSE, INPUT_0, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEINPUT, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, SendInput, VIRTUAL_KEY, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowW, GetClassNameW, GetDlgCtrlID,
    GetSystemMetrics, GetMessageExtraInfo, GetWindowRect,
    GetWindowThreadProcessId, PostMessageW, SendMessageW, SetForegroundWindow,
    ShowWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_SHOW,
};

const WM_COMMAND: u32 = 0x0111;
/// Edit control: select a range (start in wparam, end in lparam; -1 =
/// to the end). The raw file-dialog edit does NOT implement Ctrl+A
/// select-all — that combo types a literal 'a' — so the selection is
/// set with EM_SETSEL before the typed path replaces it.
const EM_SETSEL: u32 = 0x00B1;
const WM_GETTEXT: u32 = 0x000D;
const WM_GETTEXTLENGTH: u32 = 0x000E;
/// Win32 button notification codes (winuser.h): BN_CLICKED = 0.
const BN_CLICKED: u32 = 0;
const ID_ADD_HAND: u16 = 118;
const FILENAME_EDIT_ID: i32 = 1148;
const IDOK: i32 = 1;

const DIALOG_TITLE: &str = "Choose a hand image (PNG with a transparent background)";

static SETTINGS: AtomicUsize = AtomicUsize::new(0);
static APP_PID: AtomicUsize = AtomicUsize::new(0);
static STILL_ALIVE: AtomicUsize = AtomicUsize::new(0);
static WANT_ID: AtomicI32 = AtomicI32::new(-1);
static FOUND_ID: AtomicUsize = AtomicUsize::new(0);

fn out(msg: &str) {
    println!("{msg}");
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())])
}

fn is_settings(hwnd: HWND) -> bool {
    class_name(hwnd) == "TinyHandsSettings"
}

fn get_pid(hwnd: HWND) -> u32 {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(std::ptr::addr_of_mut!(pid)));
    }
    pid
}

// SAFETY: callback only reads class names and stores found handles.
extern "system" fn find_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    if is_settings(hwnd) {
        SETTINGS.store(hwnd.0 as usize, Ordering::Relaxed);
    }
    BOOL(1)
}

// SAFETY: callback only reads class names and the owning pid.
extern "system" fn alive_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    if is_settings(hwnd) && get_pid(hwnd) == APP_PID.load(Ordering::Relaxed) as u32 {
        STILL_ALIVE.store(1, Ordering::Relaxed);
    }
    BOOL(1)
}

fn app_gone() -> bool {
    if APP_PID.load(Ordering::Relaxed) == 0 {
        return false;
    }
    STILL_ALIVE.store(0, Ordering::Relaxed);
    unsafe {
        let _ = EnumWindows(Some(alive_cb), LPARAM(0));
    }
    STILL_ALIVE.load(Ordering::Relaxed) == 0
}

// SAFETY: callback only reads the control id and stores the handle.
unsafe extern "system" fn id_cb(h: HWND, _l: LPARAM) -> BOOL {
    if GetDlgCtrlID(h) == WANT_ID.load(Ordering::Relaxed) {
        FOUND_ID.store(h.0 as usize, Ordering::Relaxed);
        return BOOL(0);
    }
    BOOL(1)
}

/// Find a child control by its dialog control id.
fn find_child_by_ctrl_id(parent: HWND, id: i32) -> HWND {
    WANT_ID.store(id, Ordering::Relaxed);
    FOUND_ID.store(0, Ordering::Relaxed);
    unsafe {
        let _ = EnumChildWindows(Some(parent), Some(id_cb), LPARAM(0));
    }
    HWND(FOUND_ID.load(Ordering::Relaxed) as *mut core::ffi::c_void)
}

static FOUND_EDIT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: callback only reads class names and stores the handle.
unsafe extern "system" fn edit_cb(h: HWND, _l: LPARAM) -> BOOL {
    if class_name(h) == "Edit" {
        FOUND_EDIT.store(h.0 as usize, Ordering::Relaxed);
        return BOOL(0);
    }
    BOOL(1)
}

fn find_first_edit(parent: HWND) -> HWND {
    FOUND_EDIT.store(0, Ordering::Relaxed);
    unsafe {
        let _ = EnumChildWindows(Some(parent), Some(edit_cb), LPARAM(0));
    }
    HWND(FOUND_EDIT.load(Ordering::Relaxed) as *mut core::ffi::c_void)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// One real keyboard event into the system input queue.
///
/// SAFETY: well-formed single-INPUT array; SendInput validates it.
unsafe fn key_event(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        // Union literal: initialise exactly one variant.
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: GetMessageExtraInfo().0 as usize,
            },
        },
    };
    let _ = SendInput(std::slice::from_ref(&input), std::mem::size_of::<INPUT>() as i32);
}

/// Press + release one key (0 = key-down only when flags carries
/// KEYEVENTF_UNICODE with wVk = 0).
fn key_press(vk: VIRTUAL_KEY, scan: u16) {
    unsafe {
        key_event(vk, scan, KEYBD_EVENT_FLAGS(0));
        key_event(vk, scan, KEYEVENTF_KEYUP);
    }
}

/// Type one UTF-16 code unit as a Unicode keystroke (layout
/// independent; wVk stays 0, the scan code carries the character).
fn type_char(u: u16) {
    unsafe {
        key_event(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE);
        key_event(VIRTUAL_KEY(0), u, KEYBD_EVENT_FLAGS(4 | 2)); // UNICODE | KEYUP
    }
}

/// The virtual screen bounds (all monitors) in pixels.
fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// A real left mouse click at screen coordinates (x, y).
///
/// SAFETY: well-formed three-INPUT array; SendInput validates it.
unsafe fn mouse_click(x: i32, y: i32) {
    let (vx, vy, vw, vh) = virtual_screen();
    if vw <= 0 || vh <= 0 {
        out("VIRTUAL_SCREEN_UNAVAILABLE");
        return;
    }
    // Absolute mouse coordinates are normalised to [0, 65535] over the
    // virtual screen.
    let nx = (((x - vx).max(0) * 65535) / vw) as i32;
    let ny = (((y - vy).max(0) * 65535) / vh) as i32;
    let mk = |flags: MOUSE_EVENT_FLAGS| INPUT {
        r#type: INPUT_MOUSE,
        // Union literal: initialise exactly one variant.
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: GetMessageExtraInfo().0 as usize,
            },
        },
    };
    let inputs = [
        mk(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE),
        mk(MOUSEEVENTF_LEFTDOWN),
        mk(MOUSEEVENTF_LEFTUP),
    ];
    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

/// List every top-level window of the app process with class + title.
/// (Caller has already resolved the app pid into `APP_PID`.)
fn dump_windows() {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let pid = APP_PID.load(Ordering::Relaxed) as u32;
    out(&format!("target pid={pid}"));
    // SAFETY: callback only reads window properties and prints them.
    unsafe extern "system" fn dump_cb(h: HWND, l: LPARAM) -> BOOL {
        let pid = l.0 as u32;
        let mut wpid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(h, Some(std::ptr::addr_of_mut!(wpid)));
        }
        if wpid == pid {
            let mut cls = vec![0u16; 128];
            let cn = unsafe { GetClassNameW(h, &mut cls[..]) };
            let class = String::from_utf16_lossy(&cls[..cn.max(0) as usize]);
            let mut tit = vec![0u16; 512];
            let tn = unsafe { GetWindowTextW(h, &mut tit[..]) };
            let title = String::from_utf16_lossy(&tit[..tn.max(0) as usize]);
            println!("hwnd={:08x} cls={class} title={title}", h.0 as usize);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(dump_cb), LPARAM(pid as isize));
    }
    out("DUMP_DONE");
}

/// Wait up to `tries` * 100 ms for the dialog to disappear.
fn wait_dialog_closed(tries: u32) -> bool {
    for _ in 0..tries {
        let w = to_wide(DIALOG_TITLE);
        match unsafe { FindWindowW(None, windows::core::PCWSTR(w.as_ptr())) } {
            Ok(h) if h.0.is_null() => return true,
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    false
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "dump" {
        unsafe {
            let _ = EnumWindows(Some(find_cb), LPARAM(0));
        }
        let sw = HWND(SETTINGS.load(Ordering::Relaxed) as *mut core::ffi::c_void);
        if sw.0.is_null() {
            out("FATAL: no TinyHandsSettings window (app running?)");
            return;
        }
        APP_PID.store(get_pid(sw) as usize, Ordering::Relaxed);
        dump_windows();
        return;
    }
    let png_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "usage: addhandprobe <png-path>|dump".to_string());
    out(&format!("target png: {png_path}"));

    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(0));
    }
    let sw = HWND(SETTINGS.load(Ordering::Relaxed) as *mut core::ffi::c_void);
    if sw.0.is_null() {
        out("FATAL: no TinyHandsSettings window");
        return;
    }
    APP_PID.store(get_pid(sw) as usize, Ordering::Relaxed);
    out(&format!(
        "settings window {:08x} pid={}",
        sw.0 as usize,
        APP_PID.load(Ordering::Relaxed)
    ));

    // Show the settings window so the dialog has a visible owner.
    unsafe {
        let _ = ShowWindow(sw, SW_SHOW);
    }
    std::thread::sleep(Duration::from_millis(300));

    // Fire the "Make your own…" button (control id 118).
    let btn = find_child_by_ctrl_id(sw, ID_ADD_HAND as i32);
    out(&format!(
        "add-hand button hwnd={:08x} (ctrl id 118)",
        btn.0 as usize
    ));
    // Post, don't send: the handler opens a modal file dialog on the
    // app's main thread, so a synchronous SendMessageW would block
    // this probe until the dialog closes (and this probe is the only
    // one that can close it).
    unsafe {
        let _ = PostMessageW(
            Some(sw),
            WM_COMMAND,
            WPARAM(((BN_CLICKED << 16) | ID_ADD_HAND as u32) as usize),
            LPARAM(btn.0 as isize),
        );
        out("WM_COMMAND (BN_CLICKED|118) posted");
    }

    // Wait for the file dialog to appear.
    let mut found = false;
    let mut dlg: HWND = HWND(std::ptr::null_mut());
    for _ in 0..150 {
        std::thread::sleep(Duration::from_millis(100));
        if app_gone() {
            out("APP_DIED_BEFORE_DIALOG");
            return;
        }
        let w = to_wide(DIALOG_TITLE);
        let f = unsafe { FindWindowW(None, windows::core::PCWSTR(w.as_ptr())) };
        match f {
            Ok(h) if !h.0.is_null() => {
                dlg = h;
                found = true;
                break;
            }
            _ => {}
        }
    }
    if !found {
        out("NO_DIALOG");
        return;
    }
    out(&format!("dialog hwnd={:08x}", dlg.0 as usize));
    std::thread::sleep(Duration::from_millis(600));

    // Drive the dialog with REAL input events only: the modern common
    // dialog ignores synthetic WM_COMMAND IDOK / EN_CHANGE (verified
    // empirically — the dialog stayed open for both). SendInput events
    // go through the system input queue and are processed by the
    // app's own modal message loop.
    unsafe {
        let _ = ShowWindow(dlg, SW_SHOW);
    }
    // A quick Alt press lets a background process set the foreground
    // (legacy foreground-lock bypass).
    key_press(VK_MENU, 0);
    unsafe {
        let _ = SetForegroundWindow(dlg);
    }
    std::thread::sleep(Duration::from_millis(400));

    // Focus the filename edit with a real mouse click at its centre.
    let mut edit = find_child_by_ctrl_id(dlg, FILENAME_EDIT_ID);
    if edit.0.is_null() {
        edit = find_first_edit(dlg);
    }
    if edit.0.is_null() {
        out("NO_EDIT in dialog");
    } else {
        // SAFETY: GetDlgCtrlID only reads the control id.
        let edit_id = unsafe { GetDlgCtrlID(edit) } as u32;
        out(&format!(
            "filename edit hwnd={:08x} id={edit_id}",
            edit.0 as usize
        ));
        let mut rect = RECT::default();
        match unsafe { GetWindowRect(edit, &mut rect) } {
            Ok(()) => {
                let cx = (rect.left + rect.right) / 2;
                let cy = (rect.top + rect.bottom) / 2;
                unsafe { mouse_click(cx, cy); }
                out(&format!("real click on filename edit at ({cx},{cy})"));
            }
            Err(e) => out(&format!("EDIT_RECT_ERROR {e}")),
        }
    }
    std::thread::sleep(Duration::from_millis(400));

    // Select-all via EM_SETSEL (the raw edit ignores Ctrl+A and would
    // type a literal 'a'), then type the full path — the typed
    // characters replace the selection (KEYEVENTF_UNICODE, layout
    // independent).
    unsafe {
        let _ = SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
    out("edit selection set to all");
    for u in png_path.encode_utf16() {
        type_char(u);
        std::thread::sleep(Duration::from_millis(15));
    }
    out("PATH_TYPED");
    std::thread::sleep(Duration::from_millis(500));

    // Real Enter in the filename edit.
    key_press(VK_RETURN, 0);
    out("real Enter sent");

    let mut closed = wait_dialog_closed(100);
    if !closed {
        // Fallback: a real mouse click on the OK button (control
        // id IDOK = 1).
        let ok_btn = find_child_by_ctrl_id(dlg, IDOK);
        out(&format!(
            "Enter did not close the dialog; OK button hwnd={:08x}; trying a real click",
            ok_btn.0 as usize
        ));
        if !ok_btn.0.is_null() {
            let mut rect = RECT::default();
            match unsafe { GetWindowRect(ok_btn, &mut rect) } {
                Ok(()) => {
                    let cx = (rect.left + rect.right) / 2;
                    let cy = (rect.top + rect.bottom) / 2;
                    unsafe { mouse_click(cx, cy); }
                    out(&format!("real click on OK button at ({cx},{cy})"));
                }
                Err(e) => out(&format!("OK_RECT_ERROR {e}")),
            }
            closed = wait_dialog_closed(100);
        }
    }
    out(if closed { "dialog closed" } else { "dialog still open" });

    // Watch the app for 120 s; report the moment it dies.
    let start = std::time::Instant::now();
    loop {
        if app_gone() {
            out(&format!(
                "APP_DIED after {:?}  ← CRASH REPRODUCED",
                start.elapsed()
            ));
            return;
        }
        if start.elapsed() > Duration::from_secs(120) {
            out("APP_ALIVE after 120 s — no crash");
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }

    // Print the settings-window Static texts as outcome evidence.
    let rows: Mutex<Vec<String>> = Mutex::new(Vec::new());
    // SAFETY: callback only reads texts and stores into the mutex Vec.
    unsafe extern "system" fn rows_cb(h: HWND, l: LPARAM) -> BOOL {
        let out = l.0 as *mut Mutex<Vec<String>>;
        if class_name(h) != "Static" {
            return BOOL(1);
        }
        let len = unsafe { SendMessageW(h, WM_GETTEXTLENGTH, None, None) }.0 as i32;
        if len <= 0 {
            return BOOL(1);
        }
        let mut tb = vec![0u16; len as usize + 1];
        unsafe {
            let _ = SendMessageW(
                h,
                WM_GETTEXT,
                Some(WPARAM(tb.len())),
                Some(LPARAM(tb.as_mut_ptr() as isize)),
            );
        }
        let text = String::from_utf16_lossy(&tb);
        if text.trim().is_empty() {
            return BOOL(1);
        }
        if let Ok(mut v) = (*out).lock() {
            v.push(text);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(Some(sw), Some(rows_cb), LPARAM(&rows as *const _ as isize));
    }
    for t in rows.into_inner().expect("poisoned") {
        out(&format!("STATIC: {t}"));
    }
}
