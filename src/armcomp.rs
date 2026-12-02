//! Shared CPU compositor for the arm (rod + hand strips) and its
//! drop shadow.
//!
//! This is the fast path that replaces the eight per-frame GDI+
//! `GdipDrawImageRectRectI` resamples (2 arm + 6 shadow), which measured
//! at ~90–150 ms/frame on the user's machine. Both renderers now
//! composite the arm through this one function, so the two modes stay
//! bit-identical for the arm:
//!
//! - **GDI+ overlay** (`render::draw_frame`) composites into the
//!   transparent layered-window DIB after the ink, before the laser.
//! - **D2D capture** (`capture::composite_arm`) composites into the
//!   captured-desktop DIB (opaque).
//!
//! # Pixel format and blending
//!
//! The source is the decoded hand PNG sampled by
//! [`HandImage::argb_pixels`](crate::gdiplus::HandImage::argb_pixels) —
//! **premultiplied** `0xAARRGGBB`, row-major, row 0 = top (GDI+'s
//! canonical 32bpp format). The destination DIB is 32bpp top-down and
//! GDI+ also writes it premultiplied (probed: a 0x80 red fill lands as
//! `0x80800000`), so both sides use the same convention and the blend is
//! the standard premultiplied Porter–Duff **over**:
//!
//! ```text
//! out_a = dst_a + src_a·(1 − dst_a)
//! out_c = src_c_pm + dst_c·(1 − src_a)      (per premultiplied channel)
//! ```
//!
//! On the capture mode's opaque destination (`dst_a = 1`) this reduces
//! exactly to the previous `dst·(1−α) + src` formula, so capture output
//! is unchanged; on the transparent overlay it composites correctly over
//! the GDI+ ink and leaves transparency where the arm is not drawn.
//!
//! The shadow is the reference CALayer shadow approximated by three
//! silhouette passes (weights 4/2/2 at offsets 0 / ±0.5·radius along the
//! screen-frame shadow direction `(lift·0.6, lift)`), per-pass opacity
//! `opacity·weight/8`, RGB forced to black — so each pass only lifts the
//! destination's alpha / darkens it.
//!
//! # Cost
//!
//! The inner loop is incremental: screen→local coordinates step by the
//! constants `(c, −s)` (x) and `(s, c)` (y), and the source UV steps by
//! precomputed constants, so a pixel costs one 2×2 bilinear gather and
//! the 4-channel blend — no per-pixel trig or division.

use crate::armview::Pose;
use crate::measure::HandMetrics;

/// Composite the full arm (shadow passes, then rod + hand) into the DIB.
///
/// `dib` is the 32bpp top-down `fw`×`fh` frame (byte order B,G,R,A, row 0
/// = top); `pixels` the premultiplied hand pixels (`iw × ih`); `pose` /
/// `metrics` the current pose and measured geometry; `show_shadow`
/// enables the three silhouette passes.
pub fn composite_arm(
    dib: *mut u8,
    fw: u32,
    fh: u32,
    pixels: &[u32],
    iw: u32,
    ih: u32,
    pose: &Pose,
    metrics: &HandMetrics,
    show_shadow: bool,
) {
    if pixels.is_empty() {
        return;
    }
    // Source rows from the measured (normalized) geometry.
    let wrist_row = (metrics.wrist * ih as f32) as i32;
    let rod_row = (metrics.rod_end * ih as f32) as i32;
    let hand_top_row = (metrics.hand_top * ih as f32) as i32;
    // Pose matrix: rotate about the grip, rod axis shifted by
    // `rod_shift` — translate(grip) · rotate · translate(rod_shift).
    let c = pose.rotation.cos();
    let s = pose.rotation.sin();
    let base_m31 = pose.grip.x + c * pose.rod_shift;
    let base_m32 = pose.grip.y + s * pose.rod_shift;
    let half_w = -pose.width_pts / 2.0;
    let rod_dst = (half_w, -pose.rod_len, -half_w, 0.0);
    let rod_src = (0.0, wrist_row as f32, iw as f32, rod_row as f32);
    let hand_dst = (
        half_w,
        -pose.rod_len - pose.hand_pts,
        -half_w,
        -pose.rod_len,
    );
    let hand_src = (0.0, hand_top_row as f32, iw as f32, wrist_row as f32);

    // Shadow first so the arm strips sit on top (reference layer order).
    if show_shadow {
        let sx = pose.lift * 0.6;
        let sy = pose.lift;
        let len = (sx * sx + sy * sy).sqrt();
        let (ux, uy) = if len > 0.0 { (sx / len, sy / len) } else { (0.0, 1.0) };
        let radius = 1.0_f32.max(pose.lift * 0.35) + 5.0 * pose.press;
        let opacity = 0.26 + 0.02 * pose.press;
        let half = radius * 0.5;
        for &(weight, t) in &[(4.0_f32, 0.0_f32), (2.0_f32, half), (2.0_f32, -half)] {
            let m31 = base_m31 + sx + t * ux;
            let m32 = base_m32 + sy + t * uy;
            let pass_opacity = opacity * weight / 8.0;
            if rod_row > wrist_row {
                composite_strip(dib, fw, fh, pixels, iw, ih, c, s, m31, m32, rod_dst, rod_src, pass_opacity, true);
            }
            if wrist_row > hand_top_row {
                composite_strip(dib, fw, fh, pixels, iw, ih, c, s, m31, m32, hand_dst, hand_src, pass_opacity, true);
            }
        }
    }

    // The arm itself (premultiplied hand pixels, full opacity).
    if rod_row > wrist_row {
        composite_strip(dib, fw, fh, pixels, iw, ih, c, s, base_m31, base_m32, rod_dst, rod_src, 1.0, false);
    }
    if wrist_row > hand_top_row {
        composite_strip(dib, fw, fh, pixels, iw, ih, c, s, base_m31, base_m32, hand_dst, hand_src, 1.0, false);
    }
}

/// Composite one rotated strip of the hand PNG into the DIB with the
/// premultiplied-over blend. See the module docs for the maths.
fn composite_strip(
    dib: *mut u8,
    fw: u32,
    fh: u32,
    pixels: &[u32],
    iw: u32,
    ih: u32,
    c: f32,
    s: f32,
    m31: f32,
    m32: f32,
    dst: (f32, f32, f32, f32),
    src: (f32, f32, f32, f32),
    opacity: f32,
    silhouette: bool,
) {
    let dw = dst.2 - dst.0;
    let dh = dst.3 - dst.1;
    if dw <= 0.0 || dh <= 0.0 || pixels.is_empty() {
        return;
    }
    // Screen-space bounding box of the transformed destination rect.
    let mut minx = f32::MAX;
    let mut miny = f32::MAX;
    let mut maxx = f32::MIN;
    let mut maxy = f32::MIN;
    for &(x, y) in &[(dst.0, dst.1), (dst.2, dst.1), (dst.2, dst.3), (dst.0, dst.3)] {
        let px = c * x - s * y + m31;
        let py = s * x + c * y + m32;
        if px < minx { minx = px; }
        if px > maxx { maxx = px; }
        if py < miny { miny = py; }
        if py > maxy { maxy = py; }
    }
    let x_first = minx.floor() as i32;
    let x_last = maxx.ceil() as i32;
    let y_first = miny.floor() as i32;
    let y_last = maxy.ceil() as i32;
    let xf = x_first.max(0);
    let xl = x_last.min(fw as i32);
    let yf = y_first.max(0);
    let yl = y_last.min(fh as i32);
    if xl <= xf || yl <= yf {
        return;
    }
    let ku = (src.2 - src.0) / dw;
    let kv = (src.3 - src.1) / dh;
    // Per-pixel increments of local coords (x: (c,−s), y: (s,c)) and of
    // the source UV (scaled by the destination→source ratio).
    let du_dx = c * ku;
    let dv_dx = -s * kv;

    unsafe {
        for sy in yf..yl {
            // Recompute this row's base from the integer pixel coords
            // (no drift), then step across the row incrementally.
            let dy = sy as f32 + 0.5 - m32;
            let dx0 = xf as f32 + 0.5 - m31;
            let mut lx = c * dx0 + s * dy;
            let mut ly = -s * dx0 + c * dy;
            let mut u = src.0 + (lx - dst.0) * ku;
            let mut v = src.1 + (ly - dst.1) * kv;
            for sx in xf..xl {
                let in_dst = (dst.0..dst.2).contains(&lx) && (dst.1..dst.3).contains(&ly);
                if in_dst {
                    let (a, r, g, b) = sample_premult(pixels, iw, ih, u, v);
                    let sa = a * opacity;
                    if sa > 0.004 {
                        let (sr, sg, sb) = if silhouette { (0.0, 0.0, 0.0) } else { (r, g, b) };
                        let idx = ((sy as usize) * (fw as usize) + sx as usize) * 4;
                        let om = 1.0 - sa;
                        let da = *dib.add(idx + 3) as f32;
                        // Premultiplied "over": out = src + dst·(1 − src_a).
                        *dib.add(idx) = clamp_u8(sb * 255.0 + *dib.add(idx) as f32 * om);
                        *dib.add(idx + 1) = clamp_u8(sg * 255.0 + *dib.add(idx + 1) as f32 * om);
                        *dib.add(idx + 2) = clamp_u8(sr * 255.0 + *dib.add(idx + 2) as f32 * om);
                        *dib.add(idx + 3) = clamp_u8(da + (255.0 - da) * sa);
                    }
                }
                lx += c;
                ly -= s;
                u += du_dx;
                v += dv_dx;
            }
        }
    }
}

/// Bilinear sample of the premultiplied hand pixels at (u, v) (bitmap
/// coordinates, row 0 = top). Returns (a, r, g, b), all premultiplied in
/// 0..=1. Edge pixels clamp (the strip is stretched to fill, so the UVs
/// stay within the source rect in practice).
fn sample_premult(pixels: &[u32], iw: u32, ih: u32, u: f32, v: f32) -> (f32, f32, f32, f32) {
    let x0 = u.floor() as i32;
    let y0 = v.floor() as i32;
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;
    let at = |x: i32, y: i32| {
        let x = x.clamp(0, iw as i32 - 1);
        let y = y.clamp(0, ih as i32 - 1);
        pixels[(y as usize) * (iw as usize) + x as usize]
    };
    let p00 = at(x0, y0);
    let p10 = at(x0 + 1, y0);
    let p01 = at(x0, y0 + 1);
    let p11 = at(x0 + 1, y0 + 1);
    let mut out = [0.0_f32; 4];
    for k in 0..4 {
        let sh = 24 - 8 * k;
        let ch = |p: u32| ((p >> sh) & 0xFF) as f32;
        let top = ch(p00) * (1.0 - fx) + ch(p10) * fx;
        let bot = ch(p01) * (1.0 - fx) + ch(p11) * fx;
        out[k] = (top * (1.0 - fy) + bot * fy) / 255.0;
    }
    (out[0], out[1], out[2], out[3])
}

/// Round-and-clamp an f32 into a u8.
pub(crate) fn clamp_u8(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v.round() as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Pt;

    /// A 4×4 hand where every pixel is a semi-opaque premultiplied red
    /// (A=0x80, R=0x80, G=0, B=0). Compositing over an opaque white
    /// background at full opacity must darken the covered pixels and
    /// leave uncovered pixels untouched.
    #[test]
    fn opaque_blend_matches_reference_formula() {
        // A=0x80, R=0x80, G=0, B=0 (valid premultiplied: R ≤ A).
        let pixels: Vec<u32> = vec![0x80800000; 4 * 4];
        // 16×16 canvas, opaque white everywhere.
        let mut dib = vec![0xFFu8; 16 * 16 * 4];
        // Identity-ish pose: rod fills rows [2,4) of the source into a
        // 2×2 screen box at local (-1,-2)..(1,0); grip at (8,10).
        let metrics = HandMetrics {
            w: 4, h: 4,
            hand_top: 0.0,
            tip: 0.0,
            wrist: 0.5,
            rod_end: 1.0,
            tip_x: 0.5,
            rod_x: 0.5,
            hand_min_x: 0.0,
            hand_max_x: 1.0,
            aspect: 1.0,
        };
        let pose = Pose {
            grip: Pt::new(8.0, 10.0),
            rotation: 0.0,
            rod_len: 2.0,
            hand_pts: 2.0,
            width_pts: 2.0,
            press: 0.0,
            lift: 0.0,
            tip_off_x: 0.0,
            hand_tip_pts: 2.0,
            rod_shift: 0.0,
        };
        composite_arm(dib.as_mut_ptr(), 16, 16, &pixels, 4, 4, &pose, &metrics, false);

        // Covered pixels: opaque white (255,255,255) composited with
        // premult red (a = 128/255, R_pm = 128/255) → out_a = 255,
        // out_r = 128/255·255 + 255·(1−128/255) = 255, and
        // g/b = 255·(1−128/255) = 127.
        let covered = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 16 + x) * 4;
            [dib[i], dib[i + 1], dib[i + 2], dib[i + 3]]
        };
        // The rod occupies local y∈[-2,0) → screen y∈[8,10) → rows 8,9;
        // local x∈[-1,1) → screen x∈[7,9) → cols 7,8.
        let px = covered(7, 8);
        assert_eq!(px[3], 255, "alpha stays opaque on opaque dst");
        assert_eq!(px[2], 255, "red channel");
        assert_eq!(px[0], 127, "blue: white darkened by premult red");
        assert_eq!(px[1], 127, "green: white darkened by premult red");
        // An uncovered pixel is untouched (still white).
        assert_eq!(covered(0, 0), [255, 255, 255, 255]);
    }

    /// Over a fully transparent destination the arm writes straight
    /// premultiplied values and leaves untouched pixels at 0.
    #[test]
    fn transparent_dst_passthrough() {
        // A=0x80, R=0x80 (valid premultiplied red: R ≤ A).
        let pixels: Vec<u32> = vec![0x80800000; 4 * 4];
        let mut dib = vec![0u8; 16 * 16 * 4];
        let metrics = HandMetrics {
            w: 4, h: 4,
            hand_top: 0.0, tip: 0.0, wrist: 0.5, rod_end: 1.0,
            tip_x: 0.5, rod_x: 0.5, hand_min_x: 0.0, hand_max_x: 1.0, aspect: 1.0,
        };
        let pose = Pose {
            grip: Pt::new(8.0, 10.0), rotation: 0.0, rod_len: 2.0, hand_pts: 2.0,
            width_pts: 2.0, press: 0.0, lift: 0.0, tip_off_x: 0.0, hand_tip_pts: 2.0,
            rod_shift: 0.0,
        };
        composite_arm(dib.as_mut_ptr(), 16, 16, &pixels, 4, 4, &pose, &metrics, false);
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 16 + x) * 4;
            [dib[i], dib[i + 1], dib[i + 2], dib[i + 3]]
        };
        // Covered pixel: premultiplied red (B=0, G=0, R=128, A=128).
        assert_eq!(px(7, 8), [0, 0, 128, 128]);
        // Uncovered stays fully transparent.
        assert_eq!(px(0, 0), [0, 0, 0, 0]);
    }

    /// Regression (white-fringe fix, v0.10.0): a nearly-transparent
    /// white-fringe pixel as produced by the fixed
    /// `HandImage::argb_pixels` (A=4, premultiplied RGB=4) must not
    /// inject a visible white ring over a dark background. Before the
    /// fix the same PNG byte (A=4, straight R=G=B=255) fed this same
    /// compositor and brightened the edge by ~100 per channel.
    #[test]
    fn white_fringe_pixel_is_invisible() {
        // Source 4×4: one fringe pixel (A=4, premult RGB=4) at (1,0),
        // the rest fully transparent. With this pose the hand strip
        // samples source rows 0–1 into screen rows 6–7, cols 7–8, so
        // the fringe lands on screen pixel (7,6) with a 0.5 bilinear
        // weight (u=1.0, v=0.5).
        let pixels: Vec<u32> = vec![0x00000000, 0x04040404, 0x00000000, 0x00000000,
                                    0x00000000, 0x00000000, 0x00000000, 0x00000000,
                                    0x00000000, 0x00000000, 0x00000000, 0x00000000,
                                    0x00000000, 0x00000000, 0x00000000, 0x00000000];
        let mut dib = vec![0u8; 16 * 16 * 4]; // fully transparent dst
        let metrics = HandMetrics {
            w: 4, h: 4,
            hand_top: 0.0, tip: 0.0, wrist: 0.5, rod_end: 1.0,
            tip_x: 0.5, rod_x: 0.5, hand_min_x: 0.0, hand_max_x: 1.0, aspect: 1.0,
        };
        let pose = Pose {
            grip: Pt::new(8.0, 10.0), rotation: 0.0, rod_len: 2.0, hand_pts: 2.0,
            width_pts: 2.0, press: 0.0, lift: 0.0, tip_off_x: 0.0,
            hand_tip_pts: 2.0, rod_shift: 0.0,
        };
        composite_arm(dib.as_mut_ptr(), 16, 16, &pixels, 4, 4, &pose, &metrics, false);
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 16 + x) * 4;
            [dib[i], dib[i + 1], dib[i + 2], dib[i + 3]]
        };
        // Weighted contribution: alpha 4·0.5/255 → 2, colour 4·0.5 → 2.
        assert_eq!(px(7, 6), [2, 2, 2, 2], "fringe lands faintly, not white");
        // Neighbours stay at zero; a straight-value regression (RGB=255)
        // would give ~127 per channel.
        assert_eq!(px(8, 6), [0, 0, 0, 0]);
        assert_eq!(px(7, 7), [0, 0, 0, 0]);
        assert_eq!(px(0, 0), [0, 0, 0, 0], "uncovered untouched");
    }
}
