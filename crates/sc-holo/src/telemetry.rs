//! Live data from the game's telemetry service, through CIG's official
//! `sc-telemetry-client` (connects, streams ~20 Hz, reconnects with backoff).
//!
//! The client runs on a small tokio runtime in its own thread. The render loop
//! polls [`Telemetry::poll`] each tick and gets the newest [`Snapshot`] if one
//! arrived since the last call. sc-holo only reads: it never triggers actions.
//!
//! The passphrase comes from the `SC_HOLO_PASSPHRASE` environment variable or
//! from `sc-holo.local.toml` (gitignored; the app's passphrase box saves it
//! there). It is never logged.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sc_telemetry_client::{stream, ConnectionStatus, Passphrase};
use sc_telemetry_proto::v1::{vehicle_annunciator::AnnunciatorState, TelemetryStreamResponse};

pub const DEFAULT_ADDR: &str = "127.0.0.1:2942";
const PASSPHRASE_ENV: &str = "SC_HOLO_PASSPHRASE";
pub const LOCAL_CONFIG: &str = "sc-holo.local.toml";

/// A stream that delivers no new frame for this long counts as frozen
/// (the docs: if the sequence stops increasing, the stream is frozen).
const STALE_AFTER: Duration = Duration::from_secs(2);

/// What sc-holo needs from one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Where the player is, for the log: game state and mode, seat, which blocks the frame has.
    pub context: String,
    /// All warning lights, for the log (power, weapons, thrusters, ...).
    pub warnings: String,
    /// Game mode id ("SC_Default", "EA_Duel", ...); empty from the test game.
    pub game_mode: String,
    /// Raw flight and force-feedback numbers, for working out what follows turning.
    pub flight_debug: String,
    pub sequence: u64,
    /// Game time of the frame (ms), for rates such as turn speed.
    pub game_time_ms: i64,
    /// Recoil and stall-warning shaker (0..1), from the force-feedback block.
    pub gunfire: f32,
    pub stick_shaker: f32,
    /// `None` when not seated at a vehicle's controls (on foot, turret, passenger, menus).
    pub vehicle: Option<Vehicle>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    pub name: String,
    pub class_name: String,
    pub health: Option<f32>,
    /// (overall level, per-face levels in Front, Back, Left, Right order).
    pub shields: Option<(f32, Vec<f32>)>,
    /// `None` when the frame has no power block.
    pub shield_generators: Option<bool>,
    pub shield_emitters: Option<bool>,
    /// Power plant (reactor) on; `None` when the frame has no power block.
    pub powerplants: Option<bool>,
    pub shield_annunciator: Annunciator,
    /// "Incoming projectile hit" light: on/flashing while taking fire.
    pub hit_light: bool,
    /// Flight instruments, when the frame has them.
    pub flight: Option<Flight>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    /// Compass heading, degrees 0..360.
    pub heading: f32,
    /// Climb (+) or descent (-), m/s.
    pub vertical_speed: f32,
    /// Current G-load, when the ship has a G-meter.
    pub g: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Annunciator {
    Unknown,
    Nominal,
    Off,
    Minor { flashing: bool },
    Major { flashing: bool },
}

impl From<i32> for Annunciator {
    fn from(v: i32) -> Self {
        match AnnunciatorState::try_from(v) {
            Ok(AnnunciatorState::Nominal) => Annunciator::Nominal,
            Ok(AnnunciatorState::Off) => Annunciator::Off,
            Ok(AnnunciatorState::MinorFlashing) => Annunciator::Minor { flashing: true },
            Ok(AnnunciatorState::MinorOn) => Annunciator::Minor { flashing: false },
            Ok(AnnunciatorState::MajorFlashing) => Annunciator::Major { flashing: true },
            Ok(AnnunciatorState::MajorOn) => Annunciator::Major { flashing: false },
            _ => Annunciator::Unknown,
        }
    }
}

fn snapshot(frame: &TelemetryStreamResponse) -> Snapshot {
    let sequence = frame.header.as_ref().map_or(0, |h| h.sequence);
    let vehicle = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()).map(|s| Vehicle {
        name: s.name.clone(),
        class_name: s.class_name.clone(),
        health: s.health,
        shields: s.shields.as_ref().map(|sh| (sh.level, sh.faces.clone())),
        shield_generators: s.power.as_ref().map(|p| p.shield_generators),
        shield_emitters: s.power.as_ref().map(|p| p.shield_emitters),
        powerplants: s.power.as_ref().map(|p| p.powerplants),
        shield_annunciator: s.annunciators.as_ref().map_or(Annunciator::Unknown, |a| a.shld.into()),
        hit_light: s.annunciators.as_ref().is_some_and(|a| {
            matches!(Annunciator::from(a.hit), Annunciator::Minor { .. } | Annunciator::Major { .. })
        }),
        flight: s.flight.as_ref().and_then(|f| f.instruments.as_ref()).map(|i| Flight {
            heading: i.heading,
            vertical_speed: i.vertical_speed_indicator,
            g: i.g_meter.as_ref().map(|g| g.current),
        }),
    });
    let ff = frame.force_feedback.as_ref();
    let game = frame.game.as_ref();
    let actor = frame.actor.as_ref().and_then(|a| a.state.as_ref());
    let context = format!(
        "game {:?} mode {:?} | actor {} {:?} {:?} seat {:?} | vehicle {} weapons {} turret {}",
        game.map(|g| sc_telemetry_proto::v1::GameState::try_from(g.state).map_or("?".into(), |s| format!("{s:?}"))),
        game.map(|g| g.game_mode.as_str()).unwrap_or(""),
        if frame.actor.is_some() { "yes" } else { "no" },
        actor.map(|a| sc_telemetry_proto::v1::ActorLocomotionState::try_from(a.locomotion).map_or("?".into(), |s| format!("{s:?}"))),
        actor.map(|a| sc_telemetry_proto::v1::ActorCrewRole::try_from(a.crew_role).map_or("?".into(), |s| format!("{s:?}"))),
        actor.map(|a| a.seat_name.as_str()).unwrap_or(""),
        if frame.vehicle.as_ref().is_some_and(|v| v.state.is_some()) { "yes" } else if frame.vehicle.is_some() { "empty" } else { "no" },
        if frame.weapons.is_some() { "yes" } else { "no" },
        if frame.turret.is_some() { "yes" } else { "no" },
    );
    let inst = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()).and_then(|s| s.flight.as_ref()).and_then(|f| f.instruments.as_ref());
    let axes = |a: Option<&sc_telemetry_proto::v1::FeedbackAxes>| {
        a.map_or("-".to_owned(), |a| {
            let f = |x: Option<&sc_telemetry_proto::v1::AxisFeedback>| x.map_or("-".to_owned(), |x| format!("{:.2}/{:.2}", x.resistance, x.damping));
            format!("x {} y {} z {}", f(a.x.as_ref()), f(a.y.as_ref()), f(a.z.as_ref()))
        })
    };
    let ffb = frame.force_feedback.as_ref();
    let st = frame.vehicle.as_ref().and_then(|v| v.state.as_ref());
    let flight_debug = format!(
        "health {:?} shields {:?} power gen {:?} emit {:?} plant {:?} ann {:?} | hdg {} vs {} spd {} g {} | ff angular(res/damp) [{}] linear [{}] gun {:.2} shaker {:.2}",
        st.map(|s| s.health),
        st.and_then(|s| s.shields.as_ref()).map(|sh| (sh.level, sh.faces.clone())),
        st.and_then(|s| s.power.as_ref()).map(|p| p.shield_generators),
        st.and_then(|s| s.power.as_ref()).map(|p| p.shield_emitters),
        st.and_then(|s| s.power.as_ref()).map(|p| p.powerplants),
        st.and_then(|s| s.annunciators.as_ref()).map(|a| a.shld),
        inst.map_or("-".into(), |i| format!("{:.1}", i.heading)),
        inst.map_or("-".into(), |i| format!("{:.1}", i.vertical_speed_indicator)),
        inst.map_or("-".into(), |i| format!("{:.0}", i.speed)),
        inst.and_then(|i| i.g_meter.as_ref()).map_or("-".into(), |g| format!("{:.2}", g.current)),
        axes(ffb.and_then(|f| f.angular.as_ref())),
        axes(ffb.and_then(|f| f.linear.as_ref())),
        ffb.map_or(0.0, |f| f.gunfire),
        ffb.map_or(0.0, |f| f.stick_shaker),
    );
    let warnings = st.and_then(|s| s.annunciators.as_ref()).map_or(String::new(), |a| {
        use sc_telemetry_proto::v1::vehicle_annunciator::AnnunciatorState as A;
        let n = |v: i32| A::try_from(v).map_or("?".to_owned(), |s| {
            format!("{s:?}").replace("AnnunciatorState", "")
        });
        format!(
            "pwr {} wpn {} thr {} shld {} cool {} qdrv {} radr {} prox {} hit {} misl {}",
            n(a.pwr), n(a.wpn), n(a.thr), n(a.shld), n(a.cool), n(a.qdrv), n(a.radr), n(a.prox), n(a.hit), n(a.misl)
        )
    });
    Snapshot {
        warnings,
        game_mode: game.map(|g| g.game_mode.clone()).unwrap_or_default(),
        context,
        flight_debug,
        sequence,
        game_time_ms: frame.header.as_ref().map_or(0, |h| h.game_time_unix_ms),
        gunfire: ff.map_or(0.0, |f| f.gunfire),
        stick_shaker: ff.map_or(0.0, |f| f.stick_shaker),
        vehicle,
    }
}

/// Connection state shown in the window title and the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Off,
    /// No passphrase configured.
    NoPassphrase,
    Connecting,
    Disconnected(Option<String>),
    /// Connected and frames arriving.
    Live,
    /// Connected but no new frame for a while (game paused, loading, frozen stream).
    Stale,
    /// The game refused the passphrase; the client stops dialling.
    Rejected,
}

impl std::fmt::Display for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Link::Off => write!(f, "telemetry off"),
            Link::NoPassphrase => write!(f, "telemetry: no passphrase"),
            Link::Connecting => write!(f, "telemetry: connecting"),
            Link::Disconnected(None) => write!(f, "telemetry: waiting for game"),
            Link::Disconnected(Some(e)) => write!(f, "telemetry: waiting for game ({e})"),
            Link::Live => write!(f, "telemetry: live"),
            Link::Stale => write!(f, "telemetry: no new frames"),
            Link::Rejected => write!(f, "telemetry: passphrase rejected"),
        }
    }
}

#[derive(Default)]
struct Shared {
    status: Option<ConnectionStatus>,
    latest: Option<Snapshot>,
    fresh: bool,
    last_frame_at: Option<Instant>,
}

pub struct Telemetry {
    shared: Arc<Mutex<Shared>>,
    no_passphrase: bool,
    /// Set when this is dropped: the client thread hangs up and ends.
    stop: Arc<AtomicBool>,
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Checks a passphrase typed into the app and saves it to the local config
/// file, for next time. The value is never logged.
pub fn save_passphrase(raw: &str) -> Result<Passphrase, String> {
    let raw = raw.trim();
    let p = match Passphrase::parse(raw) {
        Ok(Some(p)) => p,
        Ok(None) => return Err("Paste the passphrase from the game first.".into()),
        Err(e) => return Err(format!("That doesn't look like the game's passphrase: {e}")),
    };
    let text = format!(
        "# sc-holo's local settings. Keep this file private: it holds your game\n\
         # telemetry passphrase (Options > Comms, FOIP, VR & Head Tracking).\n\
         passphrase = \"{raw}\"\n"
    );
    std::fs::write(LOCAL_CONFIG, text).map_err(|e| format!("Couldn't save it to {LOCAL_CONFIG}: {e}"))?;
    log!("telemetry: passphrase saved to {LOCAL_CONFIG}");
    Ok(p)
}



/// Reads the passphrase from the environment or the local config file.
/// Returns the source name for logging (never the value).
fn load_passphrase() -> Result<Option<(Passphrase, &'static str)>, String> {
    let (raw, source) = if let Ok(v) = std::env::var(PASSPHRASE_ENV) {
        (v, PASSPHRASE_ENV)
    } else if Path::new(LOCAL_CONFIG).exists() {
        let text = std::fs::read_to_string(LOCAL_CONFIG).map_err(|e| format!("reading {LOCAL_CONFIG}: {e}"))?;
        // Minimal parse of `passphrase = "..."`; nothing else lives in this file yet.
        let value = text.lines().find_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("passphrase")?.trim_start().strip_prefix('=')?.trim();
            Some(rest.trim_matches('"').trim_matches('\'').to_owned())
        });
        match value {
            Some(v) => (v, LOCAL_CONFIG),
            None => return Err(format!("{LOCAL_CONFIG} has no `passphrase = \"...\"` line")),
        }
    } else {
        return Ok(None);
    };
    match Passphrase::parse(&raw) {
        Ok(Some(p)) => Ok(Some((p, source))),
        Ok(None) => Ok(None),
        // The error text describes the problem, not the value.
        Err(e) => Err(format!("passphrase from {source} is not valid: {e}")),
    }
}

impl Telemetry {
    /// Starts the client thread. Without a passphrase, nothing is dialled and the
    /// link reports `NoPassphrase` (the game always requires one).
    pub fn start(addr: &str) -> Telemetry {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        match load_passphrase() {
            Ok(Some((p, source))) => {
                log!("telemetry: passphrase from {source}; dialling {addr}");
                Self::start_with(addr, p)
            }
            Ok(None) => {
                log!(
                    "telemetry: no passphrase. Copy it from the game (Options > Comms, FOIP, VR & Head Tracking) into \
                     the passphrase box in the panel (saved to {LOCAL_CONFIG}), or set {PASSPHRASE_ENV}. \
                     Test keys stay active."
                );
                Telemetry { shared, no_passphrase: true, stop }
            }
            Err(e) => {
                log!("telemetry: {e}. Test keys stay active.");
                Telemetry { shared, no_passphrase: true, stop }
            }
        }
    }

    /// Starts the client thread with this passphrase.
    pub fn start_with(addr: &str, passphrase: Passphrase) -> Telemetry {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let addr = addr.to_owned();
        let thread_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(e) => {
                        log!("telemetry: cannot start runtime: {e}");
                        return;
                    }
                };
                rt.block_on(run(addr, passphrase, thread_shared, thread_stop));
            })
            .expect("spawn telemetry thread");
        Telemetry { shared, no_passphrase: false, stop }
    }

    /// The in-app Demo: plays `frames` (20 per second, looping) on the demo
    /// clock instead of dialling the game. While paused the current frame
    /// holds and the link stays live.
    pub fn playback(frames: Vec<TelemetryStreamResponse>, clock: Arc<Mutex<crate::demo::Clock>>) -> Telemetry {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_shared, thread_stop) = (Arc::clone(&shared), Arc::clone(&stop));
        let hz = crate::scenario::HZ;
        let length = frames.len() as f32 / hz;
        std::thread::Builder::new()
            .name("demo".into())
            .spawn(move || {
                let mut last = Instant::now();
                let mut shown = usize::MAX;
                while !thread_stop.load(Ordering::Relaxed) && !frames.is_empty() {
                    std::thread::sleep(Duration::from_secs_f32(1.0 / hz));
                    let now = Instant::now();
                    let dt = (now - last).as_secs_f32();
                    last = now;
                    let pos = {
                        let mut c = clock.lock().unwrap();
                        if !c.paused {
                            c.pos = (c.pos + dt) % length;
                        }
                        c.pos
                    };
                    let i = ((pos * hz) as usize).min(frames.len() - 1);
                    let mut s = thread_shared.lock().unwrap();
                    s.status = Some(ConnectionStatus::Connected);
                    s.last_frame_at = Some(now);
                    if i != shown {
                        shown = i;
                        s.latest = Some(snapshot(&frames[i]));
                        s.fresh = true;
                    }
                }
            })
            .expect("spawn demo thread");
        Telemetry { shared, no_passphrase: false, stop }
    }

    /// A disabled stand-in (`--no-telemetry`).
    pub fn off() -> Telemetry {
        Telemetry { shared: Arc::new(Mutex::new(Shared::default())), no_passphrase: false, stop: Arc::new(AtomicBool::new(true)) }
    }

    /// The newest snapshot if one arrived since the last call.
    pub fn poll(&self) -> Option<Snapshot> {
        let mut s = self.shared.lock().unwrap();
        if s.fresh {
            s.fresh = false;
            s.latest.clone()
        } else {
            None
        }
    }

    pub fn link(&self) -> Link {
        if self.no_passphrase {
            return Link::NoPassphrase;
        }
        let s = self.shared.lock().unwrap();
        match &s.status {
            None => Link::Off,
            Some(ConnectionStatus::Connecting) => Link::Connecting,
            Some(ConnectionStatus::Unauthenticated) => Link::Rejected,
            Some(ConnectionStatus::Disconnected { last_error }) => Link::Disconnected(last_error.clone()),
            Some(ConnectionStatus::Connected | ConnectionStatus::Stale) => match s.last_frame_at {
                Some(t) if t.elapsed() < STALE_AFTER => Link::Live,
                _ => Link::Stale,
            },
        }
    }
}

async fn run(addr: String, passphrase: Passphrase, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    let (senders, mut rx) = stream::channels();
    let _task = stream::spawn(
        stream::Dial { addr, passphrase: Some(passphrase), after_rejection: false, fast_until: None },
        senders,
    );
    shared.lock().unwrap().status = Some(rx.status.borrow().clone());
    let mut last_seq = None;
    loop {
        tokio::select! {
            // Dropped (switching between the game and the demo, or quitting):
            // returning ends the runtime, which hangs up the connection.
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if stop.load(Ordering::Relaxed) { break; }
            }
            r = rx.frames.changed() => {
                if r.is_err() { break; }
                let snap = rx.frames.borrow_and_update().as_ref().map(snapshot);
                if let Some(snap) = snap {
                    // A repeated sequence is the same frame sent again.
                    if last_seq == Some(snap.sequence) { continue; }
                    last_seq = Some(snap.sequence);
                    let mut s = shared.lock().unwrap();
                    s.latest = Some(snap);
                    s.fresh = true;
                    s.last_frame_at = Some(Instant::now());
                }
            }
            r = rx.status.changed() => {
                if r.is_err() { break; }
                let st = rx.status.borrow_and_update().clone();
                if matches!(st, ConnectionStatus::Unauthenticated) {
                    log!("telemetry: the game refused the passphrase. Paste the current one from the game's options \
                          into sc-holo's passphrase box.");
                }
                shared.lock().unwrap().status = Some(st);
            }
        }
    }
}
