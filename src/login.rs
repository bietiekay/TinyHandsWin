//! Launch at login — the Windows counterpart of the reference
//! `launchAtLogin` (SMAppService login item, `Preferences.swift`).
//!
//! Mechanism: an `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! REG_SZ value named `TinyHandsWin` pointing at the running exe
//! (quoted path — the path may contain spaces). The settings toggle
//! writes/removes the value live; the app re-applies the stored
//! preference at startup so a moved exe is repaired on the next
//! launch (the app owns this Run value: stored OFF removes a stale
//! entry, stored ON rewrites a missing one).
//!
//! NOTE (windows-rs 0.61.3): the `Win32_System_Registry` feature is
//! not enabled in Cargo.toml (untouchable), so the advapi32 entry
//! points are declared here with the same `raw-dylib` link attribute
//! the crate's `link!` macro uses — the documented winreg.h
//! signatures (C calling convention on this host).

use std::io;

/// `HKEY_CURRENT_USER` (winreg.h: `0x80000001`).
const HKEY_CURRENT_USER: i32 = -2147483647;
/// `REG_SZ` (winreg.h: 1).
const REG_SZ: u32 = 1;
/// `KEY_READ` (winreg.h: `0x20019`).
const KEY_READ: u32 = 0x20019;
/// `KEY_SET_VALUE` (winreg.h: `0x2`).
const KEY_SET_VALUE: u32 = 0x2;
/// `ERROR_FILE_NOT_FOUND` (winerror.h: 2) — the queried value is absent.
const ERROR_FILE_NOT_FOUND: u32 = 2;

/// The Run-key subkey + value name.
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "TinyHandsWin";

// The advapi32 registry entry points (documented winreg.h signatures;
// advapi32.dll is already loaded by every Windows process, so the
// raw-dylib imports resolve at start-up).
#[link(name = "advapi32.dll", kind = "raw-dylib", modifiers = "+verbatim")]
extern "system" {
    fn RegOpenKeyExW(
        key: i32,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut i32,
    ) -> i32;
    fn RegSetValueExW(
        key: i32,
        name: *const u16,
        reserved: u32,
        value_type: u32,
        data: *const u8,
        size: u32,
    ) -> i32;
    fn RegDeleteValueW(key: i32, name: *const u16) -> i32;
    fn RegQueryValueExW(
        key: i32,
        name: *const u16,
        reserved: *mut u32,
        value_type: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: i32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn registry_error(code: u32, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("{what} failed (win32 error {code})"),
    )
}

/// Open the Run key with the given access rights (`None` = key missing).
fn open_run_key(sam: u32) -> Option<i32> {
    let subkey = wide(RUN_SUBKEY);
    let mut handle: i32 = 0;
    // SAFETY: the wide string is NUL-terminated and lives until the
    // call returns; the out-handle is written by the API.
    let r = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            sam,
            std::ptr::addr_of_mut!(handle),
        )
    };
    if r != 0 {
        return None;
    }
    Some(handle)
}

/// The REG_SZ payload: the running exe path, double-quoted (Run values
/// are parsed with quote awareness; the path may contain spaces).
fn quoted_exe() -> std::io::Result<String> {
    let exe = std::env::current_exe()
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("current_exe failed: {e}")))?;
    Ok(format!("\"{}\"", exe.to_string_lossy()))
}

/// True while the Run-key value exists (unreadable key → false).
pub fn is_enabled() -> bool {
    let Some(handle) = open_run_key(KEY_READ) else {
        return false;
    };
    let value = wide(RUN_VALUE);
    let mut size: u32 = 0;
    // SAFETY: NUL-terminated name; the size out-param is written, the
    // data buffer is intentionally NULL (existence check only).
    let r = unsafe {
        RegQueryValueExW(
            handle,
            value.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::addr_of_mut!(size),
        )
    };
    let _ = unsafe { RegCloseKey(handle) };
    r == 0
}

/// Write (`true`) or remove (`false`) the Run-key value; idempotent.
pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    if enabled {
        let data = quoted_exe()?;
        let utf16: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
        let Some(handle) = open_run_key(KEY_SET_VALUE) else {
            return Err(registry_error(2, "RegOpenKeyExW (Run)"));
        };
        let value = wide(RUN_VALUE);
        // SAFETY: NUL-terminated name; the payload is a valid UTF-16
        // byte slice with its exact byte size.
        let r = unsafe {
            RegSetValueExW(
                handle,
                value.as_ptr(),
                0,
                REG_SZ,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        let _ = unsafe { RegCloseKey(handle) };
        if r != 0 {
            return Err(registry_error(r as u32, "RegSetValueExW (Run)"));
        }
        return Ok(());
    }
    let Some(handle) = open_run_key(KEY_SET_VALUE) else {
        return Ok(()); // no Run key at all → nothing to remove
    };
    let value = wide(RUN_VALUE);
    // SAFETY: NUL-terminated name.
    let r = unsafe { RegDeleteValueW(handle, value.as_ptr()) };
    let _ = unsafe { RegCloseKey(handle) };
    if r == 0 || r as u32 == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(registry_error(r as u32, "RegDeleteValueW (Run)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_quotes_the_exe_path() {
        let data = quoted_exe().expect("current_exe on this host");
        assert!(data.starts_with('"') && data.ends_with('"'));
        // Exactly two quote bytes: the outer pair, no interior quotes
        // that would break the Run-value parsing.
        assert_eq!(data.bytes().filter(|b| *b == 0x22).count(), 2);
    }

    /// Full roundtrip on the real HKCU Run key (the mechanism under
    /// test); the machine's previous state is restored at the end.
    #[test]
    fn run_key_roundtrip_and_state_restore() {
        let initial = is_enabled();
        set_enabled(false).expect("remove (idempotent)");
        assert!(!is_enabled());
        set_enabled(true).expect("write");
        assert!(is_enabled());
        set_enabled(false).expect("remove");
        assert!(!is_enabled());
        set_enabled(initial).expect("restore previous state");
    }
}
