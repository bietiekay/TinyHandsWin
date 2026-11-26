//! Hand-asset measurement — the alpha-profile split of a composed
//! hand+stick PNG into hand and rod regions.
//!
//! 1:1 port of `HandAsset.measure` in
//! `Sources/TinyHand/PointerStyle.swift` in `nilbuild/tinyhand` on
//! GitHub (a local reference copy may be kept in the gitignored
//! `tinyhands-mac-reference/` folder)
//! (threshold `alpha > 128`, fist/wrist/handle rules, normalized
//! coordinates). The function is pure: it operates on an 8-bit alpha
//! row buffer (row 0 = top of the image, `w` pixels per row, y down),
//! which makes it directly unit-testable without GDI+.

use crate::types::Pt;

/// Measured geometry of one hand asset, normalized to the image
/// (all values are fractions in `0.0..=1.0`; `x` over the width,
/// `y` over the height, y down, row 0 at the top).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandMetrics {
    /// Image width in pixels.
    pub w: u32,
    /// Image height in pixels.
    pub h: u32,
    /// Top of the hand with a small margin (0.004·h clamped to ≥ 0).
    pub hand_top: f32,
    /// Top of the fist region (first non-empty row) — the pointer tip.
    pub tip: f32,
    /// Wrist row: first row below the fist whose filled count drops
    /// below 0.35·maxW — the hand/rod boundary.
    pub wrist: f32,
    /// Rod end: handle row (count > 1.8·rodW below wrist) or last
    /// non-empty row.
    pub rod_end: f32,
    /// Row centre of the filled span near the top (row top + h/200).
    pub tip_x: f32,
    /// Row centre of the filled span at the rod midpoint
    /// (row (wrist + rodEnd)/2) — the rod axis.
    pub rod_x: f32,
    /// Leftmost filled x in the hand region [top, wrist).
    pub hand_min_x: f32,
    /// Rightmost filled x in the hand region [top, wrist).
    pub hand_max_x: f32,
    /// Image aspect (w / h).
    pub aspect: f32,
}

/// Filled-pixel threshold (reference: `alpha > 128`).
const ALPHA_THRESHOLD: u8 = 128;

/// Measure a hand+stick PNG from its 8-bit alpha buffer.
///
/// Returns `None` when the profile cannot be measured (empty image,
/// no fist row, or no wrist row).
pub fn measure_alpha(alpha: &[u8], w: u32, h: u32) -> Option<HandMetrics> {
    if w == 0 || h == 0 || alpha.len() != (w * h) as usize {
        return None;
    }

    let count = |y: u32| -> u32 {
        let mut n = 0u32;
        let row = (y * w) as usize;
        for x in 0..w {
            if alpha[row + x as usize] > ALPHA_THRESHOLD {
                n += 1;
            }
        }
        n
    };

    let center = |y: u32| -> f32 {
        let row = (y * w) as usize;
        let mut lo = -1i64;
        let mut hi = -1i64;
        for x in 0..w {
            if alpha[row + x as usize] > ALPHA_THRESHOLD {
                if lo < 0 {
                    lo = x as i64;
                }
                hi = x as i64;
            }
        }
        if lo < 0 {
            0.5
        } else {
            (lo + hi) as f32 / 2.0 / w as f32
        }
    };

    let counts: Vec<u32> = (0..h).map(count).collect();
    let top = counts.iter().position(|&c| c > 0)? as u32;

    let search_end = (top + (0.45 * h as f32) as u32).min(h);
    let max_w = counts[top as usize..search_end as usize].iter().max().copied().unwrap_or(0);
    let fist = (top..h).find(|&y| counts[y as usize] as f64 > 0.6 * max_w as f64)?;
    let wrist = (fist..h).find(|&y| (counts[y as usize] as f64) < 0.35 * max_w as f64)?;

    let rod_w = counts[(wrist + h / 50).min(h - 1) as usize];
    let last_row = counts
        .iter()
        .rposition(|&c| c > 0)
        .unwrap_or_else(|| (h - 1) as usize) as u32;
    let from = (wrist + h / 33).min(h - 1);
    let handle = (from..h).find(|&y| counts[y as usize] as f64 > 1.8 * rod_w as f64);
    let rod_end = handle.unwrap_or(last_row);

    let (mut min_x, mut max_x) = (i64::MAX, i64::MIN);
    for y in top..wrist {
        let row = (y * w) as usize;
        for x in 0..w {
            if alpha[row + x as usize] > ALPHA_THRESHOLD {
                min_x = min_x.min(x as i64);
                max_x = max_x.max(x as i64);
            }
        }
    }
    if min_x > max_x {
        // No filled pixels in the hand region (degenerate asset).
        return None;
    }

    let fh = h as f32;
    let fw = w as f32;
    Some(HandMetrics {
        w,
        h,
        hand_top: ((top as f32 - 0.004 * fh).max(0.0)) / fh,
        tip: top as f32 / fh,
        wrist: wrist as f32 / fh,
        rod_end: rod_end as f32 / fh,
        tip_x: center(top + h / 200),
        rod_x: center((wrist + rod_end) / 2),
        hand_min_x: min_x as f32 / fw,
        hand_max_x: max_x as f32 / fw,
        aspect: fw / fh,
    })
}

/// The vertical source range of the hand part of the asset image, in
/// rows `[hand_top, wrist)` (y down, row 0 at the top).
pub fn hand_row_range(m: &HandMetrics) -> (u32, u32) {
    ((m.hand_top * m.h as f32).round() as u32, (m.wrist * m.h as f32).round() as u32)
}

/// The vertical source range of the rod part of the asset image, in
/// rows `[wrist, rod_end]` (y down, row 0 at the top).
pub fn rod_row_range(m: &HandMetrics) -> (u32, u32) {
    ((m.wrist * m.h as f32).round() as u32, (m.rod_end * m.h as f32).round() as u32)
}

/// The arm axis direction (unit vector, screen coordinates, y down)
/// from the grip point toward the pointer tip, given the pose
/// geometry. Used by the renderer to orient the arm.
pub fn axis_direction(rod_len: f32, hand_tip_pts: f32, tip_off_x: f32) -> Pt {
    // The tip sits at lateral offset tip_off_x and along-distance
    // (rod_len + hand_tip_pts) above the grip (negative y on screen).
    let dy = -(rod_len + hand_tip_pts);
    let len = (tip_off_x * tip_off_x + dy * dy).sqrt().max(f32::EPSILON);
    Pt::new(tip_off_x / len, dy / len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a synthetic asset: a 40×100 block ("hand") on rows 10..50
    /// centred at x, then a 10-px-wide rod on rows 50..99 at rod_x.
    fn synthetic_alpha(
        hand_top: u32,
        hand_bottom: u32,
        hand_left: u32,
        hand_right: u32,
        rod_top: u32,
        rod_bottom: u32,
        rod_left: u32,
        rod_right: u32,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let mut a = vec![0u8; (w * h) as usize];
        for y in hand_top..hand_bottom {
            for x in hand_left..hand_right {
                a[(y * w + x) as usize] = 255;
            }
        }
        for y in rod_top..rod_bottom {
            for x in rod_left..rod_right {
                a[(y * w + x) as usize] = 255;
            }
        }
        a
    }

    #[test]
    fn measures_a_simple_hand_and_rod() {
        // w=40, h=100. Hand rows 10..40, columns 10..30 inclusive.
        // Rod rows 40..90, columns 19..20. (Ranges are end-exclusive.)
        let a = synthetic_alpha(10, 40, 10, 31, 40, 90, 19, 21, 40, 100);
        let m = measure_alpha(&a, 40, 100).expect("should measure");
        assert_eq!(m.tip, 10.0 / 100.0, "top row");
        // fist: first row with count > 0.6·maxW → maxW = 21 (hand rows),
        // every hand row has count 21 > 12.6 → fist = 10.
        // wrist: first row after fist with count < 7.35 → row 40 (rod, 2 px).
        assert_eq!(m.wrist, 40.0 / 100.0, "wrist row");
        // No handle row exists in this synthetic profile → rodEnd is
        // the last non-empty row (89), 1:1 with the reference.
        assert!((m.rod_end - 89.0 / 100.0).abs() < 1e-6, "rod end {}", m.rod_end);
        assert!((m.hand_top - (10.0 / 100.0)).abs() < 0.01, "hand top {}", m.hand_top);
        assert!((m.rod_x - 20.0 / 40.0).abs() < 0.02, "rod x {}", m.rod_x);
        assert!((m.hand_min_x - 10.0 / 40.0).abs() < 0.001, "hand min x");
        assert!((m.hand_max_x - 30.0 / 40.0).abs() < 0.001, "hand max x");
        assert!((m.aspect - 40.0 / 100.0).abs() < 0.001, "aspect");
    }

    #[test]
    fn empty_image_fails() {
        let a = vec![0u8; 16 * 16];
        assert!(measure_alpha(&a, 16, 16).is_none());
    }

    #[test]
    fn hand_only_block_measures_degenerate_rod() {
        // A solid block on rows 10..90: the wrist is the first empty
        // row (90), the rod region is empty → rodEnd falls back to the
        // last filled row (89). 1:1 with the reference (no extra
        // guard, no panic).
        let a = synthetic_alpha(10, 90, 10, 30, 90, 90, 0, 0, 40, 100);
        let m = measure_alpha(&a, 40, 100).expect("should measure");
        assert!((m.wrist - 90.0 / 100.0).abs() < 1e-6, "wrist {}", m.wrist);
        assert!((m.rod_end - 89.0 / 100.0).abs() < 1e-6, "rod end {}", m.rod_end);
    }

    #[test]
    fn row_ranges_cover_the_image_once() {
        let a = synthetic_alpha(10, 40, 10, 30, 40, 90, 19, 21, 40, 100);
        let m = measure_alpha(&a, 40, 100).unwrap();
        let (ht, hw) = hand_row_range(&m);
        let (rt, rb) = rod_row_range(&m);
        assert!(ht <= hw);
        assert!(rt <= hw, "rod starts at/before wrist");
        assert!(rb <= m.h);
    }
}
