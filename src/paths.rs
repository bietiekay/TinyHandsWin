//! Path helpers (a Windows counterpart of the reference's
//! `exeDir`-relative asset lookup and `UserDefaults`/`Logs` locations).

use std::path::{Path, PathBuf};

/// The directory that holds `assets/` (hand PNGs, sounds, icons).
///
/// Lookup order (first existing wins), mirroring the reference
/// `HandAsset.loadImage` search: `<exe dir>/assets`, then up the exe
/// dir tree (dev build: `<repo>/target/release/exe` → the repo's
/// `assets/`, capped to a few levels), then `<cwd>/assets`. This keeps
/// the built exe runnable from any working directory (the CWD is
/// whatever the user happens to be in when they double-click or
/// double-run the binary).
pub fn assets_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let cwd = std::env::current_dir().unwrap_or_default();
    if let Some(exe) = &exe_dir {
        let cand = exe.join("assets");
        if cand.is_dir() {
            return cand;
        }
        // Dev tree: walk up from the exe dir (capped) — a release build
        // lives in `<repo>/target/release`, so the repo-level `assets/`
        // is a couple of parents up.
        let mut cur = exe.clone();
        for _ in 0..8 {
            match cur.parent() {
                Some(parent) => {
                    let cand = parent.join("assets");
                    if cand.is_dir() {
                        return cand;
                    }
                    cur = parent.to_path_buf();
                }
                None => break,
            }
        }
    }
    let cand = cwd.join("assets");
    if cand.is_dir() {
        return cand;
    }
    // Fallback: the exe dir itself (assets copied next to the binary).
    exe_dir.unwrap_or(cwd)
}

/// The application data dir: `%APPDATA%\TinyHandsWin` (settings live here).
pub fn app_data_dir() -> PathBuf {
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs_fallback());
    base.join("TinyHandsWin")
}

fn dirs_fallback() -> PathBuf {
    std::env::temp_dir().join("TinyHandsWin")
}

/// `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log` (reference
/// `Log.swift` writes `~/Library/Logs/TinyHand.log`; same format,
/// Windows-standard location — see docs/PORTING.md).
pub fn log_path() -> PathBuf {
    let local = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs_fallback());
    local.join("TinyHandsWin").join("logs").join("TinyHand.log")
}

/// The settings JSON: `%APPDATA%\TinyHandsWin\settings.json`.
pub fn prefs_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

/// The file for one tap sound (`tap_<choice>.wav`).
pub fn sound_file(choice: &str) -> PathBuf {
    assets_dir().join("sounds").join(format!("tap_{}.wav", choice))
}

pub fn asset_path(name: &str) -> PathBuf {
    assets_dir().join(name)
}

/// Cursor-hidden marker
/// (`%LOCALAPPDATA%\TinyHandsWin\state\cursor-hidden.flag`): written
/// while this run holds the system cursor hidden, removed on the
/// balanced re-show. A leftover marker tells the next Normal start to
/// run the `ShowCursor` self-heal (see `app::run_normal`) — a
/// force-killed run never runs its balanced `ShowCursor(true)`, and
/// the global hide counter would otherwise keep the cursor hidden
/// system-wide.
pub fn cursor_hidden_marker() -> PathBuf {
    let local = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs_fallback());
    local.join("TinyHandsWin").join("state").join("cursor-hidden.flag")
}

pub fn exists(p: &Path) -> bool {
    p.exists()
}
