//! Render cache — per-app cache for the GDI+ objects the per-frame
//! render used to re-create on every draw (frozen ink-stroke paths
//! and the constant stroke-shadow pen, plus the five laser brushes).
//!
//! Every entry is derived from state that does not change:
//! - frozen ink strokes never change their points (only the fade
//!   alpha, which lives in the pen colour, not the path geometry),
//! - the shadow pen colour and the laser colours are constants of
//!   the render code.
//!
//! The cache is owned by `App` (declared before `gdip`, so every
//! `Gdip*` dispose here runs while GDI+ is still up) and is shared
//! by both renderers: the GDI+ overlay draws the same cached paths
//! and brushes as the capture mode's CPU ink composite, so the two
//! modes keep drawing the identical pixels.
//!
//! Object lifetimes are explicit: each entry disposes its GDI+
//! handle either on `prune_strokes` (the stroke left the visible
//! set) or in `Drop` (process exit / renderer teardown), both while
//! GDI+ is still running.
//!
//! The decoded hand pixels (premultiplied `0xAARRGGBB`) are cached per
//! asset image so the CPU arm compositor ([`crate::armcomp`]) resamples
//! from a stable in-memory buffer instead of re-locking the GDI+ image
//! every frame. (GDI+ no longer resamples the arm strips — it used to,
//! which is why an earlier version deliberately kept the file-backed
//! image; the shared CPU compositor replaced that path.)

use windows::Win32::Graphics::GdiPlus::{GpPen, GpPath, GpSolidFill};

use crate::gdiplus;
use crate::ink::{self, SmoothPath, Stroke};
use crate::styles;
use crate::types::Pt;

/// Stable identity of a frozen stroke.
///
/// The `id` is a process-wide unique counter assigned when the stroke
/// freezes (`ink.rs`): a frozen stroke's `points` Vec can be freed and
/// its heap address reused for a later allocation, so pointer/length
/// alone are not a safe identity. `points` (ptr + len) and the
/// scheduling values `ended_at`/`fade_delay` are kept as redundant
/// guards (a pointer mismatch would signal a memory bug).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StrokeKey {
    pub id: u64,
    pub points: *const Pt,
    pub len: usize,
    pub ended_at: f64,
    pub fade_delay: f64,
}

/// One cached frozen stroke: the two GDI+ paths built from its
/// smoothed geometry (the main path and the shadow copy offset by
/// (1.0, +1.5) screen px — the reference stroke-shadow offset).
struct StrokeEntry {
    key: StrokeKey,
    main_path: *mut GpPath,
    shadow_path: *mut GpPath,
}

/// The five constant laser brushes (created once per process run).
pub struct LaserBrushes {
    /// Outer glow pass (`0x1A` alpha, laser red).
    pub glow_outer: *mut GpSolidFill,
    /// Mid glow pass (`0x40` alpha, laser red).
    pub glow_mid: *mut GpSolidFill,
    /// Inner glow pass (`0x8C` alpha, laser red).
    pub glow_inner: *mut GpSolidFill,
    /// Solid disc (`0xFF` alpha, laser red).
    pub disc: *mut GpSolidFill,
    /// Core (`LASER_CORE` at `LASER_CORE_ALPHA`, reference `dotCore`).
    pub core: *mut GpSolidFill,
}

/// Build one GDI+ path from a smoothed ink path, optionally offset by
/// `(ox, oy)` (the shadow copy uses (1.0, +1.5) screen px). The
/// caller owns the returned path (`gdiplus::delete_path`).
pub fn build_gdi_path(sp: &SmoothPath, ox: f32, oy: f32) -> std::io::Result<*mut GpPath> {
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

/// The app-owned render cache.
pub struct RenderCache {
    strokes: Vec<StrokeEntry>,
    shadow_pen: Option<(f32, *mut GpPen)>,
    laser: Option<LaserBrushes>,
    /// Decoded hand pixels (premultiplied ARGB) keyed by the
    /// `GpImage` pointer of the owning [`HandImage`] (one entry; a
    /// style switch replaces it).
    hand_px: Option<(u64, Vec<u32>)>,
}

impl RenderCache {
    /// An empty cache.
    pub fn new() -> Self {
        RenderCache {
            strokes: Vec::new(),
            shadow_pen: None,
            laser: None,
            hand_px: None,
        }
    }

    /// The decoded hand pixels (premultiplied `0xAARRGGBB`, row-major)
    /// for `img`, cached per asset. The `GpImage` pointer is stable for
    /// the lifetime of the asset, so the decode
    /// (`GdipBitmapLockBits`) runs once per asset, not per frame.
    pub fn hand_pixels(&mut self, img: &gdiplus::HandImage) -> std::io::Result<&[u32]> {
        let key = img.image() as usize as u64;
        if self.hand_px.as_ref().is_none_or(|(k, _)| *k != key) {
            let px = img.argb_pixels()?;
            self.hand_px = Some((key, px));
        }
        Ok(&self.hand_px.as_ref().expect("just cached").1)
    }

    /// The key for a frozen stroke.
    pub fn key_of(stroke: &Stroke) -> StrokeKey {
        StrokeKey {
            id: stroke.id,
            points: stroke.points.as_ptr(),
            len: stroke.points.len(),
            ended_at: stroke.ended_at,
            fade_delay: stroke.fade_delay,
        }
    }

    /// The cached (main, shadow) path pair for one frozen stroke,
    /// built from `points` on first use. `None` when the smoothed
    /// path is empty (nothing to draw, nothing cached).
    pub fn stroke_paths(
        &mut self,
        key: StrokeKey,
        points: &[Pt],
    ) -> Option<(*mut GpPath, *mut GpPath)> {
        if let Some(entry) = self.strokes.iter().find(|e| e.key == key) {
            return Some((entry.main_path, entry.shadow_path));
        }
        let sp = ink::smooth_path(points)?;
        let main = build_gdi_path(&sp, 0.0, 0.0).ok()?;
        let shadow = build_gdi_path(&sp, 1.0, 1.5).ok()?;
        self.strokes.push(StrokeEntry { key, main_path: main, shadow_path: shadow });
        Some((main, shadow))
    }

    /// Drop the cache entries of strokes that are no longer in the
    /// visible set (pruned or faded out) — their GDI+ paths are
    /// disposed here.
    pub fn prune_strokes(&mut self, live: &[StrokeKey]) {
        self.strokes.retain(|entry| {
            let keep = live.iter().any(|k| *k == entry.key);
            if !keep {
                let _ = gdiplus::delete_path(entry.main_path);
                let _ = gdiplus::delete_path(entry.shadow_path);
            }
            keep
        });
    }

    /// The number of cached stroke entries (diagnostics/tests).
    pub fn stroke_entries(&self) -> usize {
        self.strokes.len()
    }

    /// The constant stroke-shadow pen (black `0x2E000000`, round caps
    /// and joins), cached per width.
    pub fn shadow_pen(&mut self, width: f32) -> std::io::Result<*mut GpPen> {
        if let Some((w, pen)) = self.shadow_pen {
            if (w - width).abs() <= f32::EPSILON {
                return Ok(pen);
            }
        }
        let pen = gdiplus::create_round_pen(0x2E00_0000, width)?;
        self.shadow_pen = Some((width, pen));
        Ok(pen)
    }

    /// The five constant laser brushes (created once).
    pub fn laser_brushes(&mut self) -> std::io::Result<&LaserBrushes> {
        if self.laser.is_none() {
            let red = styles::INK_RED;
            let core = ((styles::LASER_CORE_ALPHA * 255.0) as u32) << 24
                | styles::LASER_CORE;
            self.laser = Some(LaserBrushes {
                glow_outer: gdiplus::create_solid_fill((0x1A << 24) | red)?,
                glow_mid: gdiplus::create_solid_fill((0x40 << 24) | red)?,
                glow_inner: gdiplus::create_solid_fill((0x8C << 24) | red)?,
                disc: gdiplus::create_solid_fill((0xFF << 24) | red)?,
                core: gdiplus::create_solid_fill(core)?,
            });
        }
        Ok(self.laser.as_ref().expect("brushes just created"))
    }
}

impl Drop for RenderCache {
    fn drop(&mut self) {
        // The dispose wrappers are safe (the raw calls live inside
        // them); ordering is guaranteed by the App field order that
        // keeps this cache alive until after GDI+ shutdown.
        for entry in &mut self.strokes {
            let _ = gdiplus::delete_path(entry.main_path);
            let _ = gdiplus::delete_path(entry.shadow_path);
        }
        if let Some((_, pen)) = self.shadow_pen {
            let _ = gdiplus::delete_pen(pen);
        }
        if let Some(b) = &self.laser {
            let _ = gdiplus::delete_solid_fill(b.glow_outer);
            let _ = gdiplus::delete_solid_fill(b.glow_mid);
            let _ = gdiplus::delete_solid_fill(b.glow_inner);
            let _ = gdiplus::delete_solid_fill(b.disc);
            let _ = gdiplus::delete_solid_fill(b.core);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GDI+ cache lifecycle: build stroke paths, prune one entry,
    /// exercise the constant pens/brushes and the Drop dispose path —
    /// a handle-leak or dispose-order regression surfaces as a crash
    /// here (or in the gdiplus smoke test after the same process).
    #[test]
    fn stroke_path_cache_lifecycle() {
        let _gdip = gdiplus::init().unwrap();
        let mut cache = RenderCache::new();
        let pts = vec![
            Pt::new(10.0, 10.0),
            Pt::new(50.0, 20.0),
            Pt::new(90.0, 60.0),
        ];
        let stroke = Stroke {
            id: 1,
            points: pts.clone(),
            ended_at: 123.0,
            fade_delay: 3.0,
        };
        let key = RenderCache::key_of(&stroke);
        let (m1, s1) = cache.stroke_paths(key, &pts).expect("paths");
        assert!(!m1.is_null() && !s1.is_null());
        // Same key → the same cached handles (no rebuild).
        let (m2, s2) = cache.stroke_paths(key, &pts).expect("paths");
        assert_eq!(m1, m2);
        assert_eq!(s1, s2);
        assert_eq!(cache.stroke_entries(), 1);
        // A different stroke (different allocation) gets its own entry.
        let other = vec![Pt::new(0.0, 0.0), Pt::new(30.0, 0.0)];
        let stroke2 = Stroke { id: 2, points: other.clone(), ended_at: 456.0, fade_delay: 0.0 };
        let key2 = RenderCache::key_of(&stroke2);
        let (o1, o2) = cache.stroke_paths(key2, &other).expect("paths");
        assert_ne!(o1, m1);
        assert_ne!(o2, s2);
        assert_eq!(cache.stroke_entries(), 2);
        // Prune: only the first stroke stays visible.
        cache.prune_strokes(&[key]);
        assert_eq!(cache.stroke_entries(), 1);
        // The constants resolve (and stay cached).
        let pen1 = cache.shadow_pen(5.0).unwrap();
        let pen2 = cache.shadow_pen(5.0).unwrap();
        assert_eq!(pen1, pen2);
        let b1 = cache.laser_brushes().unwrap();
        let glow1 = b1.glow_outer;
        let disc1 = b1.disc;
        let b2 = cache.laser_brushes().unwrap();
        assert_eq!(disc1, b2.disc);
        assert_ne!(glow1, disc1);
        // Prune everything: the remaining entry is disposed here.
        cache.prune_strokes(&[]);
        assert_eq!(cache.stroke_entries(), 0);
        drop(cache);
    }
}
