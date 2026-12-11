//! TinyHands for Windows — a native port of the macOS reference app
//! "TinyHand" (Kamran Ahmed, MIT licensed; see `LICENSE` and
//! `README.md`).
//!
//! A small hand on a stick that points at your cursor, turns clicks
//! into "tiny taps", hold-drags to draw ink, and passes Alt-clicks
//! through as real clicks.
//!
//! Module map (Windows counterpart in parentheses for the macOS
//! reference):
//!
//! - [`types`] — geometry + input polling primitives
//! - [`styles`] (`PointerStyle.swift`) — 36 hand styles + laser dot
//! - [`prefs`] (`Preferences.swift`) — JSON settings persistence
//! - [`measure`] (`HandAsset.measure`) — asset alpha-profile geometry
//! - [`ink`] (`Ink.swift`) — strokes, smoothing, fade
//! - [`armview`] (`ArmView.swift`) — grip/rod/press pose math
//! - [`gdiplus`] (`NSImage` pipeline) — GDI+ init, image loading
//! - [`armcomp`] — the CPU arm/shadow compositor shared by both
//!   render modes (replaces the slow per-frame GDI+ strip resamples)
//! - [`overlay`] (`OverlayWindow`) — layered transparent topmost window
//! - [`render`] (`ArmView` layer tree) — per-frame drawing
//! - [`toolbar`] (`Toolbar.swift`) — auto-hiding bottom toolbar
//! - [`tray`] (`NSStatusItem`) — system tray icon + menu
//! - [`settings`] (`SettingsWindow`) — settings window
//! - [`wizard`] — first-start "Getting started" wizard (tray-reopenable)
//! - [`hook`] (`InputTap.swift`) — low-level mouse/keyboard hooks
//! - [`hotkeys`] (`HotKeyCenter.swift`) — Ctrl+Alt+H / Ctrl+Alt+X
//! - [`login`] (`Preferences.launchAtLogin`) — HKCU Run-key launch at login
//! - [`sound`] (`TapSound.swift`) — tap sounds
//! - [`log`] (`Log.swift`) — file logging
//! - [`paths`] — Windows-standard data directories
//! - [`app`] (`OverlayController` + `AppDelegate`) — orchestration
//! - [`e2e`] (`E2ETest.swift`) — `--e2e-test` harness
//! - [`render_test`] (`RenderTest.swift`) — `--render-test` harness
//! - [`zorder`] — reactive topmost re-assert (`WM_WINDOWPOSCHANGED`, v0.9.3)

pub mod app;
pub mod armcomp;
pub mod armview;
pub mod capture;
pub mod capture_test;
pub mod discovery;
pub mod e2e;
pub mod gdiplus;
pub mod hook;
pub mod hotkeys;
pub mod custom_hands;
pub mod ink;
pub mod log;
pub mod login;
pub mod measure;
pub mod overlay;
pub mod paths;
pub mod prefs;
pub mod rcache;
pub mod render;
pub mod render_test;
pub mod settings;
pub mod wizard;
pub mod sound;
pub mod styles;
pub mod system_cursor;
pub mod toolbar;
pub mod tray;
pub mod types;
pub mod ui_font;
pub mod zorder;
