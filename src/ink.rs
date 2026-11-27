//! Ink strokes — data model, point deduplication, fade scheduling, and
//! the midpoint-quadratic smoothing path construction.
//!
//! 1:1 port of `Ink.swift` from the macOS reference app
//! (`Sources/TinyHand/Ink.swift` in `nilbuild/tinyhand` on GitHub;
//! a local reference copy may be kept in the gitignored
//! `tinyhands-mac-reference/` folder):
//! - a stroke starts at the original mouse-down position (after a
//!   `DRAW_START_DRAG_PT` drag distance from the down point),
//! - points are only appended at ≥ `POINT_MIN_DIST` distance,
//! - the visible path is the classic midpoint-quadratic smoothing
//!   (`redraw()`), which lags half a segment behind the cursor,
//! - on `end()` the stroke freezes and fades out after
//!   `max(0.5, fade_seconds)` seconds over 0.6 s (ease-in);
//!   `fade_seconds <= 0` keeps the stroke forever.
//!
//! Rendering (GDI+) lives in `render.rs`; this module is pure and
//! unit-testable.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::types::Pt;

/// Fade duration in seconds (reference `fadeDuration = 0.6`).
pub const FADE_DURATION: f64 = 0.6;
/// Minimum point distance for `extend` (reference: 1.5 pt).
pub const POINT_MIN_DIST: f32 = 1.5;
/// Drag distance from the down point that starts a stroke
/// (reference: 4 pt).
pub const DRAW_START_DRAG_PT: f32 = 4.0;
/// Fade delay floor (reference `fadeDelay = max(0.5, fadeSeconds)`).
pub const FADE_DELAY_MIN: f64 = 0.5;

/// One finished (frozen) stroke.
#[derive(Debug, Clone)]
pub struct Stroke {
    /// Process-wide unique id, assigned at `Ink::end` (render-cache key
    /// component — a frozen stroke's `points` Vec can be freed and its
    /// heap address reused for a later allocation, so pointer/length
    /// alone are not a safe identity; see `rcache::StrokeKey`).
    pub id: u64,
    /// Stroke points in screen coordinates (y down), start included.
    pub points: Vec<Pt>,
    /// Seconds since the epoch when the stroke was frozen.
    pub ended_at: f64,
    /// Fade delay in seconds; `0.0` means "keep forever".
    pub fade_delay: f64,
}

/// Process-wide stroke counter (monotonic; wraps after 2^64 strokes,
/// i.e. never in practice).
static STROKE_SEQ: AtomicU64 = AtomicU64::new(0);

impl Stroke {
    /// Current opacity: 1.0 while visible, easing to 0.0 during the
    /// fade (ease-in, 1:1 with the reference `CABasicAnimation`
    /// `.easeIn`), 0.0 once removed.
    pub fn alpha(&self, now: f64) -> f32 {
        if self.fade_delay <= 0.0 {
            return 1.0;
        }
        let t = now - self.ended_at;
        if t < self.fade_delay {
            return 1.0;
        }
        let p = (t - self.fade_delay) / FADE_DURATION;
        if p >= 1.0 {
            0.0
        } else {
            // ease-in: opacity drops from 1.0 with the square of the
            // progress (1:1 with the reference CABasicAnimation
            // fromValue=1 → toValue=0, timingFunction .easeIn).
            (1.0 - p * p) as f32
        }
    }

    /// True once the fade has fully completed (stroke can be removed).
    pub fn expired(&self, now: f64) -> bool {
        self.fade_delay > 0.0
            && now - self.ended_at >= self.fade_delay + FADE_DURATION
    }
}

/// The ink state: the active stroke (while drawing) plus all frozen
/// strokes awaiting their fade.
#[derive(Debug, Clone, Default)]
pub struct Ink {
    /// Current ink colour (0xRRGGBB).
    pub color: u32,
    /// Stroke width in px (`max(3, screen_h * 0.0055)`).
    pub width: f32,
    active: Option<Vec<Pt>>,
    strokes: Vec<Stroke>,
}

impl Ink {
    pub fn new(color: u32, width: f32) -> Self {
        Ink { color, width, active: None, strokes: Vec::new() }
    }

    pub fn set_color(&mut self, color: u32) {
        self.color = color;
    }

    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    /// Start the active stroke at `at` (the original down position).
    pub fn begin(&mut self, at: Pt) {
        self.active = Some(vec![at]);
    }

    /// Extend the active stroke; points closer than `POINT_MIN_DIST`
    /// to the last point are dropped (reference noise suppression).
    pub fn extend(&mut self, to: Pt) {
        if let Some(points) = self.active.as_mut() {
            if let Some(last) = points.last() {
                if last.dist(&to) < POINT_MIN_DIST {
                    return;
                }
            }
            points.push(to);
        }
    }

    /// Freeze the active stroke. `fade_seconds <= 0` keeps it forever;
    /// otherwise it fades out after `max(0.5, fade_seconds)` seconds.
    pub fn end(&mut self, fade_seconds: i32, now: f64) {
        let Some(points) = self.active.take() else {
            return;
        };
        let fade_delay = if fade_seconds <= 0 {
            0.0
        } else {
            (fade_seconds as f64).max(FADE_DELAY_MIN)
        };
        self.strokes.push(Stroke {
            id: STROKE_SEQ.fetch_add(1, Ordering::SeqCst),
            points,
            ended_at: now,
            fade_delay,
        });
    }

    /// Drop the active stroke and remove all frozen strokes
    /// (deactivate, screen change, "Clear Drawing", exit).
    pub fn clear(&mut self) {
        self.active = None;
        self.strokes.clear();
    }

    pub fn is_drawing(&self) -> bool {
        self.active.is_some()
    }

    pub fn stroke_count(&self) -> usize {
        self.strokes.len()
    }

    /// Points of the active stroke, if one is being drawn.
    pub fn active_points(&self) -> Option<&[Pt]> {
        self.active.as_deref()
    }

    /// All frozen strokes.
    pub fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    /// Remove strokes whose fade has completed. Returns true when the
    /// set changed.
    pub fn prune(&mut self, now: f64) -> bool {
        let before = self.strokes.len();
        self.strokes.retain(|s| !s.expired(now));
        self.strokes.len() != before
    }
}

/// One cubic Bezier segment (GDI+ `AddBezier`).
#[derive(Debug, Clone, Copy)]
pub struct Cubic {
    pub p0: Pt,
    pub c1: Pt,
    pub c2: Pt,
    pub p1: Pt,
}

/// A smoothed ink path: start point, cubic segments, and an optional
/// straight line to the final point.
#[derive(Debug, Clone)]
pub struct SmoothPath {
    pub start: Pt,
    pub cubics: Vec<Cubic>,
    /// Final straight segment target (reference `addLine(to: last)`).
    pub line_end: Option<Pt>,
}

/// Build the smoothed path from raw stroke points, 1:1 with the
/// reference `Ink.redraw()`:
///
/// ```text
/// move to p0
/// for i in 1..n: quad(to: mid(p[i-1], p[i]), control: p[i-1])
/// line to p[n-1]   (when n > 1)
/// ```
///
/// Each quadratic is converted to a cubic (`c1 = q0 + 2/3·(q1−q0)`,
/// `c2 = q2 + 2/3·(q1−q2)`). For a single point the result is a
/// degenerate path whose `line_end` is the point itself (a visible dot
/// through the round line cap).
pub fn smooth_path(points: &[Pt]) -> Option<SmoothPath> {
    let first = *points.first()?;
    if points.len() == 1 {
        return Some(SmoothPath { start: first, cubics: Vec::new(), line_end: Some(first) });
    }
    let mut cubics = Vec::with_capacity(points.len() - 1);
    let mut prev_mid = first; // M_0 = p0
    for i in 1..points.len() {
        let p = points[i];
        let prev = points[i - 1];
        let mid = prev.mid(&p); // M_i
        // Quadratic from prev_mid to mid with control prev → cubic.
        let c1 = Pt::new(
            prev_mid.x + (2.0 / 3.0) * (prev.x - prev_mid.x),
            prev_mid.y + (2.0 / 3.0) * (prev.y - prev_mid.y),
        );
        let c2 = Pt::new(
            mid.x + (2.0 / 3.0) * (prev.x - mid.x),
            mid.y + (2.0 / 3.0) * (prev.y - mid.y),
        );
        cubics.push(Cubic { p0: prev_mid, c1, c2, p1: mid });
        prev_mid = mid;
    }
    Some(SmoothPath { start: first, cubics, line_end: points.last().copied() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> f64 {
        1_000_000.0
    }

    #[test]
    fn begin_extend_end_freezes_the_stroke() {
        let mut ink = Ink::new(0x8754F2, 5.0);
        ink.begin(Pt::new(0.0, 0.0));
        ink.extend(Pt::new(10.0, 0.0));
        assert!(ink.is_drawing());
        assert_eq!(ink.stroke_count(), 0);
        ink.end(3, now());
        assert!(!ink.is_drawing());
        assert_eq!(ink.stroke_count(), 1);
        let s = &ink.strokes()[0];
        assert_eq!(s.points.len(), 2);
        assert!((s.fade_delay - 3.0).abs() < 1e-9);
    }

    #[test]
    fn extend_drops_nearby_points() {
        let mut ink = Ink::new(0x8754F2, 5.0);
        ink.begin(Pt::new(0.0, 0.0));
        ink.extend(Pt::new(0.5, 0.2)); // < 1.5 → dropped
        ink.extend(Pt::new(3.0, 0.0)); // ≥ 1.5 → kept
        let pts = ink.active_points().unwrap();
        assert_eq!(pts.len(), 2);
    }

    #[test]
    fn fade_timing() {
        let mut ink = Ink::new(0x8754F2, 5.0);
        ink.begin(Pt::new(0.0, 0.0));
        ink.end(3, now()); // frozen at now()
        let s = &ink.strokes()[0];
        assert_eq!(s.alpha(now() - 1.0), 1.0, "before frozen");
        assert_eq!(s.alpha(now() + 0.5), 1.0, "within the delay");
        assert_eq!(s.alpha(now() + 3.0), 1.0, "at delay start");
        let mid = s.alpha(now() + 3.0 + 0.3);
        assert!((0.0..1.0).contains(&mid), "during fade: {mid}");
        assert_eq!(s.alpha(now() + 3.0 + 0.7), 0.0, "after fade");
        assert!(!s.expired(now() + 3.0 + 0.5));
        assert!(s.expired(now() + 3.0 + 0.61));
    }

    #[test]
    fn keep_forever_when_fade_zero() {
        let mut ink = Ink::new(0x8754F2, 5.0);
        ink.begin(Pt::new(0.0, 0.0));
        ink.end(0, now());
        let s = &ink.strokes()[0];
        assert_eq!(s.alpha(now() + 1000.0), 1.0);
        assert!(!s.expired(now() + 1000.0));
    }

    #[test]
    fn prune_removes_expired_strokes() {
        let mut ink = Ink::new(0x8754F2, 5.0);
        ink.begin(Pt::new(0.0, 0.0));
        ink.end(3, now());
        assert!(!ink.prune(now() + 2.0));
        assert!(ink.prune(now() + 4.0));
        assert_eq!(ink.stroke_count(), 0);
    }

    #[test]
    fn clear_drops_active_and_frozen() {
        let mut ink = Ink::new(0x8754F2, 5.0);
        ink.begin(Pt::new(0.0, 0.0));
        ink.end(0, now());
        ink.begin(Pt::new(1.0, 1.0));
        ink.clear();
        assert!(!ink.is_drawing());
        assert_eq!(ink.stroke_count(), 0);
    }

    #[test]
    fn smooth_path_single_point_is_a_dot() {
        let sp = smooth_path(&[Pt::new(5.0, 5.0)]).unwrap();
        assert!(sp.cubics.is_empty());
        assert_eq!(sp.line_end, Some(Pt::new(5.0, 5.0)));
    }

    #[test]
    fn smooth_path_two_points() {
        let sp = smooth_path(&[Pt::new(0.0, 0.0), Pt::new(10.0, 0.0)]).unwrap();
        assert_eq!(sp.cubics.len(), 1);
        // Degenerate quadratic (control == start): straight to midpoint.
        let c = sp.cubics[0];
        assert_eq!(c.p0, Pt::new(0.0, 0.0));
        assert_eq!(c.p1, Pt::new(5.0, 0.0));
        assert_eq!(sp.line_end, Some(Pt::new(10.0, 0.0)));
    }

    #[test]
    fn smooth_path_tracks_the_midpoint_scheme() {
        let pts = vec![
            Pt::new(0.0, 0.0),
            Pt::new(10.0, 0.0),
            Pt::new(20.0, 10.0),
            Pt::new(30.0, 10.0),
        ];
        let sp = smooth_path(&pts).unwrap();
        assert_eq!(sp.cubics.len(), 3);
        // Last cubic ends at mid(p2, p3) = (25, 10); line to p3.
        assert_eq!(sp.cubics[2].p1, Pt::new(25.0, 10.0));
        assert_eq!(sp.line_end, Some(Pt::new(30.0, 10.0)));
    }
}
