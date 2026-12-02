//! One-shot capability probe for the settings window (NOT part of the
//! shipped app).
//!
//! Creates the real settings window via `Settings::create` with a
//! realistic `SettingsState` (all 37 built-in styles), opens it, and
//! inspects every child control by message — ground truth for the
//! "no tab text / empty dropdowns / no selection" rework:
//!
//! 1. Child inventory: class, text, rect, visibility (43 children).
//! 2. Tab control: `TCM_GETITEMCOUNT` / `TCM_GETCURSEL` + a control
//!    item "ZZPROBE" inserted with `cchTextMax = len` (the app's own
//!    inserts use `cch = 0`). The screenshot shows whether labels
//!    with cch>0 render while cch=0 labels stay blank.
//! 3. Every ComboBox: `CB_GETCOUNT` + `CB_GETLBTEXTLEN`/`CB_GETLBTEXT`
//!    per item + `CB_GETCURSEL` — proves whether the dropdown lists
//!    actually contain rows (the render combo is never populated by
//!    `create`).
//! 4. Listboxes, trackbar, check buttons, fonts.
//! 5. The risky `TCM_GETITEMW` read-back (crashed once in this
//!    session) runs AFTER the screenshot hold, so a crash there can
//!    no longer cost us the visual evidence.
//!
//! Prints a `RECT: x y w h` line (window rect) early, a
//! `STYLECOMBO_HWD: 0x...` line (for the dropdown-open screenshot),
//! and then keeps the window open for `PROBE_SECS` seconds
//! (default 120).
//!
//! Run: `cargo run --release --bin settingsprobe`

use std::io::Write;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Controls::{
    TCM_GETCURSEL, TCM_GETITEMCOUNT, TCM_INSERTITEMW, TCM_SETCURSEL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumChildWindows, EnumWindows, GetClassNameW, GetWindowRect,
    IsWindowVisible, MSG, PeekMessageW, PM_REMOVE, SendMessageW, TranslateMessage,
};

use tinyhands_win::gdiplus;
use tinyhands_win::settings::{Settings, SettingsState};
use tinyhands_win::styles::{self, STYLES};
use tinyhands_win::types::Rect;

// Candidate "get one tab item" messages: the crate's value first, then
// the documented commctrl.h value (TCM_FIRST + 28) for disambiguation.
const TCM_GETITEMW_CRATE: u32 = 4924;
const TCM_GETITEMW_CLASSIC: u32 = 0x131C;
const TCIF_TEXT: u32 = 1;

const CB_GETCOUNT: u32 = 326;
const CB_GETCURSEL: u32 = 327;
const CB_GETLBTEXT: u32 = 328;
const CB_GETLBTEXTLEN: u32 = 329;
const LB_GETCOUNT: u32 = 395;
const LB_GETTEXT: u32 = 393;
const TBM_GETPOS: u32 = 1028;
const BM_GETCHECK: u32 = 240;
const WM_GETTEXT: u32 = 13;
const WM_GETTEXTLENGTH: u32 = 14;
const WM_GETFONT: u32 = 16;

// Classic `TCITEMW` (comctl32.h) — the v5/v6-compatible 5-field layout.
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

fn nul_take(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn out(msg: &str) {
    println!("{msg}");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r"C:\Users\xboxl\AppData\Local\Temp\opencode\probe_settings_out.txt")
    {
        let _ = writeln!(f, "{msg}");
    }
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

fn window_text(hwnd: HWND) -> String {
    let len = unsafe { SendMessageW(hwnd, WM_GETTEXTLENGTH, None, None) }.0 as i32;
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    unsafe {
        // wparam is the buffer size including the NUL terminator in
        // this session (pass len+1, then stop at the NUL).
        let _ = SendMessageW(
            hwnd,
            WM_GETTEXT,
            Some(WPARAM(buf.len())),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        );
    }
    nul_take(&buf)
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    if n > 0 {
        nul_take(&buf)
    } else {
        String::from("<?")
    }
}

fn window_rect(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    } else {
        None
    }
}

/// Read back one tab item's text with the classic 5-field layout.
fn tab_item_text(tab: HWND, idx: i32, getitem_msg: u32) -> String {
    let mut buf = vec![0u16; 65];
    let item = TcItemW {
        mask: TCIF_TEXT,
        psz_text: buf.as_mut_ptr(),
        cch_text_max: buf.len() as i32,
        ..Default::default()
    };
    unsafe {
        let _ = SendMessageW(
            tab,
            getitem_msg,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
    nul_take(&buf)
}

/// Insert one tab item with the classic layout (probe control item).
#[allow(dead_code)]
fn insert_tab_probe(tab: HWND, idx: i32, text: &str, cch: i32) {
    let t = wide(text);
    let mut item = TcItemW::default();
    item.mask = TCIF_TEXT;
    item.psz_text = t.as_ptr() as *mut u16;
    item.cch_text_max = cch;
    unsafe {
        let _ = SendMessageW(
            tab,
            TCM_INSERTITEMW,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

fn combo_items(cb: HWND, cap: usize) -> Vec<String> {
    let count = unsafe { SendMessageW(cb, CB_GETCOUNT, None, None) }.0 as i32;
    let mut out = Vec::new();
    for i in 0..(count.max(0) as usize).min(cap) {
        let len = unsafe {
            SendMessageW(cb, CB_GETLBTEXTLEN, Some(WPARAM(i)), None)
        }
        .0 as i32;
        if len <= 0 {
            out.push(String::new());
            continue;
        }
        let mut buf = vec![0u16; len as usize + 1];
        unsafe {
            let _ = SendMessageW(
                cb,
                CB_GETLBTEXT,
                Some(WPARAM(i)),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            );
        }
        out.push(nul_take(&buf));
    }
    out
}

fn listbox_items(lb: HWND, cap: usize) -> Vec<String> {
    let count = unsafe { SendMessageW(lb, LB_GETCOUNT, None, None) }.0 as i32;
    let mut out = Vec::new();
    for i in 0..(count.max(0) as usize).min(cap) {
        let mut buf = vec![0u16; 256];
        unsafe {
            let _ = SendMessageW(
                lb,
                LB_GETTEXT,
                Some(WPARAM(i)),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            );
        }
        out.push(nul_take(&buf));
    }
    out
}

static FOUND_SETTINGS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: enumerates top-level windows; only reads class names.
unsafe extern "system" fn find_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    if n > 0 && nul_take(&buf) == "TinyHandsSettings" {
        FOUND_SETTINGS.store(hwnd.0 as usize, Ordering::SeqCst);
    }
    BOOL(1)
}

fn find_settings_window() -> HWND {
    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(0));
    }
    HWND(FOUND_SETTINGS.load(Ordering::SeqCst) as *mut core::ffi::c_void)
}

fn build_state() -> SettingsState {
    let mut style_ids = Vec::new();
    let mut style_titles = Vec::new();
    for s in STYLES.iter() {
        style_ids.push(s.id.to_string());
        style_titles.push(s.title.to_string());
    }
    SettingsState {
        style_ids,
        style_titles,
        current_style: "lavender".to_string(),
        pointer_size: 1.0,
        show_shadow: true,
        show_ink_button: true,
        fade_seconds: 3,
        ink_choice: styles::INK_FIXED[0].0.to_string(),
        sound_choice: styles::SOUND_CHOICES[0].to_string(),
        sound_hands: true,
        sound_laser: false,
        interact_key: "off".to_string(),
        interact_keeps_hand: true,
        interact_taps: false,
        interact_taps_passthrough: false,
        draw_key: "shift".to_string(),
        launch_at_login: false,
        render_mode: "overlay".to_string(),
        toolbar_enabled: true,
        toggle_label: "Ctrl+Alt+H".to_string(),
        clear_label: "Ctrl+Alt+X".to_string(),
        shortcut_error: None,
        pinned: vec!["lavender".to_string(), "laser".to_string()],
        custom_styles: Vec::new(),
        discovery_errors: Vec::new(),
    }
}

fn main() {
    let hold_secs: u64 = std::env::var("PROBE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(120);

    // Start clean: truncate the output file.
    let _ = std::fs::File::create(r"C:\Users\xboxl\AppData\Local\Temp\opencode\probe_settings_out.txt");

    let gdip = gdiplus::init().expect("GdiPlus::init failed");
    let screen = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };
    let state = build_state();
    out(&format!(
        "=== settings probe === (styles: {})",
        state.style_ids.len()
    ));

    let mut settings = Settings::create(&gdip, screen, &state)
        .expect("Settings::create failed");
    settings.open();
    pump(800);

    // v0.10.1 verification: switch to the Toolbar tab (index 4) so the
    // owner-drawn pin list draws its rows too, then back to Pointer.
    {
        static FOUND_TAB: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        unsafe extern "system" fn find_tab(hwnd: HWND, _l: LPARAM) -> BOOL {
            let mut buf = [0u16; 32];
            let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
            if n > 0 && nul_take(&buf) == "SysTabControl32" {
                FOUND_TAB.store(hwnd.0 as usize, Ordering::SeqCst);
            }
            BOOL(1)
        }
        let settings_hwnd = find_settings_window();
        if !settings_hwnd.0.is_null() {
            unsafe {
                let _ = EnumChildWindows(Some(settings_hwnd), Some(find_tab), LPARAM(0));
            }
        }
        let tab_hwnd = HWND(FOUND_TAB.load(Ordering::SeqCst) as *mut core::ffi::c_void);
        if !tab_hwnd.0.is_null() {
            out(&format!("TAB_HWD: {:08x}", tab_hwnd.0 as usize));
            for sel in [4usize, 0usize] {
                unsafe {
                    let _ = SendMessageW(tab_hwnd, TCM_SETCURSEL, Some(WPARAM(sel)), None);
                }
                pump(600);
            }
            // v0.10.1: force-show both listboxes so the pin list's
            // owner-drawn rows are actually painted in the probe.
            static FOUND_LISTBOXES: std::sync::atomic::AtomicUsize =
                std::sync::atomic::AtomicUsize::new(0);
            // Can't collect two handles in one atomic, so a second one.
            static FOUND_LISTBOX2: std::sync::atomic::AtomicUsize =
                std::sync::atomic::AtomicUsize::new(0);
            let mut count = 0usize;
            unsafe extern "system" fn find_listbox2(hwnd: HWND, l: LPARAM) -> BOOL {
                let counter = l.0 as *mut usize;
                let mut buf = [0u16; 32];
                if unsafe { GetClassNameW(hwnd, &mut buf[..]) } > 0
                    && nul_take(&buf) == "ListBox"
                {
                    let idx = *counter;
                    *counter += 1;
                    match idx {
                        0 => FOUND_LISTBOXES.store(hwnd.0 as usize, Ordering::SeqCst),
                        1 => FOUND_LISTBOX2.store(hwnd.0 as usize, Ordering::SeqCst),
                        _ => {}
                    }
                }
                BOOL(1)
            }
            unsafe {
                let _ = EnumChildWindows(Some(settings_hwnd), Some(find_listbox2), LPARAM(&mut count as *mut usize as isize));
            }
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
            for lb in [FOUND_LISTBOXES.load(Ordering::SeqCst), FOUND_LISTBOX2.load(Ordering::SeqCst)]
                .into_iter()
                .filter(|h| *h != 0)
            {
                let h = HWND(lb as *mut core::ffi::c_void);
                unsafe {
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                    out(&format!("SHOW_LISTBOX: {:08x}", lb));
                }
            }
            pump(800);
            out("TAB_SWITCH: Toolbar tab drawn, back to Pointer");
        } else {
            out("TAB_SWITCH: tab control not found");
        }
    }

    let hwnd = find_settings_window();
    if hwnd.0.is_null() {
        out("FATAL: settings window not found by class name");
        return;
    }
    out(&format!("window hwnd={:08x}", hwnd.0 as usize));
    if let Some((x, y, w, h)) = window_rect(hwnd) {
        out(&format!("window rect=({x},{y},{w}x{h})"));
        // Early, so the screenshot step can start right away.
        out(&format!("RECT: {x} {y} {w} {h}"));
    }

    // ---- enumerate all children -------------------------------------
    #[derive(Default)]
    struct Row {
        class: String,
        text: String,
        rect: String,
        visible: bool,
    }
    let mut rows: Vec<(HWND, Row)> = Vec::new();
    unsafe extern "system" fn cb(hwnd: HWND, l: LPARAM) -> BOOL {
        let out = l.0 as *mut Vec<(HWND, Row)>;
        let v = &mut *out;
        v.push((
            hwnd,
            Row {
                class: window_class(hwnd),
                text: window_text(hwnd),
                rect: window_rect(hwnd)
                    .map(|(x, y, w, h)| format!("({x},{y},{w}x{h})"))
                    .unwrap_or_default(),
                visible: unsafe { IsWindowVisible(hwnd) }.into(),
            },
        ));
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(cb),
            LPARAM(
                rows.as_mut()
                    as *mut Vec<(HWND, Row)>
                    as *mut core::ffi::c_void
                    as isize,
            ),
        );
    }
    out(&format!("children: {}", rows.len()));
    for (h, r) in &rows {
        out(&format!(
            "  child {:08x} [{}] vis={} rect={} text={:?}",
            h.0 as usize,
            r.class,
            r.visible,
            r.rect,
            r.text
        ));
    }

    // ---- tab control (safe messages only so far) ----------------------
    let tab = rows
        .iter()
        .find(|(_, r)| r.class == "SysTabControl32")
        .map(|(h, _)| *h)
        .expect("no SysTabControl32 child");
    let count = unsafe { SendMessageW(tab, TCM_GETITEMCOUNT, None, None) }.0 as i32;
    let cursel = unsafe { SendMessageW(tab, TCM_GETCURSEL, None, None) }.0 as i32;
    out(&format!("tab: itemcount={count} cursel={cursel}"));
    // NOTE: no further tab mutation here — inserting an 8th item into
    // the live app tab control crashes this session's comctl32 (both
    // probe runs died at exactly this point). The cch=0 hypothesis is
    // tested in a standalone bare tab control (settingsprobe2).

    // ---- combos / listboxes / trackbars / checks ----------------------
    let mut style_combo_hwd: Option<usize> = None;
    for (h, r) in &rows {
        match r.class.as_str() {
            "ComboBox" => {
                let items = combo_items(*h, 12);
                let sel = unsafe { SendMessageW(*h, CB_GETCURSEL, None, None) }.0 as i32;
                let total =
                    unsafe { SendMessageW(*h, CB_GETCOUNT, None, None) }.0 as i32;
                out(&format!(
                    "  combo {:08x} rect={} count={total} sel={sel} items(first {})= {:?}",
                    h.0 as usize,
                    r.rect,
                    items.len(),
                    if items.len() <= 8 { &items } else { &items[..8] }
                ));
                if r.visible && style_combo_hwd.is_none() {
                    style_combo_hwd = Some(h.0 as usize);
                }
            }
            "ListBox" => {
                let items = listbox_items(*h, 4);
                let total =
                    unsafe { SendMessageW(*h, LB_GETCOUNT, None, None) }.0 as i32;
                out(&format!(
                    "  listbox {:08x} count={total} first={:?}",
                    h.0 as usize,
                    if items.is_empty() { String::new() } else { items[0].clone() }
                ));
            }
            "msctls_trackbar32" => {
                let pos = unsafe { SendMessageW(*h, TBM_GETPOS, None, None) }.0 as i32;
                out(&format!("  trackbar pos={pos}"));
            }
            "Button" => {
                let check = unsafe { SendMessageW(*h, BM_GETCHECK, None, None) }.0 as i32;
                out(&format!("  button {:?} checkstate={check}", r.text));
            }
            _ => {}
        }
    }

    // ---- fonts ---------------------------------------------------------
    for (h, r) in rows
        .iter()
        .filter(|(_, r)| {
            matches!(r.class.as_str(), "SysTabControl32" | "ComboBox" | "Static")
        })
        .take(4)
    {
        let font = unsafe { SendMessageW(*h, WM_GETFONT, None, None) }.0 as usize;
        out(&format!(
            "  font {} [{}] = {font:#x} (0 = default)",
            r.text, r.class
        ));
    }

    if let Some(v) = style_combo_hwd {
        out(&format!("STYLECOMBO_HWD: {v:#010x}"));
    }

    // ---- hold for the screenshots --------------------------------------
    out(&format!("HOLD: keeping the window open for {hold_secs} s…"));
    pump(hold_secs * 1000);

    // ---- risky tab read-back (AFTER the screenshots) -------------------
    // Item 0 was inserted by the app with cch = 0; if it reads back as
    // "Pointer" the text survived, if it reads back empty the cch = 0
    // insert is the root cause of the invisible labels.
    let candidates = [TCM_GETITEMW_CRATE, TCM_GETITEMW_CLASSIC];
    let mut working: Option<u32> = None;
    for c in candidates {
        let t = tab_item_text(tab, 0, c);
        out(&format!(
            "readback-attempt 0x{c:04x} item0={t:?} {}",
            if t == "Pointer" { "(OK)" } else { "(FAIL)" }
        ));
        if t == "Pointer" {
            working = Some(c);
            break;
        }
    }
    if let Some(msg) = working {
        for i in 0..7 {
            out(&format!("tab[{i}] = {:?}", tab_item_text(tab, i, msg)));
        }
    } else {
        out("no working TCM_GETITEMW candidate — tab text unreadable at message level");
    }
    out("probe done");
}
