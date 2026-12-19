# Open questions

## Agreed scope (2026-12-18)

Focus on a polished hologram of the player's current ship:
- hull colour shifts as health drops (telemetry gives one 0–1 `health` value, optional per ship);
- a shield bubble split into the faces the ship reports (1, 2 or 4: Front, Back, Left, Right), each coloured by its level,
  with a brief flash on the face that just dropped.
Out of scope: hit locations, per-component damage, crew/player positions, map data. The API doesn't provide them, and
reading them any other way would break the API's acceptable-use terms.
To check at the telemetry step: whether the current `.proto` has anything beyond `health`
(e.g. a separate armour value). The earlier research found only `health`.

Which ship is shown: the player's own vehicle (`VehicleState.class_name` → mapping table → model), switching
automatically, with an idle screen when there's no vehicle. The user would prefer the **target**, but the API has no target
data. Revisit if a future patch adds it (re-check the `.proto` at the telemetry step).
To check with the capture tool: what `VehicleState` reports when the player is a passenger, in a turret seat, or on
foot inside a ship rather than piloting.

Status: OPEN / ANSWERED. Newest notes at the bottom of each item.

## Bridge / Looking Glass Go

0. **Smart App Control blocks new sc-holo builds** — OPEN (needs a decision)
   2026-12-18 16:08: Windows Smart App Control (state: On) blocked a fresh `target\release\sc-holo.exe`
   (CodeIntegrity events 3033/3077, "did not meet the Enterprise signing level requirements"). Earlier builds ran fine,
   so the verdict varies per build. Every rebuild risks this.

1. **Does Bridge need continuous frames, or does it hold the last quilt?** — ANSWERED: it needs them.
   With nothing sent, the Go drops to Bridge's idle screen (Looking Glass logo on a black-to-grey gradient).
   sc-holo now re-renders only on change and re-sends the cached quilt at a keep-alive rate (K cycles 20/10/5/2/1/0.5 Hz).
   Still open: the lowest rate that keeps the Go lit (needs a build that Windows will run).
   Earlier notes:
   Test: run `sc-holo`, press Space. While paused nothing is rendered or sent to Bridge.
   If the hologram stays on the Go, Bridge holds the last quilt and "redraw only on change" can skip sending entirely.
2. **Which reduced quilt size looks good on the Go?** — OPEN (needs the Go)
   Default is 11×6 views at 4092×4092. Keys 1–5 switch live between 100 / 85 / 75 / 60 / 50 % (4092 → ~3478 / 3069 / 2455 / 2046).
3. **Are vx/vy swapped in the docs' sample loop?** — ANSWERED: no.
   `main.cpp` passes `bridgeData.vx, bridgeData.vy` to `draw_interop_quilt_texture_gl`, and `bridge_utils.hpp` fills them from
   `get_default_quilt_settings(..., &quilt_width, &quilt_height, &vx, &vy)`, i.e. vx = columns, vy = rows. The loop is
   `for y < vy { for x < vx }`, view index `y*vx + x`, tile placed at GL row `vy-1-y` (top of the texture first) and rendered
   with the up vector inverted. sc-holo copies this exactly.
4. **Is the Go image mirrored left/right?** — OPEN (needs the Go)
   The sample's convention (inverted up + top-row-first) should be right, but it can't be checked without the display. Press M to flip if the ship looks mirrored.
5. **Best focus / depthiness on the Go** — OPEN (needs the Go)
   The sample sets focus −2.0 for portrait displays, which shifted the ship from the left to the right edge of the tiles in an offline test
   (clipped in the outer views). sc-holo defaults to 0 (model centre on the focal plane). Tune with `[` `]` (focus) and `;` `'` (depthiness).
6. **Go not detected as a display** — ANSWERED
   Fix: the Go must be on one of the two rear **USB4 / 40G** Type-C ports (video from the Ryzen iGPU). The rear 20G port
   and the 10G ports are data-only. On USB4 it appears as `Generic Monitor (LKG-E15446)`, 1440×2560, extended.
   Bridge reports: quilt 4092×4092, 11×6, aspect 0.5625, **viewcone 54°** (not the sample's 40°), max texture 32768.
   First run: ~20 quilts/s, all sends OK, GPU ~0.4 ms/quilt, CPU ~4.4 ms/frame (mostly the Bridge hand-off; likely the
   cross-adapter copy from the RTX 5090 to the iGPU). Watch this at the in-game FPS step.
   Earlier notes:
   2026-12-18: after power-on, Windows sees the Go over USB (`Looking Glass Go`, serial LKG-E15446, plus its storage drive),
   but not as a monitor. sc-holo → Bridge: `initialize_bridge` OK, `get_displays` returns 0 displays. So the USB data link
   works but no video reaches the Go. Likely cause: the USB-C port used doesn't carry DisplayPort video (RTX 5090 has no
   USB-C output; motherboard USB-C ports usually carry iGPU video only, if any).

## Telemetry

7. **Does `sc-telemetry-proto`'s build.rs vendor protoc?** — ANSWERED: no.
   Installed 2026-12-18: winget `Google.Protobuf` 36.2 (libprotoc 36.2) at
   `%LOCALAPPDATA%\Microsoft\WinGet\Packages\Google.Protobuf_Microsoft.Winget.Source_8wekyb3d8bbwe\bin\protoc.exe`; added
   to the user PATH (new shells), and works from the user's own terminal too.
   build.rs uses `tonic_prost_build`, which needs `protoc` on PATH. The repo README lists `protoc` as a prerequisite
   (Windows: download from the Protocol Buffers releases and add it to PATH). Install it at the telemetry step.

## Telemetry: full field list (read from the .proto files, StarDeck v1.0.1, 2026-12-18)

The handoff summary was incomplete. The stream (`TelemetryStream`, ~20 Hz) has these frames:
- **Vehicle** (when controlling a vehicle): name / class_name / manufacturer / type; `health` (one 0–1 ratio "over all items
  and Maelstrom damage", optional); shields `level` + `faces[]` (1/2/4, Front, Back, Left, Right; ratio vs. max with all
  generators active); **annunciators** with nominal / off / minor / major (flashing or steady) for pwr, wpn, thr, shld,
  cool, qdrv, radr, prox, **hit (incoming projectile hit)**, **misl (incoming missile)**; **power toggles** (powerplants,
  engines, weapons, coolers, life support, gravity, sensors, shield generators, shield emitters); doors (open/locked);
  external lights; flight state (landed, gear / VTOL / transformation deploy state); flight settings (coupled, ESP,
  G-safe, cruise, speed limiter, proximity assist…); instruments (speed, hydrogen fuel, quantum fuel, G-meter,
  boost engaged/output/reserves/critical, altitude, radar altitude, vertical speed, atmospheric density, heading);
  master mode + spooled; quantum travel (state, spool, calibration, destination, ETA, remaining distance).
- **Weapons** (when weapon controls are available): preset name/index; each weapon's name, powered, ready to fire,
  in preset; countermeasures (decoy/noise, charges left); weapon HUD settings.
- **Events**: spawn, death, downed, respawn, enter seat, leave seat.
- **Actor** (player character): vitals (health, oxygen, hunger, thirst, body temperature, heart rate, gravity, pressure,
  intoxication); locomotion (on foot / EVA / seated); crew role (pilot / gunner / crew) and seat name; operator mode
  (flight, combat, turret, missile, scanning, mining, quantum nav, refuel, salvage); location hierarchy (system → planet
  → moon → local), jurisdiction, armistice zone; tracked contract (title, objective, progress, deadline); CrimeStat;
  UEC balance; player handle; environment (outside temperature, radiation, breathable).
- **Turret**: light amplification. **Force feedback**: axis resistance/damping, gunfire, stick shaker.
- **Game**: state (menu / loading / in game), pause menu open, game mode; optional debug block (client FPS, frame /
  main / render / **GPU ms**, VRAM, ping, packet loss, server FPS, shard). The debug block needs the game setting
  `server.game.telemetry.debug.displayinfo`. It's useful for measuring sc-holo's in-game FPS impact.
- RPCs besides the stream: `TriggerGameAction` / `ListTriggerableActions` (StarDeck buttons). sc-holo doesn't need them.

Shield shell that hugs the hull (built 2026-12-18, `shell.rs`): the old bubble was an egg fitted to the bounding
box, so diagonal wings poked through (Scorpius: 25 % of vertices outside, 37 % past the surface; Cutlass Red 7 %).
First try (radius per direction from the centre, smoothed) gave lobes and pinched "heart/doughnut" shapes: the user
found it bulbous. Now an offset surface: voxel grid (96 cells along the length), hull triangles rasterised, exact
distance transform, outside = flood fill from the grid edge beyond the clearance (no inner shells), field blurred,
surface nets + gradient normals (grid 128 cells along the length since the user asked for closer shields on big
ships: close end 2.8 % clearance, was 5.5 %). Hug (H key overrides for the current ship). Default by ship size, user's rule: small/medium 90 % (was 80 %, user wanted tighter), large 90 %, capital 100 %
(RSI size class or listed length >= 60 / 150 m, whichever is bigger; 188 / 47 / 15 ships). Size class and length come
with the manufacturer query (adding them to the list query breaks paging, like manufacturer). goes from clearance 28 % of the half-length with heavy
rounding (soft bubble) to 2.8 % with light rounding (close glow). ~0.3 s per ship per hug change.
`cargo run --release -p sc-holo --example bubble_fit`: all 66 downloaded ships fully inside at hug 0 / 0.5 / 1.

Automatic ship matching (built 2026-12-18, `shipmatch.rs`): the game's vehicle `name` + `class_name` are scored
against the catalogue by word overlap (manufacturer words/codes dropped, Mk variants unified, the page URL's words
count, e.g. "Mercury" <- crusader-mercury-star-runner). It must beat the runner-up clearly, else nothing switches and
the panel says to pick by hand. A hand pick while seated pauses auto-matching; "Remember for this ship" saves
`CLASS_NAME = "/pledge/ships/..."` to `ship-map.toml`, which wins over automatic matching. Verified with the mock
(`--ship "Anvil F7C Hornet Mk II" ANVL_Hornet_F7C_Mk2`) and unit tests on the real catalogue. Real class names are
still to be seen in game.

Motion data in 5.0.4 (for driving the hologram's pose): NO attitude (pitch/roll angles), position or angular
velocity. There is: `VehicleFlightInstruments` (speed, G-meter current/peak, vertical speed, compass heading 0-360,
altitude, boost) and `ForceFeedbackFrame` (per-axis resistance/damping for pitch/roll/yaw and lateral/longitudinal/
vertical, gunfire recoil, stick shaker). Usable for effects (tilt/lean from feedback, shake on recoil, heading spin),
not a true orientation mirror. Force-feedback values are unsigned magnitudes, so they can't give turn direction.
Built (`motion.rs`, key L toggles): bank from the compass-heading rate (45 deg/s -> full 25 deg), nose from climb
rate (100 m/s -> 12 deg), shake from G above 3 (full at 9 G), gun recoil and the stall shaker. Verified against the
mock's scripted manoeuvres. To check in game: whether `heading` is meaningful in space (it may only be a planetary
compass, in which case banking would only work near planets) and whether the G-meter reads as expected.

Checked in the live game (2026-12-18, Arena Commander "EA_PirateSwarm", Constellation Mk IV Phoenix, 52 samples
while flying and turning in space): compass `heading` and `vertical_speed_indicator` stayed at exactly 0.0; the
`force_feedback` block was not sent at all (so no gunfire recoil or stick shaker either); `speed` (144-222 m/s) and
the G-meter (2.5-5.8 G, cruise already about 2.5 G in that ship) did change. So in space lean has nothing to follow
and only G-shake works. Still to check: heading and climb rate near or on a planet; whether force feedback needs a
game option or a force-feedback device. Idea, not built: lean from speed changes (nose up when accelerating, down
when braking), and maybe a higher G-shake threshold. Turning in space needs CIG to add angular rates or attitude.

Ship selector (built 2026-12-18): egui panel in the preview window (search, list by manufacturer; picking a ship
downloads its model to `models/ships/` on first use and swaps it in). The list comes from RSI's GraphQL and is cached
in `models/catalog.json` (Refresh list re-fetches). Findings:
- **RSI paging quirk:** asking for `manufacturer { name }` in the ship query changes the paging order, so 16 ships
  repeat and 16 never appear (240 of 256). The minimal query (id, title, url, media.ctm) returns all 256 exactly once.
  So the list is fetched minimal, then manufacturers come from a separate query at page sizes 30/25/15/10 until all
  are covered (one ship still has none: listed under "Other"). Page size is capped at 30; schema lookups are blocked.
- 256 ships, 250 with models. Dedupe by store `id` (unique), not URL.
- egui 0.38 has no fonts unless the `default_fonts` feature is on (text showed as boxes). Bridge shares our GL
  context, so egui's texture/pixel-store state is reset before each UI paint.
- The selector is manual; matching the live `class_name` to a model is still to do (sync tool / mapping table).

Telemetry connection (built 2026-12-18; licence accepted by the user the same day):
- Uses CIG's `sc-telemetry-client` + `sc-telemetry-proto` (git, tag sc-5.0.4) on a current-thread tokio runtime in
  its own thread (`crates/sc-holo/src/telemetry.rs`). Needs protoc on PATH to build. Duplicate sequences are ignored;
  no new frame for 2 s = "no new frames".
- Passphrase: `SC_HOLO_PASSPHRASE`, else `sc-holo.local.toml` (`passphrase = "..."`, gitignored; template
  `sc-holo.local.toml.example`). Never logged. With no passphrase, nothing is dialled and the test keys stay active.
- Mapping: `health` → hull colour; `shields.faces` → bubble; bubble "powered" = shield_generators && shield_emitters.
  The `shld` annunciator is read but not drawn yet.
- The first frame with a vehicle switches off the test keys and the regen simulation for the rest of the session
  (`--no-telemetry` keeps them). Out of the seat, the last ship's state is held.
- Mock: `cargo run --release -p sc-holo --example mock_game` (60 s scripted loop on a random loopback port, passphrase
  `mock-passphrase`). Verified end to end on the Go: menu → seated → hits/regen → generators off → unseated → stream
  end → reconnect in under 1 s.
- Still open (needs the real game): passenger/turret behaviour; whether lower shield power lowers the regen ceiling;
  shields in quantum travel; the real `class_name` for each ship (model selection comes with the sync tool).

Pop-out (2026-12-18): user found the ship "embedded". Cause: focus −0.7 put the zero-parallax plane (the display
surface) ~1 unit in front of the ship's centre, so most of the ship sat behind it; the ship also touched the frame edges.
Replaced manual focus with `pop` (surface position behind the centre, in ship radii; default 0.5, focus derived ≈ +0.39
at depthiness 0.8) and shrank the fit to 75 % width. User-tuned defaults on the Go: pop 30 %, depthiness 0.6, model size 1.3 (sharp enough from every side; nose slightly soft). Later the same day the user found pop -30 % (ship slightly behind the surface) clearer, and bubble brightness 30 %: both now defaults.

Shield bubble + health tint (built 2026-12-18, test keys only so far):
- Model orientation: RSI models face **-Z**, +Y up, starboard +X (checked top-down on the Mercury: port-only shield
  lit the pilot's left). Shield faces follow telemetry order Front, Back, Left, Right; 1/2/4-face layouts handled.
- Mercury Star Runner (`/media/r8rkg5ooz653ar/source/CRUSADER_MERCURY_STARRUNNER.ctm` on robertsspaceindustries.com):
  418,604 vertices, 774,837 triangles, about 10x the Aurora. GPU ~2.2-2.9 ms per quilt (Aurora 0.3 ms), CPU ~5 ms per
  send. Mesh simplification in the sync tool should bring this back down.
- Official SDK repo: `cig-oss/starcitizen-sdk` (tag sc-5.0.4) has the protos (identical to StarDeck v1.0.1 apart from line
  endings), a `sc-telemetry-proto` crate and the Telemetry Viewer (Tauri). Build against this, not StarDeck.
- **Shield power allocation is not in the API** (re-checked in SDK 5.0.4 too) (user asked for bubble brightness by allocated vs. max power). Only:
  `VehiclePowerState.shield_generators` / `shield_emitters` (on/off), the `shld` annunciator (nominal / off / minor /
  major), and face levels "relative to the max with all generators active". So fewer generators running should cap the
  regen ceiling below 1.0. **Check in game:** lower shield power, let shields regen, and see whether the faces settle
  below 100 %. If so, brightness could follow an estimated ceiling (the level where regen stops).
- Regen: telemetry shows it directly (faces rise frame by frame). In test mode it's simulated (key G): 2.5 s pause after a
  hit, 6 s after a collapse, +10 %/s. Shown levels ease with τ 0.12 s to smooth the 20 Hz steps.
- Quantum travel: the user expects shields to drop in QT. Whatever the faces/power toggles report will be shown;
  confirm in game.
- Health ramp: cyan ≥75 %, amber 50 %, orange 25 %, red 0 %. Still open: the user's verdict on colours, bubble
  brightness and the hit flash.

Official announcement + docs (read 2026-12-18): comm-link "Introducing Telemetry & StarDeck" (Alpha 5.0) and
https://developers.robertsspaceindustries.com/sc/sdk/5.0.0/telemetry/ (Star Citizen SDK 5.0.4, the only published
release; API reference at /sc/sdk/5.0.0/api/; SDK download with the protos and the open-source Telemetry Viewer
sample at /sc/sdk/5.0.0/download/). Points that matter for sc-holo:
- "No guarantee of backward compatibility between game releases": the API is published per game release. Plan to
  regenerate against each release's protos and handle missing fields gracefully.
- The `vehicle` part is filled only when **"Seated at a vehicle's controls"**. As a turret gunner you get a `turret`
  frame (settings only) and no ship data. As a passenger, nothing. So sc-holo should keep showing the last piloted ship
  (or an idle state) when the vehicle part disappears but the actor is still seated.
- Several apps can connect at once (sc-holo can run alongside StarDeck).
- Frozen stream: `header.sequence` stops increasing. No `actor` = no player yet (menus), not a lost connection.
- `force_feedback` is "not filled yet".
- Debug statistics need **Game Telemetry Debug Info** on (`server.game.telemetry.debug.displayinfo = 1`) and refresh
  once per second.
- `stream.interval.ms` is global to all clients: leave it alone (as agreed).
- Acceptable use: hardware integration and companion apps; no automating gameplay, unfair advantage, abuse or hacking.
  Game actions exclude combat and are heavily rate-limited. sc-holo doesn't trigger actions.

Confirmed **not** in the API: target data, ship position / orientation / attitude, per-component or per-section damage,
hit location or direction, crew / other players' positions, map data.
"Which ship": the vehicle frame is present only when seated at a vehicle's controls (official docs). Actor
`crew_role` / `seat_name` and enter/leave-seat events tell pilot vs gunner vs crew. Confirm with the capture tool what a
co-pilot or remote-turret seat gets.

## Later steps

8. **Language/tooling for `sc-holo-sync`** (CTM decode + mesh simplification) — deferred to step 3.
   Note: the proof of concept already has a working Rust MG2 decoder (`crates/ctm`, ~200 lines, 19 ms for the Aurora).

## Findings

- First live-game run (2026-12-18): real class names differ from the mock's guess (e.g. `RSI_Constellation_Phoenix_GS`,
  display name "RSI Constellation Mk IV Phoenix", seat `RSI_Constellation_GS_Phoenix_Pilot_...`). Auto-match picked
  the right model (score 0.90). Shields, health, power and the annunciator all arrive. Vehicle data only comes while
  seated; sc-holo logs the frame context (game state, mode, seat) whenever it changes.

- Looking Glass Bridge 2.6.3 is at `C:\Program Files\Looking Glass\Looking Glass Bridge 2.6.3\`. Header: `runtime\bridge.h`.
  DLL: `bridge_inproc.dll`. sc-holo loads the newest `Looking Glass Bridge *` folder at runtime (override: `SC_HOLO_BRIDGE_DIR`).
- All Aurora Mk I variants (SE, LN, CL, MR, LX, ES) share one model: `https://media.robertsspaceindustries.com/4x6e0cz58vkxc/source.ctm`
  (62,455 vertices, 76,754 triangles, Y-up, 823 × 373 × 1854 units). The mapping table can share files between variants.
- Offline quilt render (4092², 66 views, full 76.7k-triangle Aurora) on the RTX 5090: ~0.3 ms GPU per quilt. Rendering cost is negligible;
  the real cost will be Bridge's interlacing plus the texture hand-off.
- Loading `bridge_inproc.dll` breaks the host process's stdout/stderr (output written after the load disappears, and a
  PowerShell host exits). It does not crash. sc-holo therefore also logs to `sc-holo.log`.
