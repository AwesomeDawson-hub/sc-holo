# Project: Star Citizen telemetry → Looking Glass Go hologram of my ship

I want a lightweight standalone Windows app that shows my current Star Citizen ship as a live 3D hologram on my Looking Glass Go. It should show shields and health from the game's telemetry. Earlier research established the facts below, and they're verified: don't redo the research, build on it.

## Hardware and machine
- Display: **Looking Glass Go**. 66 views (11×6 quilt), default quilt 4092×4092. Must be in **Desktop Mode** and connected to this PC.
- Dev machine: **this Windows PC**, which also runs Star Citizen. Build, test and run everything here. Real telemetry is available locally, and `sc-telemetry-mock` lets us test without the game running.
- Not installed yet, as far as I know (check first): Rust via rustup (the stable MSVC toolchain, Rust 1.95+ for the StarDeck crates), Visual Studio Build Tools with the C++ workload (needed by the MSVC target), protoc, CMake, Git, and Looking Glass Bridge. Prefer `winget` to install them. Tell me what you'll install before installing.
- The app shares the GPU with the game, so keeping it light matters. See the design section.

## Star Citizen telemetry (verified from the .proto files)
- Repo: https://github.com/cig-oss/sc-stardeck-plugin. Rust workspace targeting `x86_64-pc-windows-msvc`. Crates: `sc-telemetry-client`, `sc-telemetry-proto`, `sc-telemetry-mock` (a fake game server for testing). Protos are at `crates/sc-telemetry-proto/proto/sc/game/telemetry/v1/{api,types}.proto`. Licence: non-commercial Star Citizen projects only, which is fine for this. It also has a frame capture tool: `cargo run -p sc-streamdeck --bin capture -- --out frames.bin --seconds 30` (passphrase via `--passphrase` or env `SC_TELEMETRY_PASSPHRASE`). That's useful for recording real frames to replay in tests.
- Transport: gRPC on `127.0.0.1:2942`. Each call carries `authorization: Bearer <passphrase>`. Stream method: `TelemetryStream`, default 20 Hz.
- Enable in game: Options → Comms, FOIP, VR & Head Tracking → Game Telemetry = Yes, Local Services Access = Local Only. The passphrase is shown there. Or edit `user.cfg` in the game folder (e.g. `StarCitizen\LIVE\user.cfg`) with `server.game.telemetry.enabled = 1` and `server.game.telemetry.passphrase = ...`. Never log or commit the passphrase. Read it from an env var or a local config file that's in `.gitignore`.
- Available: `VehicleState.name`, `class_name` (e.g. `RSI_Aurora_MR`) and `manufacturer`; `shields.level` plus `shields.faces[]` (1, 2 or 4 faces, ordered Front, Back, Left, Right); `health` (one 0–1 number, optional); flight instruments (speed, heading, altitude); master mode; quantum drive; warning lights; weapon names.
- **Not available:** any target data, ship orientation or position, per-component health, any 3D geometry. A target hologram is therefore out of scope. The ship model can't mirror real attitude; use a slow decorative spin or a fixed pose.
- Acceptable use: companion apps and hardware are fine. No automating gameplay and no unfair advantage. The API can change between game patches.

## Ship models (verified: works with no browser)
- RSI's public GraphQL endpoint returns a `.ctm` model link for each ship. A plain POST with no auth works:
  ```
  POST https://robertsspaceindustries.com/graphql   (content-type: application/json)
  query($p:Int){ store(name:"pledge", browse:true){ search(query:{ships:{all:true}, limit:30, page:$p}){ count resources { ... on RSIShip { title url media { ctm } } } } } }
  ```
  Loop `page` from 1 until resources come back empty. That's 9 pages and 256 ships; 250 have models. No model for: 85X, Merchantman, P-72 Archimedes Emerald, PTV, Pulse, Ursa Fortuna (use a generic fallback shape).
- `ctm` is either an absolute `https://media.robertsspaceindustries.com/<id>/source.ctm` or a site-relative `/media/.../X.ctm`; resolve relative ones against https://robertsspaceindustries.com.
- Files are OpenCTM v5, MG2 compression, 1 UV map, no textures, 77k–418k triangles. Simplify them to about 20–50k triangles offline.
- Names are store titles ("Aurora Mk I MR"), not telemetry `class_name` ("RSI_Aurora_MR"). Build a mapping table: auto-match on manufacturer and name, with manual overrides. Real `class_name` values can be collected with the capture tool while flying.
- This is not an official API and may change. The models are CIG's property: personal use only. Don't bundle them if the tool is ever shared; download them on the user's machine instead.

## Looking Glass Bridge SDK (verified)
- Repo: https://github.com/Looking-Glass/bridge-sdk-samples. `BridgeRuntime/bridge.h` is the C API, and the samples are C++/GLFW/OpenGL 3.3.
- The user must install Looking Glass Bridge, which provides the runtime libraries. The Go is supported. On Windows, headers and libraries are under `C:\Program Files\Looking Glass\Looking Glass Bridge <version>\` (headers in `runtime\`). The C++ wrapper `bridge_utils.hpp` can locate the libraries.
- On Windows, use the **OpenGL** path. The header exposes `_gl` functions on all platforms and `_metal` only on macOS. The docs mention D3D11/12, but the header has no such functions, so don't rely on them.
- Flow:
  1. `initialize_bridge()`
  2. `get_displays()`
  3. `instance_window_gl()`
  4. `get_default_quilt_settings()` → aspect, quilt w/h, columns (vx) and rows (vy)
  5. Render each view into its tile of one quilt texture.
  6. `draw_interop_quilt_texture_gl(wnd, tex, RGBA, w, h, vx, vy, aspect, zoom)`
  7. `uninitialize_bridge()`
- Bridge does the lenticular interlacing. Quilt tile order: bottom-left is view 0 (leftmost), top-right is the last view. The quilt must not exceed `get_max_texture_size()`.
- Note: the docs' sample loop appears to swap vx and vy. Check against `main.cpp`.

## Agreed design (keep it as lightweight as possible)
1. **`sc-holo-sync`**: a one-time offline tool. Fetches the ship list and models, decodes CTM, simplifies the mesh, and writes compact model files keyed by `class_name`, plus the mapping table.
2. **`sc-holo`**: one small native Rust program. No browser, Electron or Node.
   - Reuses the StarDeck telemetry crates.
   - Calls Bridge through a minimal FFI layer.
   - Plain OpenGL.
   - Unlit, glowing hologram shader, with no shadows, post-processing or MSAA.
   - Shield bubble coloured per face; health tint.
   - **Redraw only on change** (shield change above ~1%, health change, ship change). Optionally a slow spin capped at about 15–20 fps. Check early whether Bridge needs continuous frames; if so, resend the cached quilt.
   - Read quilt settings from Bridge at runtime, never hard-code them. Try a reduced quilt (about 3000×3000) on the Go and compare visually.
   - Ignore telemetry frames where no displayed value changed. Don't change the game's global stream interval, since it also affects other telemetry tools.
   - Reconnect quietly when the game isn't running or restarts. Show an idle state on the Go when no vehicle is present.

## Plan (cheapest risk first)
1. **Setup:** check what's installed, then install what's missing (rustup/MSVC toolchain, VS Build Tools C++ workload, protoc, CMake, Git) via winget. I install Looking Glass Bridge myself and connect the Go in Desktop Mode. Confirm Bridge sees the display, e.g. by building and running the official native sample.
2. **Proof of concept:** one hard-coded ship model (e.g. the Aurora MR `.ctm` from the query above) spinning on the Go through Bridge, from Rust. Stop and report before going further.
3. **Sync tool:** builds the model library and mapping table.
4. **Live data:** first against `sc-telemetry-mock`, then against the real game: switch ships, drive shield and health visuals. Check the in-game FPS impact.
5. **Visual polish:** I'll describe what I see on the Go, since you can't see it.
6. **Packaging:** a simple way to start it alongside the game.

Start with step 1: tell me what's installed and what you'll install, then proceed. Work in a new project folder (e.g. `C:\code\sc-holo`) with git. Keep a running list of open questions, and stop after the proof of concept so I can confirm it looks right on the Go.
