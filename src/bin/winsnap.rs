//! Window screen-capture helper (NOT part of the shipped app).
//!
//! Finds the first top-level window of the given class, brings it to
//! the front (topmost, no move/resize), BitBlts its screen region into
//! a 24-bit BMP, and writes it to the given path.
//!
//! Usage: `winsnap <class> <out.bmp> [scale]`

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DIB_USAGE, GetDC, GetDIBits,
    HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextW,
};

// `PrintWindow` (user32) — in this crate build it sits under the
// `Win32_Storage_Xps` feature, so it's declared directly (the
// `raw-dylib` pattern settings.rs uses for comdlg32).
#[link(name = "user32.dll", kind = "raw-dylib", modifiers = "+verbatim")]
extern "system" {
    fn PrintWindow(
        hwnd: windows::Win32::Foundation::HWND,
        hdcblt: windows::Win32::Graphics::Gdi::HDC,
        nflags: u32,
    ) -> windows::core::BOOL;
}
const PW_RENDERFULLCONTENT: u32 = 2;

static FOUND: AtomicUsize = AtomicUsize::new(0);

// SAFETY: reads only the class name + window title.
unsafe extern "system" fn find_cb(hwnd: HWND, _l: LPARAM) -> BOOL {
    let mut buf = vec![0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf[..]) };
    let name = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    let want = std::env::args().nth(1).unwrap_or_default();
    if name == want {
        let title = std::env::args().nth(4).unwrap_or_default();
        if title.is_empty() {
            FOUND.store(hwnd.0 as usize, Ordering::SeqCst);
        } else {
            let mut tb = vec![0u16; 128];
            let tn = unsafe { GetWindowTextW(hwnd, &mut tb[..]) };
            let t = String::from_utf16_lossy(&tb[..tn.max(0) as usize]);
            if t.contains(title.as_str()) {
                FOUND.store(hwnd.0 as usize, Ordering::SeqCst);
            }
        }
    }
    BOOL(1)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: winsnap <class> <out.bmp> [scale]");
        std::process::exit(2);
    }
    let class = args[1].clone();
    let out_path = args[2].clone();
    let scale: i32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    if scale < 1 {
        eprintln!("scale must be >= 1");
        std::process::exit(2);
    }

    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(0));
    }
    let v = FOUND.load(Ordering::SeqCst);
    if v == 0 {
        eprintln!("no top-level window with class {class:?}");
        std::process::exit(3);
    }
    let hwnd = HWND(v as *mut core::ffi::c_void);

    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    let x = r.left;
    let y = r.top;
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 0 || h <= 0 {
        eprintln!("bad window rect (x={x} y={y} w={w} h={h})");
        std::process::exit(4);
    }
    println!("window rect=({x},{y},{w}x{h})");

    // Memory DC + compatible bitmap, rendered via PrintWindow (works
    // even when the window is occluded — no z-order fighting).
    let screen = unsafe { GetDC(None) };
    if screen.0.is_null() {
        eprintln!("GetDC(screen) failed");
        std::process::exit(5);
    }
    let mem = unsafe { CreateCompatibleDC(Some(screen)) };
    let bmp = unsafe { CreateCompatibleBitmap(screen, w, h) };
    if bmp.0.is_null() {
        eprintln!("CreateCompatibleBitmap failed");
        std::process::exit(6);
    }
    let old = unsafe { SelectObject(mem, HGDIOBJ(bmp.0)) };
    unsafe {
        let ok = PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT);
        println!("PrintWindow -> {ok:?}");
    }
    std::thread::sleep(Duration::from_millis(200));

    // Read back the pixels (top-down 32bpp) from the memory DC.
    use windows::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER};
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0, // BI_RGB
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        ..Default::default()
    };
    let row = (w * 4 + 3) & !3;
    let mut pixels = vec![0u8; (row * h as i32) as usize];
    let ok = unsafe {
        GetDIBits(
            screen,
            bmp,
            0,
            h as u32,
            Some(pixels.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bi,
            DIB_USAGE(1), // DIB_RGB_COLORS
        )
    };
    if ok <= 0 {
        eprintln!("GetDIBits failed ({ok})");
        std::process::exit(7);
    }

    // Write a 24-bit BMP (bottom-up), scaled.
    let sw = w * scale;
    let sh = h * scale;
    let srow = ((sw * 3 + 3) & !3) as i32;
    let mut out = Vec::with_capacity(54 + (srow * sh) as usize);
    let fsize = 54 + (srow * sh) as i32;
    // BITMAPFILEHEADER: "BM" + size + 2 reserved words + pixel offset.
    out.push(b'B');
    out.push(b'M');
    out.extend_from_slice(&fsize.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (54 total with the file header)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&sw.to_le_bytes());
    out.extend_from_slice(&sh.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(srow * sh).to_le_bytes());
    out.extend_from_slice(&96i32.to_le_bytes()); // dpi (nominal)
    out.extend_from_slice(&96i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // bottom-up rows: BMP row dy (0 = bottom) copies source rows
    // starting at the screen row (h-1-dy/scale) — the bottom of the
    // top-down pixel buffer.
    for dy in 0..sh {
        let src_row = ((h - 1 - dy / scale) as i32 * row) as usize;
        for dx in 0..sw {
            let sx = dx / scale;
            let p = src_row + (sx * 4) as usize;
            // BGRA → BGR
            out.push(pixels[p + 2]);
            out.push(pixels[p + 1]);
            out.push(pixels[p]);
        }
        let pad = (srow - sw * 3) as usize;
        for _ in 0..pad {
            out.push(0);
        }
    }
    match std::fs::write(&out_path, &out) {
        Ok(()) => println!("saved {out_path} ({sw}x{sh}, scale {scale})"),
        Err(e) => {
            eprintln!("write failed: {e}");
            std::process::exit(8);
        }
    }
    unsafe {
        if !old.0.is_null() {
            let _ = SelectObject(mem, old);
        }
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, screen);
    }
}
