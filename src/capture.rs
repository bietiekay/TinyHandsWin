//! The capture-mode overlay renderer — the modern Windows graphics stack
//! (D3D11 + Direct2D + a flip-model DXGI swap chain) as an *additional*
//! rendering path alongside the GDI+ layered-window mode
//! (`overlay.rs` / `render.rs`).
//!
//! The two modes share the same window contract (transparent, topmost,
//! tool window, never keyable, fully click-through, covering the virtual
//! screen) and the same per-frame state ([`FrameState`] from `render.rs`),
//! so the app can switch between them in place. They differ in *how the
//! pixels get to the screen*:
//!
//! - **GDI+ mode** ([`crate::overlay`]): a `WS_EX_LAYERED` window painted
//!   with `UpdateLayeredWindow` from a 32bpp DIB frame buffer.
//! - **Capture mode** (this module): a *non-layered* swap-chain window.
//!   A `D3D11CreateDevice` device (hardware, null-adapter; WARP fallback)
//!   owns a `FLIP_SEQUENTIAL` swap chain created with
//!   `CreateSwapChainForHwnd` over the window (B8G8R8A8,
//!   `DXGI_ALPHA_MODE_UNSPECIFIED` — the probe `src/bin/capmode_probe.rs`
//!   proved flip only works with the unspecified alpha in this session).
//!   The back buffer is drawn with a Direct2D device context
//!   (`D2D1CreateDevice` + `D2D1CreateDeviceContext`) and presented with
//!   `Present(1, 0)` (vsync).
//!
//! **The background is a refreshed live-desktop capture.** The probe
//! (`src/bin/capmode_probe.rs`) established that this display session's
//! driver (Microsoft Basic Render Driver) presents *no* swap-chain
//! variant with per-pixel alpha: flip+unspecified presents fine but is
//! opaque, flip+straight/premultiplied (also on WARP) is rejected at
//! creation (`DXGI_ERROR_INVALID_CALL`), and legacy sequential fails
//! every present with `DXGI_ERROR_DEVICE_REMOVED` — even in a fresh
//! process. The window is therefore an opaque flip window, and a plain
//! per-frame screen `BitBlt` would capture the window's *own* last
//! presented frame (self-capture), not the live desktop beneath it —
//! which freezes the background at the first frame. To capture the
//! desktop *excluding the overlay itself*, the background refresh hides
//! the window, waits until DWM has composited the hidden state (probe
//! pixels compared against the last presented content; DWM composites
//! state changes on vsync), `BitBlt`s the screen into the clean DIB,
//! and re-shows the window. The refresh runs at a modest cadence
//! (`BG_REFRESH_SECS`); between refreshes the hand keeps animating on
//! top of the last clean capture. The price is one brief invisibility
//! per refresh (~one vsync here, ~16 ms on a 60 Hz panel). Desktop
//! Duplication was rejected as the background source: it mirrors the
//! DWM output *including this window* (same self-capture) and the probe
//! found `AcquireNextFrame` unusable in this display session.
//! `Windows.Graphics.Capture` was not pursued: it is the same composited
//! desktop (self-capture included) and adds a WinRT stack that is
//! unreliable in this VNC/Basic-Render session.
//!
//! **The overlay layers are composited on the CPU into that DIB, not
//! drawn as D2D primitives.** In this session's Basic-Render-Driver
//! environment only the *first* draw command of a frame reaches the
//! presented image: the capture test proved per-frame DIB updates (a
//! marker pixel alternated colours on the screen) while every second
//! draw — a solid test bitmap, the ink, the arm strips, the laser —
//! never rendered, even with a freshly bound device context per frame
//! (the official `d2danddxgi` re-bind pattern). The working architecture
//! is therefore:
//!
//! - **Ink** — drawn directly into the DIB with GDI+
//!   ([`render::draw_ink`] on the memory DC, the same code path as the
//!   GDI+ mode), after the DIB's alpha channel is forced opaque.
//! - **Arm shadow + arm** — inverse-mapped per pixel on the CPU: the
//!   pose (`translate(grip+rod_shift) · rotate(rotation)`) is inverted
//!   for every screen pixel, the local point mapped to the rod/hand
//!   source strip, the premultiplied hand pixels (cached per asset)
//!   bilinearly sampled and alpha-blended; the shadow is 3 silhouette
//!   passes (weights 4/2/2) along the screen-frame shadow direction,
//!   per-pass opacity `opacity·weight/8` (the same model as
//!   `render.rs`).
//! - **Laser** — concentric discs (glow → solid → core) blended with a
//!   1 px anti-aliased edge.
//!
//! The composite DIB is uploaded (`CreateBitmap`, which copies the DIB —
//! the binding exposes no `UpdateBitmap`) and presented as the *single*
//! `DrawBitmap` of the frame. Flip-model detail: after each `Present`
//! the swap-chain buffer roles swap, so every frame re-acquires the
//! current back buffer (`GetBuffer(0)`) and binds a fresh
//! `ID2D1DeviceContext` to it; the context is dropped again after
//! `Present`.
//!
//! **Idle-skip**: the mode still renders on every tick (the window IS
//! the background), but a frame whose composite would be byte-identical
//! to the last presented one — no background recapture (throttled to
//! `BG_REFRESH_SECS`) and no change in pose, laser, or ink (see
//! `FrameSig`) — re-presents the cached D2D bitmap and skips the
//! full-screen `BitBlt`, the CPU/GDI+ composites and the `CreateBitmap`
//! upload. The per-frame churn remains only while something actually
//! moves.

use std::io;
use std::mem::ManuallyDrop;
use std::ptr;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{
    HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, D2D1CreateDeviceContext,
    D2D1_INTERPOLATION_MODE_CUBIC, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, ID3D11Device,
    ID3D11DeviceContext,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_SWAP_EFFECT_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter,
    IDXGIAdapter1, IDXGIDevice, IDXGIFactory2, IDXGIOutput, IDXGISwapChain,
    IDXGISwapChain1, IDXGISurface,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC,
    DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED, DXGI_MODE_SCALING_UNSPECIFIED,
    DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, HBITMAP, HGDIOBJ, HDC, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDC, ReleaseDC, SelectObject, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, MoveWindow,
    RegisterClassW, SetWindowPos, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::armview::{LASER_CORE_FRAC, LaserPose, Pose};
use crate::gdiplus::{self, PersistentGraphics};
use crate::log;
use crate::rcache;
use crate::render::{self, FrameState};
use crate::styles;
use crate::types::Rect;

const CLASS_NAME: &str = "TinyHandsWinCapture";
const WINDOW_TITLE: &str = "TinyHandsWinCapture";
const WM_NCHITTEST: u32 = 0x0084;
const HTTRANSPARENT: isize = -1;
const D3D11_SDK_VERSION: u32 = 7;

/// Background refresh cadence (seconds of app time between live-desktop
/// captures). The per-frame composite keeps the hand current on top of
/// the last capture; the capture itself is expensive (hide → DWM
/// composition → BitBlt) and therefore runs at this rate, not per frame.
const BG_REFRESH_SECS: f64 = 0.2;
/// Poll interval while waiting for DWM to composite a state change.
const HIDE_POLL_MS: u64 = 16;
/// Give up waiting for the hidden-state composition after this long and
/// capture anyway (degrades to the one-frame trail behind the hand).
const HIDE_TIMEOUT_MS: u64 = 300;
/// Give up waiting for the presented frame to composite after this long
/// (test-only synchronous path).
const PRESENT_TIMEOUT_MS: u64 = 500;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The window procedure: click-through for `WM_NCHITTEST` (a swap-chain
/// window must not swallow clicks; the app's hook decides input
/// separately), default handling otherwise.
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Module handle of the running process (class registration).
fn hinstance() -> io::Result<HINSTANCE> {
    unsafe { GetModuleHandleW(PCWSTR(ptr::null())) }
        .map(|m| HINSTANCE(m.0))
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("GetModuleHandleW failed: {e}"))
        })
}

/// The window class atom (set once registered).
static CLASS_ATOM: OnceLock<u16> = OnceLock::new();

/// Register the capture window class once per process.
fn ensure_class() -> io::Result<()> {
    if CLASS_ATOM.get().is_none() {
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(ptr::addr_of!(wc)) };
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

/// The capture-mode overlay window + its D3D11/D2D/flip-swap-chain
/// pipeline.
pub struct CaptureOverlay {
    hwnd: HWND,
    frame: Rect,
    // Kept alive (never accessed after `create()`): the swap chain and
    // the D2D objects must not outlive the device that owns them.
    #[allow(dead_code)]
    device: ID3D11Device,
    #[allow(dead_code)]
    dxgi_device: IDXGIDevice,
    swapchain: Option<IDXGISwapChain>,
    #[allow(dead_code)]
    d2d_device: ID2D1Device,
    // Per-frame background capture (GDI side): the desktop DC, a memory
    // DC holding a top-down 32bpp DIB section, and its pixel pointer.
    // `clean_*` holds the raw live-desktop capture (refreshed on a timer
    // while the overlay is hidden); `bg_*` (mem_dc) is the per-frame
    // composite target (clean desktop + ink + arm + laser) that gets
    // uploaded and presented.
    screen_dc: HDC,
    mem_dc: HDC,
    /// Persistent GDI+ graphics over `mem_dc` for the per-frame ink
    /// composite (created once, flushed per frame — no per-frame
    /// `GdipCreateFromHDC`/`GdipDeleteGraphics` churn).
    persistent: PersistentGraphics,
    bg_hbm: HBITMAP,
    bg_bits: *mut core::ffi::c_void,
    bg_pitch: u32,
    clean_dc: HDC,
    clean_hbm: HBITMAP,
    clean_bits: *mut core::ffi::c_void,
    clean_pitch: u32,
    /// App-time of the last live-desktop capture (0.0 = never).
    last_bg_refresh: f64,
    /// Probe pixels (frame-relative x, y, BGR) read from the last
    /// presented composite — used to detect when DWM has composited the
    /// hidden state (the probes no longer show our content) and when a
    /// presented frame has become visible (the probes show our content).
    last_presented_probes: Vec<(i32, i32, [u8; 3])>,
    /// The hand pixels as premultiplied `0xAARRGGBB`, cached per asset
    /// (keyed by the `GpImage` pointer) for the CPU strip compositing.
    hand_px_cache: Option<(u64, Vec<u32>)>,
    /// The D2D bitmap of the last presented composite (a copy of the
    /// work DIB at composite time). When the next frame's composite
    /// would be byte-identical (no background recapture, no
    /// pose/laser/ink change) this bitmap is re-presented instead of
    /// re-running the full-screen BitBlt, the CPU/GDI+ composites and
    /// the `CreateBitmap` upload — see [`Self::update_background`].
    last_bitmap: Option<ID2D1Bitmap1>,
    /// Signature of the last presented composite (the change detector
    /// for the reuse path above).
    last_sig: Option<FrameSig>,
    present_err_logged: bool,
}

/// Identity of one composite: everything that would change the work
/// DIB's pixels. Two frames with equal signatures and no background
/// recapture produce byte-identical DIBs, so the cached D2D bitmap can
/// be presented again without re-compositing.
///
/// `pose`/`laser` compare by value (the app only stores a new pose when
/// the quantized pose actually changed, so repeated frames carry
/// bit-identical values). Each frozen stroke is keyed by its points
/// allocation + length + scheduling values + the current fade alpha
/// byte — the last term changes every frame while a fade runs, so
/// fading strokes still re-composite every frame; settled or
/// permanent strokes do not.
#[derive(Clone, PartialEq)]
struct FrameSig {
    /// App-time of the last live-desktop capture (changes on every
    /// real background refresh).
    bg_refresh_at: f64,
    pointer_hidden: bool,
    show_shadow: bool,
    pose: Option<Pose>,
    laser: Option<LaserPose>,
    ink_color: u32,
    ink_width: f32,
    /// (stroke id, points ptr, points len, ended_at, fade_delay, alpha
    /// byte).
    strokes: Vec<(u64, usize, usize, f64, f64, u32)>,
    /// Active stroke: (points ptr, points len).
    active: Option<(usize, usize)>,
}

impl CaptureOverlay {
    /// Create the capture overlay over `screen` (the virtual-screen
    /// rect), building the whole D3D11/D2D/flip pipeline.
    pub fn create(screen: Rect) -> io::Result<CaptureOverlay> {
        ensure_class()?;
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let title = wide(WINDOW_TITLE);
        // Deliberately NOT WS_EX_LAYERED: a swap-chain window must be a
        // plain (DWM-composited) window; the per-pixel transparency comes
        // from the cleared back buffer, not from a layered surface.
        let exstyle = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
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

        // ---- DXGI factory + adapter + output --------------------------
        let factory2: IDXGIFactory2 = unsafe {
            CreateDXGIFactory2::<IDXGIFactory2>(DXGI_CREATE_FACTORY_FLAGS(0))
        }
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("CreateDXGIFactory2 failed: {e}"))
        })?;
        let adapter1: IDXGIAdapter1 = unsafe { factory2.EnumAdapters1(0) }
            .map_err(|e| {
                io::Error::new(io::ErrorKind::Other, format!("EnumAdapters1 failed: {e}"))
            })?;
        let adapter: IDXGIAdapter = adapter1
            .cast()
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("QI IDXGIAdapter failed: {e}")))?;
        let output: IDXGIOutput = unsafe { adapter.EnumOutputs(0) }
            .map_err(|e| {
                io::Error::new(io::ErrorKind::Other, format!("EnumOutputs failed: {e}"))
            })?;

        // ---- D3D11 device (hardware null-adapter → WARP) --------------
        let null_module = HMODULE(ptr::null_mut());
        let try_device =
            |driver,
             adapter_param: Option<&IDXGIAdapter>|
             -> Result<(ID3D11Device, ID3D11DeviceContext), io::Error> {
                unsafe {
                    let mut device: Option<ID3D11Device> = None;
                    let mut ctx: Option<ID3D11DeviceContext> = None;
                    let mut fl = D3D_FEATURE_LEVEL(0);
                    D3D11CreateDevice(
                        adapter_param,
                        driver,
                        null_module,
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(ptr::addr_of_mut!(device)),
                        Some(ptr::addr_of_mut!(fl)),
                        Some(ptr::addr_of_mut!(ctx)),
                    )
                    .map_err(|e| {
                        io::Error::new(io::ErrorKind::Other, format!("D3D11CreateDevice failed: {e}"))
                    })?;
                    Ok((device.ok_or_else(|| io::Error::new(io::ErrorKind::Other, "no device"))?,
                        ctx.ok_or_else(|| io::Error::new(io::ErrorKind::Other, "no device context"))?))
                }
            };
        // The D3D11 device context is only needed to create the device;
        // the D2D pipeline drives its own context. The local is dropped
        // here — the device (kept in the struct) stays alive.
        let (device, _d3d_ctx) = try_device(D3D_DRIVER_TYPE_HARDWARE, Some(&adapter))
            .or_else(|_| try_device(D3D_DRIVER_TYPE_HARDWARE, None))
            .or_else(|_| try_device(D3D_DRIVER_TYPE_WARP, None))
            .map_err(|e| {
                let _ = unsafe { DestroyWindow(hwnd) };
                e
            })?;
        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("QI IDXGIDevice failed: {e}")))?;

        // ---- Swap chain: flip sequential → legacy sequential ----------
        let desc1 = DXGI_SWAP_CHAIN_DESC1 {
            Width: screen.w as u32,
            Height: screen.h as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: windows::core::BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_UNSPECIFIED,
            Flags: 0,
        };
        let mut swapchain: Option<IDXGISwapChain> = None;
        let flip_result = (|| -> Result<IDXGISwapChain, io::Error> {
            let sc1: IDXGISwapChain1 = unsafe {
                factory2.CreateSwapChainForHwnd(
                    &dxgi_device,
                    hwnd,
                    ptr::addr_of!(desc1),
                    None,
                    &output,
                )
            }
            .map_err(|e| {
                io::Error::new(io::ErrorKind::Other, format!("CreateSwapChainForHwnd failed: {e}"))
            })?;
            sc1.cast()
                .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("QI IDXGISwapChain failed: {e}")))
        })();
        match flip_result {
            Ok(sc) => swapchain = Some(sc),
            Err(flip_err) => {
                log::log(&format!(
                    "capture: flip swap chain unavailable ({flip_err}); trying legacy sequential"
                ));
                let legacy_desc = DXGI_SWAP_CHAIN_DESC {
                    BufferDesc: DXGI_MODE_DESC {
                        Width: screen.w as u32,
                        Height: screen.h as u32,
                        RefreshRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        ScanlineOrdering: DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED,
                        Scaling: DXGI_MODE_SCALING_UNSPECIFIED,
                    },
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    OutputWindow: hwnd,
                    Windowed: windows::core::BOOL(1),
                    SwapEffect: DXGI_SWAP_EFFECT_SEQUENTIAL,
                    Flags: 0,
                };
                let hr = unsafe {
                    factory2.CreateSwapChain(
                        &device,
                        ptr::addr_of!(legacy_desc),
                        ptr::addr_of_mut!(swapchain),
                    )
                };
                if hr.is_ok() {
                    if swapchain.is_none() {
                        let _ = unsafe { DestroyWindow(hwnd) };
                        return Err(io::Error::new(
                            io::ErrorKind::Other,
                            "legacy CreateSwapChain returned no swap chain".to_string(),
                        ));
                    }
                } else {
                    let _ = unsafe { DestroyWindow(hwnd) };
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("swap chain creation failed (flip: {flip_err})"),
                    ));
                }
            }
        }
        let swapchain = swapchain
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "no swap chain".to_string()))?;

        // ---- Direct2D on the back buffer ------------------------------
        let surface: IDXGISurface = unsafe { swapchain.GetBuffer::<IDXGISurface>(0) }
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("GetBuffer(0) failed: {e}")))?;
        let d2d_device: ID2D1Device = unsafe { D2D1CreateDevice(&dxgi_device, None) }
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("D2D1CreateDevice failed: {e}")))?;
        let ctx: ID2D1DeviceContext = unsafe { D2D1CreateDeviceContext(&surface, None) }
            .map_err(|e| {
                io::Error::new(io::ErrorKind::Other, format!("D2D1CreateDeviceContext failed: {e}"))
            })?;

        // ---- Per-frame background capture (GDI side) ------------------
        // The session's driver presents no swap-chain variant with
        // per-pixel alpha (probe: flip+unspecified is opaque), so the
        // window is opaque and the background is the DWM-composited
        // desktop captured into a top-down 32bpp DIB section each frame.
        let screen_dc = unsafe { GetDC(None) };
        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = screen.w;
        bmi.bmiHeader.biHeight = -screen.h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bg_bits: *mut core::ffi::c_void = ptr::null_mut();
        let bg_hbm = match unsafe {
            CreateDIBSection(
                Some(screen_dc),
                ptr::addr_of!(bmi),
                DIB_RGB_COLORS,
                ptr::addr_of_mut!(bg_bits),
                None,
                0,
            )
        } {
            Ok(hbm) => hbm,
            Err(e) => {
                unsafe {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                }
                return Err(io::Error::new(
                    io::ErrorKind::Other,
                    format!("CreateDIBSection failed: {e}"),
                ));
            }
        };
        unsafe {
            let _ = SelectObject(mem_dc, HGDIOBJ(bg_hbm.0));
        }
        let bg_pitch = (screen.w as u32) * 4;
        // Second DIB for the raw live-desktop capture (the overlay is
        // hidden while this is filled, so it never contains our own
        // content — the self-capture problem of the first iteration).
        let clean_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        let mut clean_bits: *mut core::ffi::c_void = ptr::null_mut();
        let clean_hbm = match unsafe {
            CreateDIBSection(
                Some(screen_dc),
                ptr::addr_of!(bmi),
                DIB_RGB_COLORS,
                ptr::addr_of_mut!(clean_bits),
                None,
                0,
            )
        } {
            Ok(hbm) => hbm,
            Err(e) => {
                unsafe {
                    let _ = DeleteDC(clean_dc);
                    let _ = DeleteDC(mem_dc);
                    let _ = DeleteObject(HGDIOBJ(bg_hbm.0));
                    let _ = ReleaseDC(None, screen_dc);
                }
                return Err(io::Error::new(
                    io::ErrorKind::Other,
                    format!("CreateDIBSection (clean) failed: {e}"),
                ));
            }
        };
        unsafe {
            let _ = SelectObject(clean_dc, HGDIOBJ(clean_hbm.0));
        }
        let clean_pitch = bg_pitch;
        // The D2D background bitmap (opaque: the capture's alpha byte is
        // always 255). `CreateBitmap` copies the (zeroed) DIB once; the
        // first `render_frame` refreshes it from a real capture.
        let bg_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                // Direct2D bitmaps must be premultiplied; the captured
                // screen pixels are opaque (A=255), so premultiplied and
                // straight are identical here.
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let mut bg_bitmap: ID2D1Bitmap1 =
            unsafe { ctx.CreateBitmap(
                D2D_SIZE_U { width: screen.w as u32, height: screen.h as u32 },
                Some(bg_bits),
                bg_pitch,
                ptr::addr_of!(bg_props),
            ) }
            .map_err(|e| {
                io::Error::new(io::ErrorKind::Other, format!("CreateBitmap (background) failed: {e}"))
            })?;

        // Show the window and present one captured background frame so
        // the desktop is visible immediately (opaque window: no black
        // flash before the first real render).
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = BitBlt(mem_dc, 0, 0, screen.w, screen.h, Some(screen_dc), 0, 0, SRCCOPY);
            if let Ok(fresh) = ctx.CreateBitmap(
                D2D_SIZE_U { width: screen.w as u32, height: screen.h as u32 },
                Some(bg_bits),
                bg_pitch,
                ptr::addr_of!(bg_props),
            ) {
                let _old = std::mem::replace(&mut bg_bitmap, fresh);
            }
            ctx.BeginDraw();
            let dst = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: screen.w as f32,
                bottom: screen.h as f32,
            };
            let _ = ctx.DrawBitmap(
                &bg_bitmap,
                Some(ptr::addr_of!(dst)),
                1.0,
                D2D1_INTERPOLATION_MODE_CUBIC,
                None,
                None,
            );
            let _ = ctx.EndDraw(None, None);
            let _ = swapchain.Present(1, DXGI_PRESENT(0));
        }

        Ok(CaptureOverlay {
            hwnd,
            frame: screen,
            device,
            dxgi_device,
            swapchain: Some(swapchain),
            d2d_device,
            screen_dc,
            mem_dc,
            persistent: PersistentGraphics::new(mem_dc),
            bg_hbm,
            bg_bits,
            bg_pitch,
            clean_dc,
            clean_hbm,
            clean_bits,
            clean_pitch,
            last_bg_refresh: 0.0,
            last_presented_probes: Vec::new(),
            hand_px_cache: None,
            last_bitmap: None,
            last_sig: None,
            present_err_logged: false,
        })
    }

    /// The window handle.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The screen rect the overlay covers.
    pub fn frame(&self) -> Rect {
        self.frame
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

    /// Move/resize the overlay to a new screen rect (not called by the
    /// app in v1 — the window is fixed to the virtual screen, same as the
    /// GDI+ mode). Rebuilds the background DIB section and bitmap to the
    /// new size as well.
    pub fn resize(&mut self, screen: Rect) -> io::Result<()> {
        let sc = self.swapchain.as_ref().ok_or_else(|| {
            io::Error::new(io::ErrorKind::Other, "no swap chain")
        })?;
        unsafe {
            let _ = sc.ResizeBuffers(
                2,
                screen.w as u32,
                screen.h as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            );
            // The D2D device context is bound per frame in
            // render_frame (flip model: the back buffer changes after
            // every Present), so no re-binding is needed here — only
            // the GDI capture pipeline is rebuilt at the new size.
            let _ = DeleteObject(HGDIOBJ(self.bg_hbm.0));
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = screen.w;
            bmi.bmiHeader.biHeight = -screen.h; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let mut bg_bits: *mut core::ffi::c_void = ptr::null_mut();
            let bg_hbm = match CreateDIBSection(
                Some(self.screen_dc),
                ptr::addr_of!(bmi),
                DIB_RGB_COLORS,
                ptr::addr_of_mut!(bg_bits),
                None,
                0,
            ) {
                Ok(hbm) => hbm,
                Err(e) => {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("CreateDIBSection (resize) failed: {e}"),
                    ));
                }
            };
            let _ = SelectObject(self.mem_dc, HGDIOBJ(bg_hbm.0));
            let bg_pitch = (screen.w as u32) * 4;
            self.bg_hbm = bg_hbm;
            self.bg_bits = bg_bits;
            self.bg_pitch = bg_pitch;
            // Rebuild the clean (live-desktop) DIB at the new size too.
            let _ = DeleteObject(HGDIOBJ(self.clean_hbm.0));
            let mut clean_bits: *mut core::ffi::c_void = ptr::null_mut();
            let clean_hbm = CreateDIBSection(
                Some(self.screen_dc),
                ptr::addr_of!(bmi),
                DIB_RGB_COLORS,
                ptr::addr_of_mut!(clean_bits),
                None,
                0,
            )
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::Other,
                    format!("CreateDIBSection (clean, resize) failed: {e}"),
                )
            })?;
            let _ = SelectObject(self.clean_dc, HGDIOBJ(clean_hbm.0));
            self.clean_hbm = clean_hbm;
            self.clean_bits = clean_bits;
            self.clean_pitch = bg_pitch;
            // The rebuilt clean DIB is zeroed (alpha 0) until the next
            // refresh; force it opaque so the next copy is correct.
            fix_alpha_opaque(clean_bits, screen.w, screen.h);
            MoveWindow(self.hwnd, screen.x, screen.y, screen.w, screen.h, true)
        }
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("MoveWindow failed: {e}")))?;
        self.frame = screen;
        // The previous composite bitmap no longer matches the new size.
        self.last_bitmap = None;
        self.last_sig = None;
        Ok(())
    }

    /// Prepare this frame's composite DIB: (1) refresh the *clean*
    /// background capture if the interval elapsed — the overlay is
    /// briefly hidden so the GDI capture shows the live desktop
    /// instead of the window's own opaque content (the self-capture
    /// problem, see module docs); (2) copy it into the work DIB;
    /// (3) composite the overlay layers (ink → arm shadow → arm →
    /// laser, the reference layer order) into the work DIB; (4)
    /// rebuild the D2D background bitmap on this frame's device
    /// context. The bitmap is re-created each frame (`CreateBitmap`
    /// copies the DIB; the binding exposes no `UpdateBitmap`) — the
    /// accepted per-frame churn, matching the path/brush churn of the
    /// ink passes. Returns `None` if the bitmap could not be created
    /// (the frame then presents without a fresh background).
    fn update_background(
        &mut self,
        ctx: &ID2D1DeviceContext,
        frame: &FrameState,
        cache: &mut rcache::RenderCache,
    ) -> Option<ID2D1Bitmap1> {
        self.refresh_background(frame.now);
        let sig = self.frame_sig(frame);
        if self.last_sig.as_ref() == Some(&sig) {
            // Nothing changed since the last presented composite: the
            // background refresh was throttled away and no pose, laser
            // or ink value moved, so the work DIB would be
            // byte-identical. Re-present the cached D2D bitmap and skip
            // the full-screen BitBlt, the composites and the
            // `CreateBitmap` upload. The stored probe pixels still
            // describe the presented content, so the hidden-state
            // detection and the present-wait keep working.
            return self.last_bitmap.clone();
        }
        // Copy the (clean) live-desktop capture into the work DIB that
        // carries this frame's composite. The clean DIB's alpha was
        // forced opaque at capture time (`refresh_background`), and the
        // BitBlt copies raw bytes — so the work DIB is opaque (A=255)
        // again after the copy, without a per-frame alpha pass.
        unsafe {
            let _ = BitBlt(
                self.mem_dc,
                0,
                0,
                self.frame.w,
                self.frame.h,
                Some(self.clean_dc),
                0,
                0,
                SRCCOPY,
            );
        }
        // The whole overlay is composited into the DIB (ink → arm
        // shadow → arm → laser, the reference layer order) before the
        // single `DrawBitmap` below — see render_frame.
        self.composite_ink(frame, cache);
        if !frame.pointer_hidden {
            self.composite_arm(frame);
            composite_laser_dib(
                self.bg_bits as *mut u8,
                self.frame.w as u32,
                self.frame.h as u32,
                frame,
            );
        }
        // Store probe pixels of the (about-to-be-presented) composite;
        // the next background refresh compares the screen against
        // exactly these values to detect the DWM-composited hidden
        // state.
        self.store_probes(frame);
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let bitmap = unsafe {
            ctx.CreateBitmap(
                D2D_SIZE_U {
                    width: self.frame.w as u32,
                    height: self.frame.h as u32,
                },
                Some(self.bg_bits),
                self.bg_pitch,
                ptr::addr_of!(props),
            )
            .ok()
        };
        // Remember the presented composite for the next frame's
        // identity check (only when the bitmap was actually created —
        // a failed upload must not poison the signature cache).
        if bitmap.is_some() {
            self.last_bitmap = bitmap.clone();
            self.last_sig = Some(sig);
        }
        bitmap
    }

    /// The change detector for the composite — see [`FrameSig`].
    fn frame_sig(&self, frame: &FrameState) -> FrameSig {
        let mut strokes = Vec::with_capacity(frame.ink.strokes().len());
        for s in frame.ink.strokes() {
            strokes.push((
                s.id,
                s.points.as_ptr() as usize,
                s.points.len(),
                s.ended_at,
                s.fade_delay,
                (s.alpha(frame.now) * 255.0) as u32,
            ));
        }
        FrameSig {
            bg_refresh_at: self.last_bg_refresh,
            pointer_hidden: frame.pointer_hidden,
            show_shadow: frame.show_shadow,
            pose: frame.pose,
            laser: frame.laser,
            ink_color: frame.ink.color,
            ink_width: frame.ink.width,
            active: frame.ink.active_points().map(|p| (p.as_ptr() as usize, p.len())),
            strokes,
        }
    }

    /// The ink layer, drawn into the work DIB with the persistent
    /// GDI+ graphics (the same drawing code as the GDI+ overlay mode —
    /// `render::draw_ink`, cached stroke paths included): the
    /// `GpGraphics` writes into the memory DC that currently has the
    /// DIB section selected.
    fn composite_ink(&mut self, frame: &FrameState, cache: &mut rcache::RenderCache) {
        let g = match self.persistent.graphics() {
            Ok(g) => g,
            Err(_) => return,
        };
        let _ = gdiplus::set_smoothing_mode(
            g,
            windows::Win32::Graphics::GdiPlus::SmoothingModeAntiAlias,
        );
        let _ = render::draw_ink(g, frame, cache);
        let _ = gdiplus::flush_graphics(g);
    }

    /// The arm — 3-pass silhouette shadow, then the rod + hand strips —
    /// composited directly into the background DIB. The pose
    /// (`translate(grip+shift) · rotate(rotation)`) is inverted per
    /// pixel and the hand pixels (premultiplied ARGB, cached per asset)
    /// are bilinearly sampled — the CPU equivalent of the D2D
    /// `DrawBitmap` + `perspectivetransform` path.
    fn composite_arm(&mut self, frame: &FrameState) {
        let (Some(pose), Some(hand_image), Some(metrics)) =
            (frame.pose, frame.hand_image, frame.hand_metrics)
        else {
            return;
        };
        let (iw, ih) = hand_image.size();
        // The hand pixels, cached per asset (keyed by the `GpImage`
        // pointer, same key the D2D path used).
        let key = hand_image.image() as usize as u64;
        let pixels: &[u32] = {
            if self.hand_px_cache.as_ref().is_none_or(|(k, _)| *k != key) {
                match hand_image.argb_pixels() {
                    Ok(px) => self.hand_px_cache = Some((key, px)),
                    Err(e) => {
                        if !self.present_err_logged {
                            log::log(&format!("capture hand pixels failed: {e}"));
                            self.present_err_logged = true;
                        }
                        return;
                    }
                }
            }
            &self.hand_px_cache.as_ref().expect("hand pixels just cached").1
        };
        // Source rows from the measured (normalized) geometry.
        let wrist_row = (metrics.wrist * ih as f32) as i32;
        let rod_row = (metrics.rod_end * ih as f32) as i32;
        let hand_top_row = (metrics.hand_top * ih as f32) as i32;
        let c = pose.rotation.cos();
        let s = pose.rotation.sin();
        // Pose matrix: rotate about the grip, the rod axis shifted by
        // `rod_shift` (matches render.rs translate(grip)·rotate·translate
        // (rod_shift) composition in the y-down screen frame).
        let base_m31 = pose.grip.x + c * pose.rod_shift;
        let base_m32 = pose.grip.y + s * pose.rod_shift;
        let half_w = -pose.width_pts / 2.0;
        let rod_dst = (half_w, -pose.rod_len, -half_w, 0.0);
        let rod_src = (0.0, wrist_row as f32, iw as f32, rod_row as f32);
        let hand_dst = (
            half_w,
            -pose.rod_len - pose.hand_pts,
            -half_w,
            -pose.rod_len,
        );
        let hand_src = (0.0, hand_top_row as f32, iw as f32, wrist_row as f32);
        let dib = self.bg_bits as *mut u8;
        let (fw, fh) = (self.frame.w as u32, self.frame.h as u32);
        // Arm shadow (silhouette passes) first, so the arm strips sit
        // on top: 3 passes (centre weight 4, ±0.5·radius weight 2
        // each) along the screen-frame shadow direction (lift·0.6,
        // lift), per-pass opacity `opacity·weight/8` (render.rs).
        if frame.show_shadow {
            let sx = pose.lift * 0.6;
            let sy = pose.lift;
            let len = (sx * sx + sy * sy).sqrt();
            let (ux, uy) = if len > 0.0 { (sx / len, sy / len) } else { (0.0, 1.0) };
            let radius = 1.0_f32.max(pose.lift * 0.35) + 5.0 * pose.press;
            let opacity = 0.26 + 0.02 * pose.press;
            let half = radius * 0.5;
            for (weight, t) in [(4.0_f32, 0.0_f32), (2.0_f32, half), (2.0_f32, -half)] {
                let m31 = base_m31 + sx + t * ux;
                let m32 = base_m32 + sy + t * uy;
                let pass_opacity = opacity * weight / 8.0;
                if rod_row > wrist_row {
                    composite_strip(
                        dib, fw, fh, pixels, iw, ih, c, s, m31, m32,
                        rod_dst, rod_src, pass_opacity, true,
                    );
                }
                if wrist_row > hand_top_row {
                    composite_strip(
                        dib, fw, fh, pixels, iw, ih, c, s, m31, m32,
                        hand_dst, hand_src, pass_opacity, true,
                    );
                }
            }
        }
        // The arm itself (premultiplied hand pixels, full opacity).
        if rod_row > wrist_row {
            composite_strip(
                dib, fw, fh, pixels, iw, ih, c, s, base_m31, base_m32,
                rod_dst, rod_src, 1.0, false,
            );
        }
        if wrist_row > hand_top_row {
            composite_strip(
                dib, fw, fh, pixels, iw, ih, c, s, base_m31, base_m32,
                hand_dst, hand_src, 1.0, false,
            );
        }
    }

    /// Render one frame into the flip swap chain: background capture →
    /// `BeginDraw` → `DrawBitmap` (the captured desktop, full screen) →
    /// identity transform → ink → arm → laser → `EndDraw` →
    /// `Present(1, 0)` (vsync). The session's driver presents no
    /// per-pixel-alpha swap chain (probe), so the window is opaque and
    /// the app renders this mode *continuously* — the captured desktop
    /// under the hand must stay current, an idle frame would freeze it.
    ///
    /// Flip-model detail: after each `Present` the swap-chain buffer
    /// roles swap, so a device context created once over `GetBuffer(0)`
    /// at creation time would keep drawing into the (now front) buffer.
    /// Every frame therefore re-acquires the current back buffer and
    /// binds a fresh `ID2D1DeviceContext` to it (the `d2danddxgi`
    /// sample pattern); the context is dropped again after `Present`.
    pub fn render_frame(
        &mut self,
        frame: &FrameState,
        cache: &mut rcache::RenderCache,
    ) -> io::Result<()> {
        let prof = profile_enabled();
        let t0 = if prof { Some(Instant::now()) } else { None };
        let surface: IDXGISurface = {
            let sc = self
                .swapchain
                .as_ref()
                .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "no swap chain"))?;
            unsafe { sc.GetBuffer::<IDXGISurface>(0) }
        }
        .map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("GetBuffer(0) failed: {e}"))
        })?;
        let ctx: ID2D1DeviceContext = unsafe { D2D1CreateDeviceContext(&surface, None) }
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::Other,
                    format!("D2D1CreateDeviceContext failed: {e}"),
                )
            })?;
        drop(surface); // the device context holds its own reference
        // Everything (the captured background, the ink, the arm with
        // its shadow, the laser) is composited into the DIB and
        // presented as ONE `DrawBitmap`: in this session's Basic
        // Render Driver environment only the first draw command of a
        // frame reaches the presented image (proven by the capture
        // test's marker/yellow diagnostics), so the overlay layers are
        // rasterized on the CPU instead of as D2D draw calls.
        let bg_bitmap = self.update_background(&ctx, frame, cache);
        let t_bg = if prof { Some(Instant::now()) } else { None };
        unsafe {
            ctx.BeginDraw();
            let dst = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: self.frame.w as f32,
                bottom: self.frame.h as f32,
            };
            if let Some(bg) = &bg_bitmap {
                let _ = ctx.DrawBitmap(
                    bg,
                    Some(ptr::addr_of!(dst)),
                    1.0,
                    D2D1_INTERPOLATION_MODE_CUBIC,
                    None,
                    None,
                );
            }
            if let Err(e) = ctx.EndDraw(None, None) {
                if !self.present_err_logged {
                    log::log(&format!("capture EndDraw failed: {e}"));
                    self.present_err_logged = true;
                }
                return Err(io::Error::new(
                    io::ErrorKind::Other,
                    format!("D2D EndDraw failed: {e}"),
                ));
            }
            let presented = self
                .swapchain
                .as_ref()
                .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "no swap chain"))?
                .Present(1, DXGI_PRESENT(0));
            if presented.is_err() && !self.present_err_logged {
                log::log(&format!("capture present failed: {presented:?}"));
                self.present_err_logged = true;
            }
        }
        drop(ctx);
        if prof {
            let end = Instant::now();
            let n = CAP_FRAME_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
            CAP_BG_NS.fetch_add(t_bg.unwrap().duration_since(t0.unwrap()).as_nanos() as u64, Ordering::Relaxed);
            CAP_PRESENT_NS.fetch_add(end.duration_since(t_bg.unwrap()).as_nanos() as u64, Ordering::Relaxed);
            if n % 25 == 0 {
                let ns = CAP_BG_NS.load(Ordering::Relaxed);
                let np = CAP_PRESENT_NS.load(Ordering::Relaxed);
                log::log(&format!(
                    "prof capture: frames={} bg+composite={:.2}ms present+draw={:.2}ms",
                    n,
                    ns as f64 / n as f64 / 1e6,
                    np as f64 / n as f64 / 1e6
                ));
            }
        }
        Ok(())
    }

    /// Synchronous render for the test harness: a regular `render_frame`
    /// (background refresh + composite + present) followed by a wait
    /// until DWM has composited the presented frame. The flip window's
    /// content only becomes visible at the next composition pass, so a
    /// screen capture right after an async present would still show the
    /// previous composition; this makes harness captures deterministic.
    pub fn render_frame_sync(
        &mut self,
        frame: &FrameState,
        cache: &mut rcache::RenderCache,
    ) -> io::Result<()> {
        let r = self.render_frame(frame, cache);
        if r.is_ok() {
            self.wait_until_presented();
        }
        r
    }

    /// Refresh the clean background DIB with a fresh live-desktop
    /// capture, at most once per `BG_REFRESH_SECS`. The overlay is
    /// hidden for the capture: the window is opaque and fullscreen, so
    /// a plain screen `BitBlt` would record the window's own last
    /// presented frame instead of the desktop beneath it (the
    /// self-capture problem). DWM composites state changes on vsync, so
    /// the routine polls the probe pixels (read from the last
    /// presented composite) until the screen no longer shows our
    /// content before capturing. If the wait times out it captures
    /// anyway — the background then carries the one-frame trail
    /// behind the hand, the old behaviour, a graceful degradation.
    fn refresh_background(&mut self, now: f64) {
        if self.last_bg_refresh > 0.0 && now - self.last_bg_refresh < BG_REFRESH_SECS {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        let start = Instant::now();
        let deadline = start + Duration::from_millis(HIDE_TIMEOUT_MS);
        loop {
            unsafe {
                let _ = BitBlt(
                    self.clean_dc,
                    0,
                    0,
                    self.frame.w,
                    self.frame.h,
                    Some(self.screen_dc),
                    0,
                    0,
                    SRCCOPY,
                );
            }
            let changed = self.last_presented_probes.iter().any(|&(x, y, old)| {
                self.probe_value(self.clean_bits, x, y)
                    .map(|g| {
                        (g[0] as i32 - old[0] as i32).abs() > 16
                            || (g[1] as i32 - old[1] as i32).abs() > 16
                            || (g[2] as i32 - old[2] as i32).abs() > 16
                    })
                    .unwrap_or(false)
            });
            if changed
                || (self.last_presented_probes.is_empty()
                    && start.elapsed() >= Duration::from_millis(100))
                || Instant::now() >= deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(HIDE_POLL_MS));
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            // Re-assert the topmost band in case the hide/show cycle
            // dropped the window.
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.last_bg_refresh = now;
        // Force the clean DIB's alpha channel opaque once per refresh
        // (the screen DC writes 0 into the unused high byte; BitBlt
        // copies raw bytes). Every per-frame copy into the work DIB
        // then carries A=255, so no per-frame alpha pass is needed.
        fix_alpha_opaque(self.clean_bits, self.frame.w, self.frame.h);
        if profile_enabled() {
            log::log(&format!(
                "capture bg refresh: {} ms",
                start.elapsed().as_millis()
            ));
        }
    }

    /// The BGR value at (x, y) in a top-down 32bpp DIB, or None when
    /// the point is outside the frame.
    fn probe_value(&self, bits: *mut core::ffi::c_void, x: i32, y: i32) -> Option<[u8; 3]> {
        if x < 0 || y < 0 || x >= self.frame.w || y >= self.frame.h {
            return None;
        }
        let i = ((y as u32 * self.frame.w as u32 + x as u32) * 4) as usize;
        let b = bits as *mut u8;
        unsafe {
            Some([*b.add(i), *b.add(i + 1), *b.add(i + 2)])
        }
    }

    /// Store probe pixels from the just-composited work DIB: points
    /// over drawn content (hand centre with two offsets, the laser)
    /// where the presented frame necessarily differs from the raw
    /// desktop, plus two corners as a static fallback when nothing is
    /// drawn. The probes drive both the hidden-state detection in
    /// `refresh_background` and the present-wait in
    /// `wait_until_presented`.
    fn store_probes(&mut self, frame: &FrameState) {
        self.last_presented_probes.clear();
        let (w, h) = (self.frame.w, self.frame.h);
        let mut points: Vec<(i32, i32)> = Vec::new();
        if !frame.pointer_hidden {
            if let Some(pose) = frame.pose {
                // Hand centre in screen coordinates (same transform as
                // composite_arm).
                let c = pose.rotation.cos();
                let s = pose.rotation.sin();
                let b31 = pose.grip.x + c * pose.rod_shift;
                let b32 = pose.grip.y + s * pose.rod_shift;
                let hc = -pose.rod_len - pose.hand_pts * 0.5;
                let hx = (-s * hc + b31) as i32;
                let hy = (c * hc + b32) as i32;
                points.push((hx, hy));
                points.push((hx + 40, hy + 40));
                points.push((hx - 40, hy + 40));
            }
            if let Some(l) = frame.laser {
                points.push((l.x as i32, l.y as i32));
            }
        }
        if points.is_empty() {
            points.push((3, 3));
            points.push((w - 4, h - 4));
        }
        for (x, y) in points {
            if let Some(v) = self.probe_value(self.bg_bits, x, y) {
                self.last_presented_probes.push((x, y, v));
            }
        }
    }

    /// Wait until DWM has composited the frame just presented (used by
    /// `render_frame_sync`): poll the screen at the stored probe pixels
    /// until the presented content shows up. The sample is written into
    /// the work DIB, which is safe here — the presented bitmap is a
    /// copy, and the next `update_background` re-copies the clean
    /// capture over the work DIB anyway. When only corner fallback
    /// probes exist (nothing drawn) a short fixed wait suffices.
    fn wait_until_presented(&mut self) {
        let probes = self.last_presented_probes.clone();
        if probes.is_empty() {
            std::thread::sleep(Duration::from_millis(HIDE_POLL_MS));
            return;
        }
        let start = Instant::now();
        let deadline = start + Duration::from_millis(PRESENT_TIMEOUT_MS);
        loop {
            unsafe {
                let _ = BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    self.frame.w,
                    self.frame.h,
                    Some(self.screen_dc),
                    0,
                    0,
                    SRCCOPY,
                );
            }
            let matched = probes.iter().all(|&(x, y, want)| {
                self.probe_value(self.bg_bits, x, y)
                    .map(|g| {
                        (g[0] as i32 - want[0] as i32).abs() <= 16
                            && (g[1] as i32 - want[1] as i32).abs() <= 16
                            && (g[2] as i32 - want[2] as i32).abs() <= 16
                    })
                    .unwrap_or(true)
            });
            if matched || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(HIDE_POLL_MS));
        }
    }
}

impl Drop for CaptureOverlay {
    fn drop(&mut self) {
        // Release the cached D2D composite bitmap before tearing the
        // GDI/D3D pipeline down (COM refcount keeps it valid until then).
        self.last_bitmap = None;
        unsafe {
            // Drop the swap chain BEFORE the window it presents to:
            // destroying an HWND that a live chain still references
            // removes the D3D11 device (the probe verified
            // DXGI_ERROR_DEVICE_REMOVED from exactly this order). The
            // D2D background bitmap only references a copied pixel
            // buffer (not the DIB object), so the GDI pipeline can be
            // released independently of the field drops that follow.
            drop(self.swapchain.take());
            let _ = DeleteObject(HGDIOBJ(self.bg_hbm.0));
            let _ = DeleteObject(HGDIOBJ(self.clean_hbm.0));
            let _ = DeleteDC(self.mem_dc);
            let _ = DeleteDC(self.clean_dc);
            let _ = ReleaseDC(None, self.screen_dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

// ---- CPU compositing into the background DIB --------------------------

/// Force a top-down 32bpp DIB's alpha channel fully opaque (A=255).
/// The screen DC's 32bpp pixels carry 0 in the unused high byte, and
/// `BitBlt` copies raw bytes — so the alpha is fixed once per capture
/// on the clean DIB, and every later `BitBlt` into the work DIB carries
/// it (both the GDI+ ink pass and the CPU compositing must blend
/// against an opaque background).
fn fix_alpha_opaque(bits: *mut core::ffi::c_void, w: i32, h: i32) {
    unsafe {
        let n = (w as usize) * (h as usize) * 4;
        let base = bits as *mut u8;
        for i in (3..n).step_by(4) {
            *base.add(i) = 255;
        }
    }
}

/// `TINYHANDS_PROFILE=1` enables per-frame stage logging.
fn profile_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("TINYHANDS_PROFILE")
            .map(|v| !v.is_empty() && v != "0")
            .unwrap_or(false)
    })
}

static CAP_FRAME_COUNT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static CAP_BG_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CAP_PRESENT_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One arm strip, inverse-mapped into the DIB: for every screen pixel
/// inside the pose-transformed destination box, the pose is inverted
/// (rotate −θ, un-translate), the local point mapped to the source
/// strip, the (premultiplied) hand pixels bilinearly sampled and
/// alpha-blended into the opaque BGRX destination. `silhouette` uses
/// only the source alpha (RGB = black) for the shadow passes;
/// `opacity` scales the source alpha (the D2D `DrawBitmap` opacity
/// argument).
fn composite_strip(
    dib: *mut u8,
    fw: u32,
    fh: u32,
    pixels: &[u32],
    iw: u32,
    ih: u32,
    c: f32,
    s: f32,
    m31: f32,
    m32: f32,
    dst: (f32, f32, f32, f32),
    src: (f32, f32, f32, f32),
    opacity: f32,
    silhouette: bool,
) {
    // Screen-space bounding box of the transformed destination rect.
    let mut minx = f32::MAX;
    let mut miny = f32::MAX;
    let mut maxx = f32::MIN;
    let mut maxy = f32::MIN;
    for &(x, y) in &[(dst.0, dst.1), (dst.2, dst.1), (dst.2, dst.3), (dst.0, dst.3)] {
        let px = c * x - s * y + m31;
        let py = s * x + c * y + m32;
        if px < minx {
            minx = px;
        }
        if px > maxx {
            maxx = px;
        }
        if py < miny {
            miny = py;
        }
        if py > maxy {
            maxy = py;
        }
    }
    let x0 = minx.floor() as i32;
    let x1 = maxx.ceil() as i32;
    let y0 = miny.floor() as i32;
    let y1 = maxy.ceil() as i32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let dw = dst.2 - dst.0;
    let dh = dst.3 - dst.1;
    unsafe {
        for sy in y0.max(0)..y1.min(fh as i32) {
            for sx in x0.max(0)..x1.min(fw as i32) {
                let px = sx as f32 + 0.5;
                let py = sy as f32 + 0.5;
                let dx = px - m31;
                let dy = py - m32;
                let lx = c * dx + s * dy;
                let ly = -s * dx + c * dy;
                if lx < dst.0 || lx >= dst.2 || ly < dst.1 || ly >= dst.3 {
                    continue;
                }
                let u = src.0 + (lx - dst.0) / dw * (src.2 - src.0);
                let v = src.1 + (ly - dst.1) / dh * (src.3 - src.1);
                let (a, r, g, b) = sample_premult(pixels, iw, ih, u, v);
                let a = a * opacity;
                if a <= 0.004 {
                    continue;
                }
                let (sr, sg, sb) = if silhouette { (0.0, 0.0, 0.0) } else { (r, g, b) };
                let idx = ((sy as usize) * (fw as usize) + sx as usize) * 4;
                let ob = (*dib.add(idx) as f32) * (1.0 - a) + sb * 255.0;
                let og = (*dib.add(idx + 1) as f32) * (1.0 - a) + sg * 255.0;
                let orr = (*dib.add(idx + 2) as f32) * (1.0 - a) + sr * 255.0;
                *dib.add(idx) = clamp_u8(ob);
                *dib.add(idx + 1) = clamp_u8(og);
                *dib.add(idx + 2) = clamp_u8(orr);
                *dib.add(idx + 3) = 255;
            }
        }
    }
}

/// Bilinear sample of the premultiplied hand pixels at (u, v)
/// (bitmap coordinates, row 0 = top). Returns (a, r, g, b) with all
/// channels premultiplied (0..=1).
fn sample_premult(
    pixels: &[u32],
    iw: u32,
    ih: u32,
    u: f32,
    v: f32,
) -> (f32, f32, f32, f32) {
    let x0 = u.floor() as i32;
    let y0 = v.floor() as i32;
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;
    let at = |x: i32, y: i32| {
        let x = x.clamp(0, iw as i32 - 1);
        let y = y.clamp(0, ih as i32 - 1);
        pixels[(y as usize) * (iw as usize) + x as usize]
    };
    let p00 = at(x0, y0);
    let p10 = at(x0 + 1, y0);
    let p01 = at(x0, y0 + 1);
    let p11 = at(x0 + 1, y0 + 1);
    let mut out = [0.0_f32; 4];
    for k in 0..4 {
        let sh = 24 - 8 * k;
        let ch = |p: u32| ((p >> sh) & 0xFF) as f32;
        let top = ch(p00) * (1.0 - fx) + ch(p10) * fx;
        let bot = ch(p01) * (1.0 - fx) + ch(p11) * fx;
        out[k] = (top * (1.0 - fy) + bot * fy) / 255.0;
    }
    (out[0], out[1], out[2], out[3])
}

/// The laser dot composited into the DIB: glow passes (outer →
/// inner), solid disc, core — the CPU equivalent of the D2D
/// `FillEllipse` passes, with a 1 px anti-aliased edge.
fn composite_laser_dib(dib: *mut u8, fw: u32, fh: u32, frame: &FrameState) {
    let Some(laser) = frame.laser else {
        return;
    };
    let press = frame.pose.map(|p| p.press).unwrap_or(0.0);
    let r = laser.r;
    let red = styles::INK_RED;
    // The reference CALayer glow (red, radius r·(2.2 + press), opacity
    // 1) is approximated by concentric semi-transparent discs.
    for (alpha_byte, radius) in [
        (0x1A_u32, r * (2.2 + press)),
        (0x40_u32, r * 1.6),
        (0x8C_u32, r * 1.2),
    ] {
        composite_disc(dib, fw, fh, laser.x, laser.y, radius, (alpha_byte << 24) | red);
    }
    // Solid disc.
    composite_disc(dib, fw, fh, laser.x, laser.y, r, (0xFF_u32 << 24) | red);
    // Core #FFDBD1 at 0.95 alpha (reference `dotCore`).
    let core = ((styles::LASER_CORE_ALPHA * 255.0) as u32) << 24 | styles::LASER_CORE;
    composite_disc(dib, fw, fh, laser.x, laser.y, r * LASER_CORE_FRAC, core);
}

/// One filled disc (straight ARGB) blended into the opaque DIB with a
/// 1 px anti-aliased edge.
fn composite_disc(
    dib: *mut u8,
    fw: u32,
    fh: u32,
    x: f32,
    y: f32,
    radius: f32,
    argb: u32,
) {
    let a_base = ((argb >> 24) & 0xFF) as f32 / 255.0;
    let sr = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let sg = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let sb = (argb & 0xFF) as f32 / 255.0;
    let x0 = (x - radius - 1.0).floor() as i32;
    let x1 = (x + radius + 1.0).ceil() as i32;
    let y0 = (y - radius - 1.0).floor() as i32;
    let y1 = (y + radius + 1.0).ceil() as i32;
    let r_edge = radius + 0.5;
    unsafe {
        for sy in y0.max(0)..y1.min(fh as i32) {
            for sx in x0.max(0)..x1.min(fw as i32) {
                let dx = sx as f32 + 0.5 - x;
                let dy = sy as f32 + 0.5 - y;
                let d = (dx * dx + dy * dy).sqrt();
                if d >= r_edge {
                    continue;
                }
                let a = a_base * (r_edge - d).min(1.0);
                if a <= 0.004 {
                    continue;
                }
                let idx = ((sy as usize) * (fw as usize) + sx as usize) * 4;
                let ob = (*dib.add(idx) as f32) * (1.0 - a) + sb * 255.0 * a;
                let og = (*dib.add(idx + 1) as f32) * (1.0 - a) + sg * 255.0 * a;
                let orr = (*dib.add(idx + 2) as f32) * (1.0 - a) + sr * 255.0 * a;
                *dib.add(idx) = clamp_u8(ob);
                *dib.add(idx + 1) = clamp_u8(og);
                *dib.add(idx + 2) = clamp_u8(orr);
                *dib.add(idx + 3) = 255;
            }
        }
    }
}

/// Round-and-clamp an f32 into a u8.
fn clamp_u8(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v.round() as u8
    }
}
