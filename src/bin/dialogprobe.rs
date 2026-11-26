//! Isolated GetOpenFileNameW probe using the windows crate's typed
//! OPENFILENAMEW (NOT part of the shipped app). Verifies that the
//! typed-struct call opens the dialog on a fresh console thread
//! (no message queue, no owner window) — the same conditions the
//! cross-thread addhandprobe WM_COMMAND delivery creates when the
//! settings WndProc runs on the probe's thread.

use windows::core::PWSTR;
use windows::core::PCWSTR;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OPENFILENAMEW, OPEN_FILENAME_FLAGS, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_PATHMUSTEXIST,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    // Optional owner HWND: `dialogprobe.exe --owner 0x000203c6`
    let owner: Option<isize> = std::env::args()
        .skip(1)
        .zip(std::env::args().skip(2))
        .find(|(k, _)| k == "--owner")
        .map(|(_, v)| isize::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0));
    if owner.is_some() {
        println!("using cross-thread owner HWND");
    }
    let with_queue = std::env::args().nth(1).as_deref() == Some("--queue");
    if with_queue {
        // Bootstrap a message queue on this thread (message-only window +
        // one pump pass) before calling the modal dialog.
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, HWND_MESSAGE, PEEK_MESSAGE_REMOVE_TYPE, PeekMessageW, MSG,
        };
        unsafe {
            let _ = CreateWindowExW(
                windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0),
                windows::core::PCWSTR(wide("MessageOnly").as_ptr()),
                PCWSTR::null(),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0),
                0, 0, 0, 0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            );
            let mut m = MSG::default();
            while PeekMessageW(
                &mut m,
                None,
                0,
                0,
                PEEK_MESSAGE_REMOVE_TYPE(1 /* PM_REMOVE */),
            )
                .as_bool()
            {
                // drain
            }
        }
        println!("message queue bootstrapped on this thread");
    }

    let mut file = vec![0u16; 260];
    let filter = wide("PNG images\0*.png\0All files\0*.*\0");
    let title = wide("Choose a hand image (PNG with a transparent background)");
    let mut ofn = OPENFILENAMEW::default();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    if let Some(o) = owner {
        ofn.hwndOwner = windows::Win32::Foundation::HWND(o as *mut core::ffi::c_void);
    }
    ofn.lpstrFilter = PCWSTR(filter.as_ptr());
    ofn.lpstrFile = PWSTR(file.as_mut_ptr());
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrTitle = PCWSTR(title.as_ptr());
    ofn.Flags = OPEN_FILENAME_FLAGS(
        OFN_FILEMUSTEXIST.0 | OFN_PATHMUSTEXIST.0 | OFN_HIDEREADONLY.0,
    );

    println!("calling GetOpenFileNameW (dialog should appear; press Cancel)");
    let ok = unsafe { GetOpenFileNameW(std::ptr::addr_of_mut!(ofn)) };
    println!("GetOpenFileNameW -> {}", ok.as_bool());
    if ok.as_bool() {
        let end = file.iter().position(|&c| c == 0).unwrap();
        println!("selected: {}", String::from_utf16_lossy(&file[..end]));
    }
}
