// Release builds are a windowed app: no console window when double-clicked
// (everything is logged to sc-holo.log next to the exe instead).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! sc-holo proof of concept: one hard-coded ship model, rendered as a quilt and
//! handed to Looking Glass Bridge. Static by default: the quilt is re-rendered
//! only when something changes. Bridge doesn't hold the last frame, so the cached
//! quilt is re-sent at a keep-alive rate.
//!
//! Controls (in the small preview window):
//!   Left-drag  rotate the ship (left/right = turn, up/down = look from above/below)
//!   Wheel      model size
//!   Space      stop/start the slow automatic spin (on by default; --no-spin starts still)
//!   1..5       quilt scale 100 / 85 / 75 / 60 / 50 % of Bridge's default
//!   K          cycle the keep-alive re-send rate (20 / 10 / 5 / 2 / 1 / 0.5 Hz)
//!   M          mirror the model left/right
//!   B          bubble brightness (100 / 60 / 30 / 150 %)
//!   H          shield hug for this ship: 0 / 25 / 50 / 80 / 90 / 100 % (roomy bubble -> close
//!              to the hull). Each ship starts at 90 %, capital 100 %.
//!   L          lean into turns and shake under G / recoil on/off (live telemetry)
//! Test keys for health and shields (off once live telemetry arrives; --no-telemetry keeps them):
//!   Arrows     hit a shield face: Up = front, Down = back, Left = port, Right = starboard
//!   , .        hull health -/+ 10 %
//!   F          shield layout 4 faces â†’ 2 â†’ 1 â†’ none
//!   R          restore shields and health      P   shield power on/off
//!   O          whole ship power off/on (hull dims, shields off; fades back in on power-up)
//!   A          shield warning light: none â†’ minor â†’ minor flashing â†’ major â†’ major flashing
//!   G          simulated regen on/off (on: 2.5 s pause after a hit, 6 s after a
//!              collapse, then +10 %/s back to full)
//!   [ ]        sink in / pop out         ; '   depthiness -/+          - =   model size -/+
//!   S          save the current quilt to out/quilt.png
//!   F1         help: every key and setting
//!   (--demo starts the test game at launch; the panel's Play demo button does the same)
//!   F11        monitor mode: the ship fills the screen (normal monitor, no depth); --monitor starts in it
//!   Esc        leave monitor mode / close help; otherwise quit

#[macro_use]
mod logging;
mod motion;
mod bridge;
mod camera;
mod bubble;
mod catalog;
mod demo;
mod faces;
mod scenario;
mod help;
mod selector;
mod shell;
mod shipmatch;
mod render;
mod status;
mod telemetry;

use anyhow::{anyhow, Context, Result};
use glam::{Mat4, Vec3};
use glutin::config::{ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    PossiblyCurrentGlContext, Version,
};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use raw_window_handle::HasWindowHandle;
use std::ffi::CString;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

const APP_NAME: &str = "sc-holo";
/// RSI models face -Z with +Y up (checked on the Mercury: top-down view), so the
/// starboard side is +X. Used to place the shield faces.
const SHIP_FORWARD: Vec3 = Vec3::new(0.0, 0.0, -1.0);
const SHIP_RIGHT: Vec3 = Vec3::new(1.0, 0.0, 0.0);
/// Test-key step for shield hits and health changes.
const TEST_HIT: f32 = 0.2;
const TEST_HEALTH_STEP: f32 = 0.1;
/// Simulated regen (test mode only): pause after a hit, longer pause after a
/// face collapses, then this rate (fraction of full per second).
const REGEN_DELAY_S: f32 = 2.5;
const REGEN_DELAY_COLLAPSED_S: f32 = 6.0;
const REGEN_PER_S: f32 = 0.10;
const SPIN_RAD_PER_SEC: f32 = std::f32::consts::TAU / 24.0;
/// Default view: slightly from above, three-quarter angle.
const DEFAULT_PITCH_DEG: f32 = 20.0;
const DEFAULT_YAW_DEG: f32 = 35.0;
const MAX_PITCH_DEG: f32 = 80.0;
const DRAG_RAD_PER_PIXEL: f32 = 0.008;
/// Pop-out: where the display surface sits in the ship, in units of the ship's
/// (bubble's) radius behind its centre. 0 = centre on the surface (half in,
/// half out); 1 = the back of the bubble on the surface (all of it in front).
/// The old fixed focus of -0.7 put the surface in front of the centre, which
/// is why the ship looked embedded.
/// Negative sinks the ship behind the surface: sharper on the Go (user-tuned
/// 2026-12-18: -30 % looked clearer than +30 %).
const DEFAULT_POP: f32 = -0.3;
const POP_STEP: f32 = 0.1;
/// Slightly flattened to reduce blur at the nose/tail when they point at the viewer.
const DEFAULT_DEPTHINESS: f32 = 0.6;
/// Tuned on the Go with the Mercury (2026-12-18): depthiness 0.6, size 1.3.
const DEFAULT_MODEL_SIZE: f32 = 1.3;
/// RSI's Perseus model as the ship list saves it (4 shield faces, large hull).
/// Monitor mode: how much larger the ship may be drawn on a wide window than
/// on the Go (limited so a spinning ship still fits the window's height).
const MONITOR_ZOOM_MAX: f32 = 1.7;
/// The ship downloaded on a first run.
const FIRST_SHIP: &str = "Perseus";
const PERSEUS_MODEL: &str = "models/ships/8734v3ynju5cc.ctm";
/// Shield shell: 0 = roomy bubble .. 1 = close to the hull. Set per ship from its
/// size (catalog::Ship::shield_hug: 90 %, capital 100 %); H overrides.
const DEFAULT_HUG: f32 = catalog::HUG_NORMAL;
const HUG_STEPS: [f32; 6] = [0.0, 0.25, 0.5, 0.8, 0.9, 1.0];
/// Bubble brightness (B cycles 100 / 60 / 30 / 150 %); user-tuned to 30 % on 2026-12-18.
const DEFAULT_BUBBLE_OPACITY: f32 = 0.3;
const QUILT_SCALES: [f32; 5] = [1.0, 0.85, 0.75, 0.6, 0.5];
/// Bridge does not hold the last quilt (2026-12-18: the Go went blank when
/// nothing was sent), so the cached quilt is re-sent without re-rendering.
/// K cycles these rates to find the lowest that keeps the Go lit.
const RESEND_HZ: [f32; 6] = [20.0, 10.0, 5.0, 2.0, 1.0, 0.5];

struct Args {
    model: PathBuf,
    no_bridge: bool,
    no_telemetry: bool,
    /// Save the whole window (panel included) a few seconds after start-up.
    save_window: Option<PathBuf>,
    /// Shield hug 0..1 (default DEFAULT_HUG).
    hug: Option<f32>,
    telemetry_addr: String,
    save_quilt: Option<PathBuf>,
    save_preview: Option<PathBuf>,
    exit_after_save: bool,
    spin: bool,
    /// --monitor: start in monitor mode.
    monitor: bool,
    /// --show-help: open the help window at start.
    show_help: bool,
    /// --demo: start the test game straight away.
    demo: bool,
    fps: f32,
    quilt_scale: f32,
    yaw_deg: Option<f32>,
    /// Start-up status for offline renders: `--health 0.4 --shields 1,0.3,0.8,0`.
    health: Option<f32>,
    shields: Option<Vec<f32>>,
    flash: Option<Vec<f32>>,
    alert: status::Alert,
    pitch_deg: Option<f32>,
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        // Start-up model: the RSI Perseus (downloaded through the ship list),
        // else the Mercury that came with the first build.
        model: [PERSEUS_MODEL, "models/mercury_star_runner.ctm"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from(PERSEUS_MODEL)),
        no_bridge: false,
        no_telemetry: false,
        save_window: None,
        hug: None,
        telemetry_addr: telemetry::DEFAULT_ADDR.to_owned(),
        save_quilt: None,
        save_preview: None,
        exit_after_save: false,
        spin: true, // no attitude in the telemetry, so a slow spin shows the whole ship
        monitor: false,
        show_help: false,
        demo: false,
        yaw_deg: None,
        health: None,
        shields: None,
        flash: None,
        alert: status::Alert::None,
        pitch_deg: None,
        fps: 20.0,
        quilt_scale: 1.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow!("{arg} needs a value"));
        match arg.as_str() {
            "--model" => a.model = val()?.into(),
            "--no-bridge" => a.no_bridge = true,
            "--no-telemetry" => a.no_telemetry = true,
            "--save-window" => a.save_window = Some(val()?.into()),
            "--telemetry-addr" => a.telemetry_addr = val()?,
            "--save-quilt" => a.save_quilt = Some(val()?.into()),
            "--save-preview" => a.save_preview = Some(val()?.into()),
            "--exit" => a.exit_after_save = true,
            "--spin" => a.spin = true,
            "--no-spin" => a.spin = false,
            "--monitor" => a.monitor = true,
            "--show-help" => a.show_help = true,
            "--demo" => a.demo = true,
            "--hug" => a.hug = Some(val()?.parse()?),
            "--yaw" => a.yaw_deg = Some(val()?.parse()?),
            "--health" => a.health = Some(val()?.parse()?),
            "--alert" => {
                a.alert = match val()?.as_str() {
                    "minor" => status::Alert::Minor { flashing: false },
                    "major" => status::Alert::Major { flashing: false },
                    other => return Err(anyhow!("--alert takes minor or major, not {other}")),
                }
            }
            // Offline renders: per-face hit flash, e.g. --flash 0,0.5,0,0 (ring part-way out).
            "--flash" => {
                a.flash = Some(val()?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?)
            }
            "--shields" => {
                a.shields = Some(val()?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?)
            }
            "--pitch" => a.pitch_deg = Some(val()?.parse()?),
            "--fps" => a.fps = val()?.parse()?,
            "--quilt-scale" => a.quilt_scale = val()?.parse()?,
            "-h" | "--help" => {
                println!("sc-holo [--model file.ctm] [--no-bridge] [--no-spin] [--fps 20] [--quilt-scale 1.0] [--save-quilt q.png] [--save-preview p.png] [--exit]");
                std::process::exit(0);
            }
            other => return Err(anyhow!("unknown argument {other}")),
        }
    }
    Ok(a)
}

/// Settings used when Bridge isn't available: Looking Glass Go defaults, so the
/// quilt can still be rendered and saved for inspection.
fn go_defaults() -> bridge::DisplaySettings {
    bridge::DisplaySettings {
        name: "no Bridge (Go defaults)".into(),
        quilt_width: 4092,
        quilt_height: 4092,
        vx: 11,
        vy: 6,
        quilt_aspect: 1440.0 / 2560.0,
        display_aspect: 1440.0 / 2560.0,
        viewcone: 40.0,
        max_texture_size: 16384,
        output_width: 1440,
        output_height: 2560,
    }
}

/// A plain dart shape, shown on a first run until a real ship has downloaded.
fn placeholder_mesh() -> ctm::Mesh {
    // Nose, tail, then a ring around the body: top, right, bottom, left.
    let positions = vec![[0.0, 0.0, 10.0], [0.0, 0.0, -8.0], [0.0, 1.6, -3.0], [5.0, 0.0, -5.0], [0.0, -1.0, -3.0], [-5.0, 0.0, -5.0]];
    let mut indices = Vec::new();
    for i in 0..4u32 {
        let (a, b) = (2 + i, 2 + (i + 1) % 4);
        indices.extend_from_slice(&[0, a, b, 1, b, a]);
    }
    ctm::Mesh { positions, indices }
}

/// RSI models are Y-up (Aurora: 823 wide in X, 373 tall in Y, 1854 long in Z).
fn load_model(path: &std::path::Path) -> Result<ctm::Mesh> {
    let bytes = std::fs::read(path).with_context(|| format!("reading model {}", path.display()))?;
    let mesh = ctm::decode(&bytes).with_context(|| format!("decoding {}", path.display()))?;
    Ok(mesh)
}

/// The selector shows a spinner while the catalogue works: keep repainting.
fn action_pending_ui(cat: &catalog::Catalog) -> bool {
    cat.busy.is_some()
}

struct GpuTimer {
    query: u32,
    pending: bool,
}

impl GpuTimer {
    fn new() -> Self {
        let mut q = 0;
        unsafe { gl::GenQueries(1, &mut q) };
        GpuTimer { query: q, pending: false }
    }
    /// Returns the last finished measurement (ms), if any.
    fn poll(&mut self) -> Option<f32> {
        if !self.pending {
            return None;
        }
        let mut avail = 0;
        unsafe { gl::GetQueryObjectiv(self.query, gl::QUERY_RESULT_AVAILABLE, &mut avail) };
        if avail == 0 {
            return None;
        }
        let mut ns: u64 = 0;
        unsafe { gl::GetQueryObjectui64v(self.query, gl::QUERY_RESULT, &mut ns) };
        self.pending = false;
        Some(ns as f32 / 1e6)
    }
    fn begin(&mut self) -> bool {
        if self.pending {
            return false;
        }
        unsafe { gl::BeginQuery(gl::TIME_ELAPSED, self.query) };
        true
    }
    fn end(&mut self) {
        unsafe { gl::EndQuery(gl::TIME_ELAPSED) };
        self.pending = true;
    }
}

struct State {
    // Field order = drop order: GL objects before the context, Bridge last-ish.
    // (The egui painter is destroyed in `Drop for State`, while the context lives.)
    painter: egui_glow::Painter,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    catalog: catalog::Catalog,
    selector: selector::Selector,
    /// The preview window needs a repaint (UI), without re-rendering the quilt.
    preview_dirty: bool,
    quilt: render::Quilt,
    bubble: bubble::Bubble,
    mesh: render::Mesh,
    program: render::Program,
    timer: GpuTimer,
    bridge: Option<bridge::Bridge>,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    window: Window,

    settings: bridge::DisplaySettings,
    camera: camera::LkgCamera,
    fit_scale: f32,

    /// Health / shields shown (test keys for now, telemetry later).
    ship: status::ShipView,
    bubble_opacity: f32,
    /// Lean and shake from flight telemetry.
    motion: motion::Motion,
    /// Simulated shield regen (test mode): on/off, last hit and collapse per face.
    regen_sim: bool,
    regen_hit_at: [Option<Instant>; 4],
    regen_collapsed: [bool; 4],
    /// Live game data. Once a vehicle frame arrives, test keys and the regen
    /// simulation switch off so they never mix with real values.
    telemetry: telemetry::Telemetry,
    /// The test game, while the Demo is running.
    demo: Option<demo::Demo>,
    /// First run: download FIRST_SHIP once the ship list is in.
    want_first_ship: bool,
    /// The game's telemetry address; `None` with --no-telemetry.
    game_addr: Option<String>,
    /// The panel's game connection section (passphrase box, demo button).
    conn: selector::Conn,
    live: bool,
    /// Time base for pulses.
    clock: Instant,
    vehicle_name: Option<String>,
    seated: Option<bool>,
    last_link: Option<String>,
    /// Last logged frame context (game state, seat, blocks present).
    last_context: Option<String>,
    motion_log_at: Instant,
    /// Last logged warning lights.
    last_warnings: String,

    // Matching the live game ship to a catalogue model (shipmatch.rs).
    /// The game's class name for the ship we're in.
    live_class: Option<String>,
    /// Catalogue entry on screen (None: the start-up model).
    shown_ship: Option<catalog::Ship>,
    /// A model was picked by hand while in this ship: don't auto-switch.
    manual_pick: bool,
    /// (class name, catalogue size) the last match was made for.
    matched_for: Option<(String, usize)>,
    /// Matched ship still to load (the catalogue was busy).
    pending_auto: Option<catalog::Ship>,
    match_note: String,
    /// Ship the saved / automatic match chose, to tell a hand pick apart.
    matched_ship: Option<catalog::Ship>,
    overrides: Vec<(String, String)>,
    /// Shield face count per ship, learned from the game.
    faces: faces::Faces,

    /// Turn about the vertical axis (radians).
    yaw: f32,
    /// Positive = viewed from above (radians).
    pitch: f32,
    drag_from: Option<(f64, f64)>,
    dragging: bool,
    spinning: bool,
    mirror: bool,
    /// See DEFAULT_POP. Focus is derived from it (`focus()`).
    pop: f32,
    /// Ship + bubble radius in scene units at model size 1.
    scene_radius: f32,
    depthiness: f32,
    model_size: f32,
    quilt_scale: f32,
    dirty: bool,
    save_pending: Option<PathBuf>,
    preview_save_pending: Option<PathBuf>,
    /// Monitor mode: the ship fills the window, full screen, no panel.
    monitor: bool,
    /// The help window is open.
    help_open: bool,
    /// Whole window incl. the selector panel (debugging the UI).
    window_save_pending: Option<PathBuf>,
    /// --hug: fixed shield distance for every ship (else by size).
    hug_override: Option<f32>,
    window_save_at: Option<(Instant, PathBuf)>,
    exit_after_save: bool,
    resend_idx: usize,
    last_send: Instant,
    stat_resends: u32,

    frame_period: Duration,
    next_frame: Instant,
    last_tick: Instant,
    stat_start: Instant,
    stat_quilts: u32,
    stat_sends_ok: u32,
    stat_cpu_ms: f32,
    stat_gpu_ms: f32,
    stat_gpu_n: u32,
}

impl Drop for State {
    fn drop(&mut self) {
        self.painter.destroy();
    }
}

/// Model scale that fits the ship and its bubble in the Go's frame, and the
/// resulting scene radius (for pop-out).
fn fit_model(camera: &camera::LkgCamera, settings: &bridge::DisplaySettings, mesh: &render::Mesh, bubble: &bubble::Bubble) -> (f32, f32) {
    let half_h = camera.visible_half_height();
    let half_w = half_h * settings.display_aspect;
    let spin_r = bubble.spin_radius.max(mesh.radius_xz);
    let fit = (0.75 * half_w / spin_r.max(1e-3)).min(0.65 * half_h / bubble.half_height.max(1e-3));
    (fit, spin_r * fit)
}

impl State {
    /// Swaps in a new ship model (from the selector).
    fn set_model(&mut self, cpu: &ctm::Mesh, label: String, hug: f32) -> Result<()> {
        let mesh = render::Mesh::upload(cpu);
        let bubble = bubble::Bubble::new(&cpu.positions, &cpu.indices, mesh.center, mesh.extent * 0.5, hug)?;
        let (fit, radius) = fit_model(&self.camera, &self.settings, &mesh, &bubble);
        log!(
            "model {label}: {} vertices, {} triangles, extent {:?}, fit scale {fit:.5}",
            cpu.positions.len(),
            cpu.triangle_count(),
            mesh.extent
        );
        self.mesh = mesh;
        self.bubble = bubble;
        self.fit_scale = fit;
        self.scene_radius = radius;
        self.selector.current = label;
        self.dirty = true;
        Ok(())
    }

    fn model_matrix(&self) -> Mat4 {
        let mirror = if self.mirror { Vec3::new(-1.0, 1.0, 1.0) } else { Vec3::ONE };
        // Camera looks along +Z from -Z (see camera.rs), so a negative X rotation
        // tips the ship's top towards the viewer: seen from above.
        // Lean and shake act in the ship's own frame, under the view turn.
        let (shake_rot, shake_off) = self.motion.shake(self.scene_radius * self.model_size);
        Mat4::from_translation(shake_off)
            * Mat4::from_rotation_x(-self.pitch)
            * Mat4::from_rotation_y(self.yaw)
            * shake_rot
            * self.motion.lean()
            * Mat4::from_scale(mirror * self.fit_scale * self.model_size)
            * Mat4::from_translation(-self.mesh.center)
    }

    fn quilt_dims(&self) -> (i32, i32) {
        let max = self.settings.max_texture_size.max(1) as f32;
        let w = (self.settings.quilt_width as f32 * self.quilt_scale).min(max).round() as i32;
        let h = (self.settings.quilt_height as f32 * self.quilt_scale).min(max).round() as i32;
        (w, h)
    }

    fn rebuild_quilt(&mut self) -> Result<()> {
        let (w, h) = self.quilt_dims();
        self.quilt = render::Quilt::new(w, h, self.settings.vx, self.settings.vy)?;
        log!(
            "quilt {}x{} ({}x{} tiles of {}x{}), scale {:.0}%",
            self.quilt.width,
            self.quilt.height,
            self.quilt.vx,
            self.quilt.vy,
            self.quilt.tile_w,
            self.quilt.tile_h,
            self.quilt_scale * 100.0
        );
        self.dirty = true;
        Ok(())
    }

    fn render_quilt(&mut self) {
        let q = &self.quilt;
        // The sample's convention (inverted up, top row first) shows a mirror image
        // on the Go: Bridge flips tiles vertically, turning the 180Â°-rolled tiles
        // into left/right mirrored ones. Mirroring the world here (not the images)
        // undoes that while keeping parallax correct, so the Go matches the preview.
        let model = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * self.model_matrix();
        let total = (q.vx * q.vy) as f32;
        let timing = self.timer.begin();
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, q.fbo);
            gl::Viewport(0, 0, q.width, q.height);
            render::begin_scene(&self.program, &self.mesh);
            gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
        }
        // Same tile order as the official sample: row 0 is drawn at the top of the
        // GL texture with an inverted up vector.
        for y in 0..q.vy {
            for x in 0..q.vx {
                let inv_y = q.vy - 1 - y;
                unsafe { gl::Viewport(x * q.tile_w, inv_y * q.tile_h, q.tile_w, q.tile_h) };
                let view_index = (y * q.vx + x) as f32;
                let nv = view_index / (total - 1.0);
                let (view, proj) = self.camera.view_projection(nv, true, self.depthiness, self.focus());
                self.draw_scene(model, view, proj);
            }
        }
        unsafe { gl::BindFramebuffer(gl::FRAMEBUFFER, 0) };
        if timing {
            self.timer.end();
        }
    }

    /// Hull (tinted by health) then the shield bubble, for one view.
    fn draw_scene(&self, model: Mat4, view: Mat4, proj: Mat4) {
        let (boom, fade) = self.ship.destroyed_fx();
        let color = status::health_color(self.ship.status.health.map(|_| self.ship.shown_health))
            .lerp(Vec3::new(1.5, 1.35, 1.2), 0.75 * self.ship.hull_flash) // hull hit: white-hot flash
            .lerp(Vec3::new(1.6, 0.15, 0.08), boom) // destroyed: red flash
            * self.ship.hull_brightness();
        render::draw(
            &self.program,
            &self.mesh,
            &render::DrawParams { model, view, proj, color, scan_density: self.scan_density() },
        );
        let (alert_color, mut alert) = self.ship.status.alert.outline(self.clock.elapsed().as_secs_f32());
        // Shield fully down: the warning outline has no shield to outline (the
        // game keeps the light on "major" while it's empty).
        if self.ship.status.shields.as_ref().is_some_and(|s| s.faces.iter().all(|f| *f < 0.02)) {
            alert = 0.0;
        }
        if let Some(sh) = &self.ship.status.shields {
            self.bubble.draw(&bubble::BubbleParams {
                model,
                view,
                proj,
                faces: &self.ship.shown_faces[..sh.faces.len().min(4)],
                flash: self.ship.flash,
                ripples: self.ship.ripples,
                powered: sh.powered,
                forward: SHIP_FORWARD,
                right: SHIP_RIGHT,
                opacity: self.bubble_opacity * fade,
                alert_color,
                alert,
            });
        }
    }

    fn scan_density(&self) -> f32 {
        // ~14 soft scanlines across the model's height, in model units.
        14.0 / (self.mesh.half_height * 2.0).max(1e-3)
    }

    /// Preview window: the selector panel plus a 2D view of the ship in the
    /// space left over (at the Go's aspect ratio).
    fn render_preview(&mut self) {
        let size = self.window.inner_size();
        let (w, h) = (size.width as i32, size.height as i32);
        if w == 0 || h == 0 {
            return;
        }

        // UI pass first: it decides where the 3D view goes.
        let raw = self.egui_state.take_egui_input(&self.window);
        let live = match (&self.vehicle_name, self.live) {
            (Some(name), true) => Some(selector::LiveInfo {
                name: name.clone(),
                note: self.match_note.clone(),
                manual: self.manual_pick,
                can_remember: self.manual_pick
                    && self.shown_ship.is_some()
                    && self.shown_ship.as_ref().map(|s| &s.ctm) != self.matched_ship.as_ref().map(|s| &s.ctm),
                shields: self.ship.status.shields.as_ref().map_or(Vec::new(), |sh| {
                    let names: &[&'static str] = match sh.faces.len() {
                        1 => &["Shield"],
                        2 => &["Front", "Back"],
                        _ => &["Front", "Back", "Left", "Right"],
                    };
                    names.iter().zip(&sh.faces).map(|(n, v)| (*n, *v, status::shield_rgb8(*v))).collect()
                }),
                shields_powered: self.ship.status.shields.as_ref().is_none_or(|s| s.powered),
                hull: self.ship.status.health.map(|h| {
                    let c = status::health_color(Some(h));
                    (h, [(c.x * 255.0) as u8, (c.y * 255.0) as u8, (c.z * 255.0) as u8])
                }),
            }),
            _ => None,
        };
        self.refresh_conn();
        let mut action = None;
        let mut area = egui::Rect::NOTHING;
        let monitor = self.monitor;
        let current = self.selector.current.clone();
        let sel = &mut self.selector;
        let cat = &self.catalog;
        let help_open = &mut self.help_open;
        let conn = &mut self.conn;
        let mut out = self.egui_ctx.run_ui(raw, |ui| {
            if monitor {
                area = ui.max_rect();
                if selector::monitor_overlay(ui, &current, live.as_ref()) {
                    action = Some(selector::Action::Monitor);
                }
            } else {
                let (a, r) = selector::panel(ui, sel, cat, live.as_ref(), conn);
                action = a;
                area = r;
            }
            help::window(ui.ctx(), help_open, live.is_some());
        });
        let ppp = out.pixels_per_point;

        // Largest rect with the Go's aspect inside the free area, centred.
        let (ax, ay) = (area.min.x * ppp, area.min.y * ppp);
        let (aw, ah) = ((area.width() * ppp).max(1.0), (area.height() * ppp).max(1.0));
        // The Go's shape in the window; monitor mode uses the whole window.
        let aspect = if monitor { aw / ah } else { self.settings.display_aspect };
        let (vw, vh) = if aw / ah > aspect { (ah * aspect, ah) } else { (aw, aw / aspect) };
        let vx = (ax + (aw - vw) / 2.0).round() as i32;
        let vy_top = ay + (ah - vh) / 2.0;
        let vy = (h as f32 - vy_top - vh).round() as i32; // GL origin is bottom-left
        let (vw, vh) = (vw.round() as i32, vh.round() as i32);

        let model = self.model_matrix();
        // One centred view; in monitor mode shaped like the window.
        let go_aspect = self.camera.aspect;
        self.camera.aspect = aspect;
        let (view, mut proj) = self.camera.view_projection(0.5, false, self.depthiness, self.focus());
        self.camera.aspect = go_aspect;
        if monitor {
            // The ship is sized for the Go's tall screen, where its width is
            // the limit. A wider window has room to show it larger.
            let zoom = (aspect / go_aspect).clamp(1.0, MONITOR_ZOOM_MAX);
            proj.x_axis.x *= zoom;
            proj.y_axis.y *= zoom;
        }
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            render::begin_scene(&self.program, &self.mesh); // also resets egui's GL state
            gl::Viewport(0, 0, w, h);
            gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
            gl::Viewport(vx, vy, vw, vh);
        }
        self.draw_scene(model, view, proj);
        if let Some(path) = self.preview_save_pending.take() {
            match render::save_framebuffer_region_png(0, vx, vy, vw, vh, &path) {
                Ok(()) => log!("saved preview to {}", path.display()),
                Err(e) => log!("saving preview failed: {e:#}"),
            }
        }

        self.egui_state.handle_platform_output(&self.window, out.platform_output);
        let clipped = self.egui_ctx.tessellate(out.shapes, ppp);
        unsafe {
            // Bridge renders in this same context and can leave texture/pixel
            // state behind that garbles egui's font atlas (text as squares).
            // Put back the defaults egui expects.
            for unit in 0..8 {
                gl::BindSampler(unit, 0);
            }
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindBuffer(gl::PIXEL_UNPACK_BUFFER, 0);
            gl::BindBuffer(gl::PIXEL_PACK_BUFFER, 0);
            gl::PixelStorei(gl::UNPACK_ROW_LENGTH, 0);
            gl::PixelStorei(gl::UNPACK_SKIP_ROWS, 0);
            gl::PixelStorei(gl::UNPACK_SKIP_PIXELS, 0);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 4);
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            gl::Viewport(0, 0, w, h);
            gl::Disable(gl::DEPTH_TEST);
            gl::Disable(gl::CULL_FACE);
            gl::Disable(gl::STENCIL_TEST);
        }
        self.painter.paint_and_update_textures([w as u32, h as u32], ppp, &clipped, &mut out.textures_delta);
        if let Some(path) = self.window_save_pending.take() {
            match render::save_framebuffer_png(0, w, h, &path) {
                Ok(()) => log!("saved window to {}", path.display()),
                Err(e) => log!("saving window failed: {e:#}"),
            }
        }
        let _ = self.surface.swap_buffers(&self.context);

        match action {
            Some(selector::Action::Load(ship)) => {
                if self.live_class.is_some() {
                    // Picked by hand while in a ship: stop auto-switching until
                    // "Back to automatic" or the ship changes.
                    self.manual_pick = true;
                    self.pending_auto = None;
                    self.match_note = "Picked by hand (automatic matching paused)".into();
                }
                self.catalog.load(&ship);
            }
            Some(selector::Action::Refresh) => self.catalog.refresh(),
            Some(selector::Action::Remember) => self.remember_match(),
            Some(selector::Action::Auto) => {
                self.manual_pick = false;
                self.matched_for = None;
            }
            Some(selector::Action::Help) => self.help_open = true,
            Some(selector::Action::DemoStart) => self.start_demo(),
            Some(selector::Action::DemoStop) => self.stop_demo(),
            Some(selector::Action::DemoPause) => self.demo.iter().for_each(|d| d.set_paused(true)),
            Some(selector::Action::DemoPlay) => self.demo.iter().for_each(|d| d.set_paused(false)),
            Some(selector::Action::DemoRestart) => self.demo.iter().for_each(|d| d.restart()),
            Some(selector::Action::SavePassphrase) => match telemetry::save_passphrase(&self.conn.input) {
                Ok(p) => {
                    self.conn.input.clear();
                    self.conn.editing = false;
                    self.conn.error = None;
                    if let (None, Some(addr)) = (&self.demo, &self.game_addr) {
                        log!("telemetry: connecting with the new passphrase to {addr}");
                        self.telemetry = telemetry::Telemetry::start_with(addr, p);
                    }
                }
                Err(e) => self.conn.error = Some(e),
            },
            Some(selector::Action::Monitor) => self.set_monitor(!self.monitor),
            None => {}
        }
        if action_pending_ui(&self.catalog) {
            self.preview_dirty = true;
        }
    }

    /// Hands the current quilt texture to Bridge (no rendering).
    fn send_quilt(&mut self) -> Result<()> {
        if let Some(b) = &self.bridge {
            let q = &self.quilt;
            if b.draw_quilt(q.texture, q.width as u32, q.height as u32, q.vx as u32, q.vy as u32, self.settings.display_aspect, 1.0) {
                self.stat_sends_ok += 1;
            }
            // Bridge may switch contexts; make ours current again.
            self.context.make_current(&self.surface)?;
            self.last_send = Instant::now();
        }
        Ok(())
    }

    /// One tick: advance the spin; re-render only if something changed, otherwise
    /// just re-send the cached quilt at the keep-alive rate.
    fn tick(&mut self) -> Result<bool> {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32();
        self.last_tick = now;
        if self.spinning {
            self.yaw = (self.yaw + SPIN_RAD_PER_SEC * dt) % std::f32::consts::TAU;
            self.dirty = true;
        }
        self.poll_telemetry();
        if self.want_first_ship && self.catalog.busy.is_none() && !self.catalog.ships.is_empty() {
            self.want_first_ship = false;
            // Unless the game has already put a ship on screen.
            if self.shown_ship.is_none() {
                let first = self.catalog.ships.iter().find(|s| s.ctm.is_some() && s.title.eq_ignore_ascii_case(FIRST_SHIP)).cloned();
                match first {
                    Some(ship) => self.catalog.load(&ship),
                    None => log!("first run: no {FIRST_SHIP} in the ship list; pick a ship from the list"),
                }
            }
        }
        if let Some((ship, mesh)) = self.catalog.poll() {
            // Shield distance from the ship's size, unless --hug fixes it.
            let hug = self.hug_override.unwrap_or_else(|| ship.shield_hug());
            log!(
                "{}: size {} / {} m -> shield hug {:.0}%",
                ship.label(),
                ship.size.as_deref().unwrap_or("?"),
                ship.length_m.map_or("?".to_owned(), |l| format!("{l}")),
                hug * 100.0
            );
            self.set_model(&mesh, ship.label(), hug)?;
            if !self.live {
                // No game data: show the layout the game reported for this ship before.
                let n = self.faces.get(&ship.url).unwrap_or(faces::DEFAULT);
                if self.ship.status.shields.as_ref().map(|s| s.faces.len()) != Some(n) {
                    let mut s = self.ship.status.clone();
                    s.shields = status::ShipStatus::full(n).shields;
                    self.ship.apply(s);
                    log!("shield faces: {} shown with {n}{}", ship.label(), if self.faces.get(&ship.url).is_some() { " (from the game)" } else { " (default)" });
                }
            }
            self.shown_ship = Some(ship);
        }
        self.auto_match();
        if self.catalog.busy.is_some() || self.egui_ctx.has_requested_repaint() {
            self.preview_dirty = true;
        }
        self.simulate_regen(now, dt);
        if self.ship.status.alert.flashing() {
            self.dirty = true; // warning light pulsing
        }
        // A paused demo freezes the picture like a paused video: shake, hit
        // waves and flashes hold where they are (spin and the mouse still work).
        let frozen = self.demo.as_ref().is_some_and(|d| d.paused());
        if !frozen && self.ship.update(dt) {
            self.dirty = true; // hit flash fading or levels easing
        }
        if !frozen && self.motion.update(dt) {
            self.dirty = true; // leaning or shaking
        }
        if let Some(ms) = self.timer.poll() {
            self.stat_gpu_ms += ms;
            self.stat_gpu_n += 1;
        }

        let mut exit = false;
        if !self.dirty && self.bridge.is_some() {
            // Half a tick of slack, or timer jitter makes 20 Hz come out as 10 Hz.
            let period = Duration::from_secs_f32(1.0 / RESEND_HZ[self.resend_idx]);
            if now - self.last_send + self.frame_period / 2 >= period {
                let t0 = Instant::now();
                self.send_quilt()?;
                self.stat_resends += 1;
                self.stat_cpu_ms += t0.elapsed().as_secs_f32() * 1000.0;
            }
        }
        if self.dirty {
            let t0 = Instant::now();
            self.render_quilt();
            self.send_quilt()?;
            self.stat_cpu_ms += t0.elapsed().as_secs_f32() * 1000.0;
            self.stat_quilts += 1;
            self.render_preview();
            self.dirty = false;
            self.preview_dirty = false;

            if let Some(path) = self.save_pending.take() {
                self.quilt.save_png(&path)?;
                log!("saved quilt to {}", path.display());
            }
            exit = self.exit_after_save && self.save_pending.is_none() && self.preview_save_pending.is_none();
        }

        if self.window_save_at.as_ref().is_some_and(|(t, _)| now >= *t) {
            let (_, p) = self.window_save_at.take().unwrap();
            self.window_save_pending = Some(p);
            self.preview_dirty = true;
        }
        if self.preview_dirty {
            self.preview_dirty = false;
            self.render_preview();
        }

        let elapsed = self.stat_start.elapsed().as_secs_f32();
        if elapsed >= 2.0 {
            let renders = self.stat_quilts as f32 / elapsed;
            let resends = self.stat_resends as f32 / elapsed;
            let events = self.stat_quilts + self.stat_resends;
            let cpu = if events > 0 { self.stat_cpu_ms / events as f32 } else { 0.0 };
            let gpu = if self.stat_gpu_n > 0 { self.stat_gpu_ms / self.stat_gpu_n as f32 } else { 0.0 };
            let title = format!(
                "sc-holo | {} | {} | {} | quilt {}x{} | {:.1} renders/s + {:.1} re-sends/s (keep-alive {} Hz) | GPU {:.1} ms/render | CPU {:.1} ms/send{}{}",
                self.settings.name,
                self.telemetry.link(),
                self.vehicle_name.as_deref().unwrap_or("test ship"),
                self.quilt.width,
                self.quilt.height,
                renders,
                resends,
                RESEND_HZ[self.resend_idx],
                gpu,
                cpu,
                if self.spinning { " | spinning" } else { " | static" },
                if self.mirror { " | mirrored" } else { "" },
            );
            log!("{title} | bridge sends ok: {}", self.stat_sends_ok);
            self.window.set_title(&title);
            self.stat_start = Instant::now();
            self.stat_quilts = 0;
            self.stat_resends = 0;
            self.stat_sends_ok = 0;
            self.stat_cpu_ms = 0.0;
            self.stat_gpu_ms = 0.0;
            self.stat_gpu_n = 0;
        }
        Ok(exit)
    }

    /// Focus that puts the display surface `pop` radii behind the ship's centre.
    fn focus(&self) -> f32 {
        let plane = self.camera.base_plane_distance() + self.pop * self.scene_radius * self.model_size;
        self.camera.focus_for_plane(self.depthiness, plane)
    }

    fn print_tuning(&self) {
        log!(
            "pop-out {:.0}%  (focus {:.2})  depthiness {:.2}  model size {:.2}  mirror {}  yaw {:.0}Â°  pitch {:.0}Â°",
            self.pop * 100.0,
            self.focus(),
            self.depthiness,
            self.model_size,
            self.mirror,
            self.yaw.to_degrees(),
            self.pitch.to_degrees()
        );
    }

    fn mouse_button(&mut self, pressed: bool) {
        self.dragging = pressed;
        if !pressed {
            self.drag_from = None;
            self.print_tuning();
        }
    }

    fn cursor_moved(&mut self, x: f64, y: f64) {
        if !self.dragging {
            return;
        }
        if let Some((x0, y0)) = self.drag_from {
            let (dx, dy) = ((x - x0) as f32, (y - y0) as f32);
            if dx != 0.0 || dy != 0.0 {
                self.yaw = (self.yaw + dx * DRAG_RAD_PER_PIXEL) % std::f32::consts::TAU;
                let max = MAX_PITCH_DEG.to_radians();
                self.pitch = (self.pitch + dy * DRAG_RAD_PER_PIXEL).clamp(-max, max);
                self.dirty = true;
            }
        }
        self.drag_from = Some((x, y));
    }

    fn wheel(&mut self, lines: f32) {
        self.model_size = (self.model_size * (1.0 + 0.05 * lines)).clamp(0.1, 5.0);
        self.dirty = true;
    }

    /// Test keys: edit a copy of the status and apply it like a telemetry frame.
    fn test_status(&mut self, edit: impl FnOnce(&mut status::ShipStatus)) {
        if self.live {
            log!("live telemetry: test keys are off (restart with --no-telemetry to use them)");
            return;
        }
        let mut s = self.ship.status.clone();
        edit(&mut s);
        if let Some(sh) = &mut s.shields {
            for f in &mut sh.faces {
                *f = f.clamp(0.0, 1.0);
            }
            sh.level = sh.faces.iter().sum::<f32>() / sh.faces.len().max(1) as f32;
        }
        if let Some(h) = &mut s.health {
            *h = h.clamp(0.0, 1.0);
        }
        if self.ship.apply(s) {
            self.dirty = true;
        }
        let st = &self.ship.status;
        let faces = st.shields.as_ref().map(|s| {
            let f: Vec<String> = s.faces.iter().map(|v| format!("{:.0}%", v * 100.0)).collect();
            format!("{} [{}]{}", s.faces.len(), f.join(" "), if s.powered { "" } else { " UNPOWERED" })
        });
        log!(
            "test status: health {}  shields {}  warning {:?}",
            st.health.map_or("none".into(), |h| format!("{:.0}%", h * 100.0)),
            faces.unwrap_or_else(|| "none".into()),
            st.alert
        );
    }

    /// Arrow key â†’ shield face slot in telemetry order (Front, Back, Left, Right).
    fn hit_face(&mut self, face: usize) {
        let Some(sh) = &self.ship.status.shields else { return };
        let i = match sh.faces.len() {
            1 => 0,
            2 if face <= 1 => face,
            2 => return, // no side faces on a front/back layout
            _ => face.min(3),
        };
        let now = Instant::now();
        let left = sh.faces[i] - TEST_HIT;
        self.regen_hit_at[i] = Some(now);
        self.regen_collapsed[i] = left <= 0.0;
        self.test_status(|s| {
            if let Some(sh) = &mut s.shields {
                sh.faces[i] = left;
            }
        });
    }

    /// Test-mode stand-in for the game's shield regeneration: each face waits
    /// after its last hit (longer if it collapsed), then climbs back to full.
    /// Applied every tick like a telemetry frame. Real telemetry replaces this.
    /// Applies the newest telemetry frame, if any, and logs link changes.
    fn poll_telemetry(&mut self) {
        let link = self.telemetry.link().to_string();
        if self.last_link.as_deref() != Some(link.as_str()) {
            log!("{link}");
            self.last_link = Some(link);
        }
        let Some(snap) = self.telemetry.poll() else { return };
        if self.last_context.as_deref() != Some(snap.context.as_str()) {
            log!("telemetry frame: {}", snap.context); // logged when it changes
            self.last_context = Some(snap.context.clone());
        }
        self.motion.apply(&snap);
        if snap.vehicle.is_some() && self.motion_log_at.elapsed() >= Duration::from_millis(500) {
            self.motion_log_at = Instant::now();
            log!("motion: {}  <- {}", self.motion.describe(), snap.flight_debug); // twice a second
        }
        if !snap.warnings.is_empty() && self.last_warnings != snap.warnings {
            log!("warning lights: {} (hull {:?})", snap.warnings, snap.vehicle.as_ref().and_then(|v| v.health));
            self.last_warnings = snap.warnings.clone();
        }
        let real_game = !snap.game_mode.is_empty();
        let Some(v) = snap.vehicle else {
            if self.seated != Some(false) {
                self.seated = Some(false);
                if self.live {
                    if self.ship.vehicle_lost() {
                        log!("vehicle gone right after a hull hit: ship destroyed");
                        self.dirty = true;
                    } else {
                        log!("not at a vehicle's controls: holding the last ship's state");
                    }
                }
            }
            return;
        };
        if self.seated != Some(true) {
            self.seated = Some(true);
        }
        if !self.live {
            self.live = true;
            self.regen_sim = false;
            self.regen_hit_at = [None; 4];
            log!("live vehicle data: test keys and simulated regen off");
        }
        if self.vehicle_name.as_deref() != Some(v.name.as_str()) {
            log!("vehicle: {} ({})", v.name, v.class_name);
            self.vehicle_name = Some(v.name.clone());
        }
        if self.live_class.as_deref() != Some(v.class_name.as_str()) {
            // A different ship: match it afresh.
            self.live_class = Some(v.class_name.clone());
            self.manual_pick = false;
            self.matched_for = None;
            self.preview_dirty = true;
        }
        let powered = v.shield_generators.unwrap_or(true) && v.shield_emitters.unwrap_or(true);
        let new = status::ShipStatus {
            health: v.health,
            shields: v.shields.map(|(level, faces)| {
                // The test game always sends four faces; show the layout the
                // real game reported for the ship on screen.
                let faces = match self.shown_ship.as_ref().and_then(|s| self.faces.get(&s.url)) {
                    Some(n) if !real_game => faces::fold(&faces, n),
                    _ => faces,
                };
                status::Shields { level, faces, powered }
            }),
            alert: match v.shield_annunciator {
                telemetry::Annunciator::Minor { flashing } => status::Alert::Minor { flashing },
                telemetry::Annunciator::Major { flashing } => status::Alert::Major { flashing },
                _ => status::Alert::None,
            },
            ship_powered: v.powerplants.unwrap_or(true),
            hit_light: v.hit_light,
        };
        if self.ship.apply(new) {
            self.dirty = true;
            self.preview_dirty = true; // live shield readout in the panel
        }
        // Learn this ship's shield layout, by class and (when the model on
        // screen is the automatic match) by catalogue page.
        // Not from the test game, whose layouts are made up.
        if let Some(n) = self.ship.status.shields.as_ref().map(|s| s.faces.len()).filter(|_| real_game) {
            if self.faces.record(&v.class_name, n) {
                log!("shield faces: {} has {n}", v.class_name);
            }
            if let (Some(m), Some(shown)) = (&self.matched_ship, &self.shown_ship) {
                // Only once the match is for this ship: right after a ship
                // change the previous ship's model is still on screen.
                let matched_now = self.matched_for.as_ref().is_some_and(|(c, _)| c == &v.class_name);
                if !self.manual_pick && matched_now && m.url == shown.url && self.faces.record(&m.url, n) {
                    log!("shield faces: {} has {n}", m.label());
                }
            }
        }
    }

    /// Shows the catalogue model for the ship the game reports: a saved match
    /// from ship-map.toml, else the automatic one. Re-runs when the ship or the
    /// catalogue changes; does nothing after a hand pick.
    fn auto_match(&mut self) {
        let (Some(class), Some(name)) = (self.live_class.clone(), self.vehicle_name.clone()) else { return };
        if self.manual_pick {
            return;
        }
        if self.catalog.ships.is_empty() {
            self.match_note = "Waiting for the ship list...".into();
            return;
        }
        let key = (class.clone(), self.catalog.ships.len());
        if self.matched_for.as_ref() != Some(&key) {
            self.matched_for = Some(key);
            self.preview_dirty = true;
            let (ship, note) = match shipmatch::find(&name, &class, &self.catalog.ships, &self.overrides) {
                shipmatch::Match::Saved(s) => {
                    log!("ship match: {name} ({class}) -> {} (saved)", s.label());
                    (Some(s), "Model: your saved match".to_owned())
                }
                shipmatch::Match::Auto { ship, score } => {
                    log!("ship match: {name} ({class}) -> {} (score {score:.2})", ship.label());
                    (Some(ship), "Model matched automatically".to_owned())
                }
                shipmatch::Match::None { candidates } => {
                    log!("ship match: no confident match for {name} ({class}); best guesses {candidates:?}");
                    (None, "No sure model match: pick one below, then Remember".to_owned())
                }
            };
            self.match_note = note;
            self.matched_ship = ship.clone();
            self.pending_auto = ship.filter(|s| self.shown_ship.as_ref().map(|x| &x.ctm) != Some(&s.ctm));
        }
        if self.pending_auto.is_some() && self.catalog.busy.is_none() {
            let ship = self.pending_auto.take().unwrap();
            self.catalog.load(&ship);
        }
    }

    /// Saves the model on screen as the one for the live game ship.
    fn remember_match(&mut self) {
        let (Some(class), Some(ship)) = (self.live_class.clone(), self.shown_ship.clone()) else { return };
        match shipmatch::save_override(&class, &ship) {
            Ok(()) => {
                log!("ship match saved: {class} -> {}", ship.label());
                self.overrides = shipmatch::load_overrides();
                self.manual_pick = false;
                self.matched_for = None; // re-match: now finds the saved entry
            }
            Err(e) => {
                log!("saving {}: {e:#}", shipmatch::MAP_FILE);
                self.match_note = format!("Couldn't save {}: {e}", shipmatch::MAP_FILE);
            }
        }
    }

    fn simulate_regen(&mut self, now: Instant, dt: f32) {
        if !self.regen_sim {
            return;
        }
        let Some(sh) = &self.ship.status.shields else { return };
        if !sh.powered || sh.faces.iter().all(|f| *f >= 1.0) {
            return;
        }
        let mut s = self.ship.status.clone();
        let sh = s.shields.as_mut().unwrap();
        for (i, f) in sh.faces.iter_mut().enumerate().take(4) {
            let delay = if self.regen_collapsed[i] { REGEN_DELAY_COLLAPSED_S } else { REGEN_DELAY_S };
            let waiting = self.regen_hit_at[i].is_some_and(|t| (now - t).as_secs_f32() < delay);
            if !waiting && *f < 1.0 {
                *f = (*f + REGEN_PER_S * dt).min(1.0);
                if *f > 0.0 {
                    self.regen_collapsed[i] = false;
                }
            }
        }
        sh.level = sh.faces.iter().sum::<f32>() / sh.faces.len().max(1) as f32;
        self.ship.apply(s);
    }

    /// The panel's connection line, from the telemetry link and the demo.
    fn refresh_conn(&mut self) {
        use telemetry::Link;
        let link = self.telemetry.link();
        let (green, amber, grey, red) = ([110, 220, 120], [240, 180, 70], [150, 150, 150], [255, 110, 90]);
        let (status, color) = match (&link, self.demo.is_some()) {
            (_, true) if self.demo.as_ref().is_some_and(|d| d.paused()) => ("Demo paused", amber),
            (Link::Live, true) => ("Demo playing", green),
            (_, true) => ("Starting the demo...", grey),
            (Link::Live, false) => ("Connected to Star Citizen", green),
            (Link::Stale, false) => ("Connected, no new data (game paused or loading)", amber),
            (Link::Connecting | Link::Disconnected(_), false) => ("Waiting for Star Citizen", grey),
            (Link::NoPassphrase, false) => ("Needs your telemetry passphrase", amber),
            (Link::Rejected, false) => ("The game refused the passphrase", red),
            (Link::Off, false) => ("Game connection off", grey),
        };
        self.conn.status = status.to_owned();
        self.conn.color = color;
        self.conn.demo_running = self.demo.is_some();
        self.conn.demo_paused = self.demo.as_ref().is_some_and(|d| d.paused());
        self.conn.demo_pos = self.demo.as_ref().map_or(0.0, |d| d.position());
        self.conn.needs_passphrase = self.game_addr.is_some() && matches!(link, Link::NoPassphrase | Link::Rejected);
    }

    fn start_demo(&mut self) {
        let (d, source) = demo::Demo::start();
        // Replacing the game connection hangs it up.
        self.telemetry = source;
        self.demo = Some(d);
        self.conn.error = None;
        self.preview_dirty = true;
    }

    fn stop_demo(&mut self) {
        // Hang up on the test game before stopping it, then wait for the real one.
        self.telemetry = match &self.game_addr {
            Some(addr) => telemetry::Telemetry::start(addr),
            None => telemetry::Telemetry::off(),
        };
        self.demo = None;
        self.preview_dirty = true;
    }

    /// Monitor mode on/off: full screen on the window's monitor, panel hidden.
    fn set_monitor(&mut self, on: bool) {
        if on == self.monitor {
            return;
        }
        self.monitor = on;
        self.window.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
        self.preview_dirty = true;
        log!("monitor mode {}", if on { "on" } else { "off" });
    }

    fn key(&mut self, key: &Key, event_loop: &ActiveEventLoop) -> Result<()> {
        match key {
            Key::Named(NamedKey::Escape) => {
                if self.help_open {
                    self.help_open = false;
                    self.preview_dirty = true;
                } else if self.monitor {
                    self.set_monitor(false);
                } else {
                    event_loop.exit();
                }
                return Ok(());
            }
            Key::Named(NamedKey::F1) => {
                self.help_open = !self.help_open;
                self.preview_dirty = true;
                return Ok(());
            }
            Key::Named(NamedKey::F11) => {
                self.set_monitor(!self.monitor);
                return Ok(());
            }
            Key::Named(NamedKey::ArrowUp) => self.hit_face(0),
            Key::Named(NamedKey::ArrowDown) => self.hit_face(1),
            Key::Named(NamedKey::ArrowLeft) => self.hit_face(2),
            Key::Named(NamedKey::ArrowRight) => self.hit_face(3),
            Key::Named(NamedKey::Space) => {
                self.spinning = !self.spinning;
                log!("{}", if self.spinning { "spin on" } else { "spin off: static, quilts are rendered and sent only when something changes" });
            }
            Key::Character(c) => {
                match c.as_str() {
                    d @ ("1" | "2" | "3" | "4" | "5") => {
                        self.quilt_scale = QUILT_SCALES[d.parse::<usize>().unwrap() - 1];
                        self.rebuild_quilt()?;
                    }
                    "m" | "M" => self.mirror = !self.mirror,
                    "[" => self.pop = (self.pop - POP_STEP).max(-1.0),
                    "]" => self.pop = (self.pop + POP_STEP).min(1.5),
                    ";" => self.depthiness = (self.depthiness - 0.1).max(0.0),
                    "'" => self.depthiness += 0.1,
                    "-" => self.model_size = (self.model_size - 0.05).max(0.1),
                    "=" => self.model_size += 0.05,
                    "s" | "S" => self.save_pending = Some(PathBuf::from("out/quilt.png")),
                    "w" | "W" => {
                        self.window_save_pending = Some(PathBuf::from("out/window.png"));
                        self.preview_dirty = true;
                    }
                    "k" | "K" => {
                        self.resend_idx = (self.resend_idx + 1) % RESEND_HZ.len();
                        log!("keep-alive re-send rate: {} Hz", RESEND_HZ[self.resend_idx]);
                    }
                    // ---- test keys for health and shields (until telemetry is wired in)
                    "," | "<" => {
                        self.test_status(|s| s.health = Some(s.health.unwrap_or(1.0) - TEST_HEALTH_STEP));
                        return Ok(());
                    }
                    "." | ">" => {
                        self.test_status(|s| s.health = Some(s.health.unwrap_or(1.0) + TEST_HEALTH_STEP));
                        return Ok(());
                    }
                    "f" | "F" => {
                        // Cycle the shield layout: 4 faces â†’ 2 â†’ 1 â†’ none â†’ 4. Levels reset.
                        self.test_status(|s| {
                            s.shields = match s.shields.as_ref().map(|sh| sh.faces.len()) {
                                Some(4) => status::ShipStatus::full(2).shields,
                                Some(2) => status::ShipStatus::full(1).shields,
                                Some(_) => None,
                                None => status::ShipStatus::full(4).shields,
                            }
                        });
                        return Ok(());
                    }
                    "r" | "R" => {
                        let n = self.ship.status.shields.as_ref().map_or(4, |s| s.faces.len());
                        self.test_status(|s| *s = status::ShipStatus::full(n));
                        return Ok(());
                    }
                    "p" | "P" => {
                        self.test_status(|s| {
                            if let Some(sh) = &mut s.shields {
                                sh.powered = !sh.powered;
                            }
                        });
                        return Ok(());
                    }
                    "o" | "O" => {
                        // Whole ship off/on: the power plant, and the shields with it.
                        self.test_status(|s| {
                            s.ship_powered = !s.ship_powered;
                            let on = s.ship_powered;
                            if let Some(sh) = &mut s.shields {
                                sh.powered = on;
                            }
                        });
                        return Ok(());
                    }
                    "a" | "A" => {
                        self.test_status(|s| s.alert = s.alert.cycle());
                        return Ok(());
                    }
                    "h" | "H" => {
                        let next = HUG_STEPS.iter().copied().find(|h| *h > self.bubble.hug + 0.01).unwrap_or(HUG_STEPS[0]);
                        self.bubble.set_hug(next);
                        let (fit, radius) = fit_model(&self.camera, &self.settings, &self.mesh, &self.bubble);
                        self.fit_scale = fit;
                        self.scene_radius = radius;
                        self.dirty = true;
                        self.preview_dirty = true;
                        log!("shield hug {:.0}% (0 = roomy bubble, 100 = close to the hull), fit scale {fit:.5}", next * 100.0);
                        return Ok(());
                    }
                    "l" | "L" => {
                        self.motion.enabled = !self.motion.enabled;
                        log!("lean and shake {}", if self.motion.enabled { "on" } else { "off" });
                        return Ok(());
                    }
                    "g" | "G" if !self.live => {
                        self.regen_sim = !self.regen_sim;
                        log!("simulated shield regen {}", if self.regen_sim { "on" } else { "off" });
                        return Ok(());
                    }
                    "b" | "B" => {
                        self.bubble_opacity = match self.bubble_opacity {
                            o if o > 1.2 => 1.0,
                            o if o > 0.9 => 0.6,
                            o if o > 0.5 => 0.3,
                            _ => 1.5,
                        };
                        log!("bubble brightness {:.0}%", self.bubble_opacity * 100.0);
                    }
                    _ => return Ok(()),
                }
                self.print_tuning();
            }
            _ => return Ok(()),
        }
        self.dirty = true;
        Ok(())
    }
}

struct App {
    args: Args,
    state: Option<State>,
    error: Option<anyhow::Error>,
}

impl App {
    fn init(&mut self, event_loop: &ActiveEventLoop) -> Result<State> {
        let attrs = Window::default_attributes()
            .with_title("sc-holo")
            .with_inner_size(LogicalSize::new(640.0, 720.0));
        let template = ConfigTemplateBuilder::new().with_alpha_size(8).with_depth_size(24);
        let (window, gl_config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(event_loop, template, |configs| {
                configs.reduce(|a, b| if b.num_samples() < a.num_samples() { b } else { a }).unwrap()
            })
            .map_err(|e| anyhow!("creating window/GL config: {e}"))?;
        let window = window.ok_or_else(|| anyhow!("no window created"))?;
        let raw = window.window_handle().ok().map(|h| h.as_raw());
        let display = gl_config.display();
        let ctx_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .with_profile(GlProfile::Core)
            .build(raw);
        let not_current = unsafe { display.create_context(&gl_config, &ctx_attrs)? };
        let surf_attrs = window
            .build_surface_attributes(Default::default())
            .map_err(|e| anyhow!("surface attributes: {e}"))?;
        let surface = unsafe { display.create_window_surface(&gl_config, &surf_attrs)? };
        let context = not_current.make_current(&surface)?;
        gl::load_with(|s| display.get_proc_address(&CString::new(s).unwrap()).cast());
        let _ = surface.set_swap_interval(&context, SwapInterval::DontWait);
        let glow_ctx = std::sync::Arc::new(unsafe {
            glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s).cast())
        });
        let painter = egui_glow::Painter::new(glow_ctx, "", None, false).map_err(|e| anyhow!("egui painter: {e}"))?;
        let egui_ctx = egui::Context::default();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(painter.max_texture_side()),
        );

        unsafe {
            let ver = std::ffi::CStr::from_ptr(gl::GetString(gl::VERSION).cast());
            let rend = std::ffi::CStr::from_ptr(gl::GetString(gl::RENDERER).cast());
            log!("OpenGL {} on {}", ver.to_string_lossy(), rend.to_string_lossy());
        }

        // Bridge: our GL context must be current before instance_window_gl.
        let bridge = if self.args.no_bridge {
            None
        } else {
            match bridge::Bridge::open(APP_NAME) {
                Ok(b) => {
                    log!("Bridge: {} at {}", b.settings.name, b.dir.display());
                    log!("  {:?}", b.settings);
                    context.make_current(&surface)?;
                    Some(b)
                }
                Err(e) => {
                    log!("Bridge unavailable, preview only: {e:#}");
                    None
                }
            }
        };
        let settings = bridge.as_ref().map(|b| b.settings.clone()).unwrap_or_else(go_defaults);

        let t = Instant::now();
        // First run: no ship downloaded yet. Show a placeholder and fetch the Perseus.
        let mut first_run = false;
        let cpu_mesh = match load_model(&self.args.model) {
            Ok(m) => m,
            Err(e) => {
                log!("no ship model yet ({e:#}): showing a placeholder and downloading the {FIRST_SHIP}");
                first_run = true;
                placeholder_mesh()
            }
        };
        log!(
            "model {}: {} vertices, {} triangles ({:?})",
            self.args.model.display(),
            cpu_mesh.positions.len(),
            cpu_mesh.triangle_count(),
            t.elapsed()
        );
        let mesh = render::Mesh::upload(&cpu_mesh);
        let program = render::Program::new()?;

        let camera = camera::LkgCamera::new(settings.viewcone, settings.display_aspect);
        // Fit the shield bubble (which encloses the hull) rather than the hull itself.
        let bubble = bubble::Bubble::new(&cpu_mesh.positions, &cpu_mesh.indices, mesh.center, mesh.extent * 0.5, self.args.hug.unwrap_or(DEFAULT_HUG))?;
        drop(cpu_mesh);
        let (fit_scale, scene_radius) = fit_model(&camera, &settings, &mesh, &bubble);
        log!("model extent {:?}, fit scale {:.5}", mesh.extent, fit_scale);
        // The ship's name from the list when it's a downloaded model
        // (their files are named by an id), else the file name.
        let catalog = catalog::Catalog::open();
        let start_label = if first_run {
            format!("Downloading the {FIRST_SHIP}...")
        } else {
            catalog
            .ships
            .iter()
            .find(|s| s.model_path().is_some_and(|p| p.file_name() == self.args.model.file_name()))
            .map(|s| s.label())
            .unwrap_or_else(|| {
                self.args.model.file_stem().map(|s| s.to_string_lossy().replace('_', " ")).unwrap_or_default()
            })
        };

        let quilt = render::Quilt::new(1, 1, 1, 1)?; // replaced below
        let now = Instant::now();
        let mut st = State {
            painter,
            egui_ctx,
            egui_state,
            catalog,
            selector: selector::Selector { search: String::new(), current: start_label },
            preview_dirty: true,
            quilt,
            bubble,
            ship: { let mut view = status::ShipView::new({
                let mut s = status::ShipStatus::full(4);
                s.alert = self.args.alert;
                if let Some(h) = self.args.health {
                    s.health = Some(h);
                }
                if let (Some(f), Some(sh)) = (&self.args.shields, &mut s.shields) {
                    sh.faces = f.clone();
                }
                s
            });
            if let Some(f) = &self.args.flash {
                for (i, v) in f.iter().enumerate().take(4) {
                    view.flash[i] = *v;
                    view.ripples[i][0] = *v;
                }
            }
            view },
            bubble_opacity: DEFAULT_BUBBLE_OPACITY,
            motion: motion::Motion::new(),
            regen_sim: true,
            regen_hit_at: [None; 4],
            regen_collapsed: [false; 4],
            telemetry: if self.args.no_telemetry {
                telemetry::Telemetry::off()
            } else {
                telemetry::Telemetry::start(&self.args.telemetry_addr)
            },
            live: false,
            clock: Instant::now(),
            vehicle_name: None,
            seated: None,
            last_link: None,
            last_context: None,
            motion_log_at: Instant::now(),
            last_warnings: String::new(),
            live_class: None,
            shown_ship: None,
            manual_pick: false,
            matched_for: None,
            pending_auto: None,
            match_note: String::new(),
            matched_ship: None,
            overrides: shipmatch::load_overrides(),
            demo: None,
            want_first_ship: first_run,
            game_addr: (!self.args.no_telemetry).then(|| self.args.telemetry_addr.clone()),
            conn: selector::Conn { demo_len: scenario::SECONDS, go_found: bridge.is_some(), ..Default::default() },
            faces: faces::Faces::load(),
            mesh,
            program,
            timer: GpuTimer::new(),
            bridge,
            surface,
            context,
            window,
            settings,
            camera,
            fit_scale,
            yaw: self.args.yaw_deg.unwrap_or(DEFAULT_YAW_DEG).to_radians(),
            pitch: self.args.pitch_deg.unwrap_or(DEFAULT_PITCH_DEG).to_radians(),
            drag_from: None,
            dragging: false,
            spinning: self.args.spin && !self.args.exit_after_save, // one-shot renders stay at the given angle
            mirror: false,
            pop: DEFAULT_POP,
            scene_radius,
            depthiness: DEFAULT_DEPTHINESS,
            model_size: DEFAULT_MODEL_SIZE,
            quilt_scale: self.args.quilt_scale,
            dirty: true,
            save_pending: self.args.save_quilt.clone(),
            preview_save_pending: self.args.save_preview.clone(),
            monitor: false,
            help_open: self.args.show_help,
            window_save_pending: None,
            hug_override: self.args.hug,
            window_save_at: self.args.save_window.clone().map(|p| (Instant::now() + Duration::from_secs(8), p)),
            exit_after_save: self.args.exit_after_save,
            resend_idx: 0,
            last_send: now,
            stat_resends: 0,
            frame_period: Duration::from_secs_f32(1.0 / self.args.fps.max(1.0)),
            next_frame: now,
            last_tick: now,
            stat_start: now,
            stat_quilts: 0,
            stat_sends_ok: 0,
            stat_cpu_ms: 0.0,
            stat_gpu_ms: 0.0,
            stat_gpu_n: 0,
        };
        st.rebuild_quilt()?;
        st.print_tuning();
        if self.args.monitor {
            st.set_monitor(true);
        }
        if self.args.demo {
            st.start_demo();
        }
        Ok(st)
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match self.init(event_loop) {
            Ok(s) => self.state = Some(s),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(st) = self.state.as_mut() else { return };
        // The selector panel sees every event first; events it uses (clicks on the
        // list, typing in the search box) don't reach the 3D controls.
        let ui = st.egui_state.on_window_event(&st.window, &event);
        if ui.repaint {
            st.preview_dirty = true;
        }
        let res = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                Ok(())
            }
            WindowEvent::Resized(size) => {
                if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
                    st.surface.resize(&st.context, w, h);
                    st.preview_dirty = true;
                }
                Ok(())
            }
            // A drag that ends over the panel must still end.
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                st.mouse_button(false);
                Ok(())
            }
            _ if ui.consumed => Ok(()),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                st.mouse_button(state == ElementState::Pressed);
                Ok(())
            }
            WindowEvent::CursorMoved { position, .. } => {
                st.cursor_moved(position.x, position.y);
                Ok(())
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                st.wheel(lines);
                Ok(())
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed && !event.repeat => {
                st.key(&event.logical_key, event_loop)
            }
            _ => Ok(()),
        };
        if let Err(e) = res {
            self.error = Some(e);
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(st) = self.state.as_mut() else { return };
        let now = Instant::now();
        if now >= st.next_frame {
            match st.tick() {
                Ok(true) => {
                    event_loop.exit();
                    return;
                }
                Ok(false) => {}
                Err(e) => {
                    self.error = Some(e);
                    event_loop.exit();
                    return;
                }
            }
            st.next_frame += st.frame_period;
            if st.next_frame < now {
                st.next_frame = now + st.frame_period;
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(st.next_frame));
    }
}

fn main() -> Result<()> {
    // Keep everything (downloaded ships, passphrase file, log) next to the exe,
    // however it was started, unless the folder it was started in already
    // holds SC-Holo's files (the development shortcuts run from the repo).
    let here_has_files = [catalog::MODELS_DIR, telemetry::LOCAL_CONFIG].iter().any(|f| Path::new(f).exists());
    if !here_has_files {
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)) {
            let _ = std::env::set_current_dir(dir);
        }
    }
    let result = run();
    if let Err(e) = &result {
        log!("error: {e:#}");
        error_box(&format!("{e:#}\n\nMore detail is in sc-holo.log next to sc-holo.exe."));
    }
    result
}

fn run() -> Result<()> {
    let args = parse_args()?;
    let event_loop = EventLoop::new()?;
    let mut app = App { args, state: None, error: None };
    event_loop.run_app(&mut app)?;
    // Drop GL/Bridge state before reporting.
    app.state = None;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Without a console a failure would be silent, so show it in a message box.
fn error_box(msg: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |t: &str| t.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(msg), wide("SC-Holo could not start"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}
