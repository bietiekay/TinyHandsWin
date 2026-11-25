//! File logging — the Windows counterpart of `Log.swift`.
//!
//! Same line format as the reference (`yyyy-MM-dd HH:mm:ss.SSS [pid]
//! message`), appended, UTF-8, at the Windows-standard path
//! `%LOCALAPPDATA%\TinyHandsWin\logs\TinyHand.log` (see docs/PORTING.md).

use std::io::Write;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

fn file() -> &'static Mutex<std::fs::File> {
    FILE.get_or_init(|| {
        use crate::paths;
        let path = paths::log_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap_or_else(|_| {
                // Fallback: a temp log file (effectively unreachable).
                let tmp = std::env::temp_dir().join("tinyhands-win.log");
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&tmp)
                    .expect("could not open the fallback log file")
            });
        Mutex::new(f)
    })
}

fn local_timestamp() -> String {
    // GetLocalTime (kernel32) → local wall clock.
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    let ms = st.wMilliseconds;
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear,
        st.wMonth,
        st.wDay,
        st.wHour,
        st.wMinute,
        st.wSecond,
        ms
    )
}

/// Append one log line (the reference `Log` entry-point).
pub fn log(msg: &str) {
    let mut line = local_timestamp();
    line.push_str(&format!(" [{}] {}", std::process::id(), msg));
    let mut line = line;
    line.push('\n');
    if let Ok(mut guard) = file().lock() {
        let _ = guard.write_all(line.as_bytes());
        let _ = guard.flush();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn log_does_not_panic() {
        super::log("tinyhands-win test line");
    }
}
