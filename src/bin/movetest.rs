//! Mouse coordinate probe (NOT part of the shipped app): queries the
//! virtual desktop, moves the cursor via SendInput (no button), and
//! reads back the actual cursor position. Env: `X`, `Y`.

use std::env;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
};

fn main() {
    let x: i32 = env::var("X").ok().and_then(|s| s.parse().ok()).unwrap_or(1754);
    let y: i32 = env::var("Y").ok().and_then(|s| s.parse().ok()).unwrap_or(24);
    unsafe {
        println!(
            "primary: w={} h={}",
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN)
        );
        let xv = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let yv = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        println!("virtual desktop: x={xv} y={yv} w={vw} h={vh}");
    }
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    println!("cursor before: ({},{})", p.x, p.y);

    // Map against the virtual desktop (what VIRTUALDESK expects).
    let nx = (x * 65535).div_euclid(1919);
    let ny = (y * 65535).div_euclid(1079);
    println!("normalized (1919/1079 mapping): ({nx},{ny})");
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwExtraInfo: 0,
                time: 0,
                dwFlags: MOUSE_EVENT_FLAGS(
                    MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0 | MOUSEEVENTF_MOVE.0,
                ),
            },
        },
    };
    let n = unsafe { SendInput(&[inp], std::mem::size_of::<INPUT>() as i32) };
    println!("SendInput returned {n}");
    let _ = unsafe { GetCursorPos(&mut p) };
    println!("cursor after: ({},{})", p.x, p.y);
}
