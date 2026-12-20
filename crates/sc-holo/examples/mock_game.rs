//! A fake game for testing sc-holo's telemetry path without Star Citizen.
//!
//! Runs CIG's `sc-telemetry-mock` server on a loopback port with a scripted
//! four-minute fight at 20 Hz, then ends the stream; sc-holo reconnects and the
//! scenario replays. Run it, then start sc-holo with the printed address:
//!
//!   cargo run --release -p sc-holo --example mock_game
//!   $env:SC_HOLO_PASSPHRASE = "mock-passphrase"
//!   .\target\release\sc-holo.exe --telemetry-addr <printed address>
//!   (or the desktop shortcut "SC-Holo (test game)", which does both)
//!   `--dump` prints the script once a second instead of serving it.
//!
//! Ship: an RSI Perseus by default, with the names the real game uses. Another:
//! `--ship "Anvil F7A Hornet Mk II" ANVL_Hornet_F7A_Mk2` (name, class name).
//! Shield layout: `--faces 4` (default, quadrant), `--faces 2` (front/back halves:
//! side hits alternate between them) or `--faces 1` (one bubble).
//!
//! Numbers measured in the live game (Arena Commander, 2026-12-18/19): shields
//! regenerate ~3 %/s after a ~3 s pause (longer after a collapse), drain ~30 %/s
//! with the generators off, laser hits take 2-5 % off one face, ballistic hits
//! also damage the hull through a raised shield, the hull drops in steps once
//! the shield is down, ships die well above 0 % hull (34-63 % seen), and the
//! "hit" warning light flashes on incoming fire. No banking: the hologram no
//! longer leans on turns, so the script only climbs, dives and pulls G.
//!
//! Scenario (seconds):
//!     0-3    main menu, then seated in the Perseus, everything full
//!     6-14   skirmish: laser bursts on the front face (to ~50 %, red)
//!    14-20   laser fire on the port face (to ~65 %, orange)
//!    20-24   breather; regen starts after the pause
//!    24-34   heavy fire from behind: the back face collapses and hits spill
//!            onto the hull (~90 %); proximity warning; evasive 8-9 G, a dive
//!    34-42   ballistic hits on starboard: hull ~90 -> ~81 % with the shield up
//!    42-66   calm: everything regenerates
//!    66-70   whole ship powered down (hull dims, shields drain), back up at 70
//!   104-110  shields switched off: all faces drain to 0; on again at 110
//!   140-172  big fight: every face hammered and collapsing, hull hits in
//!            steps 81 -> 58 %, gunfire recoil, G spikes, stall shaker 158-161
//!   172-184  holding on at ~58 %, shields partly recover
//!   184-188  final burst: shields gone, hull 58 -> ~44 %, proximity alarm
//!   188      destroyed (the vehicle vanishes straight after a hull hit)
//!   188-196  on foot, respawning
//!   196-240  new Perseus, full health; light hits on the front at 205-210
//!            (ripple), regen, calm cruise

use std::time::Duration;

use sc_telemetry_mock::MockServer;
use sc_telemetry_proto::v1::{
    vehicle_annunciator::AnnunciatorState, ActorCrewRole, ActorFrame, ActorLocomotionState, ActorState,
    ForceFeedbackFrame, FrameHeader, GameFrame, GameState, Gauge, TelemetryStreamResponse, VehicleAnnunciator,
    VehicleFlight, VehicleFlightInstruments, VehicleFrame, VehiclePowerState, VehicleShields, VehicleState,
};

const HZ: f32 = 20.0;
const SECONDS: f32 = 240.0;
const PASSPHRASE: &str = "mock-passphrase";

// Shield behaviour, from the live game.
const REGEN_DELAY: f32 = 3.0;
const REGEN_DELAY_COLLAPSED: f32 = 6.0;
const REGEN_PER_S: f32 = 0.03;
const DRAIN_PER_S: f32 = 0.30;
/// Hull damage as a share of a hit that lands on an empty face.
const HULL_SHARE: f32 = 0.45;

const SEATED_AT: f32 = 3.0;
const DESTROYED_AT: f32 = 188.0;
const RESPAWN_AT: f32 = 196.0;
const FIGHT: (f32, f32) = (140.0, 172.0);

/// One hit: quadrant face (Front, Back, Left, Right), shield damage, hull damage
/// that goes through even with the shield up (ballistic).
#[derive(Clone, Copy)]
struct Hit {
    t: f32,
    face: usize,
    shield: f32,
    through: f32,
}

/// Small deterministic noise, so bursts don't look machine-made.
struct Lcg(u32);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

fn hits() -> Vec<Hit> {
    let mut rng = Lcg(7);
    let mut h = Vec::new();
    let burst = |h: &mut Vec<Hit>, t0: f32, t1: f32, every: f32, face: usize, dmg: f32, through: f32, rng: &mut Lcg| {
        let mut t = t0;
        while t < t1 {
            h.push(Hit { t, face, shield: dmg * (0.7 + 0.6 * rng.next()), through });
            t += every * (0.6 + 0.8 * rng.next());
        }
    };
    burst(&mut h, 6.0, 14.0, 0.35, 0, 0.025, 0.0, &mut rng); // front skirmish
    burst(&mut h, 14.0, 20.0, 0.5, 2, 0.03, 0.0, &mut rng); // port
    burst(&mut h, 24.0, 31.0, 0.25, 1, 0.045, 0.0, &mut rng); // from behind: back collapses
    burst(&mut h, 34.0, 42.0, 0.8, 3, 0.02, 0.008, &mut rng); // ballistic through the shield
    // Big fight: rotating pressure on every face.
    for (k, face) in [0, 2, 1, 3, 0, 1, 2, 3].iter().enumerate() {
        let t0 = FIGHT.0 + k as f32 * 4.0;
        burst(&mut h, t0, t0 + 4.0, 0.22, *face, 0.06, 0.004, &mut rng);
    }
    burst(&mut h, 176.0, 180.0, 0.6, 0, 0.03, 0.0, &mut rng); // stragglers while holding on
    for face in 0..4 {
        burst(&mut h, 184.0 + face as f32 * 0.2, 187.9, 0.3, face, 0.08, 0.006, &mut rng); // final burst
    }
    burst(&mut h, 205.0, 210.0, 0.7, 0, 0.03, 0.0, &mut rng); // new ship: light hits
    h.sort_by(|a, b| a.t.total_cmp(&b.t));
    h
}

/// (climb m/s, G, gunfire 0..1, stall shaker 0..1) at time t.
fn flying(t: f32) -> (f32, f32, f32, f32) {
    let pulse = |a: f32, b: f32, hz: f32| if (a..b).contains(&t) && ((t * hz) as i32) % 2 == 0 { 0.8 } else { 0.0 };
    let wave = |period: f32| (std::f32::consts::TAU * t / period).sin();
    match t {
        t if (6.0..20.0).contains(&t) => (25.0 * wave(5.0), 3.0 + 1.8 * wave(3.0).abs(), pulse(8.0, 12.0, 10.0), 0.0),
        t if (24.0..30.0).contains(&t) => (35.0 * wave(2.5), 6.5 + 2.5 * wave(1.5).abs(), 0.0, 0.0), // evasive, 8-9 G
        t if (30.0..33.0).contains(&t) => (-60.0, 4.5, 0.0, 0.0), // dive
        t if (33.0..42.0).contains(&t) => (20.0, 2.5, 0.0, 0.0),
        t if (FIGHT.0..FIGHT.1).contains(&t) => {
            let g = 4.0 + 5.5 * wave(4.0).abs(); // spikes to ~9.5 G
            let shaker = if (158.0..161.0).contains(&t) { 0.7 } else { 0.0 };
            (45.0 * wave(6.0), g, pulse(142.0, 150.0, 10.0), shaker)
        }
        t if (184.0..DESTROYED_AT).contains(&t) => (-30.0, 7.0, 0.0, 0.0),
        t if (205.0..210.0).contains(&t) => (10.0 * wave(4.0), 2.0, pulse(205.0, 208.0, 10.0), 0.0),
        _ => (6.0 * wave(20.0), 1.2, 0.0, 0.0), // cruising
    }
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (name, class) = match args.iter().position(|a| a == "--ship") {
            Some(i) if args.len() > i + 2 => (args[i + 1].clone(), args[i + 2].clone()),
            _ => ("RSI Perseus".to_owned(), "RSI_Perseus".to_owned()),
        };
        let n_faces = match args.iter().position(|a| a == "--faces").and_then(|i| args.get(i + 1)) {
            Some(v) => match v.parse::<usize>() {
                Ok(n @ (1 | 2 | 4)) => n,
                _ => panic!("--faces must be 1, 2 or 4"),
            },
            None => 4,
        };
        println!("ship: {name} ({class}), {n_faces} shield faces");
        let frames = scenario(&name, &class, n_faces);
        let n = frames.len();
        if args.iter().any(|a| a == "--dump") {
            // Every second: time, faces, hull, generators (for checking the script).
            for f in frames.iter().step_by(HZ as usize) {
                let t = f.header.as_ref().map_or(0, |h| h.game_time_unix_ms) as f32 / 1000.0;
                match f.vehicle.as_ref().and_then(|v| v.state.as_ref()) {
                    Some(s) => {
                        let sh = s.shields.as_ref().unwrap();
                        let fs: Vec<String> = sh.faces.iter().map(|v| format!("{:3.0}", v * 100.0)).collect();
                        println!(
                            "{t:5.0}s  faces [{}]  hull {:3.0}%  gen {}  plant {}",
                            fs.join(" "),
                            s.health.unwrap_or(0.0) * 100.0,
                            s.power.as_ref().unwrap().shield_generators,
                            s.power.as_ref().unwrap().powerplants
                        );
                    }
                    None => println!("{t:5.0}s  (no vehicle)"),
                }
            }
            return;
        }
        let mock = MockServer::builder()
            .frames(frames)
            .interval(Duration::from_millis((1000.0 / HZ) as u64))
            .passphrase(PASSPHRASE)
            .end_stream()
            .start()
            .await;
        println!("mock game listening on {}  ({n} frames, {SECONDS} s loop)", mock.addr());
        println!("passphrase: {PASSPHRASE}");
        println!("Ctrl-C to stop.");
        tokio::signal::ctrl_c().await.ok();
        mock.shutdown().await;
    });
}

fn scenario(name: &str, class: &str, n_faces: usize) -> Vec<TelemetryStreamResponse> {
    // Script hits are in quadrant order (Front, Back, Left, Right); fold them onto the layout.
    let face_of = |q: usize| match n_faces {
        1 => 0,
        2 => [0, 1, 0, 1][q],
        _ => q,
    };
    let dt = 1.0 / HZ;
    let hits = hits();
    let mut next_hit = 0;
    let mut faces = [1.0f32; 4];
    let mut last_hit = [f32::NEG_INFINITY; 4];
    let mut collapsed = [false; 4];
    let mut hull = 1.0f32;
    let mut last_any_hit = f32::NEG_INFINITY;
    let mut out = Vec::new();
    let mut step = 0u64;
    let mut t = 0.0f32;
    while t < SECONDS {
        // New ship after the respawn.
        if t >= RESPAWN_AT && t - dt < RESPAWN_AT {
            faces = [1.0; 4];
            hull = 1.0;
            collapsed = [false; 4];
            last_hit = [f32::NEG_INFINITY; 4];
        }
        let reactor_on = !(66.0..70.0).contains(&t);
        let generators_on = !(104.0..110.0).contains(&t) && reactor_on;
        let in_ship = t >= SEATED_AT && !(DESTROYED_AT..RESPAWN_AT).contains(&t);

        // Hits.
        while next_hit < hits.len() && hits[next_hit].t < t + dt {
            let h = hits[next_hit];
            next_hit += 1;
            if !in_ship {
                continue;
            }
            // On a front/back layout a side hit lands on either half: alternate.
            let f = if n_faces == 2 && h.face >= 2 { next_hit % 2 } else { face_of(h.face) };
            let taken = h.shield.min(faces[f]);
            faces[f] -= taken;
            hull -= h.through + (h.shield - taken) * HULL_SHARE;
            last_hit[f] = t;
            last_any_hit = t;
            if faces[f] <= 0.0 {
                collapsed[f] = true;
            }
        }
        // The script's arc: the hull comes down in steps through the big fight
        // (81 -> 58 %), holds at ~58 % until the final burst, which ends the ship.
        if (FIGHT.0..184.0).contains(&t) {
            let k = ((t - FIGHT.0) / (FIGHT.1 - FIGHT.0)).clamp(0.0, 1.0);
            hull = hull.max(0.81 + (0.58 - 0.81) * k);
        }
        if t < DESTROYED_AT {
            hull = hull.max(0.44);
        }
        // The killing blow lands in the last update before the vehicle vanishes.
        if (DESTROYED_AT - dt..DESTROYED_AT).contains(&t) {
            hull -= 0.05;
            last_any_hit = t;
        }
        // Regen, or drain with the generators off.
        for i in 0..n_faces {
            if !generators_on {
                faces[i] = (faces[i] - DRAIN_PER_S * dt).max(0.0);
                continue;
            }
            let delay = if collapsed[i] { REGEN_DELAY_COLLAPSED } else { REGEN_DELAY };
            if t - last_hit[i] >= delay {
                faces[i] = (faces[i] + REGEN_PER_S * dt).min(1.0);
                if faces[i] > 0.0 {
                    collapsed[i] = false;
                }
            }
        }

        let faces_now = &faces[..n_faces];
        let level = faces_now.iter().sum::<f32>() / n_faces as f32;
        let shld = if !generators_on {
            AnnunciatorState::Off
        } else if faces_now.iter().any(|f| *f <= 0.0) {
            AnnunciatorState::MajorOn
        } else if level < 0.5 {
            AnnunciatorState::MinorOn
        } else {
            AnnunciatorState::Nominal
        };
        let hit_light = if t - last_any_hit < 0.6 { AnnunciatorState::MajorFlashing } else { AnnunciatorState::Nominal };
        let prox = if (26.0..30.0).contains(&t) || (184.0..DESTROYED_AT).contains(&t) {
            AnnunciatorState::MajorOn
        } else {
            AnnunciatorState::Nominal
        };
        let (climb, g, gunfire, shaker) = flying(t);

        step += 1;
        out.push(TelemetryStreamResponse {
            force_feedback: in_ship.then(|| ForceFeedbackFrame { gunfire, stick_shaker: shaker, ..Default::default() }),
            header: Some(FrameHeader { sequence: step, game_time_unix_ms: (t * 1000.0) as i64 }),
            // No game mode: sc-holo doesn't save shield layouts from the test game.
            game: Some(GameFrame {
                state: if t < SEATED_AT { GameState::FrontEnd } else { GameState::InGame } as i32,
                ..Default::default()
            }),
            actor: (t >= SEATED_AT).then(|| ActorFrame {
                state: Some(ActorState {
                    locomotion: if in_ship { ActorLocomotionState::Seated } else { ActorLocomotionState::OnFoot } as i32,
                    crew_role: if in_ship { ActorCrewRole::Pilot } else { ActorCrewRole::Unspecified } as i32,
                    seat_name: if in_ship { format!("{class}_Pilot_Seat") } else { String::new() },
                    ..Default::default()
                }),
                ..Default::default()
            }),
            vehicle: in_ship.then(|| VehicleFrame {
                state: Some(VehicleState {
                    name: name.into(),
                    class_name: class.into(),
                    health: Some(hull.clamp(0.0, 1.0)),
                    shields: Some(VehicleShields { level, faces: faces_now.to_vec() }),
                    power: Some(VehiclePowerState {
                        powerplants: reactor_on,
                        shield_generators: generators_on,
                        shield_emitters: generators_on,
                        ..Default::default()
                    }),
                    annunciators: Some(VehicleAnnunciator {
                        pwr: if reactor_on { AnnunciatorState::Nominal } else { AnnunciatorState::Off } as i32,
                        shld: shld as i32,
                        hit: hit_light as i32,
                        prox: prox as i32,
                        ..Default::default()
                    }),
                    flight: Some(VehicleFlight {
                        instruments: Some(VehicleFlightInstruments {
                            speed: 150.0 + 60.0 * (t / 9.0).sin().abs(),
                            heading: 90.0,
                            vertical_speed_indicator: climb,
                            g_meter: Some(Gauge { current: g, max: g }),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            }),
            ..Default::default()
        });
        t += dt;
    }
    out
}
