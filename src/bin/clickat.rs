//! Sends one mouse click at env-given screen coordinates (NOT part of
//! the shipped app). Env: `X`, `Y` (default 0,0), `B` = 1 for a right
//! click (default left).
//!
//! Coordinate note (empirical, this host): button events that carry
//! `MOUSEEVENTF_ABSOLUTE` coordinates do NOT move the cursor — only a
//! pure `MOUSEEVENTF_MOVE` event does (see `movetest.rs`). So this
//! probe moves first, verifies with `GetCursorPos`, then clicks in
//! place (no coordinates on the button events).

use std::env;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

fn main() {
    let x: i32 = env::var("X").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let y: i32 = env::var("Y").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let right = env::var("B").ok().as_deref() == Some("1");

    // 1. Pure move event (the only event type that moves the cursor
    //    on this host).
    let nx = x * 65535 / 1919;
    let ny = y * 65535 / 1079;
    let mv = INPUT {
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
    let n = unsafe { SendInput(&[mv], std::mem::size_of::<INPUT>() as i32) };
    if n != 1 {
        println!("FATAL: SendInput move returned {n}");
        std::process::exit(1);
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    println!("cursor at ({},{}), target was ({x},{y})", p.x, p.y);
    if p.x != x || p.y != y {
        println!("WARNING: cursor did not reach the target");
    }

    // 2. Button down/up at the current position (no coordinates).
    let (down_flag, up_flag) = if right {
        (MOUSEEVENTF_RIGHTDOWN.0, MOUSEEVENTF_RIGHTUP.0)
    } else {
        (MOUSEEVENTF_LEFTDOWN.0, MOUSEEVENTF_LEFTUP.0)
    };
    let mk = |flag: u32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwExtraInfo: 0,
                time: 0,
                dwFlags: MOUSE_EVENT_FLAGS(flag),
            },
        },
    };
    unsafe {
        let d = SendInput(&[mk(down_flag)], std::mem::size_of::<INPUT>() as i32);
        let u = SendInput(&[mk(up_flag)], std::mem::size_of::<INPUT>() as i32);
        if d != 1 || u != 1 {
            println!("FATAL: SendInput click returned down={d} up={u}");
            std::process::exit(1);
        }
    }
    println!(
        "{}-clicked ({x},{y})",
        if right { "right" } else { "left" }
    );
}
