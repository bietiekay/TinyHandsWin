//! Per-frame overlay rendering — ink strokes, the arm (hand + rod from
//! one asset), and the laser dot.
//!
//! 1:1 with the reference `ArmView` layer tree (ink layer → arm group →
//! laser dot):
//!
//! - **Ink**: every frozen stroke (with its current fade alpha, skipped
//!   once it drops to ≤ 0.02) plus the active stroke, drawn as GDI+
//!   paths built from `ink::smooth_path` (cubic segments + final
//!   line). The reference's small stroke shadow (black, opacity 0.18,
//!   offset (1, −1.5) in y-up layer space) is drawn first as a second
//!   path with every point offset by (1.0, +1.5) screen px, stroked
//!   with pen colour `0x2E000000` at the ink width; then the real
//!   stroke with pen colour `((alpha·255) << 24) | color`, round
//!   caps/joins.
//! - **Arm** (only when the pointer is visible and pose, hand image
//!   and hand metrics are all present): two
//!   `draw_image_rect_rect_i` calls from the single asset — the rod
//!   strip (source rows `[wrist, rod_end)`, destination stretched to
//!   `width_pts × rod_len`) and the hand strip (source rows
//!   `[hand_top, wrist)`, destination `width_pts × hand_pts` directly
//!   above the rod), under the world transform
//!   `translate(grip) · rotate(rotation) · translate(rod_shift)` in
//!   arm-local coordinates where the rod axis is at x = 0, the grip is
//!   at the origin, and up (toward the tip) is −y. The rotation is
//!   applied in GDI+ degrees (`pose.rotation · 180/PI`); positive
//!   angles rotate clockwise on screen, matching the screen-frame
//!   pose math in `armview.rs`.
//! - **Laser** (laser style, only when the pointer is visible): red
//!   glow — 3 concentric passes at alpha ≈ 0.10/0.25/0.55 (bytes
//!   0x1A/0x40/0x8C) in the laser red, radii `r·(2.2 + press)`,
//!   `r·1.6`, `r·1.2` — then the solid laser-red circle of radius
//!   `r`, then the core `#FFDBD1` at 0.95 alpha, radius `0.45·r`, all
//!   centred on the cursor.
//!
//! - **Arm shadow** (only with `show_shadow` and a visible arm,
//!   reference `ArmView` CALayer shadow on the rod/hand layers): the
//!   same rod+hand strips as black silhouettes, offset in screen space
//!   by `(lift·0.6, +lift)` (reference y-up `(lift·0.6, −lift)`),
//!   Gaussian blur radius `max(1, lift·0.35) + 5·press`, opacity
//!   `0.26 + 0.02·press`. The blur is approximated by 3 silhouette
//!   passes at 0 / ±0.5·radius along the shadow direction with
//!   weights 4/2/2 (per-pass alpha = opacity·weight/8, the same
//!   pattern as the laser glow), via a `GpImageAttributes` silhouette
//!   colour matrix (R=G=B=0, A' = k·A). The shadow is drawn before the
//!   arm strips, so the arm sits on top of it (reference layer order:
//!   ink → shadow → arm → laser).
//!
//! Drawing goes through the `crate::gdiplus` wrappers (pens, paths,
//! matrices, state save/restore, image attributes). GDI+ failures
//! degrade gracefully: a failed sub-draw is skipped (the overlay keeps
//! rendering the next frame).
//!
//! The `g` parameter is the per-frame raw `*mut GpGraphics` handle
//! owned by the caller (overlay or render-test canvas); all wrappers
//! take it by value (pointers are `Copy`).

use windows::Win32::Graphics::GdiPlus::{
    GpGraphics, GpImage, GpPath, InterpolationModeHighQualityBicubic, SmoothingModeAntiAlias,
};

use crate::armview::{LASER_CORE_FRAC, LaserPose, Pose};
use crate::gdiplus::{self, HandImage};
use crate::ink::{self, Ink, SmoothPath};
use crate::log;
use crate::measure::HandMetrics;
use crate::styles;
use crate::types::Pt;

/// Everything `draw_frame` needs for one frame.
pub struct FrameState<'a> {
    /// Ink state (frozen strokes + active stroke).
    pub ink: &'a Ink,
    /// Monotonic seconds (fade clock).
    pub now: f64,
    /// Pointer currently hidden (interact / passthrough hover)?
    /// Nothing arm/laser-related is drawn when true.
    pub pointer_hidden: bool,
    /// Current hand pose (`None` while hidden or when the last pose
    /// did not change — the renderer keeps the last drawn pose state in
    /// the app; this is only `Some` when the app wants a new pose drawn,
    /// but the renderer must draw `None` as "no arm" unless the app
    /// supplies `last_pose` — see contract in app.rs).
    ///
    /// CONTRACT: `app.rs` always supplies the current pose here
    /// (`Option<Pose>` = `None` when the pointer is hidden).
    pub pose: Option<Pose>,
    /// Decoded hand asset (only `Some` together with `hand_metrics`).
    pub hand_image: Option<&'a HandImage>,
    /// Measured geometry of the hand asset.
    pub hand_metrics: Option<&'a HandMetrics>,
    /// Laser pose (laser style only).
    pub laser: Option<LaserPose>,
    /// Arm-shadow toggle (setting stored; v1 renders without the
    /// reference CALayer shadow — documented).
    pub show_shadow: bool,
}

/// Render one frame into `g` (device space, top-left origin).
pub fn draw_frame(g: *mut GpGraphics, frame: &FrameState) {
    // Anti-aliasing for the ink paths and the laser discs (set once).
    let _ = gdiplus::set_smoothing_mode(g, SmoothingModeAntiAlias);
    // The ink layer is always rendered (the reference keeps the ink
    // sibling of the hidden arm group).
    let _ = draw_ink(g, frame);
    if !frame.pointer_hidden {
        let _ = draw_arm(g, frame);
        let _ = draw_laser(g, frame);
    }
}

/// One GDI+ path from a smoothed ink path, optionally offset by
/// `(ox, oy)` (the shadow copy uses (1.0, +1.5) screen px).
fn build_path(sp: &SmoothPath, ox: f32, oy: f32) -> std::io::Result<*mut GpPath> {
    let path = gdiplus::create_path()?;
    for c in &sp.cubics {
        gdiplus::add_path_bezier(
            path,
            c.p0.x + ox,
            c.p0.y + oy,
            c.c1.x + ox,
            c.c1.y + oy,
            c.c2.x + ox,
            c.c2.y + oy,
            c.p1.x + ox,
            c.p1.y + oy,
        )?;
    }
    if let Some(end) = sp.line_end {
        let from = sp.cubics.last().map_or(sp.start, |c| c.p1);
        // A single point is a degenerate zero-length line: the round
        // line cap renders the visible dot (reference `addLine(to:
        // first)`).
        if sp.cubics.is_empty() || from != end {
            gdiplus::add_path_line(
                path,
                from.x + ox,
                from.y + oy,
                end.x + ox,
                end.y + oy,
            )?;
        }
    }
    Ok(path)
}

/// The ink layer: every visible frozen stroke, then the active one.
///
/// `pub` so the capture mode can render the ink into its background
/// DIB (same code path, different DC — see `capture::composite_ink_dib`).
pub fn draw_ink(g: *mut GpGraphics, frame: &FrameState) -> std::io::Result<()> {
    let ink = frame.ink;
    for stroke in ink.strokes() {
        let alpha = stroke.alpha(frame.now);
        if alpha > 0.02 {
            let _ = draw_stroke(g, &stroke.points, ink.color, ink.width, alpha);
        }
    }
    if let Some(points) = ink.active_points() {
        let _ = draw_stroke(g, points, ink.color, ink.width, 1.0);
    }
    Ok(())
}

/// One stroke: the shadow copy first, then the coloured path.
fn draw_stroke(
    g: *mut GpGraphics,
    points: &[Pt],
    color: u32,
    width: f32,
    alpha: f32,
) -> std::io::Result<()> {
    let Some(sp) = ink::smooth_path(points) else {
        return Ok(());
    };
    // Shadow pass (reference CALayer shadow: black, opacity 0.18,
    // offset (1, −1.5) y-up → (1, +1.5) screen px).
    let shadow = build_path(&sp, 1.0, 1.5)?;
    let shadow_pen = gdiplus::create_round_pen(0x2E00_0000, width)?;
    gdiplus::draw_path(g, shadow_pen, shadow)?;
    let _ = gdiplus::delete_pen(shadow_pen);
    let _ = gdiplus::delete_path(shadow);
    // Colour pass (the stroke alpha goes into the ARGB byte).
    let color_argb = (((alpha.clamp(0.0, 1.0) * 255.0) as u32) << 24)
        | (color & 0x00_FFFF_FFFF);
    let path = build_path(&sp, 0.0, 0.0)?;
    let pen = gdiplus::create_round_pen(color_argb, width)?;
    gdiplus::draw_path(g, pen, path)?;
    let _ = gdiplus::delete_pen(pen);
    let _ = gdiplus::delete_path(path);
    Ok(())
}

/// The arm: rod strip + hand strip under
/// `translate(grip) · rotate(rotation) · translate(rod_shift)`.
fn draw_arm(g: *mut GpGraphics, frame: &FrameState) -> std::io::Result<()> {
    let (Some(pose), Some(hand_image), Some(metrics)) =
        (frame.pose, frame.hand_image, frame.hand_metrics)
    else {
        // Diagnostic (once per process): a skipped arm is the usual
        // cause of an "invisible hand" report.
        static SKIP_LOGGED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !SKIP_LOGGED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            log::log(&format!(
                "draw_arm skipped: pose={} hand_image={} hand_metrics={}",
                frame.pose.is_some(),
                frame.hand_image.is_some(),
                frame.hand_metrics.is_some()
            ));
        }
        return Ok(());
    };
    let (iw, ih) = hand_image.size();
    // Source rows from the measured (normalized) geometry.
    let wrist_row = (metrics.wrist * ih as f32) as i32;
    let rod_row = (metrics.rod_end * ih as f32) as i32;
    let hand_top_row = (metrics.hand_top * ih as f32) as i32;
    let image = hand_image.image();

    // The wrapper translate/rotate calls PREPEND (see
    // gdiplus::MATRIX_ORDER_PREPEND — the `windows` crate's
    // `MatrixOrderPrepend` is swapped relative to the GDI+ ABI), so
    // the call order (rod shift → rotation → grip) composes to
    // translate(grip) · rotate · translate(rod_shift).
    let m = gdiplus::create_matrix()?;
    gdiplus::translate_matrix(m, pose.rod_shift, 0.0)?;
    gdiplus::rotate_matrix(m, pose.rotation * 180.0 / std::f32::consts::PI)?;
    gdiplus::translate_matrix(m, pose.grip.x, pose.grip.y)?;
    let state = gdiplus::save_state(g)?;
    gdiplus::set_world_transform(g, m)?;
    gdiplus::set_interpolation_mode(g, InterpolationModeHighQualityBicubic)?;
    // Arm shadow (reference CALayer shadow on the rod/hand layers):
    // silhouette passes first, so the arm strips drawn below sit on
    // top of the shadow.
    if frame.show_shadow {
        draw_arm_shadow(g, image, pose, iw as i32, wrist_row, rod_row, hand_top_row)?;
    }
    let half_w = (-pose.width_pts / 2.0) as i32;
    // Rod strip: source rows [wrist, rod_end) stretched to
    // width_pts × rod_len, the grip at the local origin.
    if rod_row > wrist_row {
        gdiplus::draw_image_rect_rect_i(
            g,
            image,
            half_w,
            (-pose.rod_len) as i32,
            pose.width_pts as i32,
            pose.rod_len as i32,
            0,
            wrist_row,
            iw as i32,
            rod_row - wrist_row,
        )?;
    }
    // Hand strip: source rows [hand_top, wrist) directly above the
    // rod (drawn after the rod so the hand sits on top, reference
    // sublayer order).
    if wrist_row > hand_top_row {
        gdiplus::draw_image_rect_rect_i(
            g,
            image,
            half_w,
            (-pose.rod_len - pose.hand_pts) as i32,
            pose.width_pts as i32,
            pose.hand_pts as i32,
            0,
            hand_top_row,
            iw as i32,
            wrist_row - hand_top_row,
        )?;
    }
    let _ = gdiplus::restore_state(g, state);
    let _ = gdiplus::delete_matrix(m);
    Ok(())
}

/// The arm shadow (reference `ArmView` CALayer shadow): black
/// silhouette copies of the rod+hand strips.
///
/// Reference spec (`ArmView.swift`): screen-frame offset
/// `(lift·0.6, −lift)` in y-up → `(lift·0.6, +lift)` in our y-down
/// screen frame (right + down on screen), blur radius
/// `max(1, lift·0.35) + 5·press`, opacity `0.26 + 0.02·press`. The
/// Gaussian blur is approximated by 3 silhouette passes at
/// 0 / ±0.5·radius along the shadow direction with weights 4/2/2 —
/// per-pass alpha is `opacity·weight/8`, which sums to the reference
/// opacity (the same pattern as the laser glow passes).
///
/// All geometry is in arm-local coordinates under the caller's world
/// transform (`translate(grip) · rotate(rotation) · translate(rod_shift)`);
/// the screen-frame values are rotated back into local space with
/// R(−θ) (θ = `pose.rotation`, GDI+ y-down convention: positive =
/// clockwise).
fn draw_arm_shadow(
    g: *mut GpGraphics,
    image: *mut GpImage,
    pose: Pose,
    iw: i32,
    wrist_row: i32,
    rod_row: i32,
    hand_top_row: i32,
) -> std::io::Result<()> {
    let sx = pose.lift * 0.6;
    let sy = pose.lift;
    // Shadow direction (unit, screen frame); degenerate lift falls
    // back to straight-down.
    let len = (sx * sx + sy * sy).sqrt();
    let (ux, uy) = if len > 0.0 { (sx / len, sy / len) } else { (0.0, 1.0) };
    let th = pose.rotation;
    // R(−θ) in the y-down frame maps a screen-frame vector into the
    // arm-local frame (the world transform rotates local → screen).
    let local_off_x = th.cos() * sx + th.sin() * sy;
    let local_off_y = -th.sin() * sx + th.cos() * sy;
    let dir_x = th.cos() * ux + th.sin() * uy;
    let dir_y = -th.sin() * ux + th.cos() * uy;
    let radius = 1.0_f32.max(pose.lift * 0.35) + 5.0 * pose.press;
    let opacity = 0.26 + 0.02 * pose.press;
    let half = radius * 0.5;
    let half_w = (-pose.width_pts / 2.0) as i32;
    let attrs = gdiplus::create_image_attributes()?;
    // Passes: centre (weight 4), then ±0.5·radius along the shadow
    // direction (weight 2 each).
    for (weight, t) in [(4.0_f32, 0.0_f32), (2.0_f32, half), (2.0_f32, -half)] {
        gdiplus::set_silhouette_color_matrix(attrs, opacity * weight / 8.0)?;
        let ox = (local_off_x + dir_x * t) as i32;
        let oy = (local_off_y + dir_y * t) as i32;
        // Rod strip (same source rect as the arm's rod draw).
        if rod_row > wrist_row {
            gdiplus::draw_image_rect_rect_i_attributes(
                g,
                image,
                attrs,
                half_w + ox,
                (-pose.rod_len) as i32 + oy,
                pose.width_pts as i32,
                pose.rod_len as i32,
                0,
                wrist_row,
                iw,
                rod_row - wrist_row,
            )?;
        }
        // Hand strip (same source rect as the arm's hand draw).
        if wrist_row > hand_top_row {
            gdiplus::draw_image_rect_rect_i_attributes(
                g,
                image,
                attrs,
                half_w + ox,
                (-pose.rod_len - pose.hand_pts) as i32 + oy,
                pose.width_pts as i32,
                pose.hand_pts as i32,
                0,
                hand_top_row,
                iw,
                wrist_row - hand_top_row,
            )?;
        }
    }
    gdiplus::delete_image_attributes(attrs);
    Ok(())
}

/// The laser dot: glow passes (outer → inner), solid disc, core.
fn draw_laser(g: *mut GpGraphics, frame: &FrameState) -> std::io::Result<()> {
    let Some(laser) = frame.laser else {
        return Ok(());
    };
    let press = frame.pose.map(|p| p.press).unwrap_or(0.0);
    let r = laser.r;
    let red = styles::INK_RED;
    // The reference CALayer glow (red, radius r·(2.2 + press),
    // opacity 1) is approximated by concentric semi-transparent discs.
    for (alpha_byte, radius) in [
        (0x1A, r * (2.2 + press)),
        (0x40, r * 1.6),
        (0x8C, r * 1.2),
    ] {
        let fill = gdiplus::create_solid_fill((alpha_byte << 24) | red)?;
        gdiplus::fill_ellipse(
            g,
            fill,
            laser.x - radius,
            laser.y - radius,
            2.0 * radius,
            2.0 * radius,
        )?;
        let _ = gdiplus::delete_solid_fill(fill);
    }
    // Solid disc.
    let fill = gdiplus::create_solid_fill((0xFF << 24) | red)?;
    gdiplus::fill_ellipse(g, fill, laser.x - r, laser.y - r, 2.0 * r, 2.0 * r)?;
    let _ = gdiplus::delete_solid_fill(fill);
    // Core #FFDBD1 at 0.95 alpha (reference `dotCore`).
    let core = ((styles::LASER_CORE_ALPHA * 255.0) as u32) << 24
        | styles::LASER_CORE;
    let cr = r * LASER_CORE_FRAC;
    let fill = gdiplus::create_solid_fill(core)?;
    gdiplus::fill_ellipse(g, fill, laser.x - cr, laser.y - cr, 2.0 * cr, 2.0 * cr)?;
    let _ = gdiplus::delete_solid_fill(fill);
    Ok(())
}
