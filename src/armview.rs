//! Arm pose math — grip tracking, rod stretch, aim rotation, press
//! animation, laser pose.
//!
//! 1:1 port of the geometry in `ArmView.swift` from the macOS reference
//! app (`Sources/TinyHand/ArmView.swift` in `nilbuild/tinyhand` on
//! GitHub; a local reference copy may be kept in the gitignored
//! `tinyhands-mac-reference/` folder).
//! Screen coordinates, y down. The arm emerges from below the bottom
//! edge of the screen: the grip point sits at
//! `(gripX, screenH + 0.12·screenH)` and the rod+hand are rotated so
//! that the finger tip aims at the cursor.
//!
//! This module is pure math (no GDI+, no windows calls) so the pose
//! can be unit-tested.

use crate::measure::HandMetrics;
use crate::types::Pt;

/// Grip lateral lean (fraction of screen width added to the cursor x).
pub const GRIP_LEAN: f32 = 0.30;
/// Grip clamp lower bound (fraction of screen width).
pub const GRIP_CLAMP_LO: f32 = 0.15;
/// Grip clamp upper bound (fraction of screen width).
pub const GRIP_CLAMP_HI: f32 = 1.05;
/// Grip depth below the bottom screen edge (fraction of screen height).
pub const GRIP_DEPTH: f32 = 0.12;
/// Grip smoothing per tick (exponential approach factor).
pub const GRIP_FOLLOW: f32 = 0.08;
/// Minimum rod length (fraction of screen height).
pub const MIN_ROD_FRAC: f32 = 0.05;
/// Lift (shadow only in the reference; stored for parity).
pub const LIFT_FRAC: f32 = 0.06;
/// Press relaxation factor applied each tick while not held
/// (reference: `pressAmount += (0 − pressAmount) × 0.18`).
pub const PRESS_DECAY: f32 = 0.18;
/// Hand shrink on press (reference: `handPts × (1 − 0.06·press)`).
pub const PRESS_HAND_SCALE: f32 = 0.06;
/// Laser minimum radius in px.
pub const LASER_MIN_R: f32 = 4.0;
/// Laser radius fraction (screen height × pointerSize/0.13).
pub const LASER_R_FRAC: f32 = 0.0038;
/// Laser radius press boost (`× (1 + 0.2·press)`).
pub const LASER_PRESS_BOOST: f32 = 0.2;
/// Laser core radius fraction (`core = 0.45·r`).
pub const LASER_CORE_FRAC: f32 = 0.45;
/// Laser glow radius factor (`glow = r × (2.2 + press)`).
pub const LASER_GLOW_FRAC: f32 = 2.2;

/// A computed arm pose (all values in screen pixels, y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Grip point (below the bottom screen edge).
    pub grip: Pt,
    /// Rotation of the arm about the grip, radians, screen frame
    /// (positive = clockwise on screen — matches GDI+ degrees).
    pub rotation: f32,
    /// Rod length from the grip to the wrist.
    pub rod_len: f32,
    /// Hand height (already includes the press shrink).
    pub hand_pts: f32,
    /// Scaled image width for both hand and rod strips.
    pub width_pts: f32,
    /// Current press amount (0..=1).
    pub press: f32,
    /// Lift value (`0.06·H·(1 − 0.8·press)`), shadow use.
    pub lift: f32,
    /// Lateral offset of the finger tip from the rod axis.
    pub tip_off_x: f32,
    /// Distance from the grip along the arm to the wrist
    /// (`rod_len`; the hand starts at the rod end).
    pub hand_tip_pts: f32,
    /// The rod axis x position in the scaled image
    /// (`(rodX − 0.5)·width_pts` shift used by the renderer).
    pub rod_shift: f32,
}

/// Laser pose (radius + cursor position).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaserPose {
    pub r: f32,
    pub x: f32,
    pub y: f32,
}

/// The arm state: style, asset metrics, grip tracking, press amount,
/// pose deduplication.
#[derive(Debug)]
pub struct ArmView {
    pub style_id: String,
    pub metrics: Option<HandMetrics>,
    grip_x: Option<f32>,
    grip_target: Option<f32>,
    press: f32,
    held: bool,
    last_pose: Vec<i32>,
    last_laser: Vec<i32>,
}

impl ArmView {
    pub fn new(style_id: &str, metrics: Option<HandMetrics>) -> Self {
        ArmView {
            style_id: style_id.to_string(),
            metrics,
            grip_x: None,
            grip_target: None,
            press: 0.0,
            held: false,
            last_pose: Vec::new(),
            last_laser: Vec::new(),
        }
    }

    /// Switch the pointer style (loads the new metrics).
    pub fn set_style(&mut self, style_id: &str, metrics: Option<HandMetrics>) {
        self.style_id = style_id.to_string();
        self.metrics = metrics;
        self.last_pose.clear();
        self.last_laser.clear();
    }

    /// Start a press (mouse down or interact down).
    pub fn press(&mut self) {
        self.press = 1.0;
        self.held = true;
    }

    /// Release the press (mouse up); the amount decays per tick.
    pub fn release(&mut self) {
        self.held = false;
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// True while the press/grip are still animating (reference
    /// `isSettling`): press > 0.002 or grip still within 0.5 pt of the
    /// target — used to keep the busy tick pace.
    pub fn is_settling(&self) -> bool {
        if self.press > 0.002 {
            return true;
        }
        if let (Some(gx), Some(target)) = (self.grip_x, self.grip_target) {
            return (target - gx).abs() > 0.5;
        }
        false
    }

    /// Advance the hand pose toward the cursor (one tick).
    ///
    /// Returns `Some(pose)` only when the quantized pose changed since
    /// the previous call (reference pose deduplication on 0.01).
    /// Returns `None` for the laser style or when the asset metrics are
    /// missing.
    pub fn aim_hand(
        &mut self,
        cursor: Pt,
        screen_w: f32,
        screen_h: f32,
        pointer_size: f32,
    ) -> Option<Pose> {
        let a = self.metrics.as_ref()?;

        // Grip target + smoothing (reference `aim`).
        let target_x = (cursor.x + GRIP_LEAN * screen_w)
            .clamp(GRIP_CLAMP_LO * screen_w, GRIP_CLAMP_HI * screen_w);
        let gx = self
            .grip_x
            .map(|g| g + (target_x - g) * GRIP_FOLLOW)
            .unwrap_or(target_x);
        self.grip_x = Some(gx);
        self.grip_target = Some(target_x);
        // The grip sits below the bottom edge of the screen.
        let grip = Pt::new(gx, screen_h + GRIP_DEPTH * screen_h);

        if !self.held {
            self.press += (0.0 - self.press) * PRESS_DECAY;
        }

        let dx = cursor.x - grip.x;
        let dy = cursor.y - grip.y;
        let reach = (dx * dx + dy * dy).sqrt();
        let aim_angle = dy.atan2(dx);

        let hand_pts = pointer_size * screen_h * (1.0 - PRESS_HAND_SCALE * self.press);
        let s = hand_pts / (a.wrist - a.hand_top);
        let width_pts = s * a.aspect;
        let hand_tip_pts = (a.wrist - a.tip) * s;
        let tip_off_x = (a.tip_x - a.rod_x) * width_pts;

        let along = (reach * reach - tip_off_x * tip_off_x).max(0.0).sqrt();
        let rod_len = (MIN_ROD_FRAC * screen_h).max(along - hand_tip_pts);
        // Arm axis in the unrotated screen frame: the tip sits above the
        // grip (−y) with a lateral offset.
        let tip_angle = (-(rod_len + hand_tip_pts)).atan2(tip_off_x);
        let rotation = aim_angle - tip_angle;

        let lift = LIFT_FRAC * screen_h * (1.0 - 0.8 * self.press);

        let pose_vals = [
            rotation,
            rod_len,
            hand_pts,
            width_pts,
            grip.x,
            lift,
            self.press,
            a.aspect,
        ];
        let pose_key: Vec<i32> = pose_vals.iter().map(|v| (*v * 100.0).round() as i32).collect();
        if pose_key == self.last_pose {
            return None;
        }
        self.last_pose = pose_key;

        Some(Pose {
            grip,
            rotation,
            rod_len,
            hand_pts,
            width_pts,
            press: self.press,
            lift,
            tip_off_x,
            hand_tip_pts,
            rod_shift: (a.rod_x - 0.5) * width_pts,
        })
    }

    /// Advance the laser pose toward the cursor (one tick).
    ///
    /// Returns `Some(pose)` only when the quantized pose changed
    /// (reference deduplication on 0.01).
    pub fn aim_laser(
        &mut self,
        cursor: Pt,
        screen_h: f32,
        pointer_size: f32,
    ) -> Option<LaserPose> {
        if !self.held {
            self.press += (0.0 - self.press) * PRESS_DECAY;
        }
        let press = self.press;
        let r = (LASER_MIN_R).max(screen_h * LASER_R_FRAC * pointer_size / 0.13)
            * (1.0 + LASER_PRESS_BOOST * press);
        let key: Vec<i32> = [r, cursor.x, cursor.y]
            .iter()
            .map(|v| (*v * 100.0).round() as i32)
            .collect();
        if key == self.last_laser {
            return None;
        }
        self.last_laser = key;
        Some(LaserPose { r, x: cursor.x, y: cursor.y })
    }

    /// Current press amount (for laser rendering boost).
    pub fn press_amount(&self) -> f32 {
        self.press
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::HandMetrics;

    /// A simple synthetic metric: 200×1000 image, hand rows 100..400
    /// (fractions 0.1..0.4), rod to row 950 (0.95), tip row 100.
    fn metric() -> HandMetrics {
        HandMetrics {
            w: 200,
            h: 1000,
            hand_top: 0.1,
            tip: 0.1,
            wrist: 0.4,
            rod_end: 0.95,
            tip_x: 0.5,
            rod_x: 0.5,
            hand_min_x: 0.3,
            hand_max_x: 0.7,
            aspect: 0.2,
        }
    }

    #[test]
    fn grip_is_below_the_screen() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        let pose = arm
            .aim_hand(Pt::new(500.0, 300.0), 1000.0, 1000.0, 0.13)
            .expect("pose");
        assert!(pose.grip.y > 1000.0, "grip below screen: {}", pose.grip.y);
        assert!((pose.grip.y - 1120.0).abs() < 1.0, "grip depth {}", pose.grip.y);
        // Grip lean: cursor 500 + 0.30·1000 = 800 (within clamp).
        assert!((pose.grip.x - 800.0).abs() < 1.0, "grip x {}", pose.grip.x);
    }

    #[test]
    fn aim_toward_cursor_gives_plausible_rotation() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        // Cursor directly above the clamped grip: grip target =
        // cursor.x + 0.30·W, clamped to 1.05·W = 1050 — so put the
        // cursor at x = 1050 for a straight-up arm (near-zero rotation,
        // tip on the rod axis).
        let pose = arm
            .aim_hand(Pt::new(1050.0, 300.0), 1000.0, 1000.0, 0.13)
            .expect("pose");
        assert!(pose.rotation.abs() < 0.02, "rotation {}", pose.rotation);
        assert!(pose.rod_len > 0.0);
        assert!((pose.hand_pts - 130.0).abs() < 1.0, "hand pts {}", pose.hand_pts);
        // width_pts = s·aspect, s = 130/(0.4−0.1) = 433.3 → 86.67
        assert!((pose.width_pts - 86.67).abs() < 0.5, "width {}", pose.width_pts);
    }

    #[test]
    fn cursor_left_of_grip_rotates_arm() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        let pose = arm
            .aim_hand(Pt::new(200.0, 300.0), 1000.0, 1000.0, 0.13)
            .expect("pose");
        // Cursor left of the grip → aim angle is negative (points
        // up-left), arm must rotate counter-clockwise (negative in the
        // screen frame).
        assert!(pose.rotation < 0.0, "rotation {}", pose.rotation);
    }

    #[test]
    fn press_shrinks_the_hand() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        // The first aim produces the rest pose (repeats with the same
        // cursor are deduplicated → None).
        let rest = arm
            .aim_hand(Pt::new(800.0, 300.0), 1000.0, 1000.0, 0.13)
            .expect("rest pose")
            .hand_pts;
        arm.press();
        // Move the cursor to force a fresh pose.
        let pressed = arm
            .aim_hand(Pt::new(801.0, 300.0), 1000.0, 1000.0, 0.13)
            .map(|p| p.hand_pts);
        match pressed {
            Some(pressed) => {
                assert!(pressed < rest, "pressed {pressed} < rest {rest}");
            }
            None => panic!("expected a pressed pose"),
        }
    }

    #[test]
    fn press_decays_when_not_held() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        arm.press();
        let mut p = arm
            .aim_hand(Pt::new(800.0, 300.0), 1000.0, 1000.0, 0.13)
            .unwrap();
        assert!((p.press - 1.0).abs() < 1e-6);
        arm.release();
        for i in 0..5 {
            // keep the cursor moving so a pose is produced
            p = arm
                .aim_hand(
                    Pt::new(800.0 + i as f32, 300.0),
                    1000.0,
                    1000.0,
                    0.13,
                )
                .unwrap();
        }
        assert!(p.press < 1.0, "press decayed: {}", p.press);
        assert!(p.press > 0.0);
    }

    #[test]
    fn pose_dedup_repeats_return_none() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        assert!(
            arm
                .aim_hand(Pt::new(800.0, 300.0), 1000.0, 1000.0, 0.13)
                .is_some()
        );
        // Same cursor, same state → no change.
        assert!(
            arm
                .aim_hand(Pt::new(800.0, 300.0), 1000.0, 1000.0, 0.13)
                .is_none()
        );
    }

    #[test]
    fn laser_pose_follows_cursor() {
        let mut arm = ArmView::new("laser", None);
        let p1 = arm
            .aim_laser(Pt::new(100.0, 200.0), 1000.0, 0.13)
            .unwrap();
        assert!((p1.x - 100.0).abs() < 1e-6);
        assert!((p1.y - 200.0).abs() < 1e-6);
        // At the default pointer size the raw radius is 1000·0.0038·1
        // = 3.8 < the 4 pt floor → r = 4.0 (reference LASER_MIN_R).
        assert!((p1.r - 4.0).abs() < 0.1, "laser r {}", p1.r);
        // same cursor → dedup
        assert!(arm.aim_laser(Pt::new(100.0, 200.0), 1000.0, 0.13).is_none());
        let p2 = arm.aim_laser(Pt::new(101.0, 200.0), 1000.0, 0.13).unwrap();
        assert!((p2.x - 101.0).abs() < 1e-6);
    }

    #[test]
    fn settling_tracks_grip() {
        let mut arm = ArmView::new("lavender", Some(metric()));
        // The first aim snaps the grip to its target → already settled.
        arm.aim_hand(Pt::new(800.0, 300.0), 1000.0, 1000.0, 0.13);
        assert!(!arm.is_settling());
        // A new cursor position gives the grip a long way to travel
        // (0.08 exponential follow per tick) → settling.
        arm.aim_hand(Pt::new(200.0, 300.0), 1000.0, 1000.0, 0.13);
        assert!(arm.is_settling());
        for _ in 0..300 {
            let _ = arm.aim_hand(Pt::new(200.0, 300.0), 1000.0, 1000.0, 0.13);
        }
        // Grip converged; press is 0 → not settling.
        assert!(!arm.is_settling());
    }
}
