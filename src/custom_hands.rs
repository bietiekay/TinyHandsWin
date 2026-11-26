//! Custom hands — the Windows counterpart of `HandMaker.swift` +
//! `CustomHands.swift` from the reference app.
//!
//! Storage (reference `CustomHands`): `%APPDATA%\TinyHandsWin\Hands`
//! (overridable via `TH_HANDS_DIR`, reference `TH_HANDS_DIR`), holding
//! one composed `custom-<id>.png` per hand plus a `hands.json` index:
//!
//! ```json
//! [ { "id": "custom-1a2b3c4d", "name": "Robot", "ink": 12345678 } ]
//! ```
//!
//! Import (reference `HandMaker.make(from:)`): load the source PNG,
//! run the validation battery (transparent background, single
//! component, upright aspect, finger on top, wrist below, no soft
//! shadow), compose it on the 1024×1536 canvas (hand at the top, a
//! capsule rod with the reference 5-stop horizontal gradient down to
//! the grip row), pick an ink colour from the opaque pixels (5×5×5
//! RGB buckets), and write the result. The composed canvas matches
//! the built-in asset geometry exactly, so `measure::measure_alpha`
//! and the arm renderer work on customs unchanged.
//!
//! All pixel work goes through the `gdiplus::Framebuffer`
//! (direct DIB memory reads — no per-pixel API calls); GDI+ must be
//! up for `add` (the app initialises it in Normal mode).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::gdiplus;
use crate::paths;

/// One custom hand entry (reference `CustomHand`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CustomHand {
    /// Stable id, `custom-<8 hex>`.
    pub id: String,
    /// Display name (≤ 16 chars, reference name field).
    pub name: String,
    /// Ink colour picked from the source image (`0xRRGGBB`).
    pub ink: u32,
}

/// The hands directory (reference `CustomHands.directory`,
/// `TH_HANDS_DIR` env override → `%APPDATA%\TinyHandsWin\Hands`).
pub fn hands_dir() -> PathBuf {
    match std::env::var("TH_HANDS_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => paths::app_data_dir().join("Hands"),
    }
}

/// The `hands.json` index path.
fn index_path() -> PathBuf {
    hands_dir().join("hands.json")
}

/// The composed PNG for one custom hand.
pub fn hand_path(id: &str) -> PathBuf {
    hands_dir().join(format!("{id}.png"))
}

/// Read the custom hands index (missing/corrupt → empty list).
pub fn list() -> Vec<CustomHand> {
    match std::fs::read_to_string(index_path()) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

fn save_index(hands: &[CustomHand]) -> std::io::Result<()> {
    let dir = hands_dir();
    std::fs::create_dir_all(&dir)?;
    let text = serde_json::to_string_pretty(hands)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    let tmp = dir.join("hands.json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, index_path())?;
    Ok(())
}

/// Look up one custom hand by id.
pub fn get(id: &str) -> Option<CustomHand> {
    list().into_iter().find(|h| h.id == id)
}

/// True while `id` is a registered custom hand (used by
/// `Prefs::validate` — the file check needs no GDI+).
pub fn exists(id: &str) -> bool {
    id.starts_with("custom-") && get(id).is_some()
}

/// Delete a custom hand (PNG + index entry); idempotent.
pub fn remove(id: &str) -> std::io::Result<()> {
    if !get(id).is_some() {
        return Ok(());
    }
    let mut hands = list();
    hands.retain(|h| h.id != id);
    save_index(&hands)?;
    let p = hand_path(id);
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

/// A reference `HandMaker.Problem` (user-facing message).
fn problem(msg: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, msg)
}

/// Generate a fresh `custom-<8 hex>` id.
fn new_id() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("custom-{:08x}", n & 0xFFFF_FFFF)
}

/// Import a hand image (reference `HandMaker.make(from:)`).
///
/// Validates, composes onto the 1024×1536 canvas, picks the ink
/// colour, writes `<id>.png` + the `hands.json` entry. The display
/// name comes from the source file stem (≤ 16 chars, reference
/// `CustomHands.suggestedName`).
pub fn add(source: &Path) -> std::io::Result<CustomHand> {
    let src = match gdiplus::HandImage::load(source) {
        Ok(s) => s,
        Err(_) => return Err(problem("That file isn't an image TinyHand can read.")),
    };
    let (w, h) = src.size();
    if w < 64 || h < 64 {
        return Err(problem("The image is too small. Use one at least 512 pixels tall."));
    }

    // Read the decoded pixels straight from the image (premultiplied
    // ARGB, row 0 = top) — no re-rendering round-trip.
    let pixels = src
        .argb_pixels()
        .map_err(|e| problem(&format!("Couldn't read the image: {e}")))?;
    let pixel = |x: u32, y: u32| -> u32 {
        pixels[(y as usize) * (w as usize) + (x as usize)]
    };
    let alpha = |x: u32, y: u32| -> u8 { (pixel(x, y) >> 24) as u8 };

    // The reference checks `alphaInfo != .none` up front: approximate it
    // by sampling the corners (an opaque PNG has no transparent pixels
    // at all).
    if [
        alpha(0, 0),
        alpha(w - 1, 0),
        alpha(0, h - 1),
        alpha(w - 1, h - 1),
        alpha(w / 2, 0),
        alpha(w / 2, h - 1),
        alpha(0, h / 2),
        alpha(w - 1, h / 2),
    ]
    .iter()
    .all(|&a| a > 240)
    {
        return Err(problem(
            "The image needs a transparent background. Save it as a PNG with transparency.",
        ));
    }

    check(&alpha, w, h)?;
    let box_ = bounds(&alpha, w, h).expect("check() guarantees a non-empty box");
    let ink = pick_ink(&pixel, w, h);
    let composed = compose(&src, &alpha, box_, w, h)
        .map_err(|e| problem(&format!("TinyHand couldn't put that hand on a stick: {e}")))?;

    // Name from the file stem (reference suggestedName), ≤ 16 chars.
    let name: String = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Hand".to_string())
        .chars()
        .take(16)
        .collect();

    // Fresh id (collision → regenerate, effectively never).
    let mut id = new_id();
    while hand_path(&id).exists() || get(&id).is_some() {
        id = new_id();
    }

    // The hands dir may not exist yet (first import) — GDI+ would
    // surface that as a Win32 error (status 7) from the PNG encoder.
    std::fs::create_dir_all(hands_dir())
        .map_err(|e| problem(&format!("TinyHand couldn't save the hand: {e}")))?;
    let out = hand_path(&id);
    if let Err(e) = composed.save_png(&out) {
        return Err(problem(&format!("TinyHand couldn't save the hand: {e}")));
    }

    let mut hands = list();
    hands.push(CustomHand { id: id.clone(), name: name.clone(), ink });
    save_index(&hands)?;
    Ok(CustomHand { id, name, ink })
}

/// Validation battery (reference `HandMaker.check`).
fn check(alpha: &impl Fn(u32, u32) -> u8, w: u32, h: u32) -> std::io::Result<()> {
    // Edge solidness (< 2% of edge pixels may be opaque).
    let mut edge = 0u64;
    let mut edge_solid = 0u64;
    for x in 0..w {
        edge += 2;
        if alpha(x, 0) > 32 {
            edge_solid += 1;
        }
        if alpha(x, h - 1) > 32 {
            edge_solid += 1;
        }
    }
    for y in 0..h {
        edge += 2;
        if alpha(0, y) > 32 {
            edge_solid += 1;
        }
        if alpha(w - 1, y) > 32 {
            edge_solid += 1;
        }
    }
    if edge_solid as f64 / edge as f64 > 0.02 {
        return Err(problem(
            "The background isn't transparent, or the hand touches the edge of the image.",
        ));
    }

    // Connected components on a downsampled grid (one thing, > 97%).
    let step = std::cmp::max(1, std::cmp::min(w, h) / 256);
    let gw = (w / step) as usize;
    let gh = (h / step) as usize;
    let mut grid = vec![false; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            if alpha((gx as u32) * step, (gy as u32) * step) > 128 {
                grid[gy * gw + gx] = true;
            }
        }
    }
    let mut seen = vec![false; grid.len()];
    let mut total = 0usize;
    let mut biggest = 0usize;
    for start in 0..grid.len() {
        if !grid[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut n = 0usize;
        while let Some(i) = stack.pop() {
            n += 1;
            let x = (i % gw) as i32;
            let y = (i / gw) as i32;
            for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if nx >= 0 && ny >= 0 && (nx as usize) < gw && (ny as usize) < gh {
                    let j = (ny as usize) * gw + (nx as usize);
                    if grid[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        total += n;
        biggest = biggest.max(n);
    }
    if biggest == 0 {
        return Err(problem("The image is empty."));
    }
    if (biggest as f64) / (total as f64) < 0.97 {
        return Err(problem("The image has more than one thing in it. Use a single hand."));
    }

    let box_ = bounds(alpha, w, h)
        .ok_or_else(|| problem("The image is empty."))?;
    let bw = (box_.2 - box_.0 + 1) as f64;
    let bh = (box_.3 - box_.1 + 1) as f64;
    let aspect = bh / bw;
    if aspect < 1.05 || aspect > 2.8 {
        return Err(problem("The hand should stand upright, taller than it is wide."));
    }
    if bh / (h as f64) < 0.5 {
        return Err(problem("The hand is too small in the image. Crop it closer."));
    }

    // Top band (8% of the height): must be a single narrow finger.
    let top_band = std::cmp::max(2, (bh * 8.0 / 100.0) as i32);
    let mut finger_min = i32::MAX;
    let mut finger_max = -1i32;
    for y in box_.1..(box_.1 + top_band) {
        for x in box_.0..=box_.2 {
            if alpha(x as u32, y as u32) > 128 {
                finger_min = finger_min.min(x);
                finger_max = finger_max.max(x);
            }
        }
    }
    if finger_max >= 0 && (finger_max - finger_min + 1) as f64 / bw > 0.4 {
        return Err(problem("The top of the image should be a single finger pointing up."));
    }

    // Bottom span (4% of the height): a flat wrist or cuff (≥ 20%).
    let band = std::cmp::max(2, (bh * 4.0 / 100.0) as i32);
    let y0 = std::cmp::max(box_.1, box_.3 - band);
    let (mut lo, mut hi) = (i32::MAX, -1i32);
    for y in y0..=box_.3 {
        for x in box_.0..=box_.2 {
            if alpha(x as u32, y as u32) > 128 {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    let base_w = if hi < 0 { 0.0 } else { (hi - lo + 1) as f64 };
    if base_w / bw < 0.2 {
        return Err(problem("The hand should end in a flat wrist or cuff at the bottom."));
    }

    // Soft-pixel ratio (shadow/glow): ≤ 8% of the semi-opaque pixels.
    let (mut soft, mut any) = (0u64, 0u64);
    let mut y = 0u32;
    while y < h {
        let mut x = 0u32;
        while x < w {
            let a = alpha(x, y);
            if a > 20 {
                any += 1;
                if a < 200 {
                    soft += 1;
                }
            }
            x += 2;
        }
        y += 2;
    }
    if soft as f64 / any.max(1) as f64 > 0.08 {
        return Err(problem(
            "The hand has a soft shadow or glow around it. Ask for no shadow.",
        ));
    }
    Ok(())
}

/// Bounding box of the opaque (alpha > 128) pixels.
fn bounds(
    alpha: &impl Fn(u32, u32) -> u8,
    w: u32,
    h: u32,
) -> Option<(i32, i32, i32, i32)> {
    let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
    let (mut max_x, mut max_y) = (-1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if alpha(x, y) > 128 {
                min_x = min_x.min(x as i32);
                min_y = min_y.min(y as i32);
                max_x = max_x.max(x as i32);
                max_y = max_y.max(y as i32);
            }
        }
    }
    if max_x < 0 {
        None
    } else {
        Some((min_x, min_y, max_x, max_y))
    }
}

/// Ink colour from the opaque pixels (reference `HandMaker.ink`):
/// 5×5×5 RGB buckets over un-premultiplied colour, the densest
/// mid-luminance bucket wins; near-gray falls back to a neutral
/// gray, very bright colours are scaled down to 0.82.
///
/// Public so asset discovery (`discovery`) can pick the same ink for
/// discovered `assets/hand_*.png` styles.
pub fn pick_ink(pixel: &impl Fn(u32, u32) -> u32, w: u32, h: u32) -> u32 {
    // key → (count, r-sum, g-sum, b-sum)
    let mut buckets: HashMap<u32, (u32, f32, f32, f32)> = HashMap::new();
    let mut y = 0u32;
    while y < h {
        let mut x = 0u32;
        while x < w {
            let v = pixel(x, y);
            let a = (v >> 24) as f32;
            if a > 200.0 {
                // Stored premultiplied: un-premultiply like the
                // reference (r = rgba[i] / alpha — both 0..255,
                // the result is already the 0..1 colour).
                let r = ((v >> 16) & 0xFF) as f32 / a;
                let g = ((v >> 8) & 0xFF) as f32 / a;
                let b = (v & 0xFF) as f32 / a;
                let key = ((r * 5.0) as u32) * 36 + ((g * 5.0) as u32) * 6 + ((b * 5.0) as u32);
                let e = buckets.entry(key).or_insert((0, 0.0, 0.0, 0.0));
                e.0 += 1;
                e.1 += r;
                e.2 += g;
                e.3 += b;
            }
            x += 3;
        }
        y += 3;
    }

    let mut best: (f32, f32, f32, f32) = (-1.0, 0.53, 0.33, 0.95);
    for e in buckets.values() {
        let r = e.1 / e.0 as f32;
        let g = e.2 / e.0 as f32;
        let b = e.3 / e.0 as f32;
        let hi = r.max(g).max(b);
        let lo = r.min(g).min(b);
        let sat = if hi == 0.0 { 0.0 } else { (hi - lo) / hi };
        let lum = 0.3 * r + 0.59 * g + 0.11 * b;
        let score = e.0 as f32 * (0.25 + sat) * (if lum > 0.12 && lum < 0.85 { 1.0 } else { 0.15 });
        if score > best.0 {
            best = (score, r, g, b);
        }
    }
    let (hi, lo) = {
        let r = best.1;
        let g = best.2;
        let b = best.3;
        (r.max(g).max(b), r.min(g).min(b))
    };
    let (mut r, mut g, mut b) = (best.1, best.2, best.3);
    if hi - lo < 0.08 {
        r = 0.42;
        g = 0.45;
        b = 0.5;
    } else if hi > 0.82 {
        r *= 0.82 / hi;
        g *= 0.82 / hi;
        b *= 0.82 / hi;
    }
    let r = (r * 255.0).min(255.0) as u32;
    let g = (g * 255.0).min(255.0) as u32;
    let b = (b * 255.0).min(255.0) as u32;
    r << 16 | g << 8 | b
}

/// Compose the source onto the 1024×1536 canvas (reference
/// `HandMaker.compose`): the hand scaled so its height is 560 px at
/// the top (or its width fits 700 px), wrist centred, then a capsule
/// rod from `handBottom − 30` to row 1462 with the reference 5-stop
/// horizontal gradient (approximated by 5 solid bands clipped to the
/// capsule path). Returns the canvas frame buffer.
fn compose(
    src: &gdiplus::HandImage,
    alpha: &impl Fn(u32, u32) -> u8,
    box_: (i32, i32, i32, i32),
    w: u32,
    h: u32,
) -> std::io::Result<gdiplus::Framebuffer> {
    let (min_x, min_y, max_x, max_y) = box_;
    let canvas_w: i32 = 1024;
    let canvas_h: i32 = 1536;
    let hand_top: f32 = 150.0;
    let hand_height: f32 = 560.0;
    let bw = (max_x - min_x + 1) as f32;
    let bh = (max_y - min_y + 1) as f32;
    let scale = (hand_height / bh).min(700.0 / bw);
    let draw_w = w as f32 * scale;
    let draw_h = h as f32 * scale;

    // Wrist centre from the bottom span (reference bottomSpan).
    let band = std::cmp::max(2, (bh * 4.0 / 100.0) as i32);
    let y0 = std::cmp::max(min_y, max_y - band);
    let (mut lo, mut hi) = (i32::MAX, -1i32);
    for y in y0..=max_y {
        for x in min_x..=max_x {
            if alpha(x as u32, y as u32) > 128 {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    let center = if hi < 0 { (min_x + max_x) as f32 / 2.0 } else { (lo + hi) as f32 / 2.0 };
    let wrist_x = (center + 0.5) * scale;
    let origin_x = canvas_w as f32 / 2.0 - wrist_x;
    let origin_top = hand_top - min_y as f32 * scale;
    let hand_bottom = hand_top + bh * scale;

    let fb = gdiplus::Framebuffer::new(canvas_w, canvas_h)?;
    let g = fb.graphics()?;

    // Rod: capsule (rodW wide, handBottom−30 → 1462) with the
    // reference 5-stop horizontal gradient.
    let rod_w = 76.0_f32.min(54.0_f32.max(bw * scale * 0.18));
    let rod_top = hand_bottom - 30.0;
    let rod_bottom: f32 = 1462.0;
    let cx = canvas_w as f32 / 2.0;
    let r = rod_w / 2.0;
    let path = gdiplus::create_path()?;
    // Top cap: arc from 180° sweeping 180° (left → right over the top).
    gdiplus::add_path_arc(path, cx - r, rod_top - r, rod_w, rod_w, 180.0, 180.0)?;
    gdiplus::add_path_line(path, cx + r, rod_top, cx + r, rod_bottom)?;
    // Bottom cap: arc from 0° sweeping 180° (right → left under).
    gdiplus::add_path_arc(path, cx - r, rod_bottom - r, rod_w, rod_w, 0.0, 180.0)?;
    gdiplus::add_path_line(path, cx - r, rod_bottom, cx - r, rod_top)?;
    let state = gdiplus::save_state(g)?;
    gdiplus::set_clip_path(
        g,
        path,
        windows::Win32::Graphics::GdiPlus::CombineModeReplace,
    )?;
    // 5 stops (reference): 0, 0.22, 0.45, 0.75, 1 → four bands
    // (dark edges, bright middle = cylinder shading).
    let stops: [f32; 5] = [0.0, 0.22, 0.45, 0.75, 1.0];
    let colors: [u32; 4] = [0x000000, 0x121214, 0x3A3A3E, 0x121214];
    let span = (cx + r) - (cx - r);
    for i in 0..4 {
        let x0 = cx - r + span * stops[i];
        let x1 = cx - r + span * stops[i + 1];
        let fill = gdiplus::create_solid_fill(0xFF000000 | colors[i])?;
        gdiplus::fill_rect(g, fill, x0, rod_top - r, x1 - x0 + 1.0, rod_bottom - rod_top + rod_w)?;
        gdiplus::delete_solid_fill(fill)?;
    }
    gdiplus::restore_state(g, state)?;
    gdiplus::delete_path(path)?;

    // The hand itself, scaled (high-quality interpolation, reference
    // `interpolationQuality = .high`).
    gdiplus::set_interpolation_mode(
        g,
        windows::Win32::Graphics::GdiPlus::InterpolationModeHighQualityBicubic,
    )?;
    gdiplus::draw_image_rect_rect_i(
        g,
        src.image(),
        origin_x as i32,
        origin_top as i32,
        draw_w as i32,
        draw_h as i32,
        0,
        0,
        w as i32,
        h as i32,
    )?;
    gdiplus::finish_graphics(g, fb.dc())?;
    Ok(fb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a valid synthetic source PNG (finger + fist, solid
    /// purple, transparent background) and return its path.
    fn write_synthetic_hand(path: &Path) {
        let w: i32 = 128;
        let h: i32 = 256;
        let fb = gdiplus::Framebuffer::new(w, h).expect("frame buffer");
        let g = fb.graphics().expect("graphics");
        // Finger: 11 px wide, rows 20..90. Fist: 61 px wide, rows
        // 90..150. Box: x 34..94, y 20..150 → aspect 131/61 ≈ 2.15.
        let finger = gdiplus::create_solid_fill(0xFF_8754F2).expect("fill");
        gdiplus::fill_rect(g, finger, 59.0, 20.0, 11.0, 70.0).expect("finger");
        gdiplus::fill_rect(g, finger, 34.0, 90.0, 61.0, 60.0).expect("fist");
        gdiplus::delete_solid_fill(finger).expect("delete");
        gdiplus::finish_graphics(g, fb.dc()).expect("finish");
        fb.save_png(path).expect("save");
    }

    #[test]
    fn synthetic_hand_imports_composes_and_removes() {
        let _gdip = gdiplus::init().expect("GDI+");
        let dir = std::env::temp_dir().join("tinyhands-win-test-hands");
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("Robot.png");
        std::fs::create_dir_all(&dir).expect("dir");
        write_synthetic_hand(&src);

        // Import.
        let hand = add(&src).expect("import succeeds");
        assert!(hand.id.starts_with("custom-"), "id format");
        assert_eq!(hand.name, "Robot", "name from file stem");
        assert!(hand.ink != 0, "ink picked");
        // Blue-ish ink from the purple source (b > r > g after the
        // 0.82 luminance clamp).
        let r = (hand.ink >> 16) & 0xFF;
        let g_ = (hand.ink >> 8) & 0xFF;
        let b = hand.ink & 0xFF;
        assert!(b > r && r > g_, "purple-ish ink, got {:#08x}", hand.ink);

        // The composed PNG exists, lists, and is canvas-sized.
        assert!(hand_path(&hand.id).exists(), "composed png written");
        assert!(list().iter().any(|h| h.id == hand.id), "listed in hands.json");
        let img = gdiplus::HandImage::load(&hand_path(&hand.id)).expect("load composed");
        assert_eq!(img.size(), (1024, 1536), "canvas geometry");
        drop(img); // GDI+ keeps the file open — close it before deleting

        // Remove cleans everything up.
        remove(&hand.id).expect("remove");
        assert!(!hand_path(&hand.id).exists(), "png removed");
        assert!(!list().iter().any(|h| h.id == hand.id), "index entry removed");
        // Idempotent.
        remove(&hand.id).expect("remove idempotent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_rejects_an_opaque_background() {
        let _gdip = gdiplus::init().expect("GDI+");
        let dir = std::env::temp_dir().join("tinyhands-win-test-opaque");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("Opaque.png");
        {
            let fb = gdiplus::Framebuffer::new(128, 128).expect("frame buffer");
            let g = fb.graphics().expect("graphics");
            let fill = gdiplus::create_solid_fill(0xFF_4040_40).expect("fill");
            gdiplus::fill_rect(g, fill, 0.0, 0.0, 128.0, 128.0).expect("fill rect");
            gdiplus::delete_solid_fill(fill).expect("delete");
            gdiplus::finish_graphics(g, fb.dc()).expect("finish");
            fb.save_png(&path).expect("save");
        }
        let err = add(&path).expect_err("opaque image rejected");
        assert!(
            err.to_string().contains("transparent background"),
            "got: {err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_ids_are_unknown() {
        // No GDI+ needed — pure file lookup.
        assert!(!exists("custom-deadbeef"));
        assert!(get("custom-deadbeef").is_none());
        remove("custom-deadbeef").expect("remove unknown is ok");
    }
}
