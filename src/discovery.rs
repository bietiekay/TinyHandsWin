//! Auto-discovery of additional hand assets in the `assets/` folder.
//!
//! Every `hand_<id>.png` in the assets folder whose id is not one of
//! the built-in styles is picked up as an extra pointer style: the id
//! is the stem after `hand_`, the title is a capitalised version of
//! the stem, and validity is judged by the same rule as the built-in
//! assets — the PNG must be readable and `measure::measure_alpha` must
//! produce a hand+rod profile (a fist row and a wrist row). Files that
//! fail the check are reported with a user-facing message (shown on
//! the settings Hands tab).
//!
//! `custom-*.png` files are out of scope for discovery: that namespace
//! belongs to the custom-hands index in
//! `%APPDATA%\TinyHandsWin\Hands`.
//!
//! GDI+ must be initialised before [`discover`] (the app does this in
//! `App::new` before `Prefs::load`, so `Prefs::validate` can accept a
//! saved style that is a discovered id).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::custom_hands;
use crate::gdiplus;
use crate::measure;
use crate::styles;

/// One valid discovered hand asset.
#[derive(Debug, Clone)]
pub struct DiscoveredHand {
    /// Style id (stem after `hand_`).
    pub id: String,
    /// Display title (capitalised stem, underscores → spaces).
    pub title: String,
    /// Path to the asset PNG.
    pub path: PathBuf,
    /// Ink colour picked from the opaque pixels (same bucket logic as
    /// the custom-hands import).
    pub ink: u32,
}

/// The discovery registry (filled by [`register`], read by
/// `styles::resolve_ink`, `app::asset`, and `toolbar::hand_thumb`).
#[derive(Default)]
pub struct DiscoveryRegistry {
    hands: HashMap<String, DiscoveredHand>,
    /// User-facing error messages (one per invalid file).
    errors: Vec<String>,
}

static REGISTRY: LazyLock<Mutex<Option<DiscoveryRegistry>>> =
    LazyLock::new(|| Mutex::new(None));

/// Scan the assets folder for `hand_*.png` files beyond the built-ins
/// and return the discovery report: the valid hands plus one
/// user-facing error message per file that failed.
///
/// `known_ids` is the set of built-in style ids (their asset files are
/// skipped). Requires GDI+ to be up.
pub fn discover(
    assets_dir: &Path,
    known_ids: &HashSet<String>,
) -> (Vec<DiscoveredHand>, Vec<String>) {
    let mut hands = Vec::new();
    let mut errors = Vec::new();
    let entries = match std::fs::read_dir(assets_dir) {
        Ok(e) => e,
        Err(_) => return (hands, errors),
    };
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Case-insensitive: accept `.PNG` / `HAND_*.png` the same way
        // as the built-in loader.
        let name = name.to_lowercase();
        if !name.ends_with(".png") {
            continue;
        }
        // Only `hand_<id>.png` — the `custom-*` namespace belongs to
        // the custom-hands index in the hands folder.
        let Some(stem) = name.strip_suffix(".png") else {
            continue;
        };
        let Some(id) = stem.strip_prefix("hand_") else {
            continue;
        };
        if id.is_empty() || id.starts_with("custom-") {
            continue;
        }
        if known_ids.contains(id) {
            continue; // built-in asset
        }
        candidates.push((path, id.to_string()));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0));

    for (path, id) in candidates {
        let title = title_from_id(&id);
        let display = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let img = match gdiplus::HandImage::load(&path) {
            Ok(img) => img,
            Err(e) => {
                crate::log::log(&format!("discovery: {display} load failed ({e})"));
                errors.push(format!("{display}: can't be read as an image (\"{e}\")."));
                continue;
            }
        };
        let (w, h) = img.size();
        // One render round-trip for both the empty check and the
        // measurement (img.metrics() would render again).
        let alpha = match img.alpha_channel() {
            Ok(a) => a,
            Err(e) => {
                crate::log::log(&format!("discovery: {display} alpha failed ({e})"));
                errors.push(format!("{display}: can't be read as an image (\"{e}\")."));
                continue;
            }
        };
        if !alpha.iter().any(|&a| a > 128) {
            errors.push(
                format!("{display}: the image has no opaque pixels — save a hand on a stick with a transparent background."),
            );
            continue;
        }
        if measure::measure_alpha(&alpha, w, h).is_none() {
            errors.push(
                format!("{display}: not measurable as a hand on a stick — no fist or wrist profile found."),
            );
            continue;
        }
        // Ink from the opaque pixels (same 5×5×5 bucket logic as the
        // custom-hands import); fall back to the purple default.
        let ink = img
            .argb_pixels()
            .map(|pixels| {
                let pixel =
                    |x: u32, y: u32| -> u32 { pixels[(y as usize) * (w as usize) + (x as usize)] };
                custom_hands::pick_ink(&pixel, w, h)
            })
            .unwrap_or(styles::INK_PURPLE);
        crate::log::log(&format!(
            "discovery: valid hand id={} path={} ink={:#08x}",
            id,
            path.display(),
            ink
        ));
        hands.push(DiscoveredHand { id, title, path, ink });
    }
    hands.sort_by(|a, b| a.id.cmp(&b.id));
    errors.sort();
    (hands, errors)
}

/// Register a discovery report as the process-wide style registry.
pub fn register(hands: Vec<DiscoveredHand>, errors: Vec<String>) {
    let mut reg = DiscoveryRegistry::default();
    for h in hands {
        reg.hands.insert(h.id.clone(), h);
    }
    reg.errors = errors;
    if let Ok(mut r) = REGISTRY.lock() {
        *r = Some(reg);
    }
}

/// All registered discovered hands, sorted by id.
pub fn list() -> Vec<DiscoveredHand> {
    let Ok(g) = REGISTRY.lock() else {
        return Vec::new();
    };
    let Some(r) = g.as_ref() else {
        return Vec::new();
    };
    let mut v: Vec<DiscoveredHand> = r.hands.values().cloned().collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

/// The asset path for a discovered id.
pub fn path_for(id: &str) -> Option<PathBuf> {
    let Ok(g) = REGISTRY.lock() else {
        return None;
    };
    g.as_ref().and_then(|r| r.hands.get(id)).map(|h| h.path.clone())
}

/// The picked ink colour for a discovered id.
pub fn ink_for(id: &str) -> Option<u32> {
    let Ok(g) = REGISTRY.lock() else {
        return None;
    };
    g.as_ref().and_then(|r| r.hands.get(id)).map(|h| h.ink)
}

/// True while `id` is a registered discovered hand (used by
/// `Prefs::validate` and `App::set_style`).
pub fn is_registered(id: &str) -> bool {
    path_for(id).is_some()
}

/// The user-facing error lines (one per invalid assets-folder file).
pub fn error_lines() -> Vec<String> {
    let Ok(g) = REGISTRY.lock() else {
        return Vec::new();
    };
    g.as_ref().map(|r| r.errors.clone()).unwrap_or_default()
}

/// Display title from an id: capitalise the first letter, underscores
/// become spaces ("neon_mouse" → "Neon mouse"; first-letter-only, the
/// same convention as the built-in titles, cf. "Low poly").
fn title_from_id(id: &str) -> String {
    let spaced = id.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_from_id_shapes() {
        assert_eq!(title_from_id("cat"), "Cat");
        // First letter only (built-in convention, cf. "Low poly").
        assert_eq!(title_from_id("neon_mouse"), "Neon mouse");
        assert_eq!(title_from_id("a"), "A");
        assert_eq!(title_from_id(""), "");
        assert_eq!(title_from_id("UPPER"), "UPPER");
    }

    // Single test for the process-wide registry: the two halves below
    // share the global, so they must run sequentially in one test
    // (parallel test threads could interleave).
    #[test]
    fn registry_lifecycle() {
        // A fresh process with no register() call must read as empty,
        // never as a poisoned or half-initialised state.
        assert!(list().is_empty());
        assert!(!is_registered("anything"));
        assert_eq!(path_for("anything"), None);
        assert_eq!(ink_for("anything"), None);
        assert!(error_lines().is_empty());

        let mut reg = DiscoveryRegistry::default();
        reg.hands.insert(
            "cat".to_string(),
            DiscoveredHand {
                id: "cat".into(),
                title: "Cat".into(),
                path: PathBuf::from("/tmp/hand_cat.png"),
                ink: 0x123456,
            },
        );
        reg.errors.push("hand_bad.png: not measurable.".to_string());
        if let Ok(mut slot) = REGISTRY.lock() {
            *slot = Some(reg);
        }
        assert!(is_registered("cat"));
        assert_eq!(ink_for("cat"), Some(0x123456));
        assert_eq!(
            path_for("cat"),
            Some(PathBuf::from("/tmp/hand_cat.png"))
        );
        assert_eq!(list().len(), 1);
        assert_eq!(error_lines(), vec!["hand_bad.png: not measurable."]);
        // Restore the empty registry so other tests see a clean state
        // (the mutex is process-wide).
        if let Ok(mut slot) = REGISTRY.lock() {
            *slot = None;
        }
        assert!(list().is_empty());
    }
}
