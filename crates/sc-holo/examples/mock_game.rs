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
//! Scenario (seconds): 0–4 main menu · 4 seated in a Mercury · 8–11 front shield
//! under fire until it collapses · 11–14 port then starboard hits · 14–20 hull
//! damage to 55 % · 24 shield generators off (quantum travel) · 30 on again ·
//! 40–43 out of the seat · 43–60 seated, shields regenerating.

use std::time::Duration;

use sc_telemetry_mock::MockServer;
use sc_telemetry_proto::v1::{
    vehicle_annunciator::AnnunciatorState, FrameHeader, GameFrame, GameState, TelemetryStreamResponse,
    VehicleAnnunciator, VehicleFrame, VehiclePowerState, VehicleShields, VehicleState,
};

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
        let frames = scenario();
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

fn scenario() -> Vec<TelemetryStreamResponse> {
    let dt = 1.0 / HZ;
    let hits = hits();
    let mut faces = [1.0f32; 4];
    let mut last_hit = [f32::NEG_INFINITY; 4];
    let mut collapsed = [false; 4];
    let mut out = Vec::new();
    let mut step = 0u64;
    let mut t = 0.0f32;
    while t < SECONDS {
        let generators_on = !(24.0..30.0).contains(&t);
        // Hits and regen (only while generators run; with them off the faces drain).
        for &(ht, face, dmg) in &hits {
            if ht >= t && ht < t + dt {
                faces[face] = (faces[face] - dmg).max(0.0);
                last_hit[face] = t;
                collapsed[face] = faces[face] <= 0.0;
            }
        }
        for i in 0..4 {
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
        let level = faces.iter().sum::<f32>() / 4.0;
        let seated = t >= 4.0 && !(40.0..43.0).contains(&t);
        let shld = if !generators_on {
            AnnunciatorState::Off
        } else if faces.iter().any(|f| *f <= 0.0) {
            AnnunciatorState::MajorFlashing
        } else if level < 0.5 {
            AnnunciatorState::MinorFlashing
        } else {
            AnnunciatorState::Nominal
        };

        step += 1;
        out.push(TelemetryStreamResponse {
            header: Some(FrameHeader { sequence: step, game_time_unix_ms: (t * 1000.0) as i64 }),
            game: Some(GameFrame {
                state: if t < 4.0 { GameState::FrontEnd } else { GameState::InGame } as i32,
                ..Default::default()
            }),
            vehicle: seated.then(|| VehicleFrame {
                state: Some(VehicleState {
                    name: "Crusader Mercury Star Runner".into(),
                    class_name: "CRUS_Star_Runner".into(),
                    health: Some(health),
                    shields: Some(VehicleShields { level, faces: faces.to_vec() }),
                    power: Some(VehiclePowerState {
                        powerplants: true,
                        shield_generators: generators_on,
                        shield_emitters: generators_on,
                        ..Default::default()
                    }),
                    annunciators: Some(VehicleAnnunciator { shld: shld as i32, ..Default::default() }),
                    ..Default::default()
                }),
            }),
            ..Default::default()
        });
        t += dt;
    }
    out
}
