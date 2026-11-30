//! Reactive topmost re-assert (v0.9.3) — companion to the periodic
//! re-assert in `App::tick` (`Z_ASSERT_SECS`, 0.25 s).
//!
//! The overlay, the capture window and the toolbar panels are all
//! topmost, but an aggressive app can raise itself above them; the
//! periodic re-assert only reacts within up to 250 ms. Each of those
//! windows handles `WM_WINDOWPOSCHANGED` in its wnd_proc: when another
//! *visible* `WS_EX_TOPMOST` window moves in front of it
//! (`WINDOWPOS.hwndInsertAfter` names that rival), the window
//! re-asserts `HWND_TOPMOST` immediately via
//! [`reassert_if_demoted`].
//!
//! A shared cooldown (one `AtomicU64` across all windows) keeps a
//! Z-order shuffling storm from turning into a `SetWindowPos` storm;
//! the periodic re-assert stays as the backstop.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GWL_EXSTYLE, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
    IsWindowVisible, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_TOPMOST,
    WINDOWPOS,
};

/// Millisecond timestamp (uptime clock) of the last reactive
/// re-assert, shared across all windows that call
/// [`reassert_if_demoted`].
static LAST_REASSERT_MS: AtomicU64 = AtomicU64::new(0);

/// Minimal spacing between reactive re-asserts (ms). Short enough to
/// close the demotion window quickly, long enough to break re-assert
/// loops (each `SetWindowPos` delivers `WM_WINDOWPOSCHANGED` again).
const COOLDOWN_MS: u64 = 100;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `WM_WINDOWPOSCHANGED` handler for a topmost window: re-assert
/// topmost when a visible topmost rival moved in front.
///
/// `windowpos` is the `WINDOWPOS` the message carries (its
/// `hwndInsertAfter` is the window now ahead of `hwnd`). The special
/// values `HWND_TOP` / `HWND_BOTTOM` / `HWND_TOPMOST` /
/// `HWND_NOTOPMOST` name no rival and are ignored; the no-op case
/// (`hwndInsertAfter == HWND`) is covered by the null check.
pub fn reassert_if_demoted(hwnd: HWND, windowpos: &WINDOWPOS) {
    let rival = windowpos.hwndInsertAfter;
    // Special "position" values are not windows: HWND_TOP is null, the
    // others are small fixed pointers (1, -1, -2).
    if rival == HWND_TOP
        || rival == HWND_BOTTOM
        || rival == HWND_TOPMOST
        || rival == HWND_NOTOPMOST
    {
        return;
    }
    // Only react to a *visible* rival that is itself topmost — a
    // plain (non-topmost) window in front is not a Z-order demotion
    // for us, and a hidden topmost window does not cover us.
    let exstyle = unsafe { GetWindowLongPtrW(rival, GWL_EXSTYLE) } as u32;
    if exstyle & (WS_EX_TOPMOST.0 as u32) == 0 {
        return;
    }
    if unsafe { IsWindowVisible(rival) }.0 == 0 {
        return;
    }
    // Shared cooldown: if any window re-asserted within the last
    // `COOLDOWN_MS`, skip (a single burst of demotions is one storm).
    let now = now_ms();
    let last = LAST_REASSERT_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) < COOLDOWN_MS {
        return;
    }
    if LAST_REASSERT_MS
        .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        // Another window re-asserted between the load and the CAS —
        // same storm, let it win.
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}
