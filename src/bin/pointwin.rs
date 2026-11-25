//! `WindowFromPoint` probe: reports which window is on top at a screen
//! point (NOT part of the shipped app). Env: `X`, `Y`.

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetWindowThreadProcessId, GA_ROOT, WindowFromPoint,
};

fn main() {
    let x: i32 = std::env::var("X").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let y: i32 = std::env::var("Y").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let topmost = unsafe { WindowFromPoint(POINT { x, y }) };
    let root = unsafe { GetAncestor(topmost, GA_ROOT) };
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(root, &mut buf[..]) };
    let end = (n as usize).min(buf.len());
    let class = if n > 0 {
        String::from_utf16_lossy(&buf[..end])
    } else {
        String::new()
    };
    let mut pid: u32 = 0;
    let tid =
        unsafe { GetWindowThreadProcessId(root, Some(std::ptr::addr_of_mut!(pid))) };
    println!(
        "point ({x},{y}) -> topmost {:08x}, root {:08x} class={class:?} thread={tid} pid={pid}",
        topmost.0 as usize,
        root.0 as usize
    );
}
