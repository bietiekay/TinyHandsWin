//! GDI+ initialisation, image loading, and drawing primitives — the
//! Windows counterpart of the reference's `NSImage`/`CGImage` asset
//! pipeline (`HandAsset.loadImage` + `HandAsset.measure` +
//! `HandAsset.thumbnail`) plus the drawing half of `ArmView.layer`
//! (ink, arm, laser) that render.rs/overlay.rs build on.
//!
//! - `GdiPlus::init` wraps `GdiplusStartup` (once per process);
//!   dropping the handle calls `GdiplusShutdown`.
//! - `HandImage` decodes one hand asset PNG and exposes the raw 8-bit
//!   alpha channel (row-major, row 0 = top of the image) for
//!   `measure::measure_alpha`, plus a square hand-region thumbnail
//!   for the toolbar buttons.
//! - `icon_from_png` builds an `HICON` from a PNG (tray icons): scaled
//!   to `size`×`size`, optionally tinting the opaque pixels to
//!   `tint` (0xRRGGBB) so the black template silhouettes of the
//!   original menu bar assets stay visible on dark taskbars.
//! - `Framebuffer` is a 32bpp top-down DIB section bound to a private
//!   DC: the shared frame buffer for the overlay window, the render
//!   test PNG, and toolbar button bitmaps.
//!
//! NOTE (windows-rs 0.61.3): the GDI+ handle types (`GpGraphics`,
//! `GpImage`, `GpPen`, ...) are 1-byte opaque tokens — a handle is
//! only valid as the raw `*mut GpX` pointer value that the creation
//! functions write through their `*mut *mut GpX` out-parameters. The
//! wrapper functions below take and return exactly those raw
//! pointers. There is no `GdipCreateGraphicsFromBitmap` in this
//! crate — all graphics are created with `GdipCreateFromHDC` on a DC
//! bound to a 32bpp top-down DIB section.

use std::path::Path;
use std::ptr;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{FALSE, TRUE};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
    BITMAPINFO, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HPALETTE,
};
use windows::Win32::Graphics::GdiPlus::{
    GdipAddPathArc, GdipAddPathBezier, GdipAddPathLine, GdipBitmapLockBits,
    GdipBitmapUnlockBits, GdipCreateBitmapFromHBITMAP, GdipCreateBitmapFromScan0,
    GdipCreateFont, GdipCreateFromHDC, GdipCreateImageAttributes, GdipCreateMatrix,
    GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteFont,
    GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeleteMatrix, GdipDeletePath, GdipDeletePen,
    GdipDeleteStringFormat, GdipDisposeImage, GdipDrawImage, GdipDrawImageRectRectI,
    GdipDrawPath, GdipDrawString, GdipFillEllipse, GdipFillRectangle, GdipFlush,
    GdipGetGenericFontFamilySansSerif, GdipGetImageEncoders, GdipGetImageEncodersSize,
    GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipRestoreGraphics,
    GdipRotateMatrix, GdipSaveGraphics, GdipSaveImageToFile, GdipSetImageAttributesColorMatrix,
    GdipSetClipPath, GdipSetInterpolationMode, GdipSetPenEndCap, GdipSetPenLineJoin,
    GdipSetPenStartCap, GdipSetSmoothingMode, GdipSetWorldTransform,
    GdipStringFormatGetGenericDefault, GdipTranslateMatrix, GdiplusShutdown, GdiplusStartup,
    FillModeAlternate, FlushIntentionFlush, GdiplusStartupInput, GdiplusStartupOutput,
    ImageLockModeRead, InterpolationModeHighQualityBicubic, LineCapRound, LineJoinRound,
    Unit, UnitPixel, ColorAdjustTypeDefault, ColorMatrix,
    ColorMatrixFlagsDefault, CombineMode,
};
use windows::Win32::Graphics::GdiPlus::{
    GpBitmap, GpBrush, GpFont, GpFontFamily, GpGraphics, GpImage, GpImageAttributes, GpPath,
    GpPen, GpSolidFill, GpStringFormat, ImageCodecInfo, InterpolationMode, LineCap, LineJoin,
    Matrix, MatrixOrder, RectF, SmoothingMode, Status, BitmapData, Rect as GdiPlusRect,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

// `GdipDisposeImageAttributes` is not bound in windows-rs 0.61.3
// (the GDI+ disposal entry for `GpImageAttributes`; note the name
// differs from the `GdipDelete*` family — verified against the
// gdiplus.dll export table). Declared here with the same `raw-dylib`
// link attribute the crate's `link!` macro uses, so the resolver
// pulls the symbol from gdiplus.dll.
#[link(name = "gdiplus.dll", kind = "raw-dylib", modifiers = "+verbatim")]
extern "system" {
    fn GdipDisposeImageAttributes(imageattr: *mut GpImageAttributes) -> Status;
}

/// GDI+ success status (0).
fn check_status(st: Status) -> std::io::Result<()> {
    if st.0 == 0 {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("GDI+ call failed (status {:#04x})", st.0),
        ))
    }
}

/// NUL-terminated UTF-16 for a path.
fn wide_path(p: &Path) -> std::io::Result<Vec<u16>> {
    let s = p.to_string_lossy();
    if s.contains('\0') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path contains NUL",
        ));
    }
    Ok(s.encode_utf16().chain(std::iter::once(0)).collect())
}

/// Compare a `PCWSTR` to a literal UTF-8 string.
fn pcwstr_eq(p: PCWSTR, s: &str) -> bool {
    let want: Vec<u16> = s.encode_utf16().collect();
    let ptr = p.0;
    if ptr.is_null() {
        return false;
    }
    for (i, &c) in want.iter().enumerate() {
        if unsafe { *ptr.add(i) } != c {
            return false;
        }
    }
    let last = unsafe { *ptr.add(want.len()) };
    last == 0
}

/// A 32bpp top-down DIB section bound to a private DC.
///
/// For a top-down DIB (`biHeight < 0`) the section memory starts at
/// the top row, so pixel (x, y) (top-left origin) is at
/// `bits + y * stride + x` with stride `4 * w` bytes.
pub struct Framebuffer {
    hbm: HBITMAP,
    dc: HDC,
    bits: *mut core::ffi::c_void,
    w: i32,
    h: i32,
}

impl Framebuffer {
    /// Create a transparent (all zero) `w`×`h` 32bpp top-down frame.
    pub fn new(w: i32, h: i32) -> std::io::Result<Framebuffer> {
        if w <= 0 || h <= 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "frame buffer must be non-empty",
            ));
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize =
            std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits = ptr::null_mut();
        let hbm = unsafe {
            CreateDIBSection(
                None,
                ptr::addr_of!(bmi),
                DIB_RGB_COLORS,
                ptr::addr_of_mut!(bits),
                None,
                0,
            )
        };
        let hbm = match hbm {
            Ok(h) => h,
            Err(e) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("CreateDIBSection failed: {e:?}"),
                ))
            }
        };
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "CreateCompatibleDC failed",
            ));
        }
        unsafe { SelectObject(dc, HGDIOBJ(hbm.0)) };
        Ok(Framebuffer { hbm, dc, bits, w, h })
    }

    /// Pixel size (w, h).
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }

    /// Width in pixels.
    pub fn width(&self) -> i32 {
        self.w
    }

    /// Height in pixels.
    pub fn height(&self) -> i32 {
        self.h
    }

    /// Raw 32bpp BGRA DIB pointer (top-down, stride = width * 4 bytes).
    ///
    /// The pointer is valid for the lifetime of this frame buffer; write
    /// directly to it (e.g. the CPU arm compositor) or pass it to
    /// `GdipCreateHBITMAPFromBitmap` / a `scan0` view.
    pub fn bits(&self) -> *mut u8 {
        self.bits as *mut u8
    }

    /// The DIB handle (for `UpdateLayeredWindow` source DCs, toolbar
    /// bitmaps, ...).
    pub fn hbitmap(&self) -> HBITMAP {
        self.hbm
    }

    /// The private DC bound to this DIB (for `GdipReleaseDC`).
    pub fn dc(&self) -> HDC {
        self.dc
    }

    /// Clear the whole frame to fully transparent (0x00000000).
    pub fn clear(&self) {
        unsafe {
            ptr::write_bytes(self.bits, 0, (self.w * self.h * 4) as usize);
        }
    }

    /// A `*mut GpGraphics` bound to this DC. Only one graphics per DC
    /// at a time; finish it with [`finish_graphics`](crate::gdiplus::finish_graphics)
    /// (passing [`Framebuffer::dc`]).
    pub fn graphics(&self) -> std::io::Result<*mut GpGraphics> {
        let mut g: *mut GpGraphics = ptr::null_mut();
        check_status(unsafe { GdipCreateFromHDC(self.dc, ptr::addr_of_mut!(g)) })?;
        Ok(g)
    }

    /// A GDI+ `*mut GpImage` view of this frame's HBITMAP.
    ///
    /// Valid for the lifetime of this `Framebuffer` (the GDI+ bitmap
    /// references the DIB); dispose with [`dispose_image`].
    pub fn as_image(&self) -> std::io::Result<*mut GpImage> {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        check_status(unsafe {
            GdipCreateBitmapFromHBITMAP(
                self.hbm,
                HPALETTE::default(),
                ptr::addr_of_mut!(bmp),
            )
        })?;
        Ok(bmp as *mut GpImage)
    }

    /// Pixel (x, y) — top-left origin — as 32-bit ARGB.
    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        debug_assert!(x >= 0 && x < self.w && y >= 0 && y < self.h, "pixel out of range");
        let p = unsafe { (self.bits as *mut u32).add((y * self.w + x) as usize) };
        unsafe { *p }
    }

    /// Recolor every opaque pixel to `rgb` (0xRRGGBB), keeping alpha.
    fn tint(&self, rgb: u32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let p = unsafe { (self.bits as *mut u32).add((y * self.w + x) as usize) };
                let v = unsafe { *p };
                if v >> 24 > 0 {
                    unsafe { *p = (v & 0xFF00_0000) | rgb };
                }
            }
        }
    }

    /// Save the frame as a PNG (encoder looked up by mime type
    /// `image/png`).
    ///
    /// The bitmap is built with `GdipCreateBitmapFromScan0` directly
    /// over the DIB memory — a top-down BI_RGB 32bpp DIB is laid out
    /// exactly as GDI+ `32bppARGB` (0xAARRGGBB, little-endian). The
    /// HBITMAP view ([`as_image`]) must not be used for saving:
    /// `HBITMAP`s have no alpha channel, so GDI+ would flatten the
    /// DIB's transparency to opaque (alpha 255) in the PNG.
    pub fn save_png(&self, path: &Path) -> std::io::Result<()> {
        let wide = wide_path(path)?;
        let bmp = scan0_bitmap(self.w, self.h, self.w * 4, self.bits)?;
        let encoder = png_encoder()?;
        check_status(unsafe {
            GdipSaveImageToFile(
                bmp as *mut GpImage,
                PCWSTR(wide.as_ptr()),
                ptr::addr_of!(encoder),
                ptr::null(),
            )
        })?;
        dispose_image(bmp as *mut GpImage);
        Ok(())
    }

    /// Save the frame as a 32bpp top-down BMP (pixel data is the raw
    /// DIB memory — per-pixel alpha is preserved). Used for
    /// diagnostics: dumping the *live* overlay frame for off-screen
    /// inspection (the overlay's `render_frame` checks for a trigger
    /// file and calls this).
    pub fn save_bmp(&self, path: &Path) -> std::io::Result<()> {
        let img_size = (self.w * self.h * 4) as usize;
        let mut out = Vec::with_capacity(54 + img_size);
        // Standard 54-byte header: 14-byte file header (signature,
        // filesize, reserved x2, pixel-data offset) + 40-byte
        // BITMAPINFOHEADER.
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&((54 + img_size) as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // reserved1
        out.extend_from_slice(&0u16.to_le_bytes()); // reserved2
        out.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
        out.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        out.extend_from_slice(&self.w.to_le_bytes());
        out.extend_from_slice(&(-self.h).to_le_bytes()); // top-down
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        out.extend_from_slice(&(img_size as u32).to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes()); // x ppm
        out.extend_from_slice(&0i32.to_le_bytes()); // y ppm
        out.extend_from_slice(&0i32.to_le_bytes()); // clr used
        out.extend_from_slice(&0i32.to_le_bytes()); // clr important
        unsafe {
            out.extend_from_slice(std::slice::from_raw_parts(
                self.bits as *const u8,
                img_size,
            ));
        }
        std::fs::write(path, &out)
    }
}

/// GDI+ `PixelFormat32bppARGB` (0xAARRGGBB, premultiplied alpha) —
/// the `PixelFormat` values are not bound in windows-rs 0.61.3, so
/// the documented gdipluspixelformats.h expression is kept here:
/// index 10, 32 bits, Alpha | GDI | Canonical
/// → `10 | (32 << 8) | 0x40000 | 0x20000 | 0x200000` = `0x0026200A`.
const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;

/// A GDI+ bitmap that directly references an existing 32bpp ARGB
/// buffer (row 0 at the top, `stride` bytes per row). Disposing the
/// bitmap does NOT free the buffer (GDI+ only releases its wrapper
/// object).
pub(crate) fn scan0_bitmap(
    w: i32,
    h: i32,
    stride: i32,
    bits: *mut core::ffi::c_void,
) -> std::io::Result<*mut GpBitmap> {
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    check_status(unsafe {
        GdipCreateBitmapFromScan0(
            w,
            h,
            stride,
            PIXEL_FORMAT_32BPP_ARGB,
            Some(bits as *const u8),
            ptr::addr_of_mut!(bmp),
        )
    })?;
    Ok(bmp)
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.hbm.0));
            let _ = DeleteDC(self.dc);
        }
    }
}
/// Process-wide GDI+ startup token.
#[derive(Debug)]
pub struct GdiPlus {
    // Token from GdiplusStartup; kept so Drop can call GdiplusShutdown.
    token: usize,
}

/// Initialise GDI+ (`GdiplusStartup`). Call once per process.
pub fn init() -> std::io::Result<GdiPlus> {
    let mut token: usize = 0;
    let input = GdiplusStartupInput {
        GdiplusVersion: 3, // GdiplusVersion3
        DebugEventCallback: 0,
        SuppressBackgroundThread: FALSE,
        SuppressExternalCodecs: FALSE,
    };
    let mut output = GdiplusStartupOutput::default();
    check_status(unsafe {
        GdiplusStartup(
            ptr::addr_of_mut!(token),
            ptr::addr_of!(input),
            ptr::addr_of_mut!(output),
        )
    })?;
    Ok(GdiPlus { token })
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe {
            GdiplusShutdown(self.token);
        }
    }
}

/// One decoded hand asset PNG.
pub struct HandImage {
    img: *mut GpImage,
    w: u32,
    h: u32,
}

impl HandImage {
    /// Decode a PNG file into a GDI+ image (`GdipLoadImageFromFile`,
    /// verify `GdipGetImageWidth`/`GdipGetImageHeight`).
    pub fn load(path: &Path) -> std::io::Result<HandImage> {
        let wide = wide_path(path)?;
        let mut img: *mut GpImage = ptr::null_mut();
        check_status(unsafe {
            GdipLoadImageFromFile(PCWSTR(wide.as_ptr()), ptr::addr_of_mut!(img))
        })?;
        let mut w: u32 = 0;
        let mut h: u32 = 0;
        check_status(unsafe { GdipGetImageWidth(img, ptr::addr_of_mut!(w)) })?;
        check_status(unsafe { GdipGetImageHeight(img, ptr::addr_of_mut!(h)) })?;
        if w == 0 || h == 0 {
            dispose_image(img);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "image has zero size",
            ));
        }
        Ok(HandImage { img, w, h })
    }

    /// The underlying image handle (raw pointer, `Copy`).
    pub fn image(&self) -> *mut GpImage {
        self.img
    }

    /// Pixel size (w, h).
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// The 8-bit alpha channel, row-major, row 0 = top of the image,
    /// `w*h` bytes. Renders the image at native size into a 32bpp
    /// top-down frame and unpacks the alpha byte of each pixel.
    pub fn alpha_channel(&self) -> std::io::Result<Vec<u8>> {
        let fb = Framebuffer::new(self.w as i32, self.h as i32)?;
        let g = fb.graphics()?;
        draw_image(g, self.img, 0.0, 0.0)?;
        finish_graphics(g, fb.dc())?;
        let mut alpha = Vec::with_capacity((self.w * self.h) as usize);
        for y in 0..self.h {
            for x in 0..self.w {
                alpha.push((fb.pixel(x as i32, y as i32) >> 24) as u8);
            }
        }
        Ok(alpha)
    }

    /// Every pixel as `0xAARRGGBB` (**premultiplied**, GDI+ convention),
    /// row-major, row 0 = top of the image, `w*h` entries.
    ///
    /// Read from the decoded image via `GdipBitmapLockBits` into a
    /// 32bppARGB lock buffer (GDI+ converts any source format on the
    /// fly) — no re-rendering. `GdipBitmapLockBits` yields **straight**
    /// (un-premultiplied) ARGB, so every semi-transparent pixel is
    /// premultiplied once here ([`premultiply_pixels`]) to fulfil this
    /// contract. Without that step the hand PNGs' anti-aliased
    /// edge pixels (low alpha, bright RGB — the assets are
    /// anti-aliased against a white background) feed the
    /// premultiplied-over compositor (`armcomp`) at up to full
    /// brightness, which renders as a hard white fringe around the
    /// hand. One-time cost per asset load (results are cached in
    /// `rcache::RenderCache::hand_pixels`), zero per-frame cost.
    pub fn argb_pixels(&self) -> std::io::Result<Vec<u32>> {
        let bmp = self.img as *mut GpBitmap;
        let rect = GdiPlusRect {
            X: 0,
            Y: 0,
            Width: self.w as i32,
            Height: self.h as i32,
        };
        let mut data = BitmapData::default();
        check_status(unsafe {
            GdipBitmapLockBits(
                bmp,
                ptr::addr_of!(rect),
                ImageLockModeRead.0 as u32,
                PIXEL_FORMAT_32BPP_ARGB,
                ptr::addr_of_mut!(data),
            )
        })?;
        let mut out = Vec::with_capacity((self.w * self.h) as usize);
        // SAFETY: while locked, `Scan0` points at `w*h` readable
        // pixels; `Stride / 4` pixels per row (32bppARGB lock).
        let scan0 = data.Scan0 as *const u32;
        let stride = (data.Stride / 4) as usize;
        for y in 0..self.h {
            let row = unsafe { scan0.add(y as usize * stride) };
            for x in 0..self.w {
                out.push(unsafe { *row.add(x as usize) });
            }
        }
        check_status(unsafe { GdipBitmapUnlockBits(bmp, ptr::addr_of_mut!(data)) })?;
        premultiply_pixels(&mut out);
        Ok(out)
    }

    /// Measure the hand/rod geometry (calls `measure::measure_alpha`).
    pub fn metrics(&self) -> Option<crate::measure::HandMetrics> {
        let alpha = self.alpha_channel().ok()?;
        crate::measure::measure_alpha(&alpha, self.w, self.h)
    }

    /// Square thumbnail of the hand region for toolbar buttons —
    /// 1:1 with the reference `HandAsset.thumbnail`: crop the square
    /// `max(handW, handH) * 1.06` centred on the hand's centre
    /// (clamped to the image), draw it into a `size`×`size` 32bpp
    /// frame with high-quality interpolation.
    ///
    /// Returns a `Framebuffer` (not a `GpImage`) so the DIB stays
    /// alive with the image — use `hbitmap()` for toolbar buttons or
    /// `as_image()` for GDI+ drawing.
    pub fn thumbnail(
        &self,
        metrics: &crate::measure::HandMetrics,
        size: i32,
    ) -> std::io::Result<Framebuffer> {
        let iw = metrics.w as f32;
        let ih = metrics.h as f32;
        let l = metrics.hand_min_x * iw;
        let r = metrics.hand_max_x * iw;
        let t = metrics.hand_top * ih;
        let b = metrics.wrist * ih;
        let side = (r - l).max(b - t) * 1.06;
        let cx = (l + r) / 2.0;
        let cy = (t + b) / 2.0;
        let mut x0 = (cx - side / 2.0) as i32;
        let mut y0 = (cy - side / 2.0) as i32;
        let mut sw = side as i32;
        let mut sh = sw;
        if x0 < 0 {
            sw -= x0;
            x0 = 0;
        }
        if y0 < 0 {
            sh -= y0;
            y0 = 0;
        }
        if x0 + sw > metrics.w as i32 {
            sw = metrics.w as i32 - x0;
        }
        if y0 + sh > metrics.h as i32 {
            sh = metrics.h as i32 - y0;
        }
        if sw <= 0 || sh <= 0 || size <= 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "empty thumbnail crop",
            ));
        }
        let fb = Framebuffer::new(size, size)?;
        let g = fb.graphics()?;
        set_interpolation_mode(g, InterpolationModeHighQualityBicubic)?;
        draw_image_rect_rect_i(g, self.img, 0, 0, size, size, x0, y0, sw, sh)?;
        finish_graphics(g, fb.dc())?;
        Ok(fb)
    }
}

impl Drop for HandImage {
    fn drop(&mut self) {
        dispose_image(self.img);
    }
}

/// Premultiply straight (un-premultiplied) ARGB pixels in place, per
/// channel with rounding: `c_pm = round(c * A / 255)`.
///
/// `GdipBitmapLockBits` returns straight values (probed via
/// `src/bin/handprobe2.rs`: `assets/hand_glove.png`, row y=384, x=412 →
/// A=1, R=G=B=255, i.e. not premultiplied), while every consumer of
/// [`HandImage::argb_pixels`] — the `armcomp` compositor and
/// `custom_hands::pick_ink` — expects the premultiplied convention
/// (`c <= A`). Fully transparent (A=0) and fully opaque (A=255)
/// pixels pass through unchanged; the result is always a valid
/// premultiplied pixel.
fn premultiply_pixels(pixels: &mut [u32]) {
    for p in pixels.iter_mut() {
        let v = *p;
        let a = (v >> 24) & 0xFF;
        if a == 0 || a == 255 {
            continue;
        }
        let scale = |c: u32| (c * a + 127) / 255;
        *p = (a << 24)
            | (scale((v >> 16) & 0xFF) << 16)
            | (scale((v >> 8) & 0xFF) << 8)
            | scale(v & 0xFF);
    }
}

/// The PNG encoder CLSID (enumerated from GDI+ by mime type).
fn png_encoder() -> std::io::Result<windows::core::GUID> {
    let mut num: u32 = 0;
    let mut size: u32 = 0;
    check_status(unsafe {
        GdipGetImageEncodersSize(ptr::addr_of_mut!(num), ptr::addr_of_mut!(size))
    })?;
    let mut buf = vec![0u8; size as usize];
    check_status(unsafe {
        GdipGetImageEncoders(num, size, buf.as_mut_ptr() as *mut ImageCodecInfo)
    })?;
    let list: &[ImageCodecInfo] =
        unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ImageCodecInfo, num as usize) };
    for e in list {
        if pcwstr_eq(e.MimeType, "image/png") {
            return Ok(e.Clsid);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::Other,
        "no PNG encoder found in GDI+",
    ))
}

/// Build an `HICON` of `size`×`size` from a PNG.
///
/// `tint` (0xRRGGBB, `None` = keep original colours) recolors every
/// opaque pixel (alpha > 0) — used to turn the original black
/// template tray silhouettes into white for dark taskbars.
///
/// The returned `HICON` is owned by the caller (`DestroyIcon`).
pub fn icon_from_png(path: &Path, size: i32, tint: Option<u32>) -> std::io::Result<HICON> {
    let img = HandImage::load(path)?;
    let fb = Framebuffer::new(size, size)?;
    let g = fb.graphics()?;
    set_interpolation_mode(g, InterpolationModeHighQualityBicubic)?;
    draw_image_rect_rect_i(
        g,
        img.img,
        0,
        0,
        size,
        size,
        0,
        0,
        img.w as i32,
        img.h as i32,
    )?;
    finish_graphics(g, fb.dc())?;
    if let Some(t) = tint {
        fb.tint(t);
    }
    // All-zero AND mask (32bpp alpha icons ignore it, but it must exist).
    let mask = unsafe { CreateBitmap(size, size, 1, 1, None) };
    if mask.is_invalid() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "CreateBitmap (AND mask) failed",
        ));
    }
    let info = ICONINFO {
        fIcon: TRUE,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: fb.hbm,
    };
    let icon = unsafe { CreateIconIndirect(ptr::addr_of!(info)) };
    let _ = unsafe { DeleteObject(HGDIOBJ(mask.0)) };
    match icon {
        Ok(i) => Ok(i),
        Err(e) => Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("CreateIconIndirect failed: {e:?}"),
        )),
    }
}
// -------------------------------------------------------------------
// GDI+ drawing primitives (wrappers around the raw-pointer bindings).
//
// Handles are raw `*mut GpX` pointers (the 0.61.3 `GpX` types are
// 1-byte tokens; only the pointer value is the actual handle).
// -------------------------------------------------------------------

/// Draw `img` at its native size at (x, y).
pub fn draw_image(g: *mut GpGraphics, img: *mut GpImage, x: f32, y: f32) -> std::io::Result<()> {
    check_status(unsafe { GdipDrawImage(g, img, x, y) })
}

/// Draw the source rect (pixels, `UnitPixel`) into the dest rect (pixels).
pub fn draw_image_rect_rect_i(
    g: *mut GpGraphics,
    img: *mut GpImage,
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
    sx: i32,
    sy: i32,
    sw: i32,
    sh: i32,
) -> std::io::Result<()> {
    check_status(unsafe {
        GdipDrawImageRectRectI(
            g,
            img,
            dx,
            dy,
            dw,
            dh,
            sx,
            sy,
            sw,
            sh,
            UnitPixel,
            ptr::null(),
            0,
            ptr::null_mut(),
        )
    })
}

/// Draw the source rect (pixels, `UnitPixel`) into the dest rect
/// (pixels) with per-image colour attributes (the arm-shadow
/// silhouette passes).
pub fn draw_image_rect_rect_i_attributes(
    g: *mut GpGraphics,
    img: *mut GpImage,
    attributes: *const GpImageAttributes,
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
    sx: i32,
    sy: i32,
    sw: i32,
    sh: i32,
) -> std::io::Result<()> {
    check_status(unsafe {
        GdipDrawImageRectRectI(
            g,
            img,
            dx,
            dy,
            dw,
            dh,
            sx,
            sy,
            sw,
            sh,
            UnitPixel,
            attributes,
            0,
            ptr::null_mut(),
        )
    })
}

/// Create a `GpImageAttributes` for per-draw colour adjustments
/// (arm-shadow silhouettes).
pub fn create_image_attributes() -> std::io::Result<*mut GpImageAttributes> {
    let mut h = ptr::null_mut();
    check_status(unsafe { GdipCreateImageAttributes(std::ptr::addr_of_mut!(h)) })?;
    Ok(h)
}

/// Release a `GpImageAttributes`.
pub fn delete_image_attributes(h: *mut GpImageAttributes) {
    if !h.is_null() {
        unsafe { GdipDisposeImageAttributes(h) };
    }
}

/// Set a silhouette colour matrix on the attributes: RGB → 0,
/// A' = `k`·A (row-major 5×5 matrix: the alpha row starts at m[15],
/// the A-coefficient is m[18], the homogeneous identity is m[24]).
pub fn set_silhouette_color_matrix(h: *mut GpImageAttributes, k: f32) -> std::io::Result<()> {
    let mut m = [0.0f32; 25];
    m[18] = k;
    m[24] = 1.0;
    let matrix = ColorMatrix { m };
    check_status(unsafe {
        GdipSetImageAttributesColorMatrix(
            h,
            ColorAdjustTypeDefault,
            true,
            std::ptr::addr_of!(matrix),
            ptr::null(),
            ColorMatrixFlagsDefault,
        )
    })
}

/// Replace the graphics clip region with a path (custom-hands rod
/// gradient; `CombineModeReplace` per the documented signature).
pub fn set_clip_path(g: *mut GpGraphics, path: *mut GpPath, mode: CombineMode) -> std::io::Result<()> {
    check_status(unsafe { GdipSetClipPath(g, path, mode) })
}

/// Interpolation used when scaling images.
pub fn set_interpolation_mode(
    g: *mut GpGraphics,
    mode: InterpolationMode,
) -> std::io::Result<()> {
    check_status(unsafe { GdipSetInterpolationMode(g, mode) })
}

/// A `*mut GpGraphics` bound to an existing DC (counterpart of
/// `Framebuffer::graphics` for foreign DCs — e.g. the capture mode's
/// memory DC holding the background DIB section). The DC's currently
/// selected bitmap is the drawing surface; finish with
/// [`finish_graphics`].
pub fn graphics_from_dc(hdc: HDC) -> std::io::Result<*mut GpGraphics> {
    let mut g: *mut GpGraphics = ptr::null_mut();
    check_status(unsafe { GdipCreateFromHDC(hdc, ptr::addr_of_mut!(g)) })?;
    Ok(g)
}

/// Anti-aliasing for paths/ellipses.
pub fn set_smoothing_mode(g: *mut GpGraphics, mode: SmoothingMode) -> std::io::Result<()> {
    check_status(unsafe { GdipSetSmoothingMode(g, mode) })
}

/// Set the world transform (e.g. the arm pose matrix).
pub fn set_world_transform(g: *mut GpGraphics, m: *mut Matrix) -> std::io::Result<()> {
    check_status(unsafe { GdipSetWorldTransform(g, m) })
}

/// Push the graphics state; pair with [`restore_state`].
pub fn save_state(g: *mut GpGraphics) -> std::io::Result<u32> {
    let mut state: u32 = 0;
    check_status(unsafe { GdipSaveGraphics(g, ptr::addr_of_mut!(state)) })?;
    Ok(state)
}

/// Pop the graphics state saved by [`save_state`].
pub fn restore_state(g: *mut GpGraphics, state: u32) -> std::io::Result<()> {
    check_status(unsafe { GdipRestoreGraphics(g, state) })
}

/// Flush, release the DC, and delete a graphics object — the
/// counterpart of `Framebuffer::graphics` (pass that frame's
/// `dc()`).
pub fn finish_graphics(g: *mut GpGraphics, _dc: HDC) -> std::io::Result<()> {
    // GdipDeleteGraphics releases the DC association itself ("releases
    // any system resources it is using"), so the standard per-frame
    // pattern is flush + delete. GdipReleaseDC only pairs with the
    // HDC from GdipGetHDC (which may differ from the original DC) and
    // is not needed here — calling it with the original DC returns
    // InvalidParameter (0x02).
    let r1 = unsafe { GdipFlush(g, FlushIntentionFlush) };
    let r3 = unsafe { GdipDeleteGraphics(g) };
    check_status(r1)?;
    check_status(r3)
}

/// Flush a persistent graphics object (created by
/// [`PersistentGraphics`]) — the drawing is committed to the bound DC
/// but the graphics stays alive for the next frame.
pub fn flush_graphics(g: *mut GpGraphics) -> std::io::Result<()> {
    check_status(unsafe { GdipFlush(g, FlushIntentionFlush) })
}

/// A `*mut GpGraphics` bound to a fixed DC, created once and reused
/// for every frame — the per-frame pattern (create → draw → flush →
/// delete) costs a GDI+ object allocation on every frame, while a
/// graphics object is designed to live as long as its DC.
///
/// Only ONE such graphics per DC may exist at a time (the same
/// invariant as [`Framebuffer::graphics`]). Drop deletes the
/// graphics (and flushes it) while the DC is still alive — declare
/// the field BEFORE the frame buffer / DC it is bound to.
pub struct PersistentGraphics {
    g: Option<*mut GpGraphics>,
    dc: HDC,
}

impl PersistentGraphics {
    /// Bind to `dc` without creating the graphics yet (it is created
    /// lazily on the first [`Self::graphics`] call).
    pub fn new(dc: HDC) -> Self {
        PersistentGraphics { g: None, dc }
    }

    /// The persistent graphics handle (created on first use).
    pub fn graphics(&mut self) -> std::io::Result<*mut GpGraphics> {
        if let Some(g) = self.g {
            return Ok(g);
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        check_status(unsafe { GdipCreateFromHDC(self.dc, ptr::addr_of_mut!(g)) })?;
        self.g = Some(g);
        Ok(g)
    }
}

impl Drop for PersistentGraphics {
    fn drop(&mut self) {
        if let Some(g) = self.g {
            unsafe {
                let _ = GdipFlush(g, FlushIntentionFlush);
                let _ = GdipDeleteGraphics(g);
            }
        }
    }
}

/// Delete a `GpGraphics` created by other means.
pub fn delete_graphics(g: *mut GpGraphics) -> std::io::Result<()> {
    check_status(unsafe { GdipDeleteGraphics(g) })
}

/// Create a solid pen (`color` = 0xAARRGGBB) of `width` points.
pub fn create_pen1(color: u32, width: f32) -> std::io::Result<*mut GpPen> {
    let mut pen: *mut GpPen = ptr::null_mut();
    check_status(unsafe { GdipCreatePen1(color, width, UnitPixel, ptr::addr_of_mut!(pen)) })?;
    Ok(pen)
}

/// Delete a pen.
pub fn delete_pen(p: *mut GpPen) -> std::io::Result<()> {
    check_status(unsafe { GdipDeletePen(p) })
}

/// Round caps make ink/laser strokes like the reference's
/// `CGLineCapRound`.
pub fn set_pen_start_cap(p: *mut GpPen, cap: LineCap) -> std::io::Result<()> {
    check_status(unsafe { GdipSetPenStartCap(p, cap) })
}

pub fn set_pen_end_cap(p: *mut GpPen, cap: LineCap) -> std::io::Result<()> {
    check_status(unsafe { GdipSetPenEndCap(p, cap) })
}

pub fn set_pen_line_join(p: *mut GpPen, join: LineJoin) -> std::io::Result<()> {
    check_status(unsafe { GdipSetPenLineJoin(p, join) })
}

/// Convenience: a round-capped, round-joined pen (reference default).
pub fn create_round_pen(color: u32, width: f32) -> std::io::Result<*mut GpPen> {
    let pen = create_pen1(color, width)?;
    set_pen_start_cap(pen, LineCapRound)?;
    set_pen_end_cap(pen, LineCapRound)?;
    set_pen_line_join(pen, LineJoinRound)?;
    Ok(pen)
}

/// Create a solid fill brush (`color` = 0xAARRGGBB).
pub fn create_solid_fill(color: u32) -> std::io::Result<*mut GpSolidFill> {
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    check_status(unsafe { GdipCreateSolidFill(color, ptr::addr_of_mut!(brush)) })?;
    Ok(brush)
}

/// Delete a solid fill.
pub fn delete_solid_fill(b: *mut GpSolidFill) -> std::io::Result<()> {
    check_status(unsafe { GdipDeleteBrush(b as *mut GpBrush) })
}

/// Fill an ellipse (laser tip dot) with the solid fill.
pub fn fill_ellipse(
    g: *mut GpGraphics,
    fill: *mut GpSolidFill,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> std::io::Result<()> {
    check_status(unsafe { GdipFillEllipse(g, fill as *mut GpBrush, x, y, w, h) })
}

/// Fill an axis-aligned rect with the solid fill (panel backgrounds).
pub fn fill_rect(
    g: *mut GpGraphics,
    fill: *mut GpSolidFill,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> std::io::Result<()> {
    check_status(unsafe { GdipFillRectangle(g, fill as *mut GpBrush, x, y, w, h) })
}

/// Create a path (used for the laser line, rounded panel rects).
pub fn create_path() -> std::io::Result<*mut GpPath> {
    let mut path: *mut GpPath = ptr::null_mut();
    check_status(unsafe { GdipCreatePath(FillModeAlternate, ptr::addr_of_mut!(path)) })?;
    Ok(path)
}

/// Delete a path.
pub fn delete_path(p: *mut GpPath) -> std::io::Result<()> {
    check_status(unsafe { GdipDeletePath(p) })
}

/// Add a straight segment to a path.
pub fn add_path_line(
    p: *mut GpPath,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
) -> std::io::Result<()> {
    check_status(unsafe { GdipAddPathLine(p, x1, y1, x2, y2) })
}

/// Add a circular arc (rounded-corner rects: `x`,`y`,`width`,`height`
/// are the arc bounding box, angles in degrees).
pub fn add_path_arc(
    p: *mut GpPath,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    start_deg: f32,
    sweep_deg: f32,
) -> std::io::Result<()> {
    check_status(unsafe {
        GdipAddPathArc(p, x, y, w, h, start_deg, sweep_deg)
    })
}

/// Add a cubic Bézier to a path.
pub fn add_path_bezier(
    p: *mut GpPath,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x3: f32,
    y3: f32,
    x4: f32,
    y4: f32,
) -> std::io::Result<()> {
    check_status(unsafe {
        GdipAddPathBezier(p, x1, y1, x2, y2, x3, y3, x4, y4)
    })
}

/// Stroke a path with a pen.
pub fn draw_path(g: *mut GpGraphics, pen: *mut GpPen, path: *mut GpPath) -> std::io::Result<()> {
    check_status(unsafe { GdipDrawPath(g, pen, path) })
}

/// GDI+ `MatrixOrderPrepend` as a raw ABI value (left multiplication:
/// `m = C · m`, so `C` is applied to a point AFTER the matrix's
/// current transform).
///
/// The `windows 0.61.3` crate ships the enum constants swapped
/// relative to the GDI+ ABI — its `MatrixOrderPrepend` is `0`, which
/// gdiplus.dll reads as *Append* — so passing the crate's constant
/// silently composed every matrix call in reverse. Symptom:
/// `render::draw_arm`'s world matrix rotated the arm about the screen
/// origin instead of the grip, the hand rendered entirely off-canvas
/// and the live frame stayed empty (invisible hand, reported over
/// VNC). Verified by the `capture_probe --handflow` bisection
/// (controls A–G: reversed order renders the hand at the cursor, the
/// crate-constant order renders nothing).
const MATRIX_ORDER_PREPEND: MatrixOrder = MatrixOrder(1);

/// Create an identity matrix (arm pose transform).
pub fn create_matrix() -> std::io::Result<*mut Matrix> {
    let mut m: *mut Matrix = ptr::null_mut();
    check_status(unsafe { GdipCreateMatrix(ptr::addr_of_mut!(m)) })?;
    Ok(m)
}

/// Delete a matrix.
pub fn delete_matrix(m: *mut Matrix) -> std::io::Result<()> {
    check_status(unsafe { GdipDeleteMatrix(m) })
}

/// `m = translate(dx, dy) · m` (true prepend: the new transform is
/// applied to a point after the matrix's current transform — matching
/// the reference `CGAffineTransformTranslate` pre-multiply order).
pub fn translate_matrix(m: *mut Matrix, dx: f32, dy: f32) -> std::io::Result<()> {
    check_status(unsafe {
        GdipTranslateMatrix(m, dx, dy, MATRIX_ORDER_PREPEND)
    })
}

/// `m = rotate(angle_deg) · m` (true prepend; degrees, positive =
/// clockwise in GDI+'s y-down device space — the same sign convention
/// as `armview::Pose::rotation`).
pub fn rotate_matrix(m: *mut Matrix, angle_deg: f32) -> std::io::Result<()> {
    check_status(unsafe {
        GdipRotateMatrix(m, angle_deg, MATRIX_ORDER_PREPEND)
    })
}

/// Dispose a `GpImage`.
pub fn dispose_image(img: *mut GpImage) {
    unsafe {
        let _ = GdipDisposeImage(img);
    }
}

// -------------------------------------------------------------------
// Text (toolbar "X" / speaker glyph / first-run hint; settings About)
// -------------------------------------------------------------------

/// The generic sans-serif font family (Segoe UI on Windows). Not
/// owned by the caller — do **not** delete it.
pub fn generic_sans_serif_family() -> std::io::Result<*mut GpFontFamily> {
    let mut family: *mut GpFontFamily = ptr::null_mut();
    check_status(unsafe {
        GdipGetGenericFontFamilySansSerif(ptr::addr_of_mut!(family))
    })?;
    Ok(family)
}

/// Delete a font family created by other means (not the generic one).
pub fn delete_font_family(f: *mut GpFontFamily) -> std::io::Result<()> {
    check_status(unsafe { GdipDeleteFontFamily(f) })
}

/// Create a font (`style` = GDI+ `FontStyle` bits, e.g. 0 regular,
/// 1 bold; `unit` = `UnitPixel` for pixel sizes).
pub fn create_font(
    family: *mut GpFontFamily,
    em_size: f32,
    style: i32,
    unit: Unit,
) -> std::io::Result<*mut GpFont> {
    let mut font: *mut GpFont = ptr::null_mut();
    check_status(unsafe {
        GdipCreateFont(family, em_size, style, unit, ptr::addr_of_mut!(font))
    })?;
    Ok(font)
}

/// Delete a font.
pub fn delete_font(f: *mut GpFont) -> std::io::Result<()> {
    check_status(unsafe { GdipDeleteFont(f) })
}

/// The generic default string format (pair with `delete_string_format`).
pub fn string_format_generic_default() -> std::io::Result<*mut GpStringFormat> {
    let mut format: *mut GpStringFormat = ptr::null_mut();
    check_status(unsafe {
        GdipStringFormatGetGenericDefault(ptr::addr_of_mut!(format))
    })?;
    Ok(format)
}

/// Delete a string format.
pub fn delete_string_format(f: *mut GpStringFormat) -> std::io::Result<()> {
    check_status(unsafe { GdipDeleteStringFormat(f) })
}

/// Draw UTF-8 `text` into the layout rect (pixels) with the font and
/// solid fill (length `-1` = NUL-terminated).
pub fn draw_string(
    g: *mut GpGraphics,
    text: &str,
    font: *mut GpFont,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    format: *mut GpStringFormat,
    fill: *mut GpSolidFill,
) -> std::io::Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let rect = RectF { X: x, Y: y, Width: w, Height: h };
    check_status(unsafe {
        GdipDrawString(
            g,
            PCWSTR(wide.as_ptr()),
            -1,
            font,
            std::ptr::addr_of!(rect),
            format,
            fill as *const GpBrush,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GDI+ end-to-end smoke test: draw into a DIB frame buffer.
    /// Guards the raw-pointer handle convention of the wrappers — a
    /// regression here surfaces as `InvalidParameter` (0x02) from the
    /// raw bindings.
    #[test]
    fn smoke_draw_into_framebuffer() {
        let _gdip = super::init().unwrap();
        let fb = Framebuffer::new(10, 10).unwrap();
        let g = fb.graphics().unwrap();
        let fill = super::create_solid_fill(0xFFFF0000).unwrap();
        super::fill_rect(g, fill, 0.0, 0.0, 10.0, 10.0).unwrap();
        super::fill_ellipse(g, fill, 2.0, 2.0, 4.0, 4.0).unwrap();
        super::delete_solid_fill(fill).unwrap();
        super::finish_graphics(g, fb.dc()).unwrap();
    }

    /// Straight → premultiplied conversion (the white-fringe fix):
    /// semi-transparent edge pixels must shed their bright RGB to the
    /// alpha-weighted contribution; opaque/transparent pass through.
    /// Values mirror the probe output for `assets/hand_glove.png`.
    #[test]
    fn premultiply_pixels_converts_straight_to_premultiplied() {
        let mut px = vec![
            0xFF804020, // opaque, unchanged
            0x00FFFFFF, // transparent, unchanged
            0x01FFFFFF, // A=1 white edge → 1 per channel (was injecting full white)
            0x02BFBFBF, // A=2, RGB=191 → 1 per channel
            0x80FFFFFF, // A=128, white → 0x80 per channel
            0x57900098, // A=87, R=144 B=152 → R=49, B=52
        ];
        super::premultiply_pixels(&mut px);
        assert_eq!(px[0], 0xFF804020);
        assert_eq!(px[1], 0x00FFFFFF);
        assert_eq!(px[2], 0x01010101);
        assert_eq!(px[3], 0x02010101);
        assert_eq!(px[4], 0x80808080);
        assert_eq!(px[5], 0x57310034);
    }

    /// The result is always a valid premultiplied pixel (each colour
    /// channel ≤ alpha) — the invariant the compositor's over-blend
    /// relies on.
    #[test]
    fn premultiply_pixels_keeps_premultiplied_invariant() {
        let mut px = Vec::new();
        for a in 1..255u32 {
            for &c in &[0u32, 1, 42, 128, 254, 255] {
                px.push((a << 24) | (c << 16) | (c << 8) | c);
            }
        }
        super::premultiply_pixels(&mut px);
        for &p in &px {
            let a = (p >> 24) & 0xFF;
            assert!((p >> 16) & 0xFF <= a, "R > A for {p:#010x}");
            assert!((p >> 8) & 0xFF <= a, "G > A for {p:#010x}");
            assert!(p & 0xFF <= a, "B > A for {p:#010x}");
        }
    }
}
