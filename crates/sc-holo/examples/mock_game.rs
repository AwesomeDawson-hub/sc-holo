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

#[path = "../src/scenario.rs"]
mod scenario;
use scenario::{scenario, HZ, SECONDS};

const PASSPHRASE: &str = "mock-passphrase";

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
