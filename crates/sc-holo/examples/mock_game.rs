//! A fake game for testing sc-holo's telemetry path without Star Citizen.
//!
//! Runs CIG's `sc-telemetry-mock` server on a loopback port with a scripted
//! one-minute scenario at 20 Hz, then ends the stream; sc-holo reconnects and the
//! scenario replays. Run it, then start sc-holo with the printed address:
//!
//!   cargo run --release -p sc-holo --example mock_game
//!   $env:SC_HOLO_PASSPHRASE = "mock-passphrase"
//!   .\target\release\sc-holo.exe --telemetry-addr <printed address>
//!
//! Another ship: `--ship "Anvil F7C Hornet Mk II" ANVL_Hornet_F7C_Mk2` (name, class name).
//! Shield layout: `--faces 4` (default, quadrant), `--faces 2` (front/back: port hits
//! land on the front, starboard on the back) or `--faces 1` (one bubble).
//!
//! Scenario (seconds): 0–4 main menu · 4 seated in a Mercury · 8–11 front shield
//! under fire until it collapses · 11–14 port then starboard hits · 14–20 hull
//! damage to 55 % · 24 shield generators off (quantum travel) · 30 on again ·
//! 40–43 out of the seat · 43–60 seated, shields regenerating.
//!
//! Flying (for lean and shake): 8–14 right turn while firing · 14–17 hard climbing
//! left pull at 6.5 G · 17–20 dive · 30–36 gentle left turn, stall shaker at
//! 34–36 · 44–56 S-turns.
//! Power: 36–39 whole ship off (power plant and shields), back on at 39.

use std::time::Duration;

use sc_telemetry_mock::MockServer;
use sc_telemetry_proto::v1::{
    vehicle_annunciator::AnnunciatorState, ForceFeedbackFrame, FrameHeader, GameFrame, GameState, Gauge,
    TelemetryStreamResponse, VehicleAnnunciator, VehicleFlight, VehicleFlightInstruments, VehicleFrame,
    VehiclePowerState, VehicleShields, VehicleState,
};

/// (turn rate deg/s, climb m/s, G, gunfire 0..1, stall shaker 0..1) at time t.
fn flying(t: f32) -> (f32, f32, f32, f32, f32) {
    let firing = |a: f32, b: f32| if (a..b).contains(&t) && (t * 10.0) as i32 % 2 == 0 { 0.8 } else { 0.0 };
    match t {
        t if (8.0..14.0).contains(&t) => (35.0, 0.0, 2.5, firing(8.0, 11.0), 0.0),
        t if (14.0..17.0).contains(&t) => (-40.0, 80.0, 6.5, 0.0, 0.0),
        t if (17.0..20.0).contains(&t) => (0.0, -60.0, 4.0, 0.0, 0.0),
        t if (30.0..36.0).contains(&t) => (-15.0, 0.0, 1.3, 0.0, if t >= 34.0 { 0.7 } else { 0.0 }),
        t if (44.0..56.0).contains(&t) => {
            let r = 40.0 * (std::f32::consts::TAU * (t - 44.0) / 6.0).sin();
            (r, 0.0, 1.0 + r.abs() / 12.0, 0.0, 0.0)
        }
        _ => (0.0, 0.0, 1.0, 0.0, 0.0),
    }
}

const HZ: f32 = 20.0;
const SECONDS: f32 = 60.0;
const PASSPHRASE: &str = "mock-passphrase";

// Same shape as the game: a pause after a hit, a longer one after a collapse, then a steady climb.
const REGEN_DELAY: f32 = 2.5;
const REGEN_DELAY_COLLAPSED: f32 = 6.0;
const REGEN_PER_S: f32 = 0.12;

/// (time, face, damage) — faces in Front, Back, Left, Right order.
fn hits() -> Vec<(f32, usize, f32)> {
    let mut h = Vec::new();
    let mut t = 8.0;
    while t < 11.0 {
        h.push((t, 0, 0.09)); // sustained fire on the front
        t += 0.25;
    }
    for i in 0..4 {
        h.push((11.0 + i as f32 * 0.4, 2, 0.15)); // port
        h.push((12.5 + i as f32 * 0.4, 3, 0.12)); // starboard
    }
    h.push((16.0, 1, 0.3)); // one heavy hit to the back
    h
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (name, class) = match args.iter().position(|a| a == "--ship") {
            Some(i) if args.len() > i + 2 => (args[i + 1].clone(), args[i + 2].clone()),
            _ => ("Crusader Mercury Star Runner".to_owned(), "CRUS_Star_Runner".to_owned()),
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
    let mut faces = [1.0f32; 4];
    let mut last_hit = [f32::NEG_INFINITY; 4];
    let mut collapsed = [false; 4];
    let mut out = Vec::new();
    let mut step = 0u64;
    let mut t = 0.0f32;
    let mut heading = 90.0f32;
    while t < SECONDS {
        let reactor_on = !(36.0..39.0).contains(&t);
        let generators_on = !(24.0..30.0).contains(&t) && reactor_on;
        // Hits and regen (only while generators run; with them off the faces drain).
        for &(ht, face, dmg) in &hits {
            if ht >= t && ht < t + dt {
                let face = face_of(face);
                faces[face] = (faces[face] - dmg).max(0.0);
                last_hit[face] = t;
                collapsed[face] = faces[face] <= 0.0;
            }
        }
        for i in 0..n_faces {
            if !generators_on {
                faces[i] = (faces[i] - 0.5 * dt).max(0.0);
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
        let health = if t < 14.0 { 1.0 } else if t < 20.0 { 1.0 - 0.45 * (t - 14.0) / 6.0 } else { 0.55 };
        let faces_now = &faces[..n_faces];
        let level = faces_now.iter().sum::<f32>() / n_faces as f32;
        let seated = t >= 4.0 && !(40.0..43.0).contains(&t);
        let shld = if !generators_on {
            AnnunciatorState::Off
        } else if faces_now.iter().any(|f| *f <= 0.0) {
            AnnunciatorState::MajorFlashing
        } else if level < 0.5 {
            AnnunciatorState::MinorFlashing
        } else {
            AnnunciatorState::Nominal
        };

        let (turn, climb, g, gunfire, shaker) = flying(t);
        heading = (heading + turn * dt).rem_euclid(360.0);

        step += 1;
        out.push(TelemetryStreamResponse {
            force_feedback: seated.then(|| ForceFeedbackFrame { gunfire, stick_shaker: shaker, ..Default::default() }),
            header: Some(FrameHeader { sequence: step, game_time_unix_ms: (t * 1000.0) as i64 }),
            game: Some(GameFrame {
                state: if t < 4.0 { GameState::FrontEnd } else { GameState::InGame } as i32,
                ..Default::default()
            }),
            vehicle: seated.then(|| VehicleFrame {
                state: Some(VehicleState {
                    name: name.into(),
                    class_name: class.into(),
                    health: Some(health),
                    shields: Some(VehicleShields { level, faces: faces_now.to_vec() }),
                    power: Some(VehiclePowerState {
                        powerplants: reactor_on,
                        shield_generators: generators_on,
                        shield_emitters: generators_on,
                        ..Default::default()
                    }),
                    annunciators: Some(VehicleAnnunciator { shld: shld as i32, ..Default::default() }),
                    flight: Some(VehicleFlight {
                        instruments: Some(VehicleFlightInstruments {
                            speed: 180.0,
                            heading,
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
