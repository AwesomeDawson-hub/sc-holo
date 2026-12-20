//! Ship status shown by the hologram, shaped like the telemetry `VehicleState`
//! (health + shields), plus the hit-flash bookkeeping. Test keys drive it for
//! now; the telemetry client will call `ShipView::apply` with real frames.

use glam::Vec3;

/// Telemetry face order: Front, Back, Left, Right. Count is 1, 2 or 4.
#[derive(Debug, Clone, PartialEq)]
pub struct Shields {
    /// Overall level 0..1.
    pub level: f32,
    /// Per-face level 0..1 in telemetry order.
    pub faces: Vec<f32>,
    /// Shield generators/emitters powered (from `VehiclePowerState`).
    pub powered: bool,
}

/// The shield warning light (telemetry `annunciators.shld`), drawn as a pulse on
/// the bubble outline. Nominal, off and unknown all mean "no alert".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alert {
    #[default]
    None,
    Minor { flashing: bool },
    Major { flashing: bool },
}

impl Alert {
    pub fn flashing(self) -> bool {
        matches!(self, Alert::Minor { flashing: true } | Alert::Major { flashing: true })
    }

    /// Outline colour and strength at time `t` (seconds). Flashing pulses at
    /// ~1.5 Hz (major) or ~1 Hz (minor); steady holds a constant glow.
    pub fn outline(self, t: f32) -> (Vec3, f32) {
        let pulse = |hz: f32| 0.5 + 0.5 * (t * hz * std::f32::consts::TAU).sin();
        match self {
            Alert::None => (Vec3::ZERO, 0.0),
            Alert::Minor { flashing } => (Vec3::new(1.0, 0.62, 0.12), if flashing { pulse(1.0) } else { 0.75 }),
            Alert::Major { flashing } => (Vec3::new(1.0, 0.10, 0.08), if flashing { pulse(1.6) } else { 0.65 }),
        }
    }

    /// Next state for the test key: none → minor → minor flashing → major → major flashing → none.
    pub fn cycle(self) -> Alert {
        match self {
            Alert::None => Alert::Minor { flashing: false },
            Alert::Minor { flashing: false } => Alert::Minor { flashing: true },
            Alert::Minor { flashing: true } => Alert::Major { flashing: false },
            Alert::Major { flashing: false } => Alert::Major { flashing: true },
            Alert::Major { flashing: true } => Alert::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShipStatus {
    /// Overall hull health 0..1; `None` when the game has no health source.
    pub health: Option<f32>,
    /// `None` when the vehicle has no shield controller.
    pub shields: Option<Shields>,
    /// Shield warning light.
    pub alert: Alert,
    /// Power plant on. Off: the hull hologram dims (shields usually go off too).
    pub ship_powered: bool,
    /// The game's "incoming hit" light is on.
    pub hit_light: bool,
}

impl ShipStatus {
    pub fn full(face_count: usize) -> Self {
        ShipStatus {
            health: Some(1.0),
            shields: Some(Shields { level: 1.0, faces: vec![1.0; face_count], powered: true }),
            alert: Alert::None,
            ship_powered: true,
            hit_light: false,
        }
    }
}

/// Smallest change worth a redraw (design: "shield change above ~1%").
const CHANGE_EPS: f32 = 0.01;
/// Flash decay time constant, seconds.
const FLASH_TAU: f32 = 0.45;
/// A face drop this big between updates counts as a hit (flash + ripple).
const HIT_EPS: f32 = 0.003;
/// Hull brightness with the power plant off (health colour kept).
pub const UNPOWERED_BRIGHTNESS: f32 = 0.4;
/// Power-down fade time constant, and power-up time (systems coming online).
const POWER_DOWN_TAU: f32 = 0.15;
const POWER_UP_S: f32 = 1.0;
/// Easing time constant for shown levels, seconds. Telemetry arrives at 20 Hz;
/// this turns the steps (hits, regen ticks) into smooth motion.
const EASE_TAU: f32 = 0.12;

/// Status plus visual state derived from it (per-face hit flashes).
pub struct ShipView {
    pub status: ShipStatus,
    /// Flash intensity per face slot (0..1), decaying.
    pub flash: [f32; 4],
    /// Hit ripples per face: up to RIPPLES at once, each its own strength
    /// (1 at the hit, decaying; 0 = free). A new hit takes the weakest slot,
    /// so rings already travelling keep going and overlap.
    pub ripples: [[f32; RIPPLES]; 4],
    /// Eased per-face levels and health actually drawn.
    pub shown_faces: [f32; 4],
    pub shown_health: f32,
    /// 0 (power plant off) .. 1 (on), animated.
    pub shown_power: f32,
    /// Seconds since the hull last lost health (for telling destruction from
    /// simply leaving the seat).
    since_hull_drop: f32,
    /// Seconds since the ship was destroyed, while showing that.
    destroyed: Option<f32>,
    /// Hull hit flash (0..1), decaying.
    pub hull_flash: f32,
}

/// Hit ripples that can travel over one face at the same time.
pub const RIPPLES: usize = 4;
/// How long one hit wave lasts, seconds (its strength falls evenly 1 -> 0).
pub const RIPPLE_S: f32 = 1.2;

/// Hull hit flash decay.
const HULL_FLASH_TAU: f32 = 0.3;
/// Shield faces below this count as empty (hits land on the hull).
const SHIELD_EMPTY: f32 = 0.02;

/// A vehicle that vanishes within this long of a hull hit was destroyed.
const DESTROYED_WITHIN_S: f32 = 2.0;
/// Destruction: a red flash this long, then a fade to a faint ghost.
const DESTROY_FLASH_S: f32 = 0.4;
const DESTROY_FADE_S: f32 = 2.0;
const DESTROYED_GHOST: f32 = 0.08;

impl ShipView {
    pub fn new(status: ShipStatus) -> Self {
        let mut v = ShipView {
            status,
            flash: [0.0; 4],
            ripples: [[0.0; RIPPLES]; 4],
            shown_faces: [0.0; 4],
            shown_health: 1.0,
            shown_power: 1.0,
            since_hull_drop: f32::INFINITY,
            destroyed: None,
            hull_flash: 0.0,
        };
        v.snap();
        v
    }

    fn targets(&self) -> ([f32; 4], f32) {
        let mut f = [0.0; 4];
        if let Some(sh) = &self.status.shields {
            for (i, l) in sh.faces.iter().take(4).enumerate() {
                f[i] = *l;
            }
        }
        (f, self.status.health.unwrap_or(1.0))
    }

    /// Jump shown values to the targets (layout change, start-up).
    fn snap(&mut self) {
        let (f, h) = self.targets();
        self.shown_faces = f;
        self.shown_health = h;
        self.shown_power = if self.status.ship_powered { 1.0 } else { 0.0 };
    }

    /// Hull brightness factor: dim with the power plant off, eased in on
    /// power-up; fading out after destruction.
    pub fn hull_brightness(&self) -> f32 {
        let p = self.shown_power.clamp(0.0, 1.0);
        let s = p * p * (3.0 - 2.0 * p); // smoothstep: slow start, firm finish
        (UNPOWERED_BRIGHTNESS + (1.0 - UNPOWERED_BRIGHTNESS) * s) * self.destroyed_fx().1
    }

    /// The game dropped the vehicle. If the hull was hit just before, the ship
    /// was destroyed: start the red flash and fade. Returns true if so.
    pub fn vehicle_lost(&mut self) -> bool {
        if self.destroyed.is_none() && self.since_hull_drop < DESTROYED_WITHIN_S {
            self.destroyed = Some(0.0);
            return true;
        }
        false
    }

    /// (red flash 0..1, fade 1..ghost) for a destroyed ship; (0, 1) otherwise.
    pub fn destroyed_fx(&self) -> (f32, f32) {
        let Some(t) = self.destroyed else { return (0.0, 1.0) };
        let flash = (1.0 - t / DESTROY_FLASH_S).clamp(0.0, 1.0);
        let f = ((t - DESTROY_FLASH_S) / DESTROY_FADE_S).clamp(0.0, 1.0);
        let fade = 1.0 - (1.0 - DESTROYED_GHOST) * f * f * (3.0 - 2.0 * f);
        (flash, fade)
    }

    /// Applies a new status. Returns true if anything visible changed.
    /// A face that dropped by more than HIT_EPS flashes (only while the
    /// shield generators run; with them off the drain isn't a hit).
    pub fn apply(&mut self, new: ShipStatus) -> bool {
        let mut changed = false;
        // Vehicle data again (respawned, or back in a seat): no longer destroyed.
        if self.destroyed.take().is_some() {
            changed = true;
        }
        if let (Some(a), Some(b)) = (self.status.health, new.health) {
            if b < a - 0.001 {
                self.since_hull_drop = 0.0;
                // The hull lost health: a hit landed on it.
                self.hull_flash = 1.0;
                changed = true;
            }
        }
        // The game's hit light came on with no shield left to take it.
        let shields_empty = new.shields.as_ref().is_none_or(|s| !s.powered || s.faces.iter().all(|f| *f < SHIELD_EMPTY));
        if new.hit_light && !self.status.hit_light && shields_empty {
            self.hull_flash = 1.0;
            changed = true;
        }
        let mut relayout = false;
        match (&self.status.shields, &new.shields) {
            (Some(old), Some(cur)) if old.faces.len() == cur.faces.len() => {
                for (i, (o, c)) in old.faces.iter().zip(&cur.faces).enumerate().take(4) {
                    // With the generators off the faces drain on their own:
                    // that's not a hit, so no flash.
                    if *c < *o - HIT_EPS && cur.powered {
                        // Full flash for a fresh hit; under sustained fire
                        // (still flashing) a gentler top-up, not a blinding glow.
                        self.flash[i] = if self.flash[i] > 0.15 { self.flash[i].max(0.55) } else { 1.0 };
                        // A new ring in the weakest (oldest) slot.
                        let slot = &mut self.ripples[i];
                        let j = (0..RIPPLES).min_by(|a, b| slot[*a].total_cmp(&slot[*b])).unwrap();
                        slot[j] = 1.0;
                        changed = true;
                    }
                    if (c - o).abs() > CHANGE_EPS {
                        changed = true;
                    }
                }
                if old.powered != cur.powered {
                    changed = true;
                }
            }
            (a, b) => {
                changed |= a != b;
                relayout = true;
            }
        }
        match (self.status.health, new.health) {
            (Some(a), Some(b)) => changed |= (a - b).abs() > CHANGE_EPS,
            (a, b) => changed |= a.is_some() != b.is_some(),
        }
        changed |= self.status.alert != new.alert;
        changed |= self.status.ship_powered != new.ship_powered;
        // Keep sub-threshold drift too, so small steps accumulate correctly.
        self.status = new;
        if relayout {
            // Face layout changed: no easing between unrelated slots.
            self.snap();
            self.flash = [0.0; 4];
            self.ripples = [[0.0; RIPPLES]; 4];
        }
        changed
    }

    /// Advances flash decay and easing. Returns true while anything is still
    /// moving (needs redraws).
    pub fn update(&mut self, dt: f32) -> bool {
        let k = (-dt / FLASH_TAU).exp();
        let mut active = false;
        self.since_hull_drop += dt;
        if self.hull_flash > 0.0 {
            self.hull_flash *= (-dt / HULL_FLASH_TAU).exp();
            if self.hull_flash < 0.01 {
                self.hull_flash = 0.0;
            }
            active = true;
        }
        if let Some(t) = &mut self.destroyed {
            if *t < DESTROY_FLASH_S + DESTROY_FADE_S {
                *t += dt;
                active = true;
            }
        }
        let e = 1.0 - (-dt / EASE_TAU).exp();
        let (tf, th) = self.targets();
        for (s, t) in self.shown_faces.iter_mut().zip(tf) {
            // Big steps ease; small ones (the game's slow regen is ~0.13 % per
            // update) are taken as they come, but still count as a change so
            // the hologram and the panel redraw.
            if (*s - t).abs() > 0.002 {
                *s += (t - *s) * e;
                active = true;
            } else if *s != t {
                *s = t;
                active = true;
            }
        }
        if (self.shown_health - th).abs() > 0.002 {
            self.shown_health += (th - self.shown_health) * e;
            active = true;
        } else if self.shown_health != th {
            self.shown_health = th;
            active = true;
        }
        if self.status.ship_powered {
            if self.shown_power < 1.0 {
                self.shown_power = (self.shown_power + dt / POWER_UP_S).min(1.0);
                active = true;
            }
        } else if self.shown_power > 0.002 {
            self.shown_power *= (-dt / POWER_DOWN_TAU).exp();
            active = true;
        } else {
            self.shown_power = 0.0;
        }
        for f in &mut self.flash {
            if *f > 0.01 {
                *f *= k;
                active = true;
            } else {
                *f = 0.0;
            }
        }
        // Hit waves run at an even pace, so the travel is visible.
        for r in self.ripples.iter_mut().flatten() {
            if *r > 0.0 {
                *r = (*r - dt / RIPPLE_S).max(0.0);
                active = true;
            }
        }
        active
    }
}

/// Hull colour for a health value: cyan when healthy, through amber and orange,
/// to red near destruction. `None` (no health source) stays cyan.
pub fn health_color(health: Option<f32>) -> Vec3 {
    // Ships can be destroyed well above 0 % (an F7A Hornet Mk II died at 34,
    // 63.5, 55 and 40 %), so 50 % and below is red: the danger zone. The
    // colour moves quickly from cyan to red between 75 and 50 %.
    const STOPS: [(f32, Vec3); 6] = [
        (0.00, Vec3::new(1.00, 0.12, 0.10)), // red
        (0.50, Vec3::new(1.00, 0.12, 0.10)), // red
        (0.59, Vec3::new(1.00, 0.45, 0.15)), // orange
        (0.67, Vec3::new(1.00, 0.72, 0.25)), // amber
        (0.75, Vec3::new(0.25, 0.85, 1.00)), // cyan
        (1.00, Vec3::new(0.25, 0.85, 1.00)),
    ];
    let h = health.unwrap_or(1.0).clamp(0.0, 1.0);
    for w in STOPS.windows(2) {
        let (a, ca) = w[0];
        let (b, cb) = w[1];
        if h <= b {
            let t = (h - a) / (b - a);
            return ca.lerp(cb, t);
        }
    }
    STOPS[STOPS.len() - 1].1
}

#[cfg(test)]
mod tests {

    #[test]
    fn rapid_hits_overlap_instead_of_restarting() {
        let mut v = ShipView::new(ShipStatus::full(4));
        let mut s = v.status.clone();
        // Three hits on the front, 0.2 s apart.
        for _ in 0..3 {
            s.shields.as_mut().unwrap().faces[0] -= 0.03;
            v.apply(s.clone());
            for _ in 0..4 {
                v.update(0.05);
            }
        }
        let mut live: Vec<f32> = v.ripples[0].iter().copied().filter(|r| *r > 0.01).collect();
        live.sort_by(|a, b| b.total_cmp(a));
        assert_eq!(live.len(), 3, "three rings travelling at once: {live:?}");
        assert!(live[0] > live[1] && live[1] > live[2], "each at its own stage: {live:?}");
        // A fifth and sixth hit reuse the oldest slots; no more than RIPPLES at once.
        for _ in 0..3 {
            s.shields.as_mut().unwrap().faces[0] -= 0.03;
            v.apply(s.clone());
        }
        assert_eq!(v.ripples[0].iter().filter(|r| **r > 0.01).count(), RIPPLES);
        assert!(v.ripples[1].iter().all(|r| *r == 0.0), "other faces untouched");
    }

    #[test]
    fn hull_hits_flash_the_hull() {
        let mut v = ShipView::new(ShipStatus::full(1));
        let mut s = v.status.clone();
        // Shield up: the hit light alone doesn't flash the hull (the shield ripples).
        s.hit_light = true;
        v.apply(s.clone());
        assert_eq!(v.hull_flash, 0.0);
        s.hit_light = false;
        v.apply(s.clone());
        // Shield empty: the hit light flashes the hull.
        s.shields.as_mut().unwrap().faces[0] = 0.0;
        v.apply(s.clone());
        s.hit_light = true;
        v.apply(s.clone());
        assert_eq!(v.hull_flash, 1.0);
        for _ in 0..40 {
            v.update(0.05);
        }
        assert_eq!(v.hull_flash, 0.0);
        // Hull losing health flashes it too.
        s.health = Some(0.9);
        v.apply(s);
        assert_eq!(v.hull_flash, 1.0);
    }

    #[test]
    fn vanishing_right_after_a_hull_hit_is_destruction() {
        let mut v = ShipView::new(ShipStatus::full(1));
        let mut s = v.status.clone();
        s.health = Some(0.43);
        v.apply(s.clone());
        for _ in 0..100 {
            v.update(0.05);
        }
        // Leaving the seat long after the last hit: not destroyed.
        assert!(!v.vehicle_lost());
        assert_eq!(v.destroyed_fx(), (0.0, 1.0));
        // A final hit (43 -> 34 %), then the vehicle vanishes: destroyed.
        s.health = Some(0.34);
        v.apply(s.clone());
        v.update(0.05);
        assert!(v.vehicle_lost());
        assert!(v.destroyed_fx().0 > 0.5, "red flash first");
        for _ in 0..60 {
            v.update(0.05);
        }
        let (flash, fade) = v.destroyed_fx();
        assert_eq!(flash, 0.0);
        assert!(fade < 0.1, "faded to a ghost: {fade}");
        // Back in a ship: normal again.
        s.health = Some(1.0);
        v.apply(s);
        assert_eq!(v.destroyed_fx(), (0.0, 1.0));
    }

    #[test]
    fn draining_with_generators_off_does_not_flash() {
        let mut v = ShipView::new(ShipStatus::full(4));
        let mut s = v.status.clone();
        s.shields.as_mut().unwrap().powered = false;
        v.apply(s.clone());
        for _ in 0..20 {
            for f in &mut s.shields.as_mut().unwrap().faces {
                *f = (*f - 0.015).max(0.0); // the game's drain, ~30 %/s
            }
            v.apply(s.clone());
            assert_eq!(v.flash, [0.0; 4]);
        }
        // Powered again: a real hit flashes.
        s.shields.as_mut().unwrap().powered = true;
        v.apply(s.clone());
        s.shields.as_mut().unwrap().faces[0] -= 0.05;
        v.apply(s);
        assert_eq!(v.flash[0], 1.0);
    }

    #[test]
    fn slow_regen_still_redraws() {
        // The game's regen: ~0.13 % per update. Each one must trigger a redraw.
        let mut v = ShipView::new(ShipStatus::full(1));
        let mut level = 0.5;
        let set = |v: &mut ShipView, l: f32| {
            let mut s = v.status.clone();
            s.shields.as_mut().unwrap().faces[0] = l;
            v.apply(s);
        };
        set(&mut v, level);
        for _ in 0..100 {
            v.update(0.05);
        }
        for _ in 0..20 {
            level += 0.0013;
            set(&mut v, level);
            assert!(v.update(0.05), "a small regen step must redraw");
            assert!((v.shown_faces[0] - level).abs() < 0.003);
        }
    }

    use super::*;

    #[test]
    fn power_off_dims_fast_and_power_up_fades_in() {
        let mut v = ShipView::new(ShipStatus::full(4));
        assert_eq!(v.hull_brightness(), 1.0);
        let mut off = v.status.clone();
        off.ship_powered = false;
        assert!(v.apply(off.clone()));
        for _ in 0..30 {
            v.update(1.0 / 60.0);
        }
        assert!((v.hull_brightness() - UNPOWERED_BRIGHTNESS).abs() < 0.01);
        let mut on = off;
        on.ship_powered = true;
        assert!(v.apply(on));
        for _ in 0..30 {
            v.update(1.0 / 60.0);
        }
        let mid = v.hull_brightness();
        assert!(mid > UNPOWERED_BRIGHTNESS + 0.05 && mid < 0.95, "half-way {mid}");
        for _ in 0..40 {
            v.update(1.0 / 60.0);
        }
        assert_eq!(v.hull_brightness(), 1.0);
    }
}

/// The shield colour bubble.rs draws for a face strength (keep in step with
/// its fragment shader), as 8-bit RGB for the panel readout.
pub fn shield_rgb8(level: f32) -> [u8; 3] {
    let l = level.clamp(0.0, 1.0);
    let white = Vec3::new(1.0, 1.0, 1.0);
    let pale = Vec3::new(1.0, 0.72, 0.42);
    let orange = Vec3::new(1.0, 0.45, 0.08);
    let red = Vec3::new(0.90, 0.08, 0.04);
    let darkred = Vec3::new(0.45, 0.02, 0.01);
    let c = if l > 0.90 {
        white
    } else if l > 0.80 {
        pale.lerp(white, (l - 0.80) / 0.10)
    } else if l > 0.62 {
        orange.lerp(pale, (l - 0.62) / 0.18)
    } else if l > 0.58 {
        red.lerp(orange, (l - 0.58) / 0.04)
    } else if l > 0.30 {
        red
    } else {
        darkred.lerp(red, l / 0.30)
    };
    // Lift the darkest reds so they stay readable as text.
    let c = c.max(Vec3::splat(0.25));
    [(c.x * 255.0) as u8, (c.y * 255.0) as u8, (c.z * 255.0) as u8]
}
