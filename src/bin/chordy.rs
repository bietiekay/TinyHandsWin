//! Sends the re-registered toggle chord (Ctrl+Shift+Y) to prove the new
//! hotkey works end to end (NOT part of the shipped app). If the app's
//! `reassign_shortcut` registered it, the log shows "pointer activated".

use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};

fn key(vk: u16, up: bool) -> u32 {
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
    let n = unsafe { SendInput(&[inp], std::mem::size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(40));
    n as u32
}

fn main() {
    println!("sending Ctrl+Shift+Y");
    let n1 = key(0x11, false); // Ctrl
    let n2 = key(0x1A, false); // Shift
    let n3 = key(0x59, false); // Y
    let n4 = key(0x59, true);
    let n5 = key(0x1A, true);
    let n6 = key(0x11, true);
    println!(
        "done (SendInput counts: {n1} {n2} {n3} {n4} {n5} {n6})"
    );
}
