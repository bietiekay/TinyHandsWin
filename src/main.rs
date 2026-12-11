// GUI process: no console window is allocated on launch (the app goes
// straight to the tray icon; the file logger in `src/log.rs` covers all
// diagnostics). When the test harnesses (`--render-test`, `--e2e-test`,
// `--capture-test`) are launched from a console with output redirected,
// the inherited stdout/stderr handles still work.
#![windows_subsystem = "windows"]

//! Entry point.
//!
//! - *(no args)* — the full app: tray icon, settings window, hotkeys.
//! - `--render-test <out.png>` — visual regression render (all styles
//!   in one PNG; exit 0 = ok).
//! - `--e2e-test` — end-to-end harness with synthesized input
//!   (exit 0 = all expectations held).
//! - `--capture-test` — harness for the D3D11/D2D capture-mode overlay
//!   (exit 0 = all expectations held).

fn main() {
    let code = match std::env::args().nth(1).as_deref() {
        Some("--render-test") => {
            let out = std::env::args()
                .nth(2)
                .unwrap_or_else(|| "render_test.png".to_string());
            tinyhands_win::render_test::run(&out)
        }
        Some("--e2e-test") => tinyhands_win::e2e::run(),
        Some("--capture-test") => tinyhands_win::capture_test::run(),
        Some("--cursor-watchdog") => {
            if let Some(pid) = std::env::args().nth(2).and_then(|v| v.parse().ok()) {
                tinyhands_win::system_cursor::run_watchdog(pid);
            }
            0
        }
        _ => match tinyhands_win::app::run_normal() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("tinyhands-win: {e}");
                1
            }
        },
    };
    std::process::exit(code);
}
