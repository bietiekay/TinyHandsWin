//! The bottom toolbar — the Windows counterpart of `Toolbar.swift`.
//!
//! Three layered topmost windows, all GDI+-rendered and auto-hiding:
//!
//! - **Main panel** (reference 300×56, radius 16, dark-glass
//!   `#9E121212` fill + 1px `#1FFFFFFF` border): horizontal buttons —
//!   style buttons (pinned styles + the current style if not pinned;
//!   40×40, radius 10, 64px hand thumbnail; laser = red dot icon),
//!   a 1×24 divider, the ink-colour button (40×40, coloured dot,
//!   hideable via `show_ink_button`), the tap-sound button (40×40,
//!   speaker glyph, muted state), and the exit button (40×40, "X").
//!   Position: horizontally centred on the screen, 14 px above the
//!   bottom of the work area (reference: 14 px above
//!   `visibleFrame.minY`).
//! - **Ink tray** (reference 200×40, radius 14; fitted to its 9
//!   swatches as the reference does, 286×40): 9 swatches
//!   (30×30, radius 15, spacing 2, insets 5/6) — "Match the pointer"
//!   (rainbow dot) + red/orange/yellow/green/blue/purple/white/black.
//!   Opens 8 px above the main panel, centred over the ink button.
//!   Clicking a swatch applies the ink choice and closes the tray.
//! - **First-run hint** (reference 300×36, radius 12, click-through):
//!   "Click to tap · Hold Shift to draw · Hold {key} to click for real ·
//!   Esc to exit" (two centred lines to fit the panel) — visible 10 s
//!   after the first activation (`firstRunHintShown` flag).
//!
//! Auto-hide (reference, 1:1): `revealed = !drawing && (near || now <
//! reveal_until)`; `near` = the cursor inside the panel rect grown by
//! ±80 px horizontally, plus 90 px above and 10 px below. Fades: show
//! 150 ms, hide 350 ms, linear. Presentation: each panel renders its
//! content once into a private `Framebuffer`; a fade copies the content
//! into a per-panel presentation DIB with every pixel's alpha scaled by
//! the fade factor, blitted via `UpdateLayeredWindow`. While the factor
//! is a constant (0 → the window is hidden; 1 → the content surface is
//! blitted directly, no per-pixel work) the steady state does nothing.
//! While revealed the panel receives mouse input (no
//! `WS_EX_TRANSPARENT`; only the hint window is click-through); the
//! input hook passes the panel frame through (published by the app per
//! tick). Clicks are captured by the panel window and reported via
//! `tick()` (the window is `WS_EX_NOACTIVATE`, so clicks never steal
//! focus).
//!
//! All three windows are layered topmost popups; the main panel is
//! created once per activation (the app destroys the whole toolbar on
//! deactivate), the tray and hint are created lazily.

use std::collections::HashMap;
use std::io;
use std::sync::{LazyLock, Mutex, Once};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::Graphics::GdiPlus::{
    GpGraphics, GpPath, InterpolationModeHighQualityBicubic, LineCapRound,
    LineJoinRound, SmoothingModeAntiAlias, UnitPixel,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST,
    RegisterClassW, SetWindowPos, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOMOVE, SWP_NOACTIVATE, SWP_NOSIZE, SystemParametersInfoW,
    SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ULW_ALPHA,
    UpdateLayeredWindow, WNDCLASSW, WINDOWPOS, WINDOW_EX_STYLE, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use crate::gdiplus::{self, Framebuffer, GdiPlus, HandImage};
use crate::log;
use crate::paths;
use crate::styles;
use crate::types::{Pt, Rect};

/// One toolbar click, reported through `tick()`.
#[derive(Debug, Clone)]
pub enum ToolAction {
    /// A style button was clicked (style id).
    PickStyle(String),
    /// The ink button was clicked (open/close the ink tray).
    InkTray,
    /// The sound button was clicked (toggle the tap sound).
    Sound,
    /// The exit button was clicked.
    Exit,
    /// An ink-tray swatch was clicked (ink choice id: "match" or one of
    /// the fixed colour ids).
    InkSwatch(String),
}

/// The toolbar's rendered state (rebuilt on settings changes).
#[derive(Debug, Clone)]
pub struct ToolbarState {
    /// Pinned style ids (reference `pinnedStyles`).
    pub pinned: Vec<String>,
    /// The current style id (appended to the buttons if not pinned).
    pub current: String,
    /// The current ink colour (for the ink button dot), 0xRRGGBB.
    pub ink_color: u32,
    /// Tap sound enabled (for the current style family).
    pub sound_on: bool,
    /// Show the ink button (reference `showInkButton`).
    pub show_ink_button: bool,
}

const CLASS_NAME: &str = "TinyHandsToolbar";
const WINDOW_TITLE: &str = "TinyHandsToolbar";

const PANEL_W: i32 = 300;
const PANEL_H: i32 = 56;
const PANEL_RADIUS: f32 = 16.0;
/// The reference tray is fitted to its 9 swatches (9×30 + 8×2 + 2×6).
const TRAY_W: i32 = 286;
const TRAY_H: i32 = 40;
const TRAY_RADIUS: f32 = 14.0;
const HINT_W: i32 = 300;
const HINT_H: i32 = 36;
const HINT_RADIUS: f32 = 12.0;

const BTN_SIZE: i32 = 40;
const BTN_GAP: i32 = 8;
const BTN_RADIUS: f32 = 10.0;
const PANEL_INSET: i32 = 8;
const DIV_W: i32 = 1;
const DIV_H: i32 = 24;

const SWATCH_SIZE: i32 = 30;
const SWATCH_GAP: i32 = 2;
const SWATCH_INSET_X: i32 = 6;
const SWATCH_INSET_Y: i32 = 5;

const FADE_SHOW_SECS: f64 = 0.150;
const FADE_HIDE_SECS: f64 = 0.350;
const HINT_SECS: f64 = 10.0;
/// Reference `place` offset: 14 px above the work area bottom.
const PANEL_BOTTOM_GAP: i32 = 14;
/// Auto-hide grown rect (reference): ±80 px horizontal, +90 above,
/// +10 below the panel.
const GROWN_H: i32 = 80;
const GROWN_UP: i32 = 90;
const GROWN_DOWN: i32 = 10;

const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_WINDOWPOSCHANGED: u32 = 0x0047;

// 0xAARRGGBB colours (GDI+ solid fills are pre-multiplied).
const PANEL_FILL: u32 = 0x9E121212;
const PANEL_BORDER: u32 = 0x1FFFFFFF;
const DIVIDER_FILL: u32 = 0x2FFFFFFF;
const HIGHLIGHT_FILL: u32 = 0x2EFFFFFF; // white @ 0.18
const TEXT_COLOR: u32 = 0xFFE5E5E5;
const DOT_SHADOW: u32 = 0x59000000; // black @ 0.35
const DOT_HIGHLIGHT: u32 = 0x59FFFFFF; // white @ 0.35
const GLYPH_ON: u32 = 0xD9FFFFFF; // white @ 0.85
const GLYPH_MUTED: u32 = 0x73FFFFFF; // white @ 0.45

/// WndProc → tick loop: the captured click action (at most one per
/// tick; the WndProc is an extern fn with no `self`).
static PENDING: Mutex<Option<ToolAction>> = Mutex::new(None);
/// Window handle → the hit rects (local coordinates) + their actions.
/// `LazyLock`: `HashMap::new()` is not a const fn, so the map cannot be
/// built in a static initializer expression.
static HITS: LazyLock<Mutex<HashMap<isize, Vec<(Rect, ToolAction)>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hinstance() -> std::io::Result<HINSTANCE> {
    let m = unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("GetModuleHandleW failed: {e:?}"),
            )
        })?;
    Ok(HINSTANCE(m.0))
}

/// Register the toolbar window class once per process (all three
/// panels share it; only the ex-style differs per window).
fn ensure_class() -> std::io::Result<()> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let instance = hinstance().expect("module handle for the running process");
        let class = wide(CLASS_NAME);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(toolbar_wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
        if atom == 0 {
            panic!("RegisterClassW failed for {CLASS_NAME}");
        }
    });
    Ok(())
}

/// WndProc of the main panel + ink tray (the hint window is
/// click-through and receives nothing): on WM_LBUTTONDOWN hit-test the
/// stored rects, store the matching action in [`PENDING`], and swallow
/// the click (LRESULT 0). On `WM_WINDOWPOSCHANGED` the reactive
/// topmost re-assert runs (v0.9.3, see `crate::zorder`).
unsafe extern "system" fn toolbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    _w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if msg == WM_LBUTTONDOWN {
        let x = (l.0 & 0xFFFF) as i32;
        let y = ((l.0 >> 16) & 0xFFFF) as i32;
        let mut hit = None;
        if let Ok(guard) = HITS.lock() {
            if let Some(list) = guard.get(&(hwnd.0 as isize)) {
                hit = list
                    .iter()
                    .rev()
                    .find(|(r, _)| {
                        x >= r.x && x < r.x + r.w
                            && y >= r.y && y < r.y + r.h
                    })
                    .map(|(_, a)| a.clone());
            }
        }
        if let Some(action) = hit {
            if let Ok(mut pending) = PENDING.lock() {
                *pending = Some(action);
            }
        }
        return LRESULT(0);
    }
    if msg == WM_WINDOWPOSCHANGED {
        // SAFETY: for WM_WINDOWPOSCHANGED Windows guarantees that a
        // non-null `lparam` points to the message's `WINDOWPOS`; we
        // only read it.
        if l.0 != 0 {
            crate::zorder::reassert_if_demoted(hwnd, &*(l.0 as *const WINDOWPOS));
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, _w, l) }
}

/// One panel's presentation surface: a 32bpp top-down DIB bound to a
/// private DC (mirrors the `gdiplus` DIB layout), blitted to the window
/// with `UpdateLayeredWindow` (per-pixel alpha). Used for the faded
/// copies; at full opacity the content `Framebuffer`'s own DC is
/// blitted directly.
struct PresentDib {
    hbm: HBITMAP,
    dc: HDC,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl PresentDib {
    fn new(w: i32, h: i32) -> io::Result<PresentDib> {
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits = std::ptr::null_mut();
        let hbm = unsafe {
            CreateDIBSection(
                None,
                std::ptr::addr_of!(bmi),
                DIB_RGB_COLORS,
                std::ptr::addr_of_mut!(bits),
                None,
                0,
            )
        }
        .map_err(|_| {
            io::Error::new(io::ErrorKind::Other, "CreateDIBSection (present) failed")
        })?;
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(hbm.0));
            }
            return Err(io::Error::new(
                io::ErrorKind::Other,
                "CreateCompatibleDC (present) failed",
            ));
        }
        unsafe {
            let _ = SelectObject(dc, HGDIOBJ(hbm.0));
        }
        Ok(PresentDib {
            hbm,
            dc,
            bits: bits as *mut u32,
            w,
            h,
        })
    }

    fn write(&self, x: i32, y: i32, v: u32) {
        unsafe {
            *self.bits.add((y * self.w + x) as usize) = v;
        }
    }

    fn present(&self, hwnd: HWND, x: i32, y: i32) {
        present_dc(hwnd, self.dc, self.w, self.h, x, y);
    }
}

impl Drop for PresentDib {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.hbm.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Blit `dc` to the layered window with per-pixel alpha at screen
/// position (x, y). `UpdateLayeredWindow` also *moves* the layered
/// window to the given point, so the panel's real position must be
/// passed on every presentation (a layered window presented at (0,0)
/// ends up over the screen's top-left corner and never receives its
/// clicks).
fn present_dc(hwnd: HWND, dc: HDC, w: i32, h: i32, x: i32, y: i32) {
    let pt = POINT { x, y };
    let size = SIZE { cx: w, cy: h };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pt),
            Some(&size),
            Some(dc),
            Some(&pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    };
}

/// One of the three panels: layered topmost popup + content buffer +
/// presentation DIB + fade state.
struct Panel {
    hwnd: HWND,
    pos: (i32, i32),
    w: i32,
    h: i32,
    content: Framebuffer,
    present: PresentDib,
    shown: bool,
    fade: f64,
    fade_from: f64,
    fade_target: f64,
    fade_start: f64,
}

impl Panel {
    fn create(x: i32, y: i32, w: i32, h: i32, transparent: bool) -> io::Result<Panel> {
        ensure_class()?;
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let name = wide(WINDOW_TITLE);
        // Main panel + tray are clickable (no WS_EX_TRANSPARENT); the
        // hint window is click-through.
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
            | if transparent {
                WS_EX_TRANSPARENT
            } else {
                WINDOW_EX_STYLE(0)
            };
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                PCWSTR(class.as_ptr()),
                PCWSTR(name.as_ptr()),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("CreateWindowExW (panel) failed: {e:?}"))
        })?;
        let content = Framebuffer::new(w, h)?;
        let present = PresentDib::new(w, h)?;
        Ok(Panel {
            hwnd,
            pos: (x, y),
            w,
            h,
            content,
            present,
            shown: false,
            fade: 0.0,
            fade_from: 0.0,
            fade_target: 0.0,
            fade_start: 0.0,
        })
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        // A panel owns its window's lifetime (a replaced first-run
        // hint is dropped inline in `show_hint`, long before the whole
        // toolbar is dropped).
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

// ---- GDI+ drawing helpers (all on the final gdiplus API) --------------

/// Rounded-rect fill = central cross (two fill_rects) + 4 corner
/// ellipses (the standard decomposition — the gdiplus module has no
/// FillPath wrapper).
fn rounded_fill(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) -> io::Result<()> {
    let brush = gdiplus::create_solid_fill(color)?;
    if h >= 2.0 * r {
        gdiplus::fill_rect(g, brush, x, y + r, w, h - 2.0 * r)?;
    }
    if w >= 2.0 * r {
        gdiplus::fill_rect(g, brush, x + r, y, w - 2.0 * r, h)?;
    }
    gdiplus::fill_ellipse(g, brush, x, y, 2.0 * r, 2.0 * r)?;
    gdiplus::fill_ellipse(g, brush, x + w - 2.0 * r, y, 2.0 * r, 2.0 * r)?;
    gdiplus::fill_ellipse(g, brush, x, y + h - 2.0 * r, 2.0 * r, 2.0 * r)?;
    gdiplus::fill_ellipse(g, brush, x + w - 2.0 * r, y + h - 2.0 * r, 2.0 * r, 2.0 * r)?;
    gdiplus::delete_solid_fill(brush)?;
    Ok(())
}

/// Rounded-rect outline path (4 arcs + connecting lines, y-down angles:
/// TL 180°, TR 270°, BR 0°, BL 90°). The path starts and ends at
/// (x, y+r) — closed.
fn rounded_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> io::Result<*mut GpPath> {
    let p = gdiplus::create_path()?;
    gdiplus::add_path_arc(p, x, y, 2.0 * r, 2.0 * r, 180.0, 90.0)?;
    gdiplus::add_path_line(p, x + r, y, x + w - r, y)?;
    gdiplus::add_path_arc(p, x + w - 2.0 * r, y, 2.0 * r, 2.0 * r, 270.0, 90.0)?;
    gdiplus::add_path_line(p, x + w, y + r, x + w, y + h - r)?;
    gdiplus::add_path_arc(p, x + w - 2.0 * r, y + h - 2.0 * r, 2.0 * r, 2.0 * r, 0.0, 90.0)?;
    gdiplus::add_path_line(p, x + w - r, y + h, x + r, y + h)?;
    gdiplus::add_path_arc(p, x, y + h - 2.0 * r, 2.0 * r, 2.0 * r, 90.0, 90.0)?;
    Ok(p)
}

/// 1px rounded border (path inset by 0.5 so the stroke stays inside).
fn rounded_border(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) -> io::Result<()> {
    let p = rounded_path(x + 0.5, y + 0.5, w - 1.0, h - 1.0, r)?;
    let pen = gdiplus::create_pen1(color, 1.0)?;
    gdiplus::set_pen_start_cap(pen, LineCapRound)?;
    gdiplus::set_pen_end_cap(pen, LineCapRound)?;
    gdiplus::set_pen_line_join(pen, LineJoinRound)?;
    gdiplus::draw_path(g, pen, p)?;
    gdiplus::delete_pen(pen)?;
    gdiplus::delete_path(p)?;
    Ok(())
}

/// The laser dot icon in a 40×40 button rect (reference `icon(for:)`
/// laser variant: red glow + solid red disc + pale core).
fn laser_icon(g: *mut GpGraphics, x: i32, y: i32, size: f32) -> io::Result<()> {
    let cx = x as f32 + size / 2.0;
    let cy = y as f32 + size / 2.0;
    let glow = gdiplus::create_solid_fill(0x40FF281E)?; // red @ 0.25
    gdiplus::fill_ellipse(g, glow, cx - 15.0, cy - 15.0, 30.0, 30.0)?;
    gdiplus::delete_solid_fill(glow)?;
    let red = gdiplus::create_solid_fill(styles::INK_RED)?;
    gdiplus::fill_ellipse(g, red, cx - 11.0, cy - 11.0, 22.0, 22.0)?;
    gdiplus::delete_solid_fill(red)?;
    let core = gdiplus::create_solid_fill(0xF2FFDBD1)?; // #FFDBD1 @ 0.95
    gdiplus::fill_ellipse(g, core, cx - 5.0, cy - 5.0, 10.0, 10.0)?;
    gdiplus::delete_solid_fill(core)?;
    Ok(())
}

/// Ink-colour dot (reference `inkDot`): dark drop-shadow ring, the
/// colour disc, a white highlight ellipse.
fn ink_dot(g: *mut GpGraphics, x: i32, y: i32, size: f32, color: u32) -> io::Result<()> {
    let cx = x as f32 + size / 2.0;
    let cy = y as f32 + size / 2.0;
    let r = 9.0;
    let ring = gdiplus::create_solid_fill(DOT_SHADOW)?;
    gdiplus::fill_ellipse(g, ring, cx - r + 1.0, cy - r + 2.0, 2.0 * r + 3.0, 2.0 * r + 3.0)?;
    gdiplus::delete_solid_fill(ring)?;
    let c = gdiplus::create_solid_fill(color | 0xFF00_0000)?;
    gdiplus::fill_ellipse(g, c, cx - r, cy - r, 2.0 * r, 2.0 * r)?;
    gdiplus::delete_solid_fill(c)?;
    let hi = gdiplus::create_solid_fill(DOT_HIGHLIGHT)?;
    gdiplus::fill_ellipse(g, hi, cx - 0.55 * r, cy - 0.65 * r, 0.7 * r, 0.5 * r)?;
    gdiplus::delete_solid_fill(hi)?;
    Ok(())
}

/// Speaker glyph (port of SF "speaker.wave.2.fill"): filled cabinet
/// rect, bold round-joined cone outline, 1-2 wave arcs. Muted = no
/// waves + a small "×" overlay.
fn sound_glyph(g: *mut GpGraphics, x: i32, y: i32, size: f32, on: bool) -> io::Result<()> {
    let color = if on { GLYPH_ON } else { GLYPH_MUTED };
    let ox = x as f32 + size / 2.0 - 9.0;
    let oy = y as f32 + size / 2.0 - 10.0;
    // Cabinet (filled).
    let b = gdiplus::create_solid_fill(color)?;
    gdiplus::fill_rect(g, b, ox + 3.0, oy + 13.0, 5.0, 8.0)?;
    gdiplus::delete_solid_fill(b)?;
    // Cone (triangle; thick round-joined pen reads as solid at this
    // size — the gdiplus module has no FillPath wrapper).
    let cone = gdiplus::create_path()?;
    gdiplus::add_path_line(cone, ox + 8.0, oy + 13.0, ox + 16.0, oy + 5.0)?;
    gdiplus::add_path_line(cone, ox + 16.0, oy + 5.0, ox + 16.0, oy + 27.0)?;
    gdiplus::add_path_line(cone, ox + 16.0, oy + 27.0, ox + 8.0, oy + 19.0)?;
    gdiplus::add_path_line(cone, ox + 8.0, oy + 19.0, ox + 8.0, oy + 13.0)?;
    let pen = gdiplus::create_pen1(color, 3.0)?;
    gdiplus::set_pen_start_cap(pen, LineCapRound)?;
    gdiplus::set_pen_end_cap(pen, LineCapRound)?;
    gdiplus::set_pen_line_join(pen, LineJoinRound)?;
    gdiplus::draw_path(g, pen, cone)?;
    gdiplus::delete_pen(pen)?;
    gdiplus::delete_path(cone)?;
    if on {
        // Two wave arcs to the right of the cone (centre at the cone
        // tip (ox+16, oy+16)); y-down degrees: start 315°, sweep 90°.
        let p1 = gdiplus::create_path()?;
        gdiplus::add_path_arc(p1, ox + 11.0, oy + 11.0, 10.0, 10.0, 315.0, 90.0)?;
        let p2 = gdiplus::create_path()?;
        gdiplus::add_path_arc(p2, ox + 8.0, oy + 8.0, 16.0, 16.0, 315.0, 90.0)?;
        let wpen = gdiplus::create_pen1(color, 2.0)?;
        gdiplus::set_pen_start_cap(wpen, LineCapRound)?;
        gdiplus::set_pen_end_cap(wpen, LineCapRound)?;
        gdiplus::draw_path(g, wpen, p1)?;
        gdiplus::draw_path(g, wpen, p2)?;
        gdiplus::delete_pen(wpen)?;
        gdiplus::delete_path(p1)?;
        gdiplus::delete_path(p2)?;
    } else {
        // Muted: a small "×" over the glyph.
        let xm = gdiplus::create_path()?;
        gdiplus::add_path_line(xm, ox + 10.0, oy + 10.0, ox + 22.0, oy + 22.0)?;
        gdiplus::add_path_line(xm, ox + 22.0, oy + 10.0, ox + 10.0, oy + 22.0)?;
        let xpen = gdiplus::create_pen1(color, 3.0)?;
        gdiplus::set_pen_start_cap(xpen, LineCapRound)?;
        gdiplus::set_pen_end_cap(xpen, LineCapRound)?;
        gdiplus::draw_path(g, xpen, xm)?;
        gdiplus::delete_pen(xpen)?;
        gdiplus::delete_path(xm)?;
    }
    Ok(())
}

/// Exit button "X" (bold, ~20 px, `#E5E5E5`).
fn exit_x(g: *mut GpGraphics, x: i32, y: i32, _size: f32) -> io::Result<()> {
    let family = gdiplus::generic_sans_serif_family()?;
    let font = gdiplus::create_font(family, 20.0, 1, UnitPixel)?;
    let fmt = gdiplus::string_format_generic_default()?;
    let brush = gdiplus::create_solid_fill(TEXT_COLOR)?;
    // The generic string format is top-left aligned; offset the box to
    // centre the glyph inside the button.
    gdiplus::draw_string(g, "X", font, x as f32 + 13.0, y as f32 + 11.0, 15.0, 22.0, fmt, brush)?;
    gdiplus::delete_solid_fill(brush)?;
    gdiplus::delete_string_format(fmt)?;
    gdiplus::delete_font(font)?;
    Ok(())
}

/// Hand thumbnail into a 40×40 button (64 px square crop scaled,
/// high-quality interpolation).
fn hand_thumb(g: *mut GpGraphics, style_id: &str, x: i32, y: i32, size: f32) -> io::Result<()> {
    // Custom hands live in the hands dir (`custom-<id>.png`); built-ins
    // and discovered hands (`hand_<id>.png` beyond the built-ins) in
    // `assets/`.
    let path = if let Some(name) = styles::asset_name(style_id) {
        paths::asset_path(&name)
    } else if styles::is_custom(style_id) {
        crate::custom_hands::hand_path(style_id)
    } else if let Some(p) = crate::discovery::path_for(style_id) {
        p
    } else {
        return Ok(()); // laser has no asset
    };
    let display = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(img) = HandImage::load(&path) else {
        log::log(&format!("toolbar: thumbnail load failed: {display}"));
        return Ok(());
    };
    let Some(metrics) = img.metrics() else {
        return Ok(());
    };
    let Ok(thumb) = img.thumbnail(&metrics, 64) else {
        return Ok(());
    };
    let Ok(timg) = thumb.as_image() else {
        return Ok(());
    };
    gdiplus::set_interpolation_mode(g, InterpolationModeHighQualityBicubic)?;
    gdiplus::draw_image_rect_rect_i(
        g,
        timg,
        x,
        y,
        size as i32,
        size as i32,
        0,
        0,
        64,
        64,
    )?;
    gdiplus::dispose_image(timg);
    Ok(())
}

/// Rainbow "Match the pointer" swatch: three overlapping coloured
/// circles (red/green/blue, semi-transparent — clearly multi-colour).
fn rainbow_dot(g: *mut GpGraphics, cx: f32, cy: f32) -> io::Result<()> {
    let r = 10.0;
    for (dx, dy, color) in [
        (-4.0, -2.0, 0xCCFF291F),
        (4.0, -2.0, 0xCC30C25A),
        (0.0, 5.0, 0xCC0A84FF),
    ] {
        let b = gdiplus::create_solid_fill(color)?;
        gdiplus::fill_ellipse(g, b, cx + dx - r, cy + dy - r, 2.0 * r, 2.0 * r)?;
        gdiplus::delete_solid_fill(b)?;
    }
    Ok(())
}

/// First-run hint content (reference `showHint`): rounded dark
/// background + 1 px border + two 12 px `#E5E5E5` lines.
fn render_hint_content(g: *mut GpGraphics, line1: &str, line2: &str) -> io::Result<()> {
    gdiplus::set_smoothing_mode(g, SmoothingModeAntiAlias)?;
    rounded_fill(g, 0.0, 0.0, HINT_W as f32, HINT_H as f32, HINT_RADIUS, PANEL_FILL)?;
    rounded_border(
        g,
        0.0,
        0.0,
        HINT_W as f32,
        HINT_H as f32,
        HINT_RADIUS,
        PANEL_BORDER,
    )?;
    let family = gdiplus::generic_sans_serif_family()?;
    let font = gdiplus::create_font(family, 12.0, 0, UnitPixel)?;
    let fmt = gdiplus::string_format_generic_default()?;
    let brush = gdiplus::create_solid_fill(TEXT_COLOR)?;
    gdiplus::draw_string(
        g, line1, font, 8.0, 3.0, HINT_W as f32 - 16.0, 15.0, fmt, brush,
    )?;
    gdiplus::draw_string(
        g, line2, font, 8.0, 18.0, HINT_W as f32 - 16.0, 15.0, fmt, brush,
    )?;
    gdiplus::delete_solid_fill(brush)?;
    gdiplus::delete_string_format(fmt)?;
    gdiplus::delete_font(font)?;
    Ok(())
}

// ---- Main panel layout (local panel coordinates) ----------------------

/// The main panel's button row in local panel coordinates.
struct MainLayout {
    /// (style id, rect, laser?) in row order.
    buttons: Vec<(String, Rect, bool)>,
    divider: Rect,
    ink: Option<Rect>,
    sound: Rect,
    exit: Rect,
}

/// Reference row order: style buttons (pinned + current if not pinned),
/// divider, ink (hideable), sound, exit — centred in the fixed 300 px
/// panel; overflow clips (the reference pins at most ~5 styles).
fn layout_main(state: &ToolbarState) -> MainLayout {
    let mut ids: Vec<String> = state.pinned.clone();
    if !ids.contains(&state.current) {
        ids.push(state.current.clone());
    }
    let n_extra: i32 = if state.show_ink_button { 3 } else { 2 };
    let n_items = ids.len() as i32 + 1 + n_extra;
    let total = (n_items - 1) * BTN_GAP
        + ids.len() as i32 * BTN_SIZE
        + DIV_W
        + n_extra * BTN_SIZE;
    let usable = PANEL_W - 2 * PANEL_INSET;
    let mut x = if total > usable {
        PANEL_INSET
    } else {
        (PANEL_W - total) / 2
    };
    let y = (PANEL_H - BTN_SIZE) / 2;
    let mut buttons = Vec::new();
    for id in &ids {
        let is_laser = styles::by_id(id).map(|s| s.laser).unwrap_or(false);
        buttons.push((id.clone(), Rect::new(x, y, BTN_SIZE, BTN_SIZE), is_laser));
        x += BTN_SIZE + BTN_GAP;
    }
    let divider = Rect::new(x, (PANEL_H - DIV_H) / 2, DIV_W, DIV_H);
    x += DIV_W + BTN_GAP;
    let ink = if state.show_ink_button {
        let r = Rect::new(x, y, BTN_SIZE, BTN_SIZE);
        x += BTN_SIZE + BTN_GAP;
        Some(r)
    } else {
        None
    };
    let sound = Rect::new(x, y, BTN_SIZE, BTN_SIZE);
    x += BTN_SIZE + BTN_GAP;
    let exit = Rect::new(x, y, BTN_SIZE, BTN_SIZE);
    MainLayout { buttons, divider, ink, sound, exit }
}

/// Screen position of the main panel: horizontally centred on the
/// given screen rect, 14 px above the bottom of the work area
/// (`SPI_GETWORKAREA`; the screen rect as fallback).
fn work_area_pos(screen: Rect, w: i32, h: i32) -> (i32, i32) {
    let mut r = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::addr_of_mut!(r) as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }.is_ok();
    let bottom = if ok { r.bottom } else { screen.y + screen.h };
    (screen.x + (screen.w - w) / 2, bottom - h - PANEL_BOTTOM_GAP)
}

/// The toolbar (main panel + lazy ink tray + lazy hint).
pub struct Toolbar {
    _screen: Rect,
    main: Panel,
    revealed: bool,
    reveal_until_internal: f64,
    state: ToolbarState,
    button_rects: HashMap<String, Rect>,
    main_hits: Vec<(Rect, ToolAction)>,
    ink_rect: Option<Rect>,
    ink_open: bool,
    tray: Option<Panel>,
    tray_hits: Vec<(Rect, ToolAction)>,
    hint: Option<Panel>,
    hint_until: f64,
}

impl Toolbar {
    /// Create the toolbar for `screen` with the given state. The main
    /// panel is hidden until `show()`.
    pub fn create(gdip: &GdiPlus, screen: Rect, state: &ToolbarState) -> std::io::Result<Toolbar> {
        let _ = gdip;
        // A fresh toolbar never reports a stale click.
        if let Ok(mut pending) = PENDING.lock() {
            *pending = None;
        }
        let (px, py) = work_area_pos(screen, PANEL_W, PANEL_H);
        let main = Panel::create(px, py, PANEL_W, PANEL_H, false)?;
        let mut tb = Toolbar {
            _screen: screen,
            main,
            revealed: false,
            reveal_until_internal: 0.0,
            state: state.clone(),
            button_rects: HashMap::new(),
            main_hits: Vec::new(),
            ink_rect: None,
            ink_open: false,
            tray: None,
            tray_hits: Vec::new(),
            hint: None,
            hint_until: 0.0,
        };
        tb.render_main();
        tb.publish_hits();
        Ok(tb)
    }

    pub fn hwnd(&self) -> HWND {
        self.main.hwnd
    }

    /// The on-screen frame of the revealed main panel (for the
    /// hook passthrough rect; union with the open ink tray, reference
    /// `Toolbar.frame`), `None` while hidden.
    pub fn frame(&self) -> Option<Rect> {
        if !self.revealed {
            return None;
        }
        let mut r = Rect::new(self.main.pos.0, self.main.pos.1,
                              self.main.w, self.main.h);
        if self.ink_open {
            if let Some(t) = &self.tray {
                r = r.union(&Rect::new(t.pos.0, t.pos.1, t.w, t.h));
            }
        }
        Some(r)
    }

    pub fn is_revealed(&self) -> bool {
        self.revealed
    }

    /// The on-screen centre of a style button (e2e: clicking the laser
    /// button). `None` if the style has no button or the panel is
    /// hidden.
    pub fn button_center(&self, style_id: &str) -> Option<Pt> {
        if !self.revealed {
            return None;
        }
        let r = self.button_rects.get(style_id)?;
        Some(Pt::new(
            self.main.pos.0 as f32 + r.x as f32 + r.w as f32 / 2.0,
            self.main.pos.1 as f32 + r.y as f32 + r.h as f32 / 2.0,
        ))
    }

    /// Hit-test a hook-captured screen point against the visible
    /// panels (main panel, then the ink tray while open) and return
    /// the matching action. Mirrors the `toolbar_wnd_proc` hit-test
    /// (same rects, same order) but in screen coordinates — used
    /// because the OS hit-test for the layered panel is unreliable in
    /// some environments.
    pub fn hit_screen(&self, pt: &Pt) -> Option<ToolAction> {
        let local = Pt::new(
            pt.x - self.main.pos.0 as f32,
            pt.y - self.main.pos.1 as f32,
        );
        if (pt.x as i32) >= self.main.pos.0
            && (pt.x as i32) < self.main.pos.0 + self.main.w
            && (pt.y as i32) >= self.main.pos.1
            && (pt.y as i32) < self.main.pos.1 + self.main.h
        {
            return self
                .main_hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains_pt(&local))
                .map(|(_, a)| a.clone());
        }
        if let Some(t) = &self.tray {
            let local = Pt::new(
                pt.x - t.pos.0 as f32,
                pt.y - t.pos.1 as f32,
            );
            if (pt.x as i32) >= t.pos.0
                && (pt.x as i32) < t.pos.0 + t.w
                && (pt.y as i32) >= t.pos.1
                && (pt.y as i32) < t.pos.1 + t.h
            {
                return self
                    .tray_hits
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains_pt(&local))
                    .map(|(_, a)| a.clone());
            }
        }
        None
    }

    /// Rebuild the button layout + rendering for a new state
    /// (settings changed / style picked).
    pub fn set_state(&mut self, state: &ToolbarState) {
        if !state.show_ink_button && self.ink_open {
            self.close_ink_tray();
        }
        self.state = state.clone();
        self.render_main();
        self.publish_hits();
    }

    /// Render the main panel content once into its Framebuffer (the
    /// fade then animates the presentation, not the rendering).
    fn render_main(&mut self) {
        let state = self.state.clone();
        let layout = layout_main(&state);
        self.button_rects = layout
            .buttons
            .iter()
            .map(|(id, r, _)| (id.clone(), *r))
            .collect();
        self.ink_rect = layout.ink;
        let mut hits: Vec<(Rect, ToolAction)> = layout
            .buttons
            .iter()
            .map(|(id, r, _)| (*r, ToolAction::PickStyle(id.clone())))
            .collect();
        if let Some(ink) = layout.ink {
            hits.push((ink, ToolAction::InkTray));
        }
        hits.push((layout.sound, ToolAction::Sound));
        hits.push((layout.exit, ToolAction::Exit));
        self.main_hits = hits;
        if let Ok(g) = self.main.content.graphics() {
            let _ = gdiplus::set_smoothing_mode(g, SmoothingModeAntiAlias);
            let _ = gdiplus::set_interpolation_mode(g, InterpolationModeHighQualityBicubic);
            let _ = rounded_fill(g, 0.0, 0.0, PANEL_W as f32, PANEL_H as f32,
                                 PANEL_RADIUS, PANEL_FILL);
            let _ = rounded_border(g, 0.0, 0.0, PANEL_W as f32, PANEL_H as f32,
                                   PANEL_RADIUS, PANEL_BORDER);
            for (id, r, is_laser) in &layout.buttons {
                if *id == state.current {
                    let _ = rounded_fill(g, r.x as f32, r.y as f32,
                                         r.w as f32, r.h as f32,
                                         BTN_RADIUS, HIGHLIGHT_FILL);
                }
                if *is_laser {
                    let _ = laser_icon(g, r.x, r.y, r.w as f32);
                } else {
                    let _ = hand_thumb(g, id, r.x, r.y, r.w as f32);
                }
            }
            let div = layout.divider;
            if let Ok(db) = gdiplus::create_solid_fill(DIVIDER_FILL) {
                let _ = gdiplus::fill_rect(g, db, div.x as f32, div.y as f32,
                                           div.w as f32, div.h as f32);
                let _ = gdiplus::delete_solid_fill(db);
            }
            if let Some(ink) = layout.ink {
                if self.ink_open {
                    let _ = rounded_fill(g, ink.x as f32, ink.y as f32,
                                         ink.w as f32, ink.h as f32,
                                         BTN_RADIUS, HIGHLIGHT_FILL);
                }
                let _ = ink_dot(g, ink.x, ink.y, ink.w as f32, state.ink_color);
            }
            let _ = sound_glyph(g, layout.sound.x, layout.sound.y,
                                layout.sound.w as f32, state.sound_on);
            let _ = exit_x(g, layout.exit.x, layout.exit.y, layout.exit.w as f32);
            let _ = gdiplus::finish_graphics(g, self.main.content.dc());
        } else {
            log::log("toolbar: main content graphics failed");
        }
        // A visible, fully-faded panel must show the new content.
        if self.main.shown && self.main.fade >= 1.0 {
            present_dc(self.main.hwnd, self.main.content.dc(),
                       self.main.w, self.main.h,
                       self.main.pos.0, self.main.pos.1);
        }
    }

    /// Publish the hit rects to the WndProc registry (main panel always,
    /// ink tray while created).
    fn publish_hits(&mut self) {
        if let Ok(mut m) = HITS.lock() {
            m.insert(self.main.hwnd.0 as isize, self.main_hits.clone());
            if let Some(t) = &self.tray {
                m.insert(t.hwnd.0 as isize, self.tray_hits.clone());
            }
        }
    }

    // ---- Fade + presentation ------------------------------------------
    //
    // These take only the panel (no `self`) so callers may hold other
    // mutable borrows of `Toolbar` fields at the same time.

    /// Present `factor` (0..=1): at 1 the content surface is blitted
    /// directly (no per-pixel work); below that every content pixel's
    /// alpha is scaled by the factor into the presentation DIB.
    fn present(p: &Panel, factor: f32) {
        if factor <= 0.0 {
            return;
        }
        if factor >= 1.0 {
            present_dc(p.hwnd, p.content.dc(), p.w, p.h, p.pos.0, p.pos.1);
            return;
        }
        let (w, h) = p.content.size();
        for y in 0..h {
            for x in 0..w {
                let v = p.content.pixel(x, y);
                let a = ((v >> 24) as f32 * factor).round() as u32;
                p.present.write(x, y, (a << 24) | (v & 0x00FF_FFFF));
            }
        }
        p.present.present(p.hwnd, p.pos.0, p.pos.1);
    }

    /// Advance a panel's fade toward its target; `true` while moving.
    /// `fade_start == 0.0` means "arm on the next tick" (`show()` /
    /// `hide()` carry no timestamp; the tick supplies it).
    fn step_fade(p: &mut Panel, now: f64) -> bool {
        if p.fade == p.fade_target {
            return false;
        }
        if p.fade_start == 0.0 {
            p.fade_start = now;
            p.fade_from = p.fade;
        }
        let dur = if p.fade_target > p.fade_from {
            FADE_SHOW_SECS
        } else {
            FADE_HIDE_SECS
        };
        let t = if dur <= 0.0 {
            1.0
        } else {
            ((now - p.fade_start) / dur).clamp(0.0, 1.0)
        };
        p.fade = p.fade_from + (p.fade_target - p.fade_from) * t;
        if t >= 1.0 {
            p.fade = p.fade_target;
        }
        Self::present(p, p.fade as f32);
        true
    }

    fn finish_hide(p: &mut Panel) {
        if p.shown {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_HIDE);
            }
            p.shown = false;
        }
    }

    fn start_show(p: &mut Panel) {
        if !p.shown {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_SHOWNOACTIVATE);
            }
            p.shown = true;
        }
        if p.fade_target < 1.0 {
            p.fade_target = 1.0;
            p.fade_start = 0.0;
        }
    }

    fn start_hide(p: &mut Panel) {
        if p.fade_target > 0.0 {
            p.fade_target = 0.0;
            p.fade_start = 0.0;
        }
    }

    /// Hide all panels immediately (deactivate): no fade, no stale
    /// clicks.
    fn reset_panel(p: &mut Panel) {
        if p.shown {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_HIDE);
            }
        }
        p.shown = false;
        p.fade = 0.0;
        p.fade_from = 0.0;
        p.fade_target = 0.0;
        p.fade_start = 0.0;
    }

    // ---- Ticks + public API -------------------------------------------

    /// One auto-hide + input tick (called from the app's tick loop):
    /// applies the revealed formula, advances the fades, and returns
    /// the click action captured since the last tick (if any).
    pub fn tick(
        &mut self,
        cursor: &Pt,
        drawing: bool,
        reveal_until: f64,
        now: f64,
    ) -> Option<ToolAction> {
        // Reference formula (1:1): revealed while not drawing and the
        // cursor is near (panel rect grown ±80 h / +90 up / +10 down)
        // or inside the reveal window.
        let grown = Rect::new(
            self.main.pos.0 - GROWN_H,
            self.main.pos.1 - GROWN_UP,
            self.main.w + 2 * GROWN_H,
            self.main.h + GROWN_UP + GROWN_DOWN,
        );
        let near = grown.contains_pt(cursor);
        let reveal = reveal_until.max(self.reveal_until_internal);
        let revealed = !drawing && (near || now < reveal);
        if revealed != self.revealed {
            self.revealed = revealed;
            if revealed {
                Self::start_show(&mut self.main);
            } else {
                Self::start_hide(&mut self.main);
                if self.ink_open {
                    self.close_ink_tray();
                }
            }
        }
        if Self::step_fade(&mut self.main, now)
            && self.main.fade_target <= 0.0
            && self.main.fade <= 0.0
        {
            Self::finish_hide(&mut self.main);
        }
        if let Some(t) = self.tray.as_mut() {
            if Self::step_fade(t, now) && t.fade_target <= 0.0 && t.fade <= 0.0 {
                Self::finish_hide(t);
            }
        }
        if let Some(h) = self.hint.as_mut() {
            // 10 s expiry.
            if self.hint_until > 0.0 && now >= self.hint_until {
                self.hint_until = 0.0;
                Self::start_hide(h);
            }
            if Self::step_fade(h, now) && h.fade_target <= 0.0 && h.fade <= 0.0 {
                Self::finish_hide(h);
            }
        }
        // Drain the click captured since the last tick (if any). A
        // swatch pick closes the tray (reference `setInkOpen(false)`).
        let mut action = None;
        if let Ok(mut pending) = PENDING.lock() {
            action = pending.take();
        }
        if matches!(action, Some(ToolAction::InkSwatch(_))) {
            self.close_ink_tray();
        }
        action
    }

    /// Extend the reveal window (e.g. 3 s on activation, 10 s for the
    /// first-run hint).
    pub fn set_reveal_until(&mut self, now: f64, secs: f64) {
        self.reveal_until_internal = now + secs;
    }

    /// Show the first-run hint (10 s): 300×36, click-through, centred
    /// over the main panel 40 px above it, two 12 px lines of
    /// `#E5E5E5` on the `#9E121212` rounded background.
    pub fn show_hint(&mut self, now: f64, interact_label: &str) {
        // Replace an existing hint (reference: showHint hides first).
        if let Some(old) = self.hint.take() {
            if old.shown {
                unsafe {
                    let _ = ShowWindow(old.hwnd, SW_HIDE);
                }
            }
            drop(old);
        }
        let x = self.main.pos.0 + (PANEL_W - HINT_W) / 2;
        let y = self.main.pos.1 - HINT_H - 40;
        let Ok(panel) = Panel::create(x, y, HINT_W, HINT_H, true) else {
            return;
        };
        let line1 = "Click to tap · Hold Shift to draw";
        let line2 = if interact_label.is_empty() {
            "Esc to exit".to_string()
        } else {
            format!(
                "Hold {interact_label} to click for real · Esc to exit"
            )
        };
        if let Ok(g) = panel.content.graphics() {
            let _ = render_hint_content(g, line1, &line2);
            let _ = gdiplus::finish_graphics(g, panel.content.dc());
        } else {
            log::log("toolbar: hint content graphics failed");
        }
        self.hint = Some(panel);
        self.hint_until = now + HINT_SECS;
        if let Some(h) = self.hint.as_mut() {
            Self::start_show(h);
        }
    }

    /// Open the ink tray: 8 px above the main panel, centred over the
    /// ink button, 9 swatches (match + 8 fixed colours).
    pub fn open_ink_tray(&mut self) {
        if self.ink_open {
            return;
        }
        let Some(ink) = self.ink_rect else {
            return; // no ink button in this state
        };
        let x = self.main.pos.0 + ink.x + ink.w / 2 - TRAY_W / 2;
        let y = self.main.pos.1 - TRAY_H - 8;
        let Ok(tray) = Panel::create(x, y, TRAY_W, TRAY_H, false) else {
            return;
        };
        let mut swatches: Vec<(Rect, ToolAction)> = Vec::new();
        if let Ok(g) = tray.content.graphics() {
            let _ = gdiplus::set_smoothing_mode(g, SmoothingModeAntiAlias);
            let _ = rounded_fill(
                g,
                0.0,
                0.0,
                TRAY_W as f32,
                TRAY_H as f32,
                TRAY_RADIUS,
                PANEL_FILL,
            );
            let _ = rounded_border(
                g,
                0.0,
                0.0,
                TRAY_W as f32,
                TRAY_H as f32,
                TRAY_RADIUS,
                PANEL_BORDER,
            );
            for i in 0..9usize {
                let sx = SWATCH_INSET_X + i as i32 * (SWATCH_SIZE + SWATCH_GAP);
                let sy = SWATCH_INSET_Y;
                let cx = sx as f32 + SWATCH_SIZE as f32 / 2.0;
                let cy = sy as f32 + SWATCH_SIZE as f32 / 2.0;
                if i == 0 {
                    let _ = rainbow_dot(g, cx, cy);
                    swatches.push((
                        Rect::new(sx, sy, SWATCH_SIZE, SWATCH_SIZE),
                        ToolAction::InkSwatch(styles::INK_MATCH.to_string()),
                    ));
                } else if let Some((id, _title, color)) = styles::INK_FIXED.get(i - 1) {
                    let _ = ink_dot(g, sx, sy, SWATCH_SIZE as f32, *color);
                    swatches.push((
                        Rect::new(sx, sy, SWATCH_SIZE, SWATCH_SIZE),
                        ToolAction::InkSwatch(id.to_string()),
                    ));
                }
            }
            let _ = gdiplus::finish_graphics(g, tray.content.dc());
        } else {
            log::log("toolbar: tray content graphics failed");
        }
        self.tray_hits = swatches;
        self.tray = Some(tray);
        self.ink_open = true;
        self.render_main(); // highlight the open ink button
        self.publish_hits();
        if let Some(t) = self.tray.as_mut() {
            Self::start_show(t);
        }
    }

    pub fn close_ink_tray(&mut self) {
        if !self.ink_open {
            return;
        }
        self.ink_open = false;
        if let Some(t) = self.tray.as_mut() {
            Self::start_hide(t);
        }
        self.render_main(); // clear the ink button highlight
    }

    pub fn ink_tray_open(&self) -> bool {
        self.ink_open
    }

    /// Hide all panels (deactivate).
    pub fn hide(&mut self) {
        self.revealed = false;
        self.ink_open = false;
        self.hint_until = 0.0;
        if let Ok(mut pending) = PENDING.lock() {
            *pending = None;
        }
        Self::reset_panel(&mut self.main);
        if let Some(t) = self.tray.as_mut() {
            Self::reset_panel(t);
        }
        if let Some(h) = self.hint.as_mut() {
            Self::reset_panel(h);
        }
    }

    /// Show the main panel at its placed position.
    pub fn show(&mut self) {
        self.revealed = true;
        Self::start_show(&mut self.main);
    }

    /// Re-assert the topmost Z-order of the visible panels (above the
    /// overlay).
    pub fn reassert_topmost(&self) {
        unsafe {
            if self.main.shown {
                let _ = SetWindowPos(
                    self.main.hwnd,
                    Some(HWND_TOPMOST),
                    self.main.pos.0,
                    self.main.pos.1,
                    self.main.w,
                    self.main.h,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            if let Some(t) = self.tray.as_ref() {
                if t.shown {
                    let _ = SetWindowPos(
                        t.hwnd,
                        Some(HWND_TOPMOST),
                        t.pos.0,
                        t.pos.1,
                        t.w,
                        t.h,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            if let Some(h) = self.hint.as_ref() {
                if h.shown {
                    let _ = SetWindowPos(
                        h.hwnd,
                        Some(HWND_TOPMOST),
                        h.pos.0,
                        h.pos.1,
                        h.w,
                        h.h,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }
}

impl Drop for Toolbar {
    fn drop(&mut self) {
        // Never leak a stale click into the next activation.
        if let Ok(mut pending) = PENDING.lock() {
            *pending = None;
        }
        if let Ok(mut m) = HITS.lock() {
            m.remove(&(self.main.hwnd.0 as isize));
            if let Some(t) = &self.tray {
                m.remove(&(t.hwnd.0 as isize));
            }
        }
        // The panels' own `Drop` impls destroy their windows when the
        // struct is deallocated (declaration order: main, tray, hint).
    }
}
