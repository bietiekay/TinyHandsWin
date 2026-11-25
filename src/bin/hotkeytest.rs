//! Sends the app's default toggle chord (Ctrl+Alt+h) via SendInput to
//! verify the live app's pump loop is alive (NOT part of the shipped
//! app). If the pump is healthy, the main window's WndProc dispatches
//! WM_HOTKEY and the log shows "pointer activated".

use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};

fn key(vk: u16, up: bool) {
    let flags = if up { KEYEVENTF_KEYUP.0 } else { 0 };
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(flags),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
    }
    std::thread::sleep(Duration::from_millis(20));
}

fn main() {
    println!("sending Ctrl+Alt+h");
    key(0x11, false); // Ctrl
    key(0x12, false); // Alt
    key(0x48, false); // H
    key(0x48, true);
    key(0x12, true);
    key(0x11, true);
    println!("done");
}
