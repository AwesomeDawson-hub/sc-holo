//! Lean and shake: makes the hologram feel tied to how the ship is flying.
//!
//! The telemetry has no attitude or rotation rates (only unsigned force-feedback
//! magnitudes), so the lean comes from the two signed values there are:
//! - bank: how fast the compass heading changes (turning right banks right).
//!   Off (BANK_FROM_HEADING): checked in game, the heading is the direction over
//!   the planet, not the ship's roll, so it leaned on yaw and on pulls while
//!   rolled but not on level pulls; in space the heading reads 0.
//! - nose up/down: the climb rate.
//! The shake comes from G-load above a threshold, gun recoil and the stall
//! shaker. All of it is display only: nothing here goes back to the game.

use glam::{Mat4, Vec3};

use crate::telemetry::Snapshot;

/// Bank from the compass heading's rate of change (off: see above).
const BANK_FROM_HEADING: bool = false;
/// Turn rate (deg/s) that gives the full bank.
const FULL_BANK_TURN_DPS: f32 = 45.0;
const MAX_BANK_DEG: f32 = 25.0;
/// Climb rate (m/s) that gives the full nose angle.
const FULL_NOSE_VS: f32 = 40.0;
const MAX_NOSE_DEG: f32 = 12.0;
/// G-load where shaking starts, and the extra G for full shake.
const SHAKE_FROM_G: f32 = 4.0; // combat flying sits at 3-5 G a lot
const SHAKE_FULL_EXTRA_G: f32 = 6.0;
/// Shake at full strength: rotation (deg) and offset (fraction of the scene radius).
const SHAKE_ROT_DEG: f32 = 1.2;
const SHAKE_OFFSET: f32 = 0.02;

const LEAN_TAU: f32 = 0.25;
const SHAKE_ATTACK_TAU: f32 = 0.05;
const SHAKE_DECAY_TAU: f32 = 0.35;

#[derive(Default)]
pub struct Motion {
    pub enabled: bool,
    /// Targets from the latest frame (radians / 0..1).
    target_bank: f32,
    target_nose: f32,
    target_shake: f32,
    /// What's on screen, eased towards the targets.
    bank: f32,
    nose: f32,
    shake: f32,
    last_heading: Option<(f32, i64)>,
    /// Turn rate, lightly smoothed between frames (deg/s).
    turn_dps: f32,
    /// Time for the shake pattern.
    t: f32,
}

fn approach(v: &mut f32, target: f32, tau: f32, dt: f32) {
    *v += (target - *v) * (1.0 - (-dt / tau).exp());
}

/// Smooth pseudo-noise in about -1..1: a few incommensurate sines.
fn wobble(t: f32, phase: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    ((tau * 7.3 * t + phase).sin() + 0.6 * (tau * 11.9 * t + 1.3 * phase + 1.3).sin()
        + 0.4 * (tau * 17.1 * t + 2.1 * phase + 2.1).sin())
        / 2.0
}

impl Motion {
    pub fn new() -> Motion {
        Motion { enabled: true, ..Default::default() }
    }

    /// Takes one telemetry frame.
    pub fn apply(&mut self, snap: &Snapshot) {
        let Some(f) = snap.vehicle.as_ref().and_then(|v| v.flight) else {
            self.last_heading = None;
            self.turn_dps = 0.0;
            self.target_bank = 0.0;
            self.target_nose = 0.0;
            self.target_shake = 0.0;
            return;
        };
        if let Some((h0, t0)) = self.last_heading {
            let dt = (snap.game_time_ms - t0) as f32 / 1000.0;
            if dt > 0.0 && dt < 1.0 {
                let dh = (f.heading - h0 + 540.0).rem_euclid(360.0) - 180.0;
                self.turn_dps += (dh / dt - self.turn_dps) * 0.5;
            } else if dt >= 1.0 {
                self.turn_dps = 0.0; // a gap: don't make up a rate
            }
        }
        self.last_heading = Some((f.heading, snap.game_time_ms));

        let bank = (self.turn_dps / FULL_BANK_TURN_DPS).clamp(-1.0, 1.0) * MAX_BANK_DEG;
        let nose = (f.vertical_speed / FULL_NOSE_VS).clamp(-1.0, 1.0) * MAX_NOSE_DEG;
        self.target_bank = if BANK_FROM_HEADING { bank.to_radians() } else { 0.0 };
        self.target_nose = nose.to_radians();

        let g = f.g.map_or(0.0, |g| ((g.abs() - SHAKE_FROM_G) / SHAKE_FULL_EXTRA_G).clamp(0.0, 1.0));
        self.target_shake = g.max(0.5 * snap.gunfire.clamp(0.0, 1.0)).max(0.9 * snap.stick_shaker.clamp(0.0, 1.0));
    }

    /// Eases towards the targets. Returns true while the picture is changing.
    pub fn update(&mut self, dt: f32) -> bool {
        let (tb, tn, ts) = if self.enabled {
            (self.target_bank, self.target_nose, self.target_shake)
        } else {
            (0.0, 0.0, 0.0)
        };
        let before = (self.bank, self.nose, self.shake);
        approach(&mut self.bank, tb, LEAN_TAU, dt);
        approach(&mut self.nose, tn, LEAN_TAU, dt);
        let tau = if ts > self.shake { SHAKE_ATTACK_TAU } else { SHAKE_DECAY_TAU };
        approach(&mut self.shake, ts, tau, dt);
        if self.shake < 1e-3 && ts == 0.0 {
            self.shake = 0.0;
        }
        self.t = (self.t + dt) % 1000.0;
        let moved = (self.bank - before.0).abs() > 1e-4 || (self.nose - before.1).abs() > 1e-4;
        moved || self.shake > 0.0
    }

    /// Rotation in the ship's own frame (nose -Z, up +Y, starboard +X), applied
    /// before the view turn.
    pub fn lean(&self) -> Mat4 {
        // Rotating about +Z by a positive angle lifts the starboard wing, so a
        // right turn (positive rate) banks with a negative angle.
        Mat4::from_rotation_z(-self.bank) * Mat4::from_rotation_x(self.nose)
    }

    /// Small shake: (rotation, world offset) for a scene of radius `radius`.
    pub fn shake(&self, radius: f32) -> (Mat4, Vec3) {
        if self.shake <= 0.0 {
            return (Mat4::IDENTITY, Vec3::ZERO);
        }
        let s = self.shake;
        let rot = SHAKE_ROT_DEG.to_radians() * s;
        let r = Mat4::from_rotation_x(rot * wobble(self.t, 0.0))
            * Mat4::from_rotation_y(rot * 0.6 * wobble(self.t, 2.0))
            * Mat4::from_rotation_z(rot * wobble(self.t, 4.0));
        let o = Vec3::new(wobble(self.t, 1.0), wobble(self.t, 3.0), 0.5 * wobble(self.t, 5.0)) * (SHAKE_OFFSET * radius * s);
        (r, o)
    }

    pub fn describe(&self) -> String {
        format!(
            "bank {:+.0}°  nose {:+.0}°  shake {:.0}%",
            self.bank.to_degrees(),
            self.nose.to_degrees(),
            self.shake * 100.0
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::{Annunciator, Flight, Vehicle};

    fn snap(t_ms: i64, heading: f32, vs: f32, g: f32, gunfire: f32) -> Snapshot {
        Snapshot {
            context: String::new(),
            game_mode: String::new(),
            warnings: String::new(),
            flight_debug: String::new(),
            sequence: t_ms as u64,
            game_time_ms: t_ms,
            gunfire,
            stick_shaker: 0.0,
            vehicle: Some(Vehicle {
                name: String::new(),
                class_name: String::new(),
                health: None,
                shields: None,
                shield_generators: None,
                shield_emitters: None,
                powerplants: None,
                shield_annunciator: Annunciator::Unknown,
                hit_light: false,
                flight: Some(Flight { heading, vertical_speed: vs, g: Some(g) }),
            }),
        }
    }

    #[test]
    fn climb_lifts_nose_and_turns_do_not_bank() {
        let mut m = Motion::new();
        // 30 deg/s right turn through north (wrap 350 -> 10), climbing 50 m/s.
        for i in 0..40 {
            let h = (350.0 + i as f32 * 1.5) % 360.0;
            m.apply(&snap(i * 50, h, 50.0, 1.0, 0.0));
            m.update(0.05);
        }
        assert_eq!(m.bank, 0.0, "banking from the heading is off");
        // 50 m/s is past the 40 m/s for the full nose angle.
        assert!(m.nose > 10f32.to_radians(), "nose {}", m.nose.to_degrees());
        assert_eq!(m.shake, 0.0);
        // Nose (-Z) goes up when climbing.
        assert!(m.lean().transform_vector3(-Vec3::Z).y > 0.0);
    }

    #[test]
    fn g_and_recoil_shake_then_settle() {
        let mut m = Motion::new();
        m.apply(&snap(0, 0.0, 0.0, 3.5, 0.0));
        m.update(0.5);
        assert_eq!(m.shake, 0.0, "3.5 G is below the shake threshold");
        m.apply(&snap(0, 0.0, 0.0, 8.0, 0.0));
        for _ in 0..10 {
            m.update(0.05);
        }
        assert!(m.shake > 0.5);
        m.apply(&snap(50, 0.0, 0.0, 1.0, 0.0));
        for _ in 0..100 {
            m.update(0.05);
        }
        assert_eq!(m.shake, 0.0);
        m.apply(&snap(100, 0.0, 0.0, 1.0, 1.0));
        m.update(0.5);
        assert!(m.shake > 0.3);
    }
}
