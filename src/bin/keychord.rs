//! Synthesize the Ctrl+Alt+H (or Ctrl+Alt+X) key chord via `SendInput`
//! — live-verification helper for the Normal-mode global hotkeys
//! (the e2e harness registers hotkeys itself in Test mode; a live
//! Normal instance registers them in `App::new`).
//!
//! Usage: `keychord.exe [h|x]` (default h).

fn main() {
    let is_clear = std::env::args().nth(1).as_deref() == Some("x");
    let vk = if is_clear { 0x58u16 } else { 0x48 }; // VK_X / VK_H
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VIRTUAL_KEY, VK_CONTROL, VK_MENU,
    };
    let sleep = |ms: u64| std::thread::sleep(std::time::Duration::from_millis(ms));
    tinyhands_win::e2e::send_key(VK_CONTROL, true);
    sleep(50);
    tinyhands_win::e2e::send_key(VK_MENU, true);
    sleep(50);
    tinyhands_win::e2e::send_key(VIRTUAL_KEY(vk), true);
    sleep(150);
    tinyhands_win::e2e::send_key(VIRTUAL_KEY(vk), false);
    sleep(50);
    tinyhands_win::e2e::send_key(VK_MENU, false);
    sleep(50);
    tinyhands_win::e2e::send_key(VK_CONTROL, false);
    println!("chord sent: {}", if is_clear { "Ctrl+Alt+X" } else { "Ctrl+Alt+H" });
}
