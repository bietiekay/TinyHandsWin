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
//!   and hand metrics are all present): the rod + hand strips and the
//!   3-pass shadow silhouette are composited **on the CPU** by
//!   [`crate::armcomp::composite_arm`] directly into the frame DIB —
//!   a bilinear resample of the decoded hand asset (cached per image
//!   in [`rcache::RenderCache`]). Both render modes use this one code
//!   path, so their arms are identical.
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
//!   by `(lift·0.6, +lift)` (reference y-up `(lift·0.6, −lift)`), blur
//!   radius `max(1, lift·0.35) + 5·press`, opacity `0.26 + 0.02·press`.
//!   The Gaussian blur is approximated by 3 silhouette passes at
//!   0 / ±0.5·radius along the shadow direction with weights 4/2/2
//!   (per-pass alpha = opacity·weight/8, the same pattern as the laser
//!   glow). The shadow is drawn before the arm strips, so the arm sits
//!   on top of it (reference layer order: ink → shadow → arm → laser).
//!
//! Ink and the laser are drawn with GDI+; the arm (the former cost
//! centre — 8 HQB resamples per frame) is the CPU composite above.
//! GDI+ failures degrade gracefully: a failed sub-draw is skipped (the
//! overlay keeps rendering the next frame).
//!
//! Per-frame object churn is kept out of the hot path by the app-owned
//! `rcache::RenderCache`: frozen ink strokes draw from cached `GpPath`
//! pairs (the geometry never changes — only the fade alpha, a pen
//! property), the stroke-shadow pen and the five laser brushes are
//! cached constants, and the arm is resampled from the cached decoded
//! hand pixels.
//!
//! The `g` parameter is the raw `*mut GpGraphics` handle owned by the
//! caller (overlay or render-test canvas); all wrappers take it by
//! value (pointers are `Copy`). The frame DIB (`fb`) is passed along
//! so the CPU arm composite can write straight into it.
//!
//! Profiling: with `TINYHANDS_PROFILE=1` in the environment, a
//! per-stage average (ink / arm+shadow / laser) is logged every 25
//! frames — that is how the render hot path is measured without
//! changing any behaviour.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use windows::Win32::Graphics::GdiPlus::{GpGraphics, SmoothingModeAntiAlias};

use crate::armcomp;
use crate::armview::{LASER_CORE_FRAC, LaserPose, Pose};
use crate::gdiplus::{self, Framebuffer, HandImage};
use crate::ink::{self, Ink};
use crate::log;
use crate::measure::HandMetrics;
use crate::rcache;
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
///
/// `fb` is the frame buffer the graphics object targets: the arm
/// composite writes straight into its DIB (the ink is GDI+-drawn into
/// the same DIB before the CPU composite, the laser after it).
pub fn draw_frame(
    g: *mut GpGraphics,
    frame: &FrameState,
    cache: &mut rcache::RenderCache,
    fb: &Framebuffer,
) {
    let prof = profile_enabled();
    let t0 = if prof { Some(std::time::Instant::now()) } else { None };
    // Anti-aliasing for the ink paths and the laser discs (set once).
    let _ = gdiplus::set_smoothing_mode(g, SmoothingModeAntiAlias);
    // The ink layer is always rendered (the reference keeps the ink
    // sibling of the hidden arm group).
    let _ = draw_ink(g, frame, cache);
    // Commit the ink to the DIB before the CPU arm composite reads it
    // (same pattern as the capture mode's composite_ink).
    let _ = gdiplus::flush_graphics(g);
    let t1 = if prof { Some(std::time::Instant::now()) } else { None };
    if !frame.pointer_hidden {
        draw_arm(frame, cache, fb);
        let t2 = if prof { Some(std::time::Instant::now()) } else { None };
        let _ = draw_laser(g, frame, cache);
        report_profile(t0, t1, t2, t0.is_some().then_some(std::time::Instant::now()));
    } else if prof {
        report_profile(t0, t1, None, Some(std::time::Instant::now()));
    }
}

/// `TINYHANDS_PROFILE=1` enables the per-frame stage logging below.
fn profile_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("TINYHANDS_PROFILE")
            .map(|v| !v.is_empty() && v != "0")
            .unwrap_or(false)
    })
}

static FRAME_COUNT: AtomicU64 = AtomicU64::new(0);
static INK_NS: AtomicU64 = AtomicU64::new(0);
static ARM_NS: AtomicU64 = AtomicU64::new(0);
static LASER_NS: AtomicU64 = AtomicU64::new(0);

/// Log the per-stage averages every 25 frames (profiling mode only).
fn report_profile(
    t0: Option<std::time::Instant>,
    t1: Option<std::time::Instant>,
    t2: Option<std::time::Instant>,
    t_end: Option<std::time::Instant>,
) {
    if let (Some(t0), Some(t1), Some(t_end)) = (t0, t1, t_end) {
        INK_NS.fetch_add(t1.duration_since(t0).as_nanos() as u64, Ordering::Relaxed);
        if let Some(t2) = t2 {
            ARM_NS.fetch_add(t2.duration_since(t1).as_nanos() as u64, Ordering::Relaxed);
            LASER_NS.fetch_add(t_end.duration_since(t2).as_nanos() as u64, Ordering::Relaxed);
        } else {
            ARM_NS.fetch_add(t_end.duration_since(t1).as_nanos() as u64, Ordering::Relaxed);
        }
        let n = FRAME_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        if n % 25 == 0 {
            let ms = |ns: u64| ns as f64 / n as f64 / 1e6;
            log::log(&format!(
                "prof render: frames={} ink={:.2}ms arm+shadow={:.2}ms laser={:.2}ms",
                n,
                ms(INK_NS.load(Ordering::Relaxed)),
                ms(ARM_NS.load(Ordering::Relaxed)),
                ms(LASER_NS.load(Ordering::Relaxed))
            ));
        }
    }
}

/// The ink layer: every visible frozen stroke, then the active one.
///
/// `pub` so the capture mode can render the ink into its background
/// DIB (same code path, different DC — see `capture::composite_ink`).
pub fn draw_ink(
    g: *mut GpGraphics,
    frame: &FrameState,
    cache: &mut rcache::RenderCache,
) -> std::io::Result<()> {
    let ink = frame.ink;
    // The frozen strokes whose paths stay cached this frame (their
    // cache entries are pruned afterwards — pruned strokes come back
    // never: their points allocation is gone or their fade completed).
    let mut live: Vec<rcache::StrokeKey> = Vec::new();
    for stroke in ink.strokes() {
        let alpha = stroke.alpha(frame.now);
        if alpha > 0.02 {
            let key = rcache::RenderCache::key_of(stroke);
            live.push(key);
            if let Some((main, shadow)) = cache.stroke_paths(key, &stroke.points) {
                // Shadow pass first (reference CALayer shadow), then
                // the coloured path — the same two `GdipDrawPath`
                // calls as before, from cached geometry.
                let shadow_pen = cache.shadow_pen(ink.width)?;
                let _ = gdiplus::draw_path(g, shadow_pen, shadow);
                let color_argb =
                    (((alpha.clamp(0.0, 1.0) * 255.0) as u32) << 24) | (ink.color & 0x00_FFFF_FFFF);
                let pen = gdiplus::create_round_pen(color_argb, ink.width)?;
                let _ = gdiplus::draw_path(g, pen, main);
                let _ = gdiplus::delete_pen(pen);
            }
        }
    }
    if let Some(points) = ink.active_points() {
        // The active stroke grows every frame — its paths are rebuilt
        // (the only per-frame path construction left).
        let _ = draw_stroke(g, points, ink.color, ink.width, 1.0, cache);
    }
    cache.prune_strokes(&live);
    Ok(())
}

/// One (active) stroke: the shadow copy first, then the coloured path.
/// The paths are built from `points` on every call — the active
/// stroke's geometry changes each frame (frozen strokes use the
/// cached paths in `draw_ink`).
fn draw_stroke(
    g: *mut GpGraphics,
    points: &[Pt],
    color: u32,
    width: f32,
    alpha: f32,
    cache: &mut rcache::RenderCache,
) -> std::io::Result<()> {
    let Some(sp) = ink::smooth_path(points) else {
        return Ok(());
    };
    // Shadow pass (reference CALayer shadow: black, opacity 0.18,
    // offset (1, −1.5) y-up → (1, +1.5) screen px).
    let shadow = rcache::build_gdi_path(&sp, 1.0, 1.5)?;
    let shadow_pen = cache.shadow_pen(width)?;
    let r_shadow = gdiplus::draw_path(g, shadow_pen, shadow);
    let _ = gdiplus::delete_path(shadow);
    // Colour pass (the stroke alpha goes into the ARGB byte).
    let color_argb = (((alpha.clamp(0.0, 1.0) * 255.0) as u32) << 24)
        | (color & 0x00_FFFF_FFFF);
    let path = rcache::build_gdi_path(&sp, 0.0, 0.0)?;
    let pen = gdiplus::create_round_pen(color_argb, width)?;
    let r_main = gdiplus::draw_path(g, pen, path);
    let _ = gdiplus::delete_pen(pen);
    let _ = gdiplus::delete_path(path);
    r_shadow?;
    r_main
}

/// The arm: the shadow silhouette passes, then the rod + hand strips,
/// composited straight into the frame DIB by
/// [`armcomp::composite_arm`] (the shared CPU path used by both
/// render modes). The hand pixels are cached per asset in `cache`.
fn draw_arm(
    frame: &FrameState,
    cache: &mut rcache::RenderCache,
    fb: &Framebuffer,
) {
    let (Some(pose), Some(hand_image), Some(metrics)) =
        (frame.pose, frame.hand_image, frame.hand_metrics)
    else {
        // Diagnostic (once per process): a skipped arm is the usual
        // cause of an `invisible hand` report.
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
        return;
    };
    let (iw, ih) = hand_image.size();
    let Ok(pixels) = cache.hand_pixels(hand_image) else {
        if !PIXELS_ERR_LOGGED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            log::log("arm pixel cache decode failed");
        }
        return;
    };
    let (fw, fh) = fb.size();
    armcomp::composite_arm(
        fb.bits(),
        fw as u32,
        fh as u32,
        pixels,
        iw,
        ih,
        &pose,
        metrics,
        frame.show_shadow,
    );
}

static PIXELS_ERR_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The laser dot: glow passes (outer → inner), solid disc, core.
/// The five brushes are cached constants (`cache.laser_brushes`).
fn draw_laser(
    g: *mut GpGraphics,
    frame: &FrameState,
    cache: &mut rcache::RenderCache,
) -> std::io::Result<()> {
    let Some(laser) = frame.laser else {
        return Ok(());
    };
    let press = frame.pose.map(|p| p.press).unwrap_or(0.0);
    let r = laser.r;
    let brushes = cache.laser_brushes()?;
    // The reference CALayer glow (red, radius r·(2.2 + press),
    // opacity 1) is approximated by concentric semi-transparent discs.
    let glow = [
        (brushes.glow_outer, r * (2.2 + press)),
        (brushes.glow_mid, r * 1.6),
        (brushes.glow_inner, r * 1.2),
    ];
    for (fill, radius) in glow {
        gdiplus::fill_ellipse(
            g,
            fill,
            laser.x - radius,
            laser.y - radius,
            2.0 * radius,
            2.0 * radius,
        )?;
    }
    // Solid disc.
    gdiplus::fill_ellipse(g, brushes.disc, laser.x - r, laser.y - r, 2.0 * r, 2.0 * r)?;
    // Core #FFDBD1 at 0.95 alpha (reference `dotCore`).
    let cr = r * LASER_CORE_FRAC;
    gdiplus::fill_ellipse(g, brushes.core, laser.x - cr, laser.y - cr, 2.0 * cr, 2.0 * cr)?;
    Ok(())
}
