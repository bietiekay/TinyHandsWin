//! Hide the Windows system cursor for every foreground application while
//! TinyHands owns the pointer. `ShowCursor` only changes the calling
//! thread's display counter, so it cannot hide cursors set by other apps.

use std::io;
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject, FillRect,
    GetDC, GetPixel, ReleaseDC, SelectObject, HGDIOBJ,
};
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCursor, DestroyCursor, DrawIconEx, GetSystemMetrics, LoadCursorW, SetSystemCursor,
    SystemParametersInfoW, DI_NORMAL, HICON, OCR_APPSTARTING, OCR_CROSS, OCR_HAND, OCR_HELP,
    OCR_IBEAM, OCR_NO, OCR_NORMAL, OCR_SIZEALL, OCR_SIZENESW, OCR_SIZENS, OCR_SIZENWSE, OCR_SIZEWE,
    OCR_UP, OCR_WAIT, SM_CXCURSOR, SM_CYCURSOR, SPI_SETCURSORS, SYSTEM_CURSOR_ID,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::{log, paths};
use windows::core::PCWSTR;

const SYSTEM_CURSORS: [SYSTEM_CURSOR_ID; 14] = [
    OCR_NORMAL,
    OCR_IBEAM,
    OCR_WAIT,
    OCR_CROSS,
    OCR_UP,
    OCR_SIZENWSE,
    OCR_SIZENESW,
    OCR_SIZEWE,
    OCR_SIZENS,
    OCR_SIZEALL,
    OCR_NO,
    OCR_HAND,
    OCR_APPSTARTING,
    OCR_HELP,
];

fn io_error(action: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::Other, format!("{action}: {error}"))
}

/// Reload the user's configured cursor scheme, including custom cursors.
fn reload() -> io::Result<()> {
    unsafe {
        SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .map_err(|e| io_error("reload system cursors", e))
}

/// Install an all-transparent cursor for each standard Windows shape.
/// `SetSystemCursor` takes ownership of each freshly created handle.
fn install_transparent() -> io::Result<()> {
    let width = unsafe { GetSystemMetrics(SM_CXCURSOR) }.max(1);
    let height = unsafe { GetSystemMetrics(SM_CYCURSOR) }.max(1);
    let stride = ((width as usize + 15) / 16) * 2;
    let and_mask = vec![0xff_u8; stride * height as usize];
    let xor_mask = vec![0_u8; stride * height as usize];
    for id in SYSTEM_CURSORS {
        let cursor = unsafe {
            CreateCursor(
                None,
                0,
                0,
                width,
                height,
                and_mask.as_ptr().cast(),
                xor_mask.as_ptr().cast(),
            )
        }
        .map_err(|e| io_error("create transparent cursor", e))?;
        if let Err(e) = unsafe { SetSystemCursor(cursor, id) } {
            let _ = unsafe { DestroyCursor(cursor) };
            let _ = reload();
            return Err(io_error("install transparent system cursor", e));
        }
    }
    Ok(())
}

/// Render the current standard arrow into a magenta bitmap. This is
/// used by the end-to-end harness to verify the actual cursor image,
/// rather than only checking TinyHands' own `hidden` flag.
pub fn normal_cursor_draws_pixels() -> io::Result<bool> {
    let width = unsafe { GetSystemMetrics(SM_CXCURSOR) }.max(1);
    let height = unsafe { GetSystemMetrics(SM_CYCURSOR) }.max(1);
    let arrow = unsafe { LoadCursorW(None, PCWSTR(OCR_NORMAL.0 as usize as *const u16)) }
        .map_err(|e| io_error("load standard cursor", e))?;
    let screen = unsafe { GetDC(None) };
    if screen.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    let mem = unsafe { CreateCompatibleDC(Some(screen)) };
    let bitmap = unsafe { CreateCompatibleBitmap(screen, width, height) };
    let brush = unsafe { CreateSolidBrush(COLORREF(0x00ff00ff)) };
    if mem.is_invalid() || bitmap.is_invalid() || brush.is_invalid() {
        if !bitmap.is_invalid() {
            let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        }
        if !brush.is_invalid() {
            let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };
        }
        if !mem.is_invalid() {
            let _ = unsafe { DeleteDC(mem) };
        }
        let _ = unsafe { ReleaseDC(None, screen) };
        return Err(io::Error::last_os_error());
    }
    let old = unsafe { SelectObject(mem, HGDIOBJ(bitmap.0)) };
    let rect = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let filled = unsafe { FillRect(mem, &rect, brush) } != 0;
    let drawn = if filled {
        unsafe { DrawIconEx(mem, 0, 0, HICON(arrow.0), width, height, 0, None, DI_NORMAL) }
            .map_err(|e| io_error("draw standard cursor", e))
    } else {
        Err(io::Error::last_os_error())
    };
    let changed = drawn.map(|_| {
        (0..height)
            .any(|y| (0..width).any(|x| unsafe { GetPixel(mem, x, y) } != COLORREF(0x00ff00ff)))
    });
    let _ = unsafe { SelectObject(mem, old) };
    let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
    let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };
    let _ = unsafe { DeleteDC(mem) };
    let _ = unsafe { ReleaseDC(None, screen) };
    changed
}

fn marker_pid() -> Option<u32> {
    std::fs::read_to_string(paths::cursor_hidden_marker())
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn process_running(pid: u32) -> bool {
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
        return false;
    };
    let running = unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
    let _ = unsafe { CloseHandle(handle) };
    running
}

/// Restore a cursor scheme left transparent by a previous process.
pub fn recover_stale() {
    let marker = paths::cursor_hidden_marker();
    if !marker.exists() || marker_pid().is_some_and(process_running) {
        return;
    }
    match reload() {
        Ok(()) => {
            let _ = std::fs::remove_file(marker);
            log::log("cursor recovery: restored the Windows cursor scheme");
        }
        Err(e) => log::log(&format!("cursor recovery failed: {e}")),
    }
}

/// Run in a second, windowless instance of this EXE. The watchdog can
/// reload the cursor scheme even if the main app crashes or is killed.
pub fn run_watchdog(pid: u32) {
    if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        let _ = unsafe { WaitForSingleObject(handle, INFINITE) };
        let _ = unsafe { CloseHandle(handle) };
    }
    if marker_pid() == Some(pid) {
        match reload() {
            Ok(()) => {
                let _ = std::fs::remove_file(paths::cursor_hidden_marker());
                log::log("cursor watchdog: restored the Windows cursor scheme");
            }
            Err(e) => log::log(&format!("cursor watchdog recovery failed: {e}")),
        }
    }
}

pub struct SystemCursor {
    hidden: bool,
    watchdog_started: bool,
}

impl SystemCursor {
    pub fn new() -> Self {
        Self {
            hidden: false,
            watchdog_started: false,
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn hide(&mut self) -> io::Result<()> {
        if self.hidden {
            return Ok(());
        }
        if !self.watchdog_started {
            Command::new(std::env::current_exe()?)
                .arg("--cursor-watchdog")
                .arg(std::process::id().to_string())
                .spawn()?;
            self.watchdog_started = true;
        }
        let marker = paths::cursor_hidden_marker();
        if let Some(dir) = marker.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&marker, std::process::id().to_string())?;
        if let Err(e) = install_transparent() {
            let _ = reload();
            let _ = std::fs::remove_file(marker);
            return Err(e);
        }
        self.hidden = true;
        log::log("cursor hidden across Windows applications");
        Ok(())
    }

    pub fn show(&mut self) -> io::Result<()> {
        if !self.hidden {
            return Ok(());
        }
        reload()?;
        self.hidden = false;
        let _ = std::fs::remove_file(paths::cursor_hidden_marker());
        log::log("Windows cursor scheme restored");
        Ok(())
    }
}

impl Drop for SystemCursor {
    fn drop(&mut self) {
        let _ = self.show();
    }
}
