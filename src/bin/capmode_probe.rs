//! One-shot capability probe for the capture mode (NOT part of the
//! shipped app).
//!
//! Verifies the modern rendering stack in this display session before
//! `src/capture.rs` is built on it:
//!
//! 1. D3D11 device — matrix of (driver type × adapter) combinations,
//!    hardware → WARP fallback, highest supported feature level.
//! 2. Swap chain for a popup HWND — matrix of (creation API × swap
//!    effect × format × alpha mode) combinations, flip-model first:
//!    `FLIP_SEQUENTIAL` via `CreateSwapChainForHwnd`, then the legacy
//!    `SEQUENTIAL` via `CreateSwapChain`.
//! 3. Direct2D device + device context on the swap chain back buffer
//!    (`D2D1CreateDevice` / `D2D1CreateDeviceContext`).
//! 4. Two `Present(1,0)` frames (magenta → green) — GDI BitBlt screen
//!    capture must show the DWM-composited content (this is how the
//!    capture mode keeps the background live: the DWM composites the
//!    transparent swap-chain window over the desktop).
//! 5. Desktop Duplication (`IDXGIOutput1::DuplicateOutput` →
//!    `AcquireNextFrame` → staging copy → `Map(READ)`): availability
//!    and whether the probe's own window content is included in the
//!    duplicated desktop (self-capture check — the reason the runtime
//!    background is the DWM composition instead of a duplicated copy).
//!
//! Run: `cargo run --release --bin capmode_probe`

use std::ptr;
use std::time::Duration;

use windows::core::Interface;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, D2D1CreateDeviceContext, ID2D1Device, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext,
    ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_OUTDUPL_FRAME_INFO, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_SWAP_EFFECT_SEQUENTIAL,
    DXGI_SCALING_STRETCH, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIAdapter1,
    IDXGIFactory2, IDXGIDevice, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication,
    IDXGIResource, IDXGISwapChain, IDXGISurface, IDXGISurface2, DXGI_CREATE_FACTORY_FLAGS,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE, DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_ALPHA_MODE_STRAIGHT,
    DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC,
    DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED, DXGI_MODE_SCALING_UNSPECIFIED, DXGI_RATIONAL,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, DestroyWindow, GetWindowRect, PM_REMOVE,
    PeekMessageW, RegisterClassW, ShowWindow, SW_SHOWNOACTIVATE, TranslateMessage, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP, MSG,
};

const CLASS: &str = "TinyHandsWinCapProbe";
const WM_NCHITTEST: u32 = 0x0084;
const HTTRANSPARENT: isize = -1;
const D3D11_SDK_VERSION: u32 = 7;

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, _w: WPARAM, _l: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        // Click-through (the swap-chain window must not swallow clicks;
        // the app's hook decides input separately).
        return LRESULT(HTTRANSPARENT);
    }
    unsafe { DefWindowProcW(hwnd, msg, _w, _l) }
}

fn pump() {
    let mut m = MSG::default();
    while unsafe { PeekMessageW(ptr::addr_of_mut!(m), None, 0, 0, PM_REMOVE) }.into() {
        unsafe {
            let _ = TranslateMessage(ptr::addr_of!(m));
            DispatchMessageW(ptr::addr_of!(m));
        }
    }
}

/// BitBlt one screen rect (x, y, w, h) into a fresh 32bpp top-down DIB.
fn gdi_capture(x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    unsafe {
        let scr = GetDC(None);
        let mem = CreateCompatibleDC(Some(scr));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits = ptr::null_mut();
        let hbm = CreateDIBSection(Some(scr), ptr::addr_of!(bmi), DIB_RGB_COLORS,
            ptr::addr_of_mut!(bits), None, 0)
            .expect("CreateDIBSection failed");
        let _ = SelectObject(mem, HGDIOBJ(hbm.0));
        BitBlt(mem, 0, 0, w, h, Some(scr), x, y, SRCCOPY).expect("BitBlt failed");
        let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, scr);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        data
    }
}

/// Sample the desktop (DWM-composited screen) pixel at (x, y) as RGB,
/// from a small GDI capture around it.  The alpha test compares the
/// composited swap-chain window pixel against this baseline.
fn desktop_px(x: i32, y: i32) -> (u8, u8, u8) {
    let data = gdi_capture(x - 8, y - 8, 16, 16);
    let i = (8 * 16 + 8) * 4; // center of the 16x16 capture
    (data[i + 2], data[i + 1], data[i]) // R,G,B
}

/// One frame on the variant's chain: (re)acquire the back buffer,
/// (re)create the D2D device context on it (the driver may invalidate
/// the previous target after `Present` — `D2D_ERR_RECREATE_TARGET`),
/// clear it with `color`, EndDraw + Present; returns the composited
/// window-centre pixel plus whether both EndDraw and Present succeeded.
fn probe_frame(
    sc: &IDXGISwapChain,
    color: &D2D1_COLOR_F,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    label: &str,
    name: &str,
) -> ((u8, u8, u8), bool) {
    let surface = match unsafe { sc.GetBuffer::<IDXGISurface>(0) } {
        Ok(s) => s,
        Err(e) => {
            println!("  {label}: GetBuffer(0) failed ({name}): {e:?}");
            return ((255, 255, 255), false);
        }
    };
    let ctx = match unsafe { D2D1CreateDeviceContext(&surface, None) } {
        Ok(c) => c,
        Err(e) => {
            println!("  {label}: D2D ctx failed ({name}): {e:?}");
            return ((255, 255, 255), false);
        }
    };
    let ok = unsafe {
        let _ = ctx.BeginDraw();
        ctx.Clear(Some(color));
        let ed = ctx.EndDraw(None, None);
        let pr = sc.Present(1, DXGI_PRESENT(0));
        println!("  {label}: frame ({name}) EndDraw={ed:?} Present={pr:?}");
        ed.is_ok() && pr.is_ok()
    };
    pump();
    std::thread::sleep(Duration::from_millis(250));
    (desktop_px(wx + ww / 2, wy + wh / 2), ok)
}

/// Two opaque present frames (magenta → green) on the variant's chain
/// must both be visible to the GDI capture; returns true when both
/// verify.
fn probe_frames(
    sc: &IDXGISwapChain,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    label: &str,
) -> bool {
    let mut ok = true;
    let magenta = D2D1_COLOR_F { r: 1.0, g: 0.0, b: 1.0, a: 1.0 };
    let ((r, g, b), pr_ok) =
        probe_frame(sc, &magenta, wx, wy, ww, wh, label, "magenta");
    println!("  {label}: present frame (magenta) px = ({r},{g},{b})");
    if !pr_ok || !(r > 200 && b > 200 && g < 60) {
        ok = false;
    }
    let green = D2D1_COLOR_F { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
    let ((r, g, b), pr_ok) = probe_frame(sc, &green, wx, wy, ww, wh, label, "green");
    println!("  {label}: present frame (green) px = ({r},{g},{b})");
    if !pr_ok || !(g > 200 && r < 60 && b < 60) {
        ok = false;
    }
    ok
}

/// Duplicate one desktop frame and sample the pixel at (wx+ww/2, wy+wh/2):
/// returns (frame acquired + readback ok, self-capture).
fn check_duplication(
    dup: &IDXGIOutputDuplication,
    device: &ID3D11Device,
    d3d_ctx: &ID3D11DeviceContext,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
) -> (bool, bool) {
    let mut usable = true;
    let mut self_capture = false;
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut res: Option<IDXGIResource> = None;
    let acquired = unsafe { dup.AcquireNextFrame(500, ptr::addr_of_mut!(info), ptr::addr_of_mut!(res)) }
        .is_ok();
    if !acquired {
        println!("  AcquireNextFrame failed");
        usable = false;
    }
    if usable {
        if let Some(surf) = res.as_ref().and_then(|r| r.cast::<IDXGISurface2>().ok()) {
            let mut sub = 0u32;
            let tex =
                unsafe { surf.GetResource::<ID3D11Texture2D>(ptr::addr_of_mut!(sub)) };
            match tex {
                Err(e) => {
                    println!("  GetResource(ID3D11Texture2D) failed: {e:?}");
                    usable = false;
                }
                Ok(tex) => {
                    let d = unsafe { dup.GetDesc() };
                    let sdesc = D3D11_TEXTURE2D_DESC {
                        Width: d.ModeDesc.Width,
                        Height: d.ModeDesc.Height,
                        MipLevels: 0,
                        ArraySize: 1,
                        Format: d.ModeDesc.Format,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut staging: Option<ID3D11Texture2D> = None;
                    let created = unsafe {
                        device.CreateTexture2D(
                            ptr::addr_of!(sdesc),
                            None,
                            Some(ptr::addr_of_mut!(staging)),
                        )
                    }
                    .is_ok();
                    if created {
                        let staging = staging.unwrap();
                        unsafe { d3d_ctx.CopyResource(&staging, &tex) };
                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                        if unsafe {
                            d3d_ctx.Map(
                                &staging,
                                0,
                                D3D11_MAP_READ,
                                0,
                                Some(ptr::addr_of_mut!(mapped)),
                            )
                        }
                        .is_ok()
                        {
                            // Sample the probe window center: is OUR window
                            // included in the duplicated desktop
                            // (self-capture)?
                            let row = mapped.pData as *const u8;
                            let pitch = mapped.RowPitch as usize;
                            let cx = wx + ww / 2;
                            let cy = wy + wh / 2;
                            let p = unsafe {
                                row.add((cy as usize) * pitch + (cx as usize) * 4)
                            };
                            let (bb, bg, br, ba) =
                                unsafe { (*p, *p.add(1), *p.add(2), *p.add(3)) };
                            println!(
                                "  duplication px @ window center = B{bb} G{bg} R{br} A{ba} (expect ~green, the last present)",
                            );
                            self_capture = bg > 200 && br < 60 && bb < 60;
                            let _ = unsafe { d3d_ctx.Unmap(&staging, 0) };
                        }
                    } else {
                        println!("  CreateTexture2D (staging) failed");
                        usable = false;
                    }
                }
            }
        } else {
            println!("  QI IDXGISurface2 failed");
            usable = false;
        }
    }
    let _ = unsafe { dup.ReleaseFrame() };
    (usable, self_capture)
}

fn main() {
    // `--variant N` isolates a single candidate in a fresh process (no
    // cross-variant device state); without args the full matrix runs.
    let args: Vec<String> = std::env::args().collect();
    let only: Option<usize> = args
        .iter()
        .position(|a| a == "--variant")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok());
    if let Some(o) = only {
        println!("single-variant mode: candidate {o}");
    }

    // ---- 1. D3D11 device (matrix: driver × adapter) ------------------
    let factory: IDXGIFactory2 =
        unsafe { CreateDXGIFactory2::<IDXGIFactory2>(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .expect("CreateDXGIFactory2 failed");
    let adapter1: IDXGIAdapter1 = unsafe { factory.EnumAdapters1(0) }
        .expect("EnumAdapters1(0) failed");
    let adapter: IDXGIAdapter = adapter1.cast().expect("QI IDXGIAdapter failed");
    if let Ok(ad) = unsafe { adapter.GetDesc() } {
        let name: Vec<u16> = ad
            .Description
            .iter()
            .take_while(|&&c| c != 0)
            .copied()
            .collect();
        println!("dxgi adapter: {}", String::from_utf16_lossy(&name));
    }
    let output: IDXGIOutput = unsafe { adapter.EnumOutputs(0) }.expect("EnumOutputs(0) failed");
    let output1: IDXGIOutput1 = output.cast().expect("QI IDXGIOutput1 failed");
    // Windowed legacy swap chain: a nominal refresh rate is fine; the
    // value is ignored for non-fullscreen windows.
    let refresh = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
    println!("output refresh rate (nominal): {}/{}", refresh.Numerator, refresh.Denominator);

    let try_device =
        |driver,
         adapter_param: Option<&IDXGIAdapter>,
         label: &str| -> Option<(ID3D11Device, ID3D11DeviceContext, D3D_FEATURE_LEVEL)> {
            unsafe {
                let mut device: Option<ID3D11Device> = None;
                let mut ctx: Option<ID3D11DeviceContext> = None;
                let mut fl = D3D_FEATURE_LEVEL(0);
                let r = D3D11CreateDevice(
                    adapter_param,
                    driver,
                    windows::Win32::Foundation::HMODULE(ptr::null_mut()),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None, // highest supported feature level
                    D3D11_SDK_VERSION,
                    Some(ptr::addr_of_mut!(device)),
                    Some(ptr::addr_of_mut!(fl)),
                    Some(ptr::addr_of_mut!(ctx)),
                );
                match r {
                    Ok(()) => {
                        println!(
                            "  d3d11 device ok: {label} (feature level {:#06x})",
                            fl.0
                        );
                        Some((device.unwrap(), ctx.unwrap(), fl))
                    }
                    Err(e) => {
                        println!("  d3d11 device failed: {label}: {e:?}");
                        None
                    }
                }
            }
        };
    let (device, d3d_ctx, _fl) =
        try_device(D3D_DRIVER_TYPE_HARDWARE, Some(&adapter), "hardware (adapter)")
            .or_else(|| try_device(D3D_DRIVER_TYPE_HARDWARE, None, "hardware (null adapter)"))
            .or_else(|| try_device(D3D_DRIVER_TYPE_WARP, None, "WARP"))
            .expect("no D3D11 device could be created");
    println!("1. D3D11 device created                      PASS");

    // D2D/flip swap chains want the DXGI device interface, not the
    // D3D11 device object (same COM object, different vtable).
    let dxgi_device: IDXGIDevice = device.cast().expect("QI IDXGIDevice failed");

    // ---- 2. Window + swap chain (matrix) -----------------------------
    let module = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");
    let instance = HINSTANCE(module.0);
    let class_w: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = windows::core::PCWSTR(class_w.as_ptr());
        let _ = RegisterClassW(ptr::addr_of!(wc));
    }
    let (wx, wy, ww, wh) = (1400i32, 150i32, 400i32, 300i32);
    // Desktop baseline under the future window centre: the alpha test
    // (3a) compares the composited window pixel against it.
    let base = desktop_px(wx + ww / 2, wy + wh / 2);
    println!(
        "  desktop baseline px (under future window centre) = ({},{},{})",
        base.0, base.1, base.2
    );
    let exstyle = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;

    // Candidate order: the flip model first (the target), then the
    // legacy sequential chain (its desc has no alpha field — the
    // driver decides). The layered variants test whether DWM honours
    // the buffer alpha on a WS_EX_LAYERED swap-chain window, and the
    // WARP variant tests whether the software driver supports explicit
    // alpha modes the hardware null-adapter driver rejects. Each
    // candidate gets a fresh HWND and is verified in place: a fully
    // transparent present must SUCCEED and show the live desktop
    // through the window (per-pixel alpha — the capture-mode
    // background concept) and two opaque frames (magenta → green)
    // must be visible to the GDI capture. The first candidate to pass
    // both wins; the rest are destroyed.
    let candidates: Vec<(&str, bool, DXGI_ALPHA_MODE, bool, bool)> = vec![
        ("flip sequential, B8G8R8A8, unspecified", true, DXGI_ALPHA_MODE_UNSPECIFIED, false, false),
        ("flip sequential, B8G8R8A8, straight", true, DXGI_ALPHA_MODE_STRAIGHT, false, false),
        ("flip sequential, B8G8R8A8, premultiplied", true, DXGI_ALPHA_MODE_PREMULTIPLIED, false, false),
        ("legacy sequential, B8G8R8A8", false, DXGI_ALPHA_MODE_UNSPECIFIED, false, false),
        ("flip sequential, B8G8R8A8, unspecified, layered window", true, DXGI_ALPHA_MODE_UNSPECIFIED, true, false),
        ("legacy sequential, B8G8R8A8, layered window", false, DXGI_ALPHA_MODE_UNSPECIFIED, true, false),
        ("WARP flip sequential, B8G8R8A8, premultiplied", true, DXGI_ALPHA_MODE_PREMULTIPLIED, false, true),
    ];
    let mut winner_hwnd = HWND::default();
    let mut winner_sc: Option<IDXGISwapChain> = None;
    let mut winner_label = String::new();

    for (idx, &(label, is_flip, alpha, layered, warp)) in candidates.iter().enumerate() {
        if only.map_or(false, |o| o != idx) {
            continue;
        }
        let exstyle = if layered {
            WS_EX_LAYERED | exstyle
        } else {
            exstyle
        };
        let hwnd = unsafe {
            CreateWindowExW(
                exstyle,
                windows::core::PCWSTR(class_w.as_ptr()),
                windows::core::PCWSTR(windows::core::w!("capmode_probe").as_ptr()),
                WS_POPUP,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .expect("CreateWindowExW failed");
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        // The variant's swap chain must be dropped BEFORE the window is
        // destroyed on the reject path: destroying the HWND while its
        // swap chain is still alive removes the D3D11 device
        // (DXGI_ERROR_DEVICE_REMOVED) and would poison the rest of the
        // matrix.
        let variant = 'v: {
            // The WARP variant needs its own device: the software
            // driver may support alpha modes the hardware
            // null-adapter driver rejects.
            let (dev, _dev_ctx, dxgi_dev) = if warp {
                let mut wdev: Option<ID3D11Device> = None;
                let mut wctx: Option<ID3D11DeviceContext> = None;
                match unsafe {
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        windows::Win32::Foundation::HMODULE(ptr::null_mut()),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(ptr::addr_of_mut!(wdev)),
                        None,
                        Some(ptr::addr_of_mut!(wctx)),
                    )
                } {
                    Ok(()) => {
                        let wdev = wdev.expect("no WARP device");
                        (
                            wdev.clone(),
                            wctx.expect("no WARP device context"),
                            wdev.cast().expect("QI IDXGIDevice failed"),
                        )
                    }
                    Err(e) => {
                        println!("  WARP device failed: {e:?}");
                        break 'v None;
                    }
                }
            } else {
                (device.clone(), d3d_ctx.clone(), dxgi_device.clone())
            };

            let sc: Option<IDXGISwapChain> = if is_flip {
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: ww as u32,
                    Height: wh as u32,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    Stereo: windows::core::BOOL(0),
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: alpha,
                    Flags: 0,
                };
                match unsafe {
                    factory.CreateSwapChainForHwnd(
                        &dxgi_dev,
                        hwnd,
                        ptr::addr_of!(desc),
                        None,
                        &output,
                    )
                } {
                    Ok(sc1) => sc1.cast().ok(),
                    Err(e) => {
                        println!("  swap chain failed: {label}: {e:?}");
                        None
                    }
                }
            } else {
                let desc = DXGI_SWAP_CHAIN_DESC {
                    BufferDesc: DXGI_MODE_DESC {
                        Width: ww as u32,
                        Height: wh as u32,
                        RefreshRate: refresh,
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
                let mut sc_opt: Option<IDXGISwapChain> = None;
                let hr = unsafe {
                    factory.CreateSwapChain(&dev, ptr::addr_of!(desc), ptr::addr_of_mut!(sc_opt))
                };
                if hr.is_ok() {
                    sc_opt
                } else {
                    println!("  swap chain failed: {label}: {hr:?}");
                    None
                }
            };
            let sc = match sc {
                Some(sc) => {
                    println!("  swap chain ok: {label}");
                    sc
                }
                None => break 'v None,
            };

            // D2D device context on the back buffer.
            let surface = match unsafe { sc.GetBuffer::<IDXGISurface>(0) } {
                Ok(s) => s,
                Err(e) => {
                    println!("  GetBuffer(0) failed: {label}: {e:?}");
                    break 'v None;
                }
            };
            let ctx = match unsafe { D2D1CreateDeviceContext(&surface, None) } {
                Ok(c) => c,
                Err(e) => {
                    println!("  D2D device context failed: {label}: {e:?}");
                    break 'v None;
                }
            };

            // Alpha test: a fully transparent present; the present
            // must SUCCEED (a never-presented window just shows the
            // desktop through) and the composited pixel must match
            // the desktop baseline (within VNC noise), not black
            // (the opaque-window signature).
            let pr = {
                unsafe {
                    ctx.BeginDraw();
                    let c = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
                    ctx.Clear(Some(&c));
                    let _ = ctx.EndDraw(None, None);
                    sc.Present(1, DXGI_PRESENT(0))
                }
            };
            println!("  {label}: transparent present {pr:?}");
            pump();
            std::thread::sleep(Duration::from_millis(250));
            let a = desktop_px(wx + ww / 2, wy + wh / 2);
            let alpha_ok = pr.is_ok()
                && (a.0 as i32 - base.0 as i32).abs() <= 8
                && (a.1 as i32 - base.1 as i32).abs() <= 8
                && (a.2 as i32 - base.2 as i32).abs() <= 8;
            println!(
                "  {label}: transparent present, composited px = ({},{},{}) vs desktop ({},{},{}): {}",
                a.0, a.1, a.2, base.0, base.1, base.2,
                if alpha_ok { "ALPHA OK" } else { "OPAQUE" }
            );

            // Present test: two opaque frames must be visible to GDI
            // (each frame re-acquires the back buffer + D2D context).
            let present_ok = probe_frames(&sc, wx, wy, ww, wh, label);

            break 'v Some((sc, alpha_ok, present_ok));
        };

        match variant {
            None => {
                let _ = unsafe { DestroyWindow(hwnd) };
                continue;
            }
            Some((sc, alpha_ok, present_ok)) => {
                if alpha_ok && present_ok {
                    winner_hwnd = hwnd;
                    winner_sc = Some(sc);
                    winner_label = label.to_string();
                    break;
                }
                // Reject path: drop the chain before the window (above).
                drop(sc);
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
    }

    let swapchain = match winner_sc {
        Some(sc) => {
            println!("2. swap chain created: {winner_label}     PASS");
            sc
        }
        None => {
            if only.is_some() {
                println!("VARIANT FAILED (alpha + present not both supported)");
            } else {
                println!("NO SWAP CHAIN VARIANT SUPPORTED IN THIS SESSION");
            }
            std::process::exit(1);
        }
    };

    // ---- 3. D2D on the winner's back buffer ---------------------------
    let surface: IDXGISurface =
        unsafe { swapchain.GetBuffer::<IDXGISurface>(0) }.expect("GetBuffer(0) failed");
    let _d2d_device: ID2D1Device =
        unsafe { D2D1CreateDevice(&dxgi_device, None) }.expect("D2D1CreateDevice failed");
    let ctx: ID2D1DeviceContext =
        unsafe { D2D1CreateDeviceContext(&surface, None) }
            .expect("D2D1CreateDeviceContext failed");
    println!("3. D2D device context on back buffer         PASS");

    // ---- 4. Two present frames, GDI-verified -------------------------
    let px = |data: &[u8], w: i32, x: i32, y: i32| -> (u8, u8, u8) {
        let i = (y as usize) * (w as usize) + x as usize;
        (data[i * 4 + 2], data[i * 4 + 1], data[i * 4]) // R,G,B
    };

    // Frame 1: magenta.
    unsafe {
        ctx.BeginDraw();
        let c = D2D1_COLOR_F { r: 1.0, g: 0.0, b: 1.0, a: 1.0 };
        ctx.Clear(Some(&c));
        ctx.EndDraw(None, None).expect("EndDraw failed");
        let pr = swapchain.Present(1, DXGI_PRESENT(0));
        println!("  present #1: {pr:?}");
    }
    pump();
    std::thread::sleep(Duration::from_millis(250));
    let d1 = gdi_capture(wx, wy, ww, wh);
    let (r, g, b) = px(&d1, ww, ww / 2, wh / 2);
    println!("  GDI capture px (window center) = ({r},{g},{b}) expect ~magenta");
    if !(r > 200 && b > 200 && g < 60) {
        println!("4a. first present visible to GDI capture  FAIL");
        std::process::exit(1);
    }
    println!("4a. first present visible to GDI capture     PASS");

    // Frame 2: green — proves live re-present.
    unsafe {
        ctx.BeginDraw();
        let c = D2D1_COLOR_F { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
        ctx.Clear(Some(&c));
        ctx.EndDraw(None, None).expect("EndDraw failed");
        let pr = swapchain.Present(1, DXGI_PRESENT(0));
        println!("  present #2: {pr:?}");
    }
    pump();
    std::thread::sleep(Duration::from_millis(250));
    let d2 = gdi_capture(wx, wy, ww, wh);
    let (r, g, b) = px(&d2, ww, ww / 2, wh / 2);
    println!("  GDI capture px (window center) = ({r},{g},{b}) expect ~green");
    if !(g > 200 && r < 60 && b < 60) {
        println!("4b. second present visible (live update)  FAIL");
        std::process::exit(1);
    }
    println!("4b. second present visible (live update)     PASS");

    // ---- 5. Desktop Duplication --------------------------------------
    match unsafe { output1.DuplicateOutput(&device) } {
        Ok(dup) => {
            let d = unsafe { dup.GetDesc() };
            println!(
                "  duplication available: {}x{} format {:?} rotation {:?} sysmem={:?}",
                d.ModeDesc.Width, d.ModeDesc.Height, d.ModeDesc.Format, d.Rotation,
                d.DesktopImageInSystemMemory
            );
            let (usable, self_capture) =
                check_duplication(&dup, &device, &d3d_ctx, wx, wy, ww, wh);
            println!(
                "  self-capture (our window visible in the duplicated desktop): {}",
                if self_capture { "yes" } else { "no / not checked" }
            );
            if usable {
                println!("5. desktop duplication usable             PASS");
            } else {
                println!("5. desktop duplication usable             FAIL (GDI BitBlt fallback will be used)");
            }
        }
        Err(e) => {
            println!("  5. desktop duplication available: no ({e:?}) — GDI BitBlt fallback will be used");
        }
    }

    // Window rect report (the exstyle deliberately omits WS_EX_LAYERED:
    // a swap-chain window must NOT be layered).
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(winner_hwnd, ptr::addr_of_mut!(wr));
    }
    println!(
        "probe window rect: ({},{}) {}x{} (no WS_EX_LAYERED)",
        wr.left,
        wr.top,
        wr.right - wr.left,
        wr.bottom - wr.top
    );
    let _ = unsafe { DestroyWindow(winner_hwnd) };
    println!("ALL CAPABILITIES OK");
}
