//! Shared typography for the native settings and welcome windows.

use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_QUALITY, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, SendMessageW};

const WM_SETFONT: u32 = 0x0030;
static BODY_FONT: OnceLock<isize> = OnceLock::new();
static TITLE_FONT: OnceLock<isize> = OnceLock::new();

fn font(title: bool) -> HFONT {
    let slot = if title { &TITLE_FONT } else { &BODY_FONT };
    let raw = *slot.get_or_init(|| {
        let face: Vec<u16> = "Segoe UI".encode_utf16().chain(Some(0)).collect();
        let handle = unsafe {
            CreateFontW(
                if title { -23 } else { -16 },
                0,
                0,
                0,
                if title { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                DEFAULT_QUALITY,
                0,
                PCWSTR(face.as_ptr()),
            )
        };
        handle.0 as isize
    });
    HFONT(raw as *mut _)
}

pub fn apply(control: HWND, title: bool) {
    let handle = font(title);
    if !handle.is_invalid() {
        unsafe {
            let _ = SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(handle.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

unsafe extern "system" fn apply_to_child(hwnd: HWND, _: LPARAM) -> windows::core::BOOL {
    apply(hwnd, false);
    true.into()
}

pub fn apply_to_children(parent: HWND) {
    unsafe {
        let _ = EnumChildWindows(Some(parent), Some(apply_to_child), LPARAM(0));
    }
}
