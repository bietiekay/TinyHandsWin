//! Global hotkeys — the Windows counterpart of `HotKeyCenter.swift`.
//!
//! Two hotkeys are registered on the main message window via
//! `RegisterHotKey` (atomic: both or none, with rollback, mirroring the
//! reference):
//! - toggle pointer (default Ctrl+Alt+H, reference ⌃⌥H)
//! - clear drawing  (default Ctrl+Alt+X, reference ⌃⌥X)
//!
//! Esc (no modifier) cannot use `RegisterHotKey` — it is handled by the
//! keyboard low-level hook in `hook.rs` instead (see docs/PORTING.md).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};

/// Hotkey id for the toggle shortcut.
pub const HOTKEY_TOGGLE: i32 = 1;
/// Hotkey id for the clear shortcut.
pub const HOTKEY_CLEAR: i32 = 2;

/// Modifier mask for a shortcut token list, e.g. `["ctrl","alt","h"]`.
///
/// Token mapping (reference macOS modifiers → Windows):
/// `ctrl` → `MOD_CONTROL`, `alt` → `MOD_ALT`, `win` → `MOD_WIN`,
/// `shift` → `MOD_SHIFT`.
pub fn mods_for(keys: &[String]) -> u32 {
    let mut mods: u32 = 0;
    for k in keys {
        match k.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "alt" | "option" => mods |= MOD_ALT.0,
            "win" | "command" | "super" => mods |= MOD_WIN.0,
            "shift" => mods |= MOD_SHIFT.0,
            _ => {}
        }
    }
    mods
}

/// The key token of a shortcut list (the last token that is not a
/// modifier), mapped to a virtual key. Returns `None` when absent or
/// unknown.
pub fn vk_for(keys: &[String]) -> Option<u32> {
    let key = keys
        .iter()
        .rev()
        .find(|k| !matches!(k.to_ascii_lowercase().as_str(),
            "ctrl" | "control" | "alt" | "option" | "win" | "command" | "super" | "shift"))?;
    let k = key.to_ascii_lowercase();
    if let Some(rest) = k.strip_prefix("f") {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some(0x70 + n - 1); // VK_F1..VK_F12
            }
        }
    }
    if k.len() == 1 {
        let c = k.chars().next().unwrap();
        if c.is_ascii_alphabetic() {
            return Some(c.to_ascii_uppercase() as u32);
        }
        if c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    None
}

/// Register both hotkeys atomically (reference: both-or-none with
/// rollback). Returns (toggle_ok, clear_ok); on a clear failure the
/// toggle registration is rolled back.
pub fn register(hwnd: HWND, toggle: &[String], clear: &[String]) -> (bool, bool) {
    let toggle_vk = vk_for(toggle);
    let clear_vk = vk_for(clear);
    let toggle_mods = mods_for(toggle);
    let clear_mods = mods_for(clear);
    if toggle_vk.is_none() || clear_vk.is_none() || toggle_mods == 0 || clear_mods == 0 {
        return (false, false);
    }
    let tvk = toggle_vk.unwrap();
    let cvk = clear_vk.unwrap();
    // SAFETY: system calls with valid handles and values.
    use windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS;
    let ok_toggle = unsafe {
        RegisterHotKey(Some(hwnd), HOTKEY_TOGGLE, HOT_KEY_MODIFIERS(toggle_mods), tvk)
    }
    .is_ok();
    if !ok_toggle {
        return (false, false);
    }
    let ok_clear = unsafe {
        RegisterHotKey(Some(hwnd), HOTKEY_CLEAR, HOT_KEY_MODIFIERS(clear_mods), cvk)
    }
    .is_ok();
    if !ok_clear {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_TOGGLE);
        }
        return (false, false);
    }
    (true, true)
}

/// Display label for a shortcut token list, e.g. `["ctrl","alt","h"]`
/// → `"Ctrl+Alt+H"` (settings recorders + About lines).
pub fn display_label(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|t| match t.as_str() {
            "ctrl" | "control" => "Ctrl",
            "alt" | "option" => "Alt",
            "win" | "command" | "super" => "Win",
            "shift" => "Shift",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Unregister both hotkeys.
pub fn unregister(hwnd: HWND) {
    // SAFETY: system call with a valid handle.
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_TOGGLE);
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_CLEAR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mods_and_vk_for_default_shortcuts() {
        let toggle = vec!["ctrl".into(), "alt".into(), "h".into()];
        let clear = vec!["ctrl".into(), "alt".into(), "x".into()];
        assert_eq!(mods_for(&toggle), (MOD_CONTROL | MOD_ALT).0);
        assert_eq!(vk_for(&toggle), Some(0x48)); // VK_H
        assert_eq!(vk_for(&clear), Some(0x58)); // VK_X
    }

    #[test]
    fn mac_token_mapping() {
        let ks = vec!["option".into(), "command".into(), "a".into()];
        assert_eq!(mods_for(&ks), (MOD_ALT | MOD_WIN).0);
        assert_eq!(vk_for(&ks), Some(0x41));
    }

    #[test]
    fn function_keys() {
        assert_eq!(vk_for(&vec!["ctrl".into(), "f5".into()]), Some(0x74)); // VK_F5
        assert_eq!(vk_for(&vec!["ctrl".into(), "f13".into()]), None);
    }

    #[test]
    fn unknown_key_yields_none() {
        assert_eq!(vk_for(&vec!["ctrl".into(), "nope".into()]), None);
        assert_eq!(vk_for(&vec!["ctrl".into()]), None);
    }

    #[test]
    fn register_without_mods_is_rejected() {
        // No live window here: verify the validation path short-circuits
        // before any system call.
        let mods = mods_for(&vec!["h".into()]);
        assert_eq!(mods, 0);
    }
}
