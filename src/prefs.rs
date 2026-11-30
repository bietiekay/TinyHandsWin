//! Settings persistence — the Windows counterpart of `Preferences.swift`.
//!
//! The reference stores its settings in `UserDefaults`; the Windows port
//! uses a JSON file at `%APPDATA%\TinyHandsWin\settings.json` with the
//! same key set (see docs/PORTING.md for the key mapping). Saving is
//! atomic: write to a temp file in the same directory, then rename.

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::styles;

/// One-shot / first-run flags (reference UserDefaults keys
/// `welcomeShown`, `firstRunHintShown`, `loginItemSetUp`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Flags {
    pub welcome_shown: bool,
    pub first_run_hint_shown: bool,
    pub login_item_set_up: bool,
}

impl Default for Flags {
    fn default() -> Self {
        Flags {
            welcome_shown: false,
            first_run_hint_shown: false,
            login_item_set_up: false,
        }
    }
}

/// All user settings (reference `Preferences` + `PointerStyle.saved` +
/// `CustomHands`-adjacent pinning). Unknown JSON fields are ignored;
/// missing fields fall back to their defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub schema_version: u32,
    /// Pointer style id (reference `pointerStyle`; legacy `dot`/`sunny`
    /// migrated on load).
    pub pointer_style: String,
    /// Pointer size, fraction of screen height (0.08…0.20, default 0.13).
    pub pointer_size: f32,
    /// Arm shadow toggle (reference `showShadow`; v1 keeps the setting,
    /// rendering is a documented V2 item).
    pub show_shadow: bool,
    /// Ink fade seconds; 0 = keep permanently (reference `fadeSeconds`).
    pub fade_seconds: i32,
    /// Tap sound choice (reference `tapSound`).
    pub sound_choice: String,
    /// Tap sound for hand styles (reference `sound.hands`).
    pub sound_hands: bool,
    /// Tap sound for the laser style (reference `sound.laser`).
    pub sound_laser: bool,
    /// Interact key for real clicks (reference `interactKey`):
    /// "alt" | "win" | "ctrl" | "off".
    pub interact_key: String,
    /// Keep the hand visible while the interact key is held
    /// (reference `interactKeepsHand`).
    pub interact_keeps_hand: bool,
    /// Inverts the interact key's role (a Windows-port addition; the
    /// reference has only the default behaviour). When true, a bare
    /// click passes straight through to the window below (as if the
    /// interact key were held) and holding the interact key makes the
    /// hand tap instead. When false (default) the reference behaviour
    /// applies: a bare click taps the hand and holding the interact key
    /// makes the click pass through.
    pub interact_taps: bool,
    /// "Tap + passthrough" (v0.9.3, only meaningful with
    /// `interact_taps` on): an interact-key-held click also reaches the
    /// OS; the hand still taps (animation + sound).
    pub interact_taps_passthrough: bool,
    /// Draw-key modifier that must be held for drags to draw ink:
    /// "shift" | "ctrl" | "win" | "none" (none = drawing disabled;
    /// v0.3: plain clicks stay default behaviour).
    pub draw_key: String,
    /// Ink colour choice: "match" or a fixed colour id
    /// (reference `inkChoice`).
    pub ink_choice: String,
    /// Show the ink-colour button in the toolbar
    /// (reference `showInkButton`).
    pub show_ink_button: bool,
    /// Whether the bottom toolbar is shown at all (v0.9.3, default on;
    /// toggleable in Settings → Toolbar).
    pub toolbar_enabled: bool,
    /// Toolbar pinning (reference `pinnedStyles`, max 8).
    pub pinned_styles: Vec<String>,
    /// Toggle shortcut tokens, e.g. ["ctrl","alt","h"]
    /// (reference `shortcut.toggle`; v1 registers defaults and shows
    /// them in Settings).
    pub toggle_shortcut: Vec<String>,
    /// Clear-drawing shortcut tokens, e.g. ["ctrl","alt","x"].
    pub clear_shortcut: Vec<String>,
    /// Launch at login (reference SMAppService; stored in v1, the
    /// Run-key write is a V2 item — documented).
    pub launch_at_login: bool,
    /// Auto-update (reference Sparkle `automaticallyChecksForUpdates`;
    /// stored in v1 — the updater itself is a V2 item, documented).
    pub auto_update: bool,
    /// Overlay rendering mode: "overlay" (GDI+ layered window, default)
    /// or "capture" (D3D11 + Direct2D flip swap chain, DWM-composited
    /// live background). See `src/capture.rs`.
    pub render_mode: String,
    pub flags: Flags,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            schema_version: 1,
            pointer_style: styles::DEFAULT_STYLE.to_string(),
            pointer_size: styles::POINTER_SIZE_DEFAULT,
            show_shadow: true,
            fade_seconds: styles::DEFAULT_FADE,
            sound_choice: styles::DEFAULT_SOUND.to_string(),
            sound_hands: true,
            sound_laser: false,
            interact_key: styles::DEFAULT_INTERACT.to_string(),
            interact_keeps_hand: false,
            interact_taps: false,
            interact_taps_passthrough: false,
            draw_key: styles::DEFAULT_DRAW_KEY.to_string(),
            ink_choice: styles::INK_MATCH.to_string(),
            show_ink_button: true,
            toolbar_enabled: true,
            pinned_styles: styles::DEFAULT_PINNED.iter().map(|s| s.to_string()).collect(),
            toggle_shortcut: vec!["ctrl".into(), "alt".into(), "h".into()],
            clear_shortcut: vec!["ctrl".into(), "alt".into(), "x".into()],
            launch_at_login: false,
            auto_update: false,
            render_mode: "overlay".to_string(),
            flags: Flags::default(),
        }
    }
}

impl Prefs {
    /// Load settings from disk; missing/corrupt file → defaults
    /// (the reference falls back to its static defaults the same way).
    pub fn load() -> Self {
        let path = paths::prefs_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Prefs>(&text) {
                Ok(mut p) => {
                    p.pointer_style =
                        styles::migrate_style_id(&p.pointer_style).to_string();
                    p.validate();
                    p
                }
                Err(_) => Prefs::default(),
            },
            Err(_) => Prefs::default(),
        }
    }

    /// Atomically persist the settings (temp file + rename).
    pub fn save(&self) -> std::io::Result<()> {
        let dir = paths::app_data_dir();
        std::fs::create_dir_all(&dir)?;
        let path = paths::prefs_path();
        let tmp = dir.join("settings.json.tmp");
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// "Reset all settings" (reference About-section reset): everything
    /// back to defaults except the one-shot flags and the launch-at-login
    /// choice (kept by the reference).
    pub fn reset(&mut self) {
        let flags = self.flags.clone();
        let launch = self.launch_at_login;
        *self = Prefs::default();
        self.flags = flags;
        self.launch_at_login = launch;
    }

    /// Clamp / validate user-editable values into their allowed ranges
    /// (unknown style/sound/interact/ink ids fall back to defaults).
    pub fn validate(&mut self) {
        self.pointer_size = styles::clamp_pointer_size(self.pointer_size);
        // A custom hand id is valid while its file is registered, and a
        // discovered assets-folder hand (`hand_<id>.png`) is valid while
        // registered (see `discovery::register` in `App::new`, which
        // runs before this first validation); deleted/removed hands
        // fall back to the default.
        if !styles::known(&self.pointer_style)
            && !crate::custom_hands::exists(&self.pointer_style)
            && !crate::discovery::is_registered(&self.pointer_style)
        {
            self.pointer_style = styles::DEFAULT_STYLE.to_string();
        }
        if !styles::SOUND_CHOICES.contains(&self.sound_choice.as_str()) {
            self.sound_choice = styles::DEFAULT_SOUND.to_string();
        }
        if !styles::INTERACT_CHOICES.contains(&self.interact_key.as_str()) {
            self.interact_key = styles::DEFAULT_INTERACT.to_string();
        }
        if !styles::DRAW_CHOICES.contains(&self.draw_key.as_str()) {
            self.draw_key = styles::DEFAULT_DRAW_KEY.to_string();
        }
        if !styles::FADE_CHOICES.contains(&self.fade_seconds) {
            self.fade_seconds = styles::DEFAULT_FADE;
        }
        if self.ink_choice != styles::INK_MATCH
            && !styles::INK_FIXED.iter().any(|(id, _, _)| *id == self.ink_choice)
        {
            self.ink_choice = styles::INK_MATCH.to_string();
        }
        // Pinned rows survive while the style still exists: built-in,
        // a registered custom hand, or a registered discovered
        // assets-folder hand.
        self.pinned_styles.retain(
            |s| {
                styles::known(s)
                    || crate::custom_hands::exists(s)
                    || crate::discovery::is_registered(s)
            },
        );
        if self.pinned_styles.is_empty() {
            self.pinned_styles =
                styles::DEFAULT_PINNED.iter().map(|s| s.to_string()).collect();
        }
        if self.pinned_styles.len() > styles::MAX_PINNED {
            self.pinned_styles.truncate(styles::MAX_PINNED);
        }
        if self.render_mode != "overlay" && self.render_mode != "capture" {
            self.render_mode = "overlay".to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_reference() {
        let p = Prefs::default();
        assert_eq!(p.pointer_style, "lavender");
        assert!((p.pointer_size - 0.13).abs() < f32::EPSILON);
        assert!(p.show_shadow);
        assert_eq!(p.fade_seconds, 3);
        assert_eq!(p.sound_choice, "thock");
        assert!(p.sound_hands);
        assert!(!p.sound_laser);
        assert_eq!(p.interact_key, "alt");
        assert!(!p.interact_keeps_hand);
        assert!(!p.interact_taps);
        assert!(!p.interact_taps_passthrough);
        assert_eq!(p.draw_key, "shift");
        assert_eq!(p.ink_choice, "match");
        assert!(p.show_ink_button);
        assert!(p.toolbar_enabled);
        assert_eq!(p.render_mode, "overlay");
        assert_eq!(p.pinned_styles.len(), 6);
        assert!(p.pinned_styles.contains(&"laser".to_string()));
        assert_eq!(p.toggle_shortcut, vec!["ctrl", "alt", "h"]);
        assert_eq!(p.clear_shortcut, vec!["ctrl", "alt", "x"]);
        assert!(!p.flags.welcome_shown);
        assert!(!p.flags.first_run_hint_shown);
    }

    #[test]
    fn roundtrip_preserves_values() {
        let mut p = Prefs::default();
        p.pointer_style = "robot".into();
        p.pointer_size = 0.17;
        p.fade_seconds = 10;
        p.ink_choice = "blue".into();
        p.pinned_styles = vec!["robot".into(), "laser".into()];
        let text = serde_json::to_string(&p).unwrap();
        let q: Prefs = serde_json::from_str(&text).unwrap();
        assert_eq!(q.pointer_style, "robot");
        assert!((q.pointer_size - 0.17).abs() < f32::EPSILON);
        assert_eq!(q.fade_seconds, 10);
        assert_eq!(q.ink_choice, "blue");
        assert_eq!(q.pinned_styles, p.pinned_styles);
    }

    #[test]
    fn legacy_style_is_migrated() {
        let p: Prefs = serde_json::from_str(r#"{ "pointer_style": "dot" }"#).unwrap();
        assert_eq!(crate::styles::migrate_style_id(&p.pointer_style), "laser");
        let q: Prefs = serde_json::from_str(r#"{ "pointer_style": "sunny" }"#).unwrap();
        assert_eq!(
            crate::styles::migrate_style_id(&q.pointer_style),
            "coral"
        );
    }

    #[test]
    fn validate_falls_back_unknown_ids() {
        let mut p = Prefs::default();
        p.pointer_style = "nope".into();
        p.pointer_size = 9.0;
        p.sound_choice = "warp".into();
        p.interact_key = "hyper".into();
        p.draw_key = "meta".into();
        p.fade_seconds = 7;
        p.ink_choice = "magenta".into();
        p.pinned_styles = vec!["nope".into(), "laser".into(), "x".into()];
        p.validate();
        assert_eq!(p.pointer_style, "lavender");
        assert!((p.pointer_size - 0.20).abs() < f32::EPSILON);
        assert_eq!(p.sound_choice, "thock");
        assert_eq!(p.interact_key, "alt");
        assert_eq!(p.draw_key, "shift");
        assert_eq!(p.fade_seconds, 3);
        assert_eq!(p.ink_choice, "match");
        assert_eq!(p.pinned_styles, vec!["laser".to_string()]);
    }

    #[test]
    fn reset_keeps_flags_and_launch() {
        let mut p = Prefs::default();
        p.pointer_style = "robot".into();
        p.flags.welcome_shown = true;
        p.flags.first_run_hint_shown = true;
        p.launch_at_login = true;
        p.reset();
        assert_eq!(p.pointer_style, "lavender");
        assert!(p.flags.welcome_shown);
        assert!(p.flags.first_run_hint_shown);
        assert!(p.launch_at_login);
    }
}
