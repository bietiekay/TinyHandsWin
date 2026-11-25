//! `--traymenu-probe` is NOT run by `main.rs`; build it directly:
//! `cargo run --bin traymenu_probe -- [flags]`.
//!
//! Empirical probe for the tray context menu (see the v0.3 "menu broken
//! after first hand use" report). It drives the REAL production path
//! (`tray::Tray::create` + `Tray::show_menu` with `TPM_RETURNCMD`) and
//! reports, per configuration:
//!
//!   - whether the menu window (`#32768`) appears, and its rect;
//!   - a BMP snapshot of the region around the menu anchor;
//!   - whether a synthesized click on the first menu item returns a
//!     selection from `TrackPopupMenu` (`Some(Toggle)`) or the menu
//!     stays open / returns nothing.
//!
//! Flags:
//!   --overlay    also create + show the real topmost GDI+ overlay
//!                (simulates "pointer is on")
//!   --other-fg   create a foreign top-level window and make it the
//!                foreground window first (simulates "the user was
//!                using another app after using the hand")
//!
//! Exit codes: 0 = menu shown AND a selection returned;
//!            1 = menu shown but no selection (stuck/dismissed);
//!            2 = menu window never appeared;
//!            4 = watchdog: show_menu never returned within 10 s.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::core::BOOL;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FALSE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, TRUE, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
    GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, MSG, RegisterClassW, SetForegroundWindow, ShowWindow, SW_HIDE, SW_SHOW,
    TranslateMessage, WNDCLASSW, WINDOW_EX_STYLE, WINDOW_STYLE, WS_OVERLAPPED, WS_POPUP,
};

const ANCHOR_X: i32 = 1500;
const ANCHOR_Y: i32 = 300;

/// State captured by the raw `EnumWindows` callback (the callback type
/// is a plain `extern "system"` function pointer, so no closures).
static MENU_RECT: Mutex<Option<RECT>> = Mutex::new(None);
static MENU_VISIBLE_COUNT: AtomicUsize = AtomicUsize::new(0);
static MENU_STOP: AtomicBool = AtomicBool::new(false);

/// Find the visible `#32768` menu window; record its rect and stop the
/// enumeration (returning `FALSE` stops `EnumWindows`).
unsafe extern "system" fn enum_menu_proc(hwnd: HWND, _l: LPARAM) -> BOOL {
    if MENU_STOP.load(Ordering::SeqCst) {
        return FALSE;
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    if n > 0 {
        let name = String::from_utf16_lossy(&buf[..n as usize]);
        if name == "#32768" && unsafe { IsWindowVisible(hwnd) }.0 != 0 {
            MENU_VISIBLE_COUNT.fetch_add(1, Ordering::SeqCst);
            let mut r = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
                *MENU_RECT.lock().unwrap() = Some(r);
                MENU_STOP.store(true, Ordering::SeqCst);
                return FALSE;
            }
        }
    }
    TRUE
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn other_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Create a plain top-level window and make it the foreground window
/// (simulates "another app the user was using").
fn make_other_foreground() -> HWND {
    let instance = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .expect("module handle");
    let class = wide("ProbeOtherFg");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(other_wnd_proc);
    wc.hInstance = HINSTANCE(instance.0);
    wc.lpszClassName = PCWSTR(class.as_ptr());
    unsafe {
        RegisterClassW(std::ptr::addr_of!(wc));
    }
    let title = wide("ProbeOtherFg");
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(WS_OVERLAPPED.0),
            500,
            300,
            400,
            300,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )
    }
    .expect("CreateWindowExW (probe other-fg)");
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    hwnd
}

/// A hidden, real (non-message-only) top-level window used as the
/// popup-menu foreground anchor — mirrors the app's hidden main window.
fn make_anchor() -> HWND {
    let instance = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .expect("module handle");
    let class = wide("ProbeAnchor");
    let mut wc = WNDCLASSW::default();
    wc.lpfnWndProc = Some(other_wnd_proc);
    wc.hInstance = HINSTANCE(instance.0);
    wc.lpszClassName = PCWSTR(class.as_ptr());
    unsafe {
        RegisterClassW(std::ptr::addr_of!(wc));
    }
    let title = wide("ProbeAnchor");
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )
    }
    .expect("CreateWindowExW (probe anchor)")
}

/// Create a foreground window and hold it while pumping messages.
/// Runs in its own process for the cross-process menu test: while it
/// owns the foreground, another probe instance opens the tray menu.
fn hold_foreground() -> ! {
    let hwnd = make_other_foreground();
    println!(
        "fg-held hwnd={:x} pid={}",
        hwnd.0 as isize,
        std::process::id()
    );
    let _ = std::io::stdout().flush();
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(25));
        std::process::exit(0);
    });
    let mut msg = MSG::default();
    loop {
        let got = unsafe { GetMessageW(std::ptr::addr_of_mut!(msg), None, 0, 0) };
        if got.0 == 0 || got.0 == -1 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(std::ptr::addr_of!(msg));
            let _ = DispatchMessageW(std::ptr::addr_of!(msg));
        }
    }
    std::process::exit(0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let with_overlay = args.contains(&"--overlay".to_string());
    let other_fg = args.contains(&"--other-fg".to_string());

    if args.contains(&"--hold-fg".to_string()) {
        hold_foreground();
    }

    // Keep the GDI+ startup token alive for the whole process — dropping
    // it shuts GDI+ down (the app keeps it in `App.gdip`).
    let _gdip = tinyhands_win::gdiplus::init().expect("GDI+ init");

    let other = if other_fg {
        Some(make_other_foreground())
    } else {
        None
    };

    let mut overlay = if with_overlay {
        let (x, y, w, h) = tinyhands_win::e2e::virtual_screen();
        let screen = tinyhands_win::types::Rect::new(x, y, w, h);
        Some(
            tinyhands_win::overlay::Overlay::create(screen)
                .expect("overlay create"),
        )
    } else {
        None
    };
    if let Some(o) = overlay.as_mut() {
        o.show().expect("overlay show");
    }

    let anchor = make_anchor();
    let mut tray = tinyhands_win::tray::Tray::create(anchor).expect("tray create");
    thread::sleep(Duration::from_millis(500));

    // Park the cursor at the menu anchor so TrackPopupMenu anchors there.
    tinyhands_win::e2e::send_mouse_move(ANCHOR_X as f32, ANCHOR_Y as f32);
    thread::sleep(Duration::from_millis(300));

    let done = Arc::new(AtomicBool::new(false));
    let watchdog_done = done.clone();
    let watchdog = thread::spawn(move || {
        thread::sleep(Duration::from_secs(10));
        if !watchdog_done.load(Ordering::SeqCst) {
            eprintln!("verdict=STUCK show_menu never returned within 10 s");
            std::process::exit(4);
        }
    });

    // Synthesised interaction: after the menu should be up, locate it,
    // snapshot it, and click the first item.
    let click = thread::spawn(move || {
        thread::sleep(Duration::from_millis(1500));
        unsafe {
            let _ = EnumWindows(Some(enum_menu_proc), LPARAM(0));
        }
        let menu_rect = MENU_RECT.lock().unwrap().clone();
        let visible_count = MENU_VISIBLE_COUNT.load(Ordering::SeqCst);
        match menu_rect {
            Some(r) => {
                println!(
                    "menu window #32768 visible, rect=({},{},{},{}) {}x{}",
                    r.left, r.top, r.right, r.bottom,
                    r.right - r.left,
                    r.bottom - r.top
                );
                // Snapshot the region around the menu (120px margin).
                if let Some((sw, sh, cap)) = tinyhands_win::e2e::capture_screen() {
                    let x0 = (r.left - 60).clamp(0, sw - 1);
                    let y0 = (r.top - 30).clamp(0, sh - 1);
                    let x1 = (r.right + 60).clamp(0, sw);
                    let y1 = (r.bottom + 30).clamp(0, sh);
                    let cw = x1 - x0;
                    let ch = y1 - y0;
                    let mut row: Vec<u8> = vec![0; (cw * 3 + 3) as usize];
                    let mut rows: Vec<Vec<u8>> = Vec::with_capacity(ch as usize);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let (b, g, r2) = tinyhands_win::e2e::sample_bgr(&cap, sw, x, y);
                            row[((x - x0) as usize * 3)..((x - x0) as usize * 3 + 3)]
                                .copy_from_slice(&[b, g, r2]);
                        }
                        rows.push(row.clone());
                    }
                    let bmp_path = std::env::temp_dir()
                        .join("traymenu_probe.bmp");
                    if let Err(e) = save_bmp_24(&bmp_path, cw, ch, &rows) {
                        eprintln!("bmp dump failed: {e}");
                    } else {
                        println!("snapshot: {}", bmp_path.display());
                    }
                }
                // Click the first menu item (upper-left area of the menu).
                let cx = (r.left + r.right) / 2;
                let cy = r.top + 20;
                thread::sleep(Duration::from_millis(200));
                tinyhands_win::e2e::send_mouse_move(cx as f32, cy as f32);
                thread::sleep(Duration::from_millis(200));
                tinyhands_win::e2e::send_mouse_down();
                thread::sleep(Duration::from_millis(100));
                tinyhands_win::e2e::send_mouse_up();
                println!("clicked first item at ({cx},{cy})");
            }
            None => {
                println!(
                    "menu window #32768 NOT found (visible top-levels seen: {visible_count})"
                );
                // Still try to dismiss: click the anchor itself.
                tinyhands_win::e2e::send_mouse_down();
                thread::sleep(Duration::from_millis(100));
                tinyhands_win::e2e::send_mouse_up();
            }
        }
    });

    // Report who owns the foreground before the menu opens — the
    // cross-process foreground is the suspected break state.
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        println!("foreground before menu: <none> (self pid={})", std::process::id());
    } else {
        let mut fg_name = [0u16; 256];
        let fg_n = unsafe { GetClassNameW(fg, &mut fg_name[..]) };
        let fg_class = String::from_utf16_lossy(&fg_name[..fg_n.max(0) as usize]);
        // Note: GetWindowThreadProcessId returns the owning THREAD id.
        let fg_thread = unsafe { GetWindowThreadProcessId(fg, None) };
        println!(
            "foreground before menu: class={fg_class} thread={fg_thread} (self pid={})",
            std::process::id()
        );
    }

    let t0 = std::time::Instant::now();
    let action = tray.show_menu(false, false);
    let elapsed_ms = t0.elapsed().as_millis();
    done.store(true, Ordering::SeqCst);

    let _ = click.join();
    let _ = watchdog;

    if let Some(o) = overlay.as_mut() {
        let _ = o.hide();
    }
    if let Some(w) = other {
        unsafe {
            let _ = ShowWindow(w, SW_HIDE);
            let _ = DestroyWindow(w);
        }
    }

    match action {
        Some(a) => {
            println!("selection returned after {elapsed_ms} ms: {a:?}");
            println!("verdict=MENU_OK");
            std::process::exit(0);
        }
        None => {
            println!("no selection returned after {elapsed_ms} ms");
            println!("verdict=NO_SELECTION");
            std::process::exit(1);
        }
    }
}

/// Write a minimal 24bpp bottom-up BMP from top-down BGR rows.
fn save_bmp_24(path: &std::path::Path, w: i32, h: i32, rows: &[Vec<u8>]) -> std::io::Result<()> {
    let row_bytes = w * 3;
    let pad = (4 - (row_bytes % 4)) % 4;
    let img_size = (row_bytes as usize + pad as usize) * h as usize;
    let mut v: Vec<u8> = Vec::with_capacity(54 + img_size);
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&(54u32 + img_size as u32).to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&54u32.to_le_bytes());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&w.to_le_bytes());
    v.extend_from_slice(&((-h) as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&24u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(img_size as u32).to_le_bytes());
    v.extend_from_slice(&2830u32.to_le_bytes());
    v.extend_from_slice(&2830u32.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    let row_pad = vec![0u8; pad as usize];
    for row in rows.iter().rev() {
        v.extend_from_slice(row);
        v.extend_from_slice(&row_pad);
    }
    std::fs::write(path, v)
}
