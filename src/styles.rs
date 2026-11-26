//! Pointer styles — 36 built-in hand styles + laser dot.
//!
//! 1:1 port of `PointerStyle.swift` from the macOS reference app
//! (`Sources/TinyHand/PointerStyle.swift` in `nilbuild/tinyhand` on
//! GitHub; a local reference copy may be kept in the gitignored
//! `tinyhands-mac-reference/` folder).
//! All hand assets are the unmodified PNGs from the original app
//! (MIT-licensed, see `LICENSE`), loaded from `assets/hand_<id>.png`.

/// One pointer style.
#[derive(Debug, Clone, Copy)]
pub struct StyleDef {
    /// Stable id (also the asset file stem for hands, `laser` has no asset).
    pub id: &'static str,
    /// User-facing title (tooltip, settings combo).
    pub title: &'static str,
    /// Default ink colour for "match the pointer" (`0xRRGGBB`).
    pub ink: u32,
    /// True for the laser dot style (no hand asset).
    pub laser: bool,
}

/// Default ink: purple `#8754F2` (reference `Ink.purple` = sRGB(0.53, 0.33, 0.95)).
pub const INK_PURPLE: u32 = 0x8754F2;
/// Laser / red ink `#FF281E` (reference `Ink.red` = sRGB(1.0, 0.16, 0.12)).
pub const INK_RED: u32 = 0xFF281E;
/// Laser core colour `#FFDBD1` at 0.95 alpha (reference `ArmView.dotCore`).
pub const LASER_CORE: u32 = 0xFFDBD1;
pub const LASER_CORE_ALPHA: f32 = 0.95;

/// The 36 built-in hand styles + the laser dot (37 total), in the exact
/// order of the reference `builtIn` table followed by `laser`.
pub const STYLES: &[StyleDef] = &[
    StyleDef { id: "lavender", title: "Lavender toy", ink: INK_PURPLE, laser: false },
    StyleDef { id: "glove", title: "Cursor glove", ink: INK_PURPLE, laser: false },
    StyleDef { id: "coral", title: "Coral vinyl", ink: INK_RED, laser: false },
    StyleDef { id: "plush", title: "Plush", ink: 0x2F86F0, laser: false },
    StyleDef { id: "robot", title: "Robot", ink: 0x16A87A, laser: false },
    StyleDef { id: "pink", title: "Bubblegum", ink: 0xEE4F98, laser: false },
    StyleDef { id: "blue", title: "Sky", ink: 0x2F86F0, laser: false },
    StyleDef { id: "mint", title: "Mint", ink: 0x16A87A, laser: false },
    StyleDef { id: "lemon", title: "Lemon", ink: 0xF2B705, laser: false },
    StyleDef { id: "black", title: "Midnight", ink: 0x1D1D21, laser: false },
    StyleDef { id: "chrome", title: "Chrome", ink: 0x6B7380, laser: false },
    StyleDef { id: "holo", title: "Holo", ink: INK_PURPLE, laser: false },
    StyleDef { id: "fuzzy", title: "Fuzzy", ink: INK_PURPLE, laser: false },
    StyleDef { id: "wood", title: "Wood", ink: 0x9A5E2C, laser: false },
    StyleDef { id: "marble", title: "Marble", ink: 0x6B7380, laser: false },
    StyleDef { id: "terrazzo", title: "Terrazzo", ink: 0xF0561D, laser: false },
    StyleDef { id: "glass", title: "Glass", ink: 0x1597E5, laser: false },
    StyleDef { id: "jelly", title: "Jelly", ink: 0xA33FE6, laser: false },
    StyleDef { id: "pastel", title: "Pastel", ink: 0xEE4F98, laser: false },
    StyleDef { id: "pixel", title: "Pixel", ink: 0x1D1D21, laser: false },
    StyleDef { id: "lowpoly", title: "Low poly", ink: INK_PURPLE, laser: false },
    StyleDef { id: "knit", title: "Knit", ink: INK_PURPLE, laser: false },
    StyleDef { id: "skeleton", title: "Skeleton", ink: 0x9A5E2C, laser: false },
    StyleDef { id: "astro", title: "Astronaut", ink: 0x2F86F0, laser: false },
    StyleDef { id: "space", title: "Space", ink: INK_RED, laser: false },
    StyleDef { id: "monster", title: "Monster", ink: 0x3E9E2E, laser: false },
    StyleDef { id: "water", title: "Water", ink: 0x1597E5, laser: false },
    StyleDef { id: "lava", title: "Lava", ink: 0xF0561D, laser: false },
    StyleDef { id: "grass", title: "Grass", ink: 0x3E9E2E, laser: false },
    StyleDef { id: "cactus", title: "Cactus", ink: 0x3E9E2E, laser: false },
    StyleDef { id: "choco", title: "Chocolate", ink: 0x9A5E2C, laser: false },
    StyleDef { id: "cloud", title: "Cloud", ink: 0x2F86F0, laser: false },
    StyleDef { id: "mech", title: "Mech", ink: 0xF0561D, laser: false },
    StyleDef { id: "neon", title: "Neon", ink: 0xE0309A, laser: false },
    StyleDef { id: "leaf", title: "Leaf", ink: 0x3E9E2E, laser: false },
    StyleDef { id: "cookie", title: "Gingerbread", ink: 0x9A5E2C, laser: false },
    StyleDef { id: "laser", title: "Laser dot", ink: INK_RED, laser: true },
];

/// The laser dot style id.
pub const LASER_ID: &str = "laser";
/// Default pointer style (reference `PointerStyle.saved` fallback).
pub const DEFAULT_STYLE: &str = "lavender";
/// Default toolbar pinning (reference `PointerStyle.defaultPinned`).
pub const DEFAULT_PINNED: &[&str] = &["lavender", "glove", "coral", "plush", "robot", "laser"];
/// Maximum number of pinned styles (reference `Preferences.maxPinned`).
pub const MAX_PINNED: usize = 8;

/// Legacy migration mapping (reference `PointerStyle.saved`): `dot` → laser,
/// `sunny` → coral.
pub fn migrate_style_id(id: &str) -> &str {
    match id {
        "dot" => LASER_ID,
        "sunny" => "coral",
        _ => id,
    }
}

/// Look up a style by id (built-ins only; custom hands live in
/// `custom_hands`).
pub fn by_id(id: &str) -> Option<&'static StyleDef> {
    STYLES.iter().find(|s| s.id == id)
}

/// True if `id` names a known built-in style.
pub fn known(id: &str) -> bool {
    by_id(id).is_some()
}

/// True for a custom hand id (`custom-<8 hex>`, reference
/// `PointerStyle.custom`; the hand entry itself is in
/// `custom_hands::list`).
pub fn is_custom(id: &str) -> bool {
    id.starts_with("custom-")
}

/// Asset file name for a style (`hand_<id>.png`), `None` for the laser.
pub fn asset_name(id: &str) -> Option<String> {
    by_id(id).filter(|s| !s.laser).map(|s| format!("hand_{}.png", s.id))
}

/// The asset stem (style id) for a built-in hand style, `None` for the
/// laser.
pub fn asset_stem(id: &str) -> Option<&'static str> {
    by_id(id).filter(|s| !s.laser).map(|s| s.id)
}

/// Ink choice id for "match the pointer".
pub const INK_MATCH: &str = "match";

/// Fixed ink choices: (id, title, 0xRRGGBB) — reference `InkChoice`.
pub const INK_FIXED: &[(&str, &str, u32)] = &[
    ("red", "Red", 0xFF291F),
    ("orange", "Orange", 0xFF8A00),
    ("yellow", "Yellow", 0xFFCC00),
    ("green", "Green", 0x30C25A),
    ("blue", "Blue", 0x0A84FF),
    ("purple", "Purple", 0x8754F2),
    ("white", "White", 0xFFFFFF),
    ("black", "Black", 0x000000),
];

/// Resolve an ink choice to a concrete colour for the current style.
///
/// `"match"` resolves to the style's own ink colour; anything else is a
/// fixed colour (unknown choices fall back to the style's ink).
pub fn resolve_ink(choice: &str, style_id: &str) -> u32 {
    /// Built-in ink first, then the custom hand's picked ink
    /// (reference: custom styles carry their own ink), then the
    /// discovered asset's picked ink, then the purple default.
    fn style_ink(style_id: &str) -> u32 {
        by_id(style_id)
            .map(|s| s.ink)
            .or_else(|| crate::custom_hands::get(style_id).map(|c| c.ink))
            .or_else(|| crate::discovery::ink_for(style_id))
            .unwrap_or(INK_PURPLE)
    }
    if choice == INK_MATCH {
        return style_ink(style_id);
    }
    INK_FIXED
        .iter()
        .find(|(id, _, _)| *id == choice)
        .map(|(_, _, c)| *c)
        .unwrap_or_else(|| style_ink(style_id))
}

/// Tap sound choices (reference `TapSound` options; files are
/// `assets/sounds/tap_<choice>.wav` from the original app).
pub const SOUND_CHOICES: &[&str] = &["thock", "click", "pop", "wood", "boop", "squeak"];
/// Default tap sound.
pub const DEFAULT_SOUND: &str = "thock";

/// Interact-key choices (reference `Preferences.interactKey`).
/// macOS `option` maps to Windows `alt`; `command` → `win`; `control` → `ctrl`.
pub const INTERACT_CHOICES: &[&str] = &["alt", "win", "ctrl", "off"];
/// Default interact key.
pub const DEFAULT_INTERACT: &str = "alt";

/// Draw-key choices: the modifier that must be held for mouse drags to
/// draw ink while the pointer is active (v0.3: without the key held,
/// plain clicks are default behaviour — tiny tap / passthrough only).
/// "none" disables drawing entirely.
pub const DRAW_CHOICES: &[&str] = &["shift", "ctrl", "win", "none"];
/// Default draw key.
pub const DEFAULT_DRAW_KEY: &str = "shift";

/// Fade-time choices (seconds; 0 = keep permanently).
pub const FADE_CHOICES: &[i32] = &[0, 3, 6, 10];
/// Default fade seconds.
pub const DEFAULT_FADE: i32 = 3;

/// Pointer-size range (fraction of screen height; reference
/// `Preferences.pointerSize` default 0.13, range 0.08…0.20).
pub const POINTER_SIZE_MIN: f32 = 0.08;
pub const POINTER_SIZE_MAX: f32 = 0.20;
pub const POINTER_SIZE_DEFAULT: f32 = 0.13;

/// Ink width (screen-height fraction), 1:1 from the reference
/// `ArmView.inkWidth = max(3, bounds.height * 0.0055)`.
pub fn ink_width_for(screen_h: f32) -> f32 {
    3.0_f32.max(screen_h * 0.0055)
}

/// Clamp a pointer-size value into the allowed range.
pub fn clamp_pointer_size(v: f32) -> f32 {
    v.clamp(POINTER_SIZE_MIN, POINTER_SIZE_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_37_styles_are_unique_and_valid() {
        assert_eq!(STYLES.len(), 37);
        let mut seen = std::collections::HashSet::new();
        for s in STYLES {
            assert!(seen.insert(s.id), "duplicate style id {}", s.id);
            assert!(!s.title.is_empty());
            if !s.laser {
                assert_eq!(asset_stem(s.id), Some(s.id));
            } else {
                assert_eq!(asset_stem(s.id), None);
            }
        }
        assert_eq!(by_id(LASER_ID).unwrap().laser, true);
        assert_eq!(by_id("lavender").unwrap().ink, INK_PURPLE);
    }

    #[test]
    fn default_pinning_resolves() {
        for id in DEFAULT_PINNED {
            assert!(known(id), "pinned style {id} unknown");
        }
    }

    #[test]
    fn ink_resolution() {
        assert_eq!(resolve_ink(INK_MATCH, "lavender"), INK_PURPLE);
        assert_eq!(resolve_ink(INK_MATCH, "coral"), INK_RED);
        assert_eq!(resolve_ink("red", "lavender"), 0xFF291F);
        assert_eq!(resolve_ink("unknown-choice", "coral"), INK_RED);
    }

    #[test]
    fn legacy_migration() {
        assert_eq!(migrate_style_id("dot"), LASER_ID);
        assert_eq!(migrate_style_id("sunny"), "coral");
        assert_eq!(migrate_style_id("lavender"), "lavender");
    }

    #[test]
    fn pointer_size_clamp() {
        assert_eq!(clamp_pointer_size(0.01), POINTER_SIZE_MIN);
        assert_eq!(clamp_pointer_size(0.5), POINTER_SIZE_MAX);
        assert_eq!(clamp_pointer_size(0.13), 0.13);
    }

    #[test]
    fn ink_width() {
        assert_eq!(ink_width_for(900.0), 4.95);
        assert_eq!(ink_width_for(100.0), 3.0);
    }
}
