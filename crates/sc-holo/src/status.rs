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
}

impl ShipStatus {
    pub fn full(face_count: usize) -> Self {
        ShipStatus {
            health: Some(1.0),
            shields: Some(Shields { level: 1.0, faces: vec![1.0; face_count], powered: true }),
            alert: Alert::None,
        }
    }
}

/// Smallest change worth a redraw (design: "shield change above ~1%").
const CHANGE_EPS: f32 = 0.01;
/// Flash decay time constant, seconds.
const FLASH_TAU: f32 = 0.18;
/// Easing time constant for shown levels, seconds. Telemetry arrives at 20 Hz;
/// this turns the steps (hits, regen ticks) into smooth motion.
const EASE_TAU: f32 = 0.12;

/// Status plus visual state derived from it (per-face hit flashes).
pub struct ShipView {
    pub status: ShipStatus,
    /// Flash intensity per face slot (0..1), decaying.
    pub flash: [f32; 4],
    /// Eased per-face levels and health actually drawn.
    pub shown_faces: [f32; 4],
    pub shown_health: f32,
}

impl ShipView {
    pub fn new(status: ShipStatus) -> Self {
        let mut v = ShipView { status, flash: [0.0; 4], shown_faces: [0.0; 4], shown_health: 1.0 };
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
    }

    /// Applies a new status. Returns true if anything visible changed.
    /// A face that dropped by more than 1% flashes.
    pub fn apply(&mut self, new: ShipStatus) -> bool {
        let mut changed = false;
        let mut relayout = false;
        match (&self.status.shields, &new.shields) {
            (Some(old), Some(cur)) if old.faces.len() == cur.faces.len() => {
                for (i, (o, c)) in old.faces.iter().zip(&cur.faces).enumerate().take(4) {
                    if *c < *o - CHANGE_EPS {
                        self.flash[i] = 1.0;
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
        // Keep sub-threshold drift too, so small steps accumulate correctly.
        self.status = new;
        if relayout {
            // Face layout changed: no easing between unrelated slots.
            self.snap();
            self.flash = [0.0; 4];
        }
        changed
    }

    /// Advances flash decay and easing. Returns true while anything is still
    /// moving (needs redraws).
    pub fn update(&mut self, dt: f32) -> bool {
        let k = (-dt / FLASH_TAU).exp();
        let mut active = false;
        let e = 1.0 - (-dt / EASE_TAU).exp();
        let (tf, th) = self.targets();
        for (s, t) in self.shown_faces.iter_mut().zip(tf) {
            if (*s - t).abs() > 0.002 {
                *s += (t - *s) * e;
                active = true;
            } else {
                *s = t;
            }
        }
        if (self.shown_health - th).abs() > 0.002 {
            self.shown_health += (th - self.shown_health) * e;
            active = true;
        } else {
            self.shown_health = th;
        }
        for f in &mut self.flash {
            if *f > 0.01 {
                *f *= k;
                active = true;
            } else {
                *f = 0.0;
            }
        }
        active
    }
}

/// Hull colour for a health value: cyan when healthy, through amber and orange,
/// to red near destruction. `None` (no health source) stays cyan.
pub fn health_color(health: Option<f32>) -> Vec3 {
    const STOPS: [(f32, Vec3); 5] = [
        (0.00, Vec3::new(1.00, 0.12, 0.10)), // red
        (0.25, Vec3::new(1.00, 0.45, 0.15)), // orange
        (0.50, Vec3::new(1.00, 0.72, 0.25)), // amber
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
    STOPS[4].1
}
