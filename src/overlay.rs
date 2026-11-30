//! The transparent topmost overlay window — the Windows counterpart of
//! the reference `OverlayWindow` (borderless, transparent, topmost,
//! never keyable, click-through).
//!
//! Implementation notes:
//! - Window: `WS_POPUP` with
//!   `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
//!   | WS_EX_TRANSPARENT` (fully click-through). The class is
//!   registered once per process (`WndProc` → `DefWindowProcW`); the
//!   window covers the given screen rect (v1: the whole virtual
//!   screen, see docs/PORTING.md).
//! - Frame buffer: one `gdiplus::Framebuffer` — a 32bpp top-down
//!   DIB-Section bound to a private `CreateCompatibleDC(NULL)`;
//!   cleared to fully transparent at the start of every frame, drawn
//!   with GDI+ (`fb.graphics()`, finished with
//!   `gdiplus::finish_graphics`).
//! - Presentation: `UpdateLayeredWindow(hwnd, NULL, pt(frame.x,
//!   frame.y), size, src_dc, pt(0,0), 0,
//!   &BLENDFUNCTION{ AC_SRC_OVER, 255, AC_SRC_ALPHA }, ULW_ALPHA)` —
//!   per-pixel alpha. **The destination `POINT` is in screen
//!   coordinates and positions the window** (docs/PORTING.md).
//! - `reassert_topmost`: `SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
//!   SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` (Windows has no window
//!   levels; the main thread re-asserts periodically as a backstop, and
//!   the wnd_proc re-asserts *reactively* on `WM_WINDOWPOSCHANGED` via
//!   `zorder::reassert_if_demoted` when a visible topmost window moves
//!   in front — v0.9.3, see docs/PORTING.md).
//!
//! GDI+ is main-thread-affine in this app: every call in this module
//! runs on the main thread (see docs/PORTING.md).

use std::io;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::Graphics::GdiPlus::GpGraphics;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, HWND_TOPMOST, MoveWindow,
    RegisterClassW, SetWindowPos, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WM_WINDOWPOSCHANGED,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP, WINDOWPOS,
};

use crate::gdiplus::{self, Framebuffer, PersistentGraphics};
use crate::log;
use crate::types::Rect;

const CLASS_NAME: &str = "TinyHandsWinOverlay";
const WINDOW_TITLE: &str = "TinyHandsWinOverlay";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The window procedure: default handling plus the reactive topmost
/// re-assert (v0.9.3, see `crate::zorder`). The overlay owns no other
/// message state; all painting happens through the layered surface.
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    if msg == WM_WINDOWPOSCHANGED {
        // SAFETY: for WM_WINDOWPOSCHANGED Windows guarantees that a
        // non-null `lparam` points to the message's `WINDOWPOS`; we
        // only read it.
        if lparam.0 != 0 {
            crate::zorder::reassert_if_demoted(hwnd, &*(lparam.0 as *const WINDOWPOS));
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Module handle of the running process (class registration).
fn hinstance() -> io::Result<HINSTANCE> {
    unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .map(|m| HINSTANCE(m.0))
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("GetModuleHandleW failed: {e}"))
        })
}

/// The window class atom (set once registered).
static CLASS_ATOM: OnceLock<u16> = OnceLock::new();

/// Register the overlay window class once per process.
fn ensure_class() -> io::Result<()> {
    if CLASS_ATOM.get().is_none() {
        let instance = hinstance()?;
        // `RegisterClassW` copies the class name into the registration,
        // so the temporary wide buffer may be dropped afterwards.
        let class = wide(CLASS_NAME);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
        if atom == 0 {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("RegisterClassW failed for {CLASS_NAME}"),
            ));
        }
        let _ = CLASS_ATOM.set(atom);
    }
    Ok(())
}

/// The overlay window + its frame buffer.
///
/// The `gdiplus::Framebuffer` (32bpp top-down DIB + private DC) is the
/// single source of pixels; presentation copies it to the layered
/// window with per-pixel alpha. One GDI+ `GpGraphics` may live per
/// frame buffer at a time; `render_frame` reuses the persistent
/// graphics object (created once, flushed per frame — no per-frame
/// create/delete churn). `persistent` is declared BEFORE `fb` so its
/// `GdipDeleteGraphics` runs while the frame buffer's DC is still
/// alive.
pub struct Overlay {
    hwnd: HWND,
    persistent: PersistentGraphics,
    fb: Framebuffer,
    frame: Rect,
}

impl Overlay {
    /// Create the overlay over `screen` (e.g. the virtual-screen rect).
    pub fn create(screen: Rect) -> io::Result<Overlay> {
        ensure_class()?;
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let title = wide(WINDOW_TITLE);
        let exstyle =
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let hwnd = unsafe {
            CreateWindowExW(
                exstyle,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                screen.x,
                screen.y,
                screen.w,
                screen.h,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("CreateWindowExW failed: {e}"))
        })?;
        let fb = Framebuffer::new(screen.w, screen.h)?;
        let persistent = PersistentGraphics::new(fb.dc());
        Ok(Overlay { hwnd, persistent, fb, frame: screen })
    }

    /// The window handle.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The screen rect the overlay currently covers.
    pub fn frame(&self) -> Rect {
        self.frame
    }

    /// Move/resize the overlay to a new screen rect (drops the old
    /// frame buffer, builds a new one, repositions the window with
    /// `MoveWindow`).
    pub fn resize(&mut self, screen: Rect) -> io::Result<()> {
        // The fresh frame buffer gets its own DC; rebind the persistent
        // graphics BEFORE the old frame buffer (and its DC) is dropped.
        let fresh = Framebuffer::new(screen.w, screen.h)?;
        self.persistent = PersistentGraphics::new(fresh.dc());
        self.fb = fresh;
        unsafe {
            MoveWindow(self.hwnd, screen.x, screen.y, screen.w, screen.h, true)
        }
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("MoveWindow failed: {e}"))
        })?;
        self.frame = screen;
        Ok(())
    }

    /// Start a transparent frame, run `draw` (which gets the raw
    /// `*mut GpGraphics` and the frame DIB so it can mix GDI+ draws with
    /// CPU compositing), finish the graphics, and present via
    /// `UpdateLayeredWindow`. `draw` receives the graphics in device
    /// space: pixel (0,0) = top-left of the covered screen rect.
    pub fn render_frame(&mut self, mut draw: impl FnMut(*mut GpGraphics, &Framebuffer)) -> io::Result<()> {
        self.fb.clear();
        let g = self.persistent.graphics()?;
        draw(g, &self.fb);
        gdiplus::flush_graphics(g)?;
        // Present with per-pixel alpha: the destination point is in
        // SCREEN coordinates (it positions the window). The source DC is
        // the frame buffer's OWN DC, which already holds the DIB.
        //
        // IMPORTANT: the DIB must NOT be re-selected into a second DC
        // here. `Framebuffer::new` keeps the HBITMAP selected in
        // `fb.dc`; selecting the same HBITMAP into a fresh presentation
        // DC puts the DIB into two DCs at once, which makes
        // `UpdateLayeredWindow` fail with 0x8007001F (ERROR_GEN_FAILURE)
        // and the hand stays invisible. Presenting via `fb.dc()` (one
        // DC) is verified to work — see `src/bin/capture_probe.rs`
        // (`--appflow` fails, `--appflow-fbdc` succeeds).
        let (w, h) = self.fb.size();
        let pt_dst = POINT { x: self.frame.x, y: self.frame.y };
        let size = SIZE { cx: w, cy: h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let presented = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(self.fb.dc()),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };

        if let Err(e) = presented {
            // Diagnostic: compare the window's actual rect to the DIB
            // size at the moment of failure (a mismatch is the usual
            // cause of 0x8007001F / ERROR_GEN_FAILURE).
            let mut wr = windows::Win32::Foundation::RECT::default();
            let _ = unsafe { GetWindowRect(self.hwnd, &mut wr) };
            log::log(&format!(
                "ULW fail diag: win={}x{} @({},{}) dib={}x{} dst=({},{}): {e}",
                wr.right - wr.left,
                wr.bottom - wr.top,
                wr.left,
                wr.top,
                w,
                h,
                pt_dst.x,
                pt_dst.y
            ));
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("UpdateLayeredWindow failed: {e}"),
            ));
        }
        // Diagnostic hook: when the trigger file `%TEMP%\tinyhands-frame.req`
        // exists, dump the presented frame (alpha preserved) to
        // `%TEMP%\tinyhands-frame.bmp` for off-screen inspection. This is
        // how "the hand is invisible on my display" reports get diagnosed
        // (see docs/PORTING.md).
        let req = std::env::temp_dir().join("tinyhands-frame.req");
        if req.is_file() {
            let out = std::env::temp_dir().join("tinyhands-frame.bmp");
            match self.fb.save_bmp(&out) {
                Ok(()) => log::log(&format!("frame dumped: {}", out.display())),
                Err(e) => log::log(&format!("frame dump failed: {e}")),
            }
            let _ = std::fs::remove_file(&req);
        }
        Ok(())
    }

    /// Show the overlay without taking focus.
    pub fn show(&self) -> io::Result<()> {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    /// Hide the overlay.
    pub fn hide(&self) -> io::Result<()> {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        Ok(())
    }

    /// Re-assert the topmost Z-order.
    pub fn reassert_topmost(&self) -> io::Result<()> {
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("SetWindowPos failed: {e}"))
        })?;
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
