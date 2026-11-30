//! `--render-test <out.png>` — visual regression render, 1:1 with the
//! reference `RenderTest.swift` (`--render-test` CLI mode).
//!
//! Renders one panel per pointer style (all 37 built-ins, in
//! `STYLES` order) into a single horizontal canvas:
//! - canvas 37·420 × 560 (15540×560), one `gdiplus::Framebuffer` +
//!   one graphics for the whole canvas (the reference translates the
//!   CGContext per panel; here the panel offset is added to the
//!   coordinates instead);
//! - panel size 420×560, background `#EDEFEA` (reference
//!   `CGColor(0.93, 0.94, 0.92, 1)` → 0xFFEDEFEA);
//! - the arm in its **pressed pose** (`press()` + held, matching
//!   `TH_RESTING`-off behaviour of the reference). The arm is aimed
//!   in panel-local space (a 420×560 view, target at (190, 380) —
//!   reference `target = (panel.width − 230, 380)`) and the resulting
//!   pose/laser is shifted by the panel offset, so every panel shows
//!   the same geometry (the grip clamp is panel-relative; the
//!   reference renders panel-local under a translated context); the
//!   grip is anchored below y = 560 (1:1 with the reference view);
//! - an ink ellipse: 61 points of a full ellipse centred at
//!   `(target.x + 40, target.y − 8)` = (230, 372) with radii
//!   40/32, starting at the angle pointing toward the target
//!   (reference `a0 = atan2(target − center)`), `begin` at the first
//!   point, `extend` along, `extend(to: target)` at the end, kept
//!   (fade 0) — with the per-style default ink colour (the reference
//!   `inkChoice` default is "match" → the style's own ink) and the
//!   same ink width as the live overlay (`max(3, 560·0.0055)`);
//! - a 6×6 px marker centred on the target, `#F2CC1A` (reference
//!   `CGColor(0.95, 0.8, 0.1, 1)` → 0xFFF2CC1A) — every style except
//!   the laser, which aims with its dot instead.
//!
//! Exit codes: 0 = ok, 3 = GDI+ init / canvas creation failed,
//! 4 = a required hand PNG is missing (the laser style has no
//! image), 5 = the PNG save failed. Prints
//! "rendered <path> <W>x<H>" on success.

use std::path::Path;

use crate::armview::{ArmView, LaserPose, Pose};
use crate::gdiplus::{self, Framebuffer, HandImage};
use crate::ink::Ink;
use crate::measure::HandMetrics;
use crate::paths;
use crate::rcache::RenderCache;
use crate::render;
use crate::styles;
use crate::types::Pt;

const PANEL_W: f32 = 420.0;
const PANEL_H: f32 = 560.0;
/// Target in panel-local coordinates (reference: panel.width − 230).
const TARGET_X: f32 = 190.0;
const TARGET_Y: f32 = 380.0;
/// Ink ellipse centre offset from the target (reference
/// `(target.x + 40, target.y − 8)`).
const ELLIPSE_DX: f32 = 40.0;
const ELLIPSE_DY: f32 = -8.0;
/// Ink ellipse radii (reference: 40 / 32).
const ELLIPSE_RX: f32 = 40.0;
const ELLIPSE_RY: f32 = 32.0;

/// Run the render test, writing the PNG to `out_path`.
pub fn run(out_path: &str) -> i32 {
    // 1. GDI+ (exit 3 on failure).
    let _gdip = match gdiplus::init() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("render-test: GDI+ init failed: {e}");
            return 3;
        }
    };

    // 2. Canvas: 37 panels × 420×560, one graphics for the whole
    //    canvas.
    let n = styles::STYLES.len();
    let canvas_w = n as i32 * 420; // 15540
    let canvas_h: i32 = 560;
    let fb = match Framebuffer::new(canvas_w, canvas_h) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("render-test: canvas creation failed: {e}");
            return 3;
        }
    };
    let g = match fb.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("render-test: canvas graphics failed: {e}");
            return 3;
        }
    };

    // The shared render cache (cached stroke paths, constant pens and
    // brushes) — declared after `_gdip` so it drops while GDI+ is
    // still up.
    let mut cache = RenderCache::new();

    // The reference ArmView uses `Preferences.pointerSize` (default
    // 0.13; the test process has no user defaults).
    let size = styles::clamp_pointer_size(styles::POINTER_SIZE_DEFAULT);

    for (i, style) in styles::STYLES.iter().enumerate() {
        let px = i as f32 * PANEL_W;
        // Panel background #EDEFEA (reference 0.93/0.94/0.92 @ 1).
        let bg = match gdiplus::create_solid_fill(0xFF_EDEFEA) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("render-test: solid-fill (bg, panel {i}) failed: {e}");
                return 3;
            }
        };
        if let Err(e) = gdiplus::fill_rect(g, bg, px, 0.0, PANEL_W, PANEL_H) {
            let _ = gdiplus::delete_solid_fill(bg);
            eprintln!("render-test: fill_rect (panel {i}) failed: {e}");
            return 3;
        }
        let _ = gdiplus::delete_solid_fill(bg);

        // Target in canvas coordinates.
        let target = Pt::new(px + TARGET_X, TARGET_Y);

        // Hand asset (the laser has no image).
        let (hand_image, metrics): (Option<HandImage>, Option<HandMetrics>) =
            if style.laser {
                (None, None)
            } else {
                match styles::asset_name(style.id) {
                    Some(name) => {
                        let path = paths::asset_path(&name);
                        match HandImage::load(&path) {
                            Ok(img) => {
                                // Metrics first: `Some(img)` moves the
                                // image below.
                                let metrics = img.metrics();
                                (Some(img), metrics)
                            }
                            Err(e) => {
                                eprintln!(
                                    "render-test: asset load failed: {name} ({e})"
                                );
                                return 4;
                            }
                        }
                    }
                    None => {
                        eprintln!("render-test: no asset for style {}", style.id);
                        return 4;
                    }
                }
            };

        // Ink: the reference ellipse (61 points, radii 40/32, centred
        // at target + (40, −8), starting at the angle toward the
        // target) + the final leg to the target, kept forever
        // (fade 0). The per-style default ink is the style's own
        // colour (reference `inkChoice` default "match").
        let mut ink = Ink::new(
            styles::resolve_ink(styles::INK_MATCH, style.id),
            styles::ink_width_for(PANEL_H),
        );
        let center = Pt::new(target.x + ELLIPSE_DX, target.y + ELLIPSE_DY);
        let a0 = (target.y - center.y).atan2(target.x - center.x);
        ink.begin(Pt::new(
            center.x + ELLIPSE_RX * a0.cos(),
            center.y + ELLIPSE_RY * a0.sin(),
        ));
        for k in 1..=60 {
            let a = a0 + (k as f32 / 60.0) * std::f32::consts::TAU;
            ink.extend(Pt::new(
                center.x + ELLIPSE_RX * a.cos(),
                center.y + ELLIPSE_RY * a.sin(),
            ));
        }
        ink.extend(target);
        ink.end(0, 0.0);

        // Aim: the pressed pose (reference: press() + held, then
        // aim). Aim in panel-local space (the grip clamp is
        // panel-relative), then shift the pose into canvas space.
        let mut arm = ArmView::new(style.id, metrics);
        arm.press();
        let local_target = Pt::new(TARGET_X, TARGET_Y);
        let pose: Option<Pose> = if style.laser {
            None
        } else {
            arm.aim_hand(local_target, PANEL_W, PANEL_H, size)
                .map(|p| Pose {
                    grip: Pt::new(p.grip.x + px, p.grip.y),
                    ..p
                })
        };
        let laser: Option<LaserPose> = if style.laser {
            arm.aim_laser(local_target, PANEL_H, size)
                .map(|l| LaserPose { x: l.x + px, ..l })
        } else {
            None
        };

        // Draw the panel's frame (ink + arm/laser) in canvas space.
        let frame = render::FrameState {
            ink: &ink,
            now: 0.0,
            pointer_hidden: false,
            pose,
            hand_image: hand_image.as_ref(),
            hand_metrics: arm.metrics.as_ref(),
            laser,
            show_shadow: false,
        };
        render::draw_frame(g, &frame, &mut cache, &fb);

        // Marker centred on the target (all styles except the laser;
        // reference 0.95/0.8/0.1 @ 1 → 0xFFF2CC1A).
        if !style.laser {
            let marker = match gdiplus::create_solid_fill(0xFF_F2CC1A) {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("render-test: solid-fill (marker, panel {i}) failed: {e}");
                    return 3;
                }
            };
            if let Err(e) = gdiplus::fill_ellipse(
                g,
                marker,
                target.x - 3.0,
                target.y - 3.0,
                6.0,
                6.0,
            ) {
                let _ = gdiplus::delete_solid_fill(marker);
                eprintln!("render-test: fill_ellipse (marker, panel {i}) failed: {e}");
                return 3;
            }
            let _ = gdiplus::delete_solid_fill(marker);
        }
    }

    // Finish: flush + release + delete the canvas graphics, then
    // save the PNG.
    if let Err(e) = gdiplus::finish_graphics(g, fb.dc()) {
        eprintln!("render-test: graphics finish failed: {e}");
        return 3;
    }
    if let Err(e) = fb.save_png(Path::new(out_path)) {
        eprintln!("render-test: PNG save failed: {e}");
        return 5;
    }
    println!("rendered {} {}x{}", out_path, canvas_w, canvas_h);
    0
}
