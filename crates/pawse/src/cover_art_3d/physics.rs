//! Rotational physics, drag inertia, idle drift, continuous media spin, and
//! smooth pose reset for the interactive 3D song art display.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::settings_store::CoverArt3DStyle;

const MAX_PITCH: f32 = FRAC_PI_2 - 0.14;
const DRAG_RAD_PER_PX: f32 = 0.0105;
const INERTIA_DAMPING: f32 = 3.1;
const MAX_ANGULAR_VEL: f32 = 16.0;
const VEL_EPSILON: f32 = 0.015;
const RESET_SPRING: f32 = 9.5;
const RESET_EPSILON: f32 = 0.008;
const ZOOM_MIN: f32 = 0.84;
const ZOOM_MAX: f32 = 1.22;

/// Interactive 3D orientation and momentum state.
#[derive(Debug, Clone)]
pub struct Art3DPhysics {
    /// Horizontal rotation around the vertical Y axis (radians).
    pub yaw: f32,
    /// Vertical tilt around the X axis (radians).
    pub pitch: f32,
    /// Rotational velocities (rad/s) for smooth coasting after drag/flick.
    pub vel_yaw: f32,
    pub vel_pitch: f32,
    /// Continuous platter/reel spin angle (radians) for Vinyl & Cassette.
    pub spin_angle: f32,
    /// Gentle idle time phase (seconds) for subtle hover breathing while playing.
    pub idle_time: f32,
    /// User-controlled zoom factor (`ZOOM_MIN..=ZOOM_MAX`).
    pub zoom: f32,
    pub dragging: bool,
    reset_target: Option<(f32, f32)>,
}

impl Art3DPhysics {
    pub fn new(style: CoverArt3DStyle) -> Self {
        let (yaw, pitch) = Self::default_angles(style);
        Self {
            yaw,
            pitch,
            vel_yaw: 0.0,
            vel_pitch: 0.0,
            spin_angle: 0.0,
            idle_time: 0.0,
            zoom: 1.0,
            dragging: false,
            reset_target: None,
        }
    }

    /// Heroic default 3/4 viewing angle tailored for each 3D object.
    pub fn default_angles(style: CoverArt3DStyle) -> (f32, f32) {
        match style {
            CoverArt3DStyle::CdJewelCase => (-0.28, 0.14),
            CoverArt3DStyle::Vinyl => (-0.18, 0.22),
            CoverArt3DStyle::FloppyDisk => (0.24, 0.14),
            CoverArt3DStyle::Cube => (-0.42, 0.28),
            CoverArt3DStyle::Cassette => (-0.22, 0.16),
        }
    }

    pub fn begin_drag(&mut self) {
        self.dragging = true;
        self.reset_target = None;
        self.vel_yaw = 0.0;
        self.vel_pitch = 0.0;
    }

    /// Apply pointer movement `(dx, dy)` in pixels over elapsed `dt` seconds.
    pub fn drag_delta(&mut self, dx: f32, dy: f32, dt: f32) {
        if !self.dragging {
            return;
        }
        let d_yaw = dx * DRAG_RAD_PER_PX;
        let d_pitch = dy * DRAG_RAD_PER_PX;
        self.yaw = wrap_angle(self.yaw + d_yaw);
        self.pitch = (self.pitch + d_pitch).clamp(-MAX_PITCH, MAX_PITCH);

        let safe_dt = dt.clamp(0.004, 0.06);
        let inst_yaw = (d_yaw / safe_dt).clamp(-MAX_ANGULAR_VEL, MAX_ANGULAR_VEL);
        let inst_pitch = (d_pitch / safe_dt).clamp(-MAX_ANGULAR_VEL, MAX_ANGULAR_VEL);
        // Low-pass filter velocity slightly so quick flicks feel crisp and smooth.
        self.vel_yaw = self.vel_yaw * 0.45 + inst_yaw * 0.55;
        self.vel_pitch = self.vel_pitch * 0.45 + inst_pitch * 0.55;
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    /// Scroll wheel / trackpad gesture: horizontal spins yaw, vertical nudges
    /// pitch or zoom cleanly.
    pub fn scroll_impulse(&mut self, delta_x: f32, delta_y: f32) {
        self.reset_target = None;
        if delta_x.abs() > 0.01 {
            self.vel_yaw = (self.vel_yaw + delta_x * 0.09).clamp(-MAX_ANGULAR_VEL, MAX_ANGULAR_VEL);
        }
        if delta_y.abs() > 0.01 {
            self.zoom = (self.zoom + delta_y * 0.003).clamp(ZOOM_MIN, ZOOM_MAX);
            self.vel_pitch = (self.vel_pitch + delta_y * 0.025)
                .clamp(-MAX_ANGULAR_VEL * 0.5, MAX_ANGULAR_VEL * 0.5);
        }
    }

    /// Give the object a playful spin impulse (e.g. on flick/action).
    pub fn flick_spin(&mut self, impulse_yaw: f32) {
        self.reset_target = None;
        self.vel_yaw = (self.vel_yaw + impulse_yaw).clamp(-MAX_ANGULAR_VEL, MAX_ANGULAR_VEL);
    }

    /// Smoothly spring back to the default viewing angle for `style`.
    pub fn trigger_reset(&mut self, style: CoverArt3DStyle) {
        self.dragging = false;
        self.vel_yaw = 0.0;
        self.vel_pitch = 0.0;
        self.reset_target = Some(Self::default_angles(style));
    }

    /// Whether the physics state still has active motion requiring animation ticks.
    pub fn is_moving(&self) -> bool {
        self.dragging
            || self.reset_target.is_some()
            || self.vel_yaw.abs() > VEL_EPSILON
            || self.vel_pitch.abs() > VEL_EPSILON
    }

    /// Advance physics by `dt` seconds.
    pub fn step(
        &mut self,
        dt: f32,
        style: CoverArt3DStyle,
        is_playing: bool,
        reduce_motion: bool,
        beat_pulse: f32,
    ) {
        let dt = dt.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return;
        }

        if let Some((target_yaw, target_pitch)) = self.reset_target {
            if reduce_motion {
                self.yaw = target_yaw;
                self.pitch = target_pitch;
                self.zoom = 1.0;
                self.reset_target = None;
                return;
            }
            let alpha = 1.0 - (-RESET_SPRING * dt).exp();
            let dyaw = shortest_angle_diff(self.yaw, target_yaw);
            let dpitch = target_pitch - self.pitch;
            self.yaw = wrap_angle(self.yaw + dyaw * alpha);
            self.pitch = (self.pitch + dpitch * alpha).clamp(-MAX_PITCH, MAX_PITCH);
            self.zoom += (1.0 - self.zoom) * alpha;
            if dyaw.abs() < RESET_EPSILON
                && dpitch.abs() < RESET_EPSILON
                && (self.zoom - 1.0).abs() < RESET_EPSILON
            {
                self.yaw = target_yaw;
                self.pitch = target_pitch;
                self.zoom = 1.0;
                self.reset_target = None;
            }
        } else if !self.dragging {
            // Apply coasting inertia with smooth exponential friction.
            if self.vel_yaw.abs() > VEL_EPSILON || self.vel_pitch.abs() > VEL_EPSILON {
                self.yaw = wrap_angle(self.yaw + self.vel_yaw * dt);
                let next_pitch = self.pitch + self.vel_pitch * dt;
                if next_pitch.abs() >= MAX_PITCH {
                    self.pitch = next_pitch.clamp(-MAX_PITCH, MAX_PITCH);
                    self.vel_pitch *= -0.35;
                } else {
                    self.pitch = next_pitch;
                }
                let damp = (-INERTIA_DAMPING * dt).exp();
                self.vel_yaw *= damp;
                self.vel_pitch *= damp;
                if self.vel_yaw.abs() <= VEL_EPSILON {
                    self.vel_yaw = 0.0;
                }
                if self.vel_pitch.abs() <= VEL_EPSILON {
                    self.vel_pitch = 0.0;
                }
            }
        }

        if is_playing && !reduce_motion {
            self.idle_time = (self.idle_time + dt) % 10_000.0;
            // Vinyl spins at ~33.3 RPM (~3.49 rad/s), scaled gracefully for visual comfort.
            // Cassette reels spin smoothly too.
            let spin_speed = match style {
                CoverArt3DStyle::Vinyl => 1.85 + beat_pulse * 0.25,
                CoverArt3DStyle::Cassette => 2.4,
                _ => 0.0,
            };
            if spin_speed > 0.0 {
                self.spin_angle = (self.spin_angle + spin_speed * dt) % TAU;
            }
            // Gentle ambient turntable drift for Cube when idle.
            if style == CoverArt3DStyle::Cube
                && !self.dragging
                && self.reset_target.is_none()
                && self.vel_yaw.abs() <= VEL_EPSILON
            {
                self.yaw = wrap_angle(self.yaw + 0.28 * dt);
            }
        }
    }

    /// Effective pose including subtle living idle sway and beat micro-tilt.
    pub fn effective_pose(
        &self,
        style: CoverArt3DStyle,
        is_playing: bool,
        reduce_motion: bool,
        beat_pulse: f32,
    ) -> (f32, f32, f32) {
        if !is_playing || reduce_motion {
            return (self.yaw, self.pitch, 0.0);
        }
        let sway = if self.dragging { 0.25 } else { 1.0 };
        let t = self.idle_time;
        let idle_yaw = match style {
            CoverArt3DStyle::Cube => 0.0,
            _ => (t * 0.75).sin() * 0.055 * sway,
        };
        let idle_pitch = (t * 0.55).cos() * 0.035 * sway - beat_pulse * 0.04;
        let roll = (t * 0.65).sin() * 0.02 * sway + beat_pulse * 0.018 * (t * 2.1).sin();
        (
            wrap_angle(self.yaw + idle_yaw),
            (self.pitch + idle_pitch).clamp(-MAX_PITCH, MAX_PITCH),
            roll,
        )
    }
}

fn wrap_angle(a: f32) -> f32 {
    let mut x = (a + PI).rem_euclid(TAU) - PI;
    if !x.is_finite() {
        x = 0.0;
    }
    x
}

fn shortest_angle_diff(from: f32, to: f32) -> f32 {
    wrap_angle(to - from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_imparts_inertia_that_coasts_and_decays_to_rest() {
        let mut p = Art3DPhysics::new(CoverArt3DStyle::Cube);
        let initial_yaw = p.yaw;
        p.begin_drag();
        p.drag_delta(30.0, -10.0, 0.016);
        assert!(p.vel_yaw > 1.0, "expected positive yaw velocity after drag");
        p.end_drag();
        assert!(p.is_moving());

        let after_drag_yaw = p.yaw;
        p.step(0.05, CoverArt3DStyle::Cube, false, false, 0.0);
        assert!(
            (p.yaw - after_drag_yaw).abs() > 0.01,
            "inertia should continue rotating after release"
        );
        assert!((p.yaw - initial_yaw).abs() > 0.1);

        for _ in 0..80 {
            p.step(0.05, CoverArt3DStyle::Cube, false, false, 0.0);
        }
        assert!(!p.is_moving(), "inertia should settle cleanly to rest");
    }

    #[test]
    fn reset_springs_back_to_default_pose() {
        let style = CoverArt3DStyle::CdJewelCase;
        let mut p = Art3DPhysics::new(style);
        p.yaw = 2.1;
        p.pitch = -0.8;
        p.zoom = 1.2;
        p.trigger_reset(style);

        for _ in 0..80 {
            p.step(0.02, style, false, false, 0.0);
        }
        let (def_yaw, def_pitch) = Art3DPhysics::default_angles(style);
        assert!((p.yaw - def_yaw).abs() < 0.02);
        assert!((p.pitch - def_pitch).abs() < 0.02);
        assert!((p.zoom - 1.0).abs() < 0.02);
        assert!(!p.is_moving());
    }

    #[test]
    fn vinyl_spins_while_playing_and_freezes_when_paused() {
        let mut p = Art3DPhysics::new(CoverArt3DStyle::Vinyl);
        p.step(0.1, CoverArt3DStyle::Vinyl, true, false, 0.4);
        let spun = p.spin_angle;
        assert!(spun > 0.1);

        p.step(0.1, CoverArt3DStyle::Vinyl, false, false, 0.0);
        assert_eq!(p.spin_angle, spun, "vinyl should stop spinning when paused");
    }
}
