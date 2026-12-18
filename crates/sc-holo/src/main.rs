//! sc-holo proof of concept: one hard-coded ship model, rendered as a quilt and
//! handed to Looking Glass Bridge. Static by default: the quilt is re-rendered
//! only when something changes. Bridge doesn't hold the last frame, so the cached
//! quilt is re-sent at a keep-alive rate.
//!
//! Controls (in the small preview window):
//!   Left-drag  rotate the ship (left/right = turn, up/down = look from above/below)
//!   Wheel      model size
//!   Space      start/stop a slow automatic spin
//!   1..5       quilt scale 100 / 85 / 75 / 60 / 50 % of Bridge's default
//!   K          cycle the keep-alive re-send rate (20 / 10 / 5 / 2 / 1 / 0.5 Hz)
//!   M          mirror the model left/right
//!   B          bubble brightness (100 / 60 / 30 / 150 %)
//! Test keys for health and shields (off once live telemetry arrives; --no-telemetry keeps them):
//!   Arrows     hit a shield face: Up = front, Down = back, Left = port, Right = starboard
//!   , .        hull health -/+ 10 %
//!   F          shield layout 4 faces → 2 → 1 → none
//!   R          restore shields and health      P   shield power on/off
//!   A          shield warning light: none → minor → minor flashing → major → major flashing
//!   G          simulated regen on/off (on: 2.5 s pause after a hit, 6 s after a
//!              collapse, then +10 %/s back to full)
//!   [ ]        sink in / pop out         ; '   depthiness -/+          - =   model size -/+
//!   S          save the current quilt to out/quilt.png
//!   Esc        quit

#[macro_use]
mod logging;
mod bridge;
mod camera;
mod bubble;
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
use std::path::PathBuf;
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
const DEFAULT_POP: f32 = 0.3;
const POP_STEP: f32 = 0.1;
/// Slightly flattened to reduce blur at the nose/tail when they point at the viewer.
const DEFAULT_DEPTHINESS: f32 = 0.6;
/// Tuned on the Go with the Mercury (2026-12-18): pop 30 %, depthiness 0.6, size 1.3.
const DEFAULT_MODEL_SIZE: f32 = 1.3;
const QUILT_SCALES: [f32; 5] = [1.0, 0.85, 0.75, 0.6, 0.5];
/// Bridge does not hold the last quilt (2026-12-18: the Go went blank when
/// nothing was sent), so the cached quilt is re-sent without re-rendering.
/// K cycles these rates to find the lowest that keeps the Go lit.
const RESEND_HZ: [f32; 6] = [20.0, 10.0, 5.0, 2.0, 1.0, 0.5];

struct Args {
    model: PathBuf,
    no_bridge: bool,
    no_telemetry: bool,
    telemetry_addr: String,
    save_quilt: Option<PathBuf>,
    save_preview: Option<PathBuf>,
    exit_after_save: bool,
    spin: bool,
    fps: f32,
    quilt_scale: f32,
    yaw_deg: Option<f32>,
    /// Start-up status for offline renders: `--health 0.4 --shields 1,0.3,0.8,0`.
    health: Option<f32>,
    shields: Option<Vec<f32>>,
    alert: status::Alert,
    pitch_deg: Option<f32>,
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        model: PathBuf::from("models/mercury_star_runner.ctm"),
        no_bridge: false,
        no_telemetry: false,
        telemetry_addr: telemetry::DEFAULT_ADDR.to_owned(),
        save_quilt: None,
        save_preview: None,
        exit_after_save: false,
        spin: false,
        yaw_deg: None,
        health: None,
        shields: None,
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
            "--telemetry-addr" => a.telemetry_addr = val()?,
            "--save-quilt" => a.save_quilt = Some(val()?.into()),
            "--save-preview" => a.save_preview = Some(val()?.into()),
            "--exit" => a.exit_after_save = true,
            "--spin" => a.spin = true,
            "--yaw" => a.yaw_deg = Some(val()?.parse()?),
            "--health" => a.health = Some(val()?.parse()?),
            "--alert" => {
                a.alert = match val()?.as_str() {
                    "minor" => status::Alert::Minor { flashing: false },
                    "major" => status::Alert::Major { flashing: false },
                    other => return Err(anyhow!("--alert takes minor or major, not {other}")),
                }
            }
            "--shields" => {
                a.shields = Some(val()?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?)
            }
            "--pitch" => a.pitch_deg = Some(val()?.parse()?),
            "--fps" => a.fps = val()?.parse()?,
            "--quilt-scale" => a.quilt_scale = val()?.parse()?,
            "-h" | "--help" => {
                println!("sc-holo [--model file.ctm] [--no-bridge] [--spin] [--fps 20] [--quilt-scale 1.0] [--save-quilt q.png] [--save-preview p.png] [--exit]");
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

/// RSI models are Y-up (Aurora: 823 wide in X, 373 tall in Y, 1854 long in Z).
fn load_model(path: &std::path::Path) -> Result<ctm::Mesh> {
    let bytes = std::fs::read(path).with_context(|| format!("reading model {}", path.display()))?;
    let mesh = ctm::decode(&bytes).with_context(|| format!("decoding {}", path.display()))?;
    Ok(mesh)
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
    /// Simulated shield regen (test mode): on/off, last hit and collapse per face.
    regen_sim: bool,
    regen_hit_at: [Option<Instant>; 4],
    regen_collapsed: [bool; 4],
    /// Live game data. Once a vehicle frame arrives, test keys and the regen
    /// simulation switch off so they never mix with real values.
    telemetry: telemetry::Telemetry,
    live: bool,
    /// Time base for pulses.
    clock: Instant,
    vehicle_name: Option<String>,
    seated: Option<bool>,
    last_link: Option<String>,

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

impl State {
    fn model_matrix(&self) -> Mat4 {
        let mirror = if self.mirror { Vec3::new(-1.0, 1.0, 1.0) } else { Vec3::ONE };
        // Camera looks along +Z from -Z (see camera.rs), so a negative X rotation
        // tips the ship's top towards the viewer: seen from above.
        Mat4::from_rotation_x(-self.pitch)
            * Mat4::from_rotation_y(self.yaw)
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
        // on the Go: Bridge flips tiles vertically, turning the 180°-rolled tiles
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
        let color = status::health_color(self.ship.status.health.map(|_| self.ship.shown_health));
        render::draw(
            &self.program,
            &self.mesh,
            &render::DrawParams { model, view, proj, color, scan_density: self.scan_density() },
        );
        let (alert_color, alert) = self.ship.status.alert.outline(self.clock.elapsed().as_secs_f32());
        if let Some(sh) = &self.ship.status.shields {
            self.bubble.draw(&bubble::BubbleParams {
                model,
                view,
                proj,
                faces: &self.ship.shown_faces[..sh.faces.len().min(4)],
                flash: self.ship.flash,
                powered: sh.powered,
                forward: SHIP_FORWARD,
                right: SHIP_RIGHT,
                opacity: self.bubble_opacity,
                alert_color,
                alert,
            });
        }
    }

    fn scan_density(&self) -> f32 {
        // ~14 soft scanlines across the model's height, in model units.
        14.0 / (self.mesh.half_height * 2.0).max(1e-3)
    }

    fn render_preview(&mut self) {
        let size = self.window.inner_size();
        let model = self.model_matrix();
        let (view, proj) = self.camera.view_projection(0.5, false, self.depthiness, self.focus());
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            gl::Viewport(0, 0, size.width as i32, size.height as i32);
            render::begin_scene(&self.program, &self.mesh);
            gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
        }
        self.draw_scene(model, view, proj);
        if let Some(path) = self.preview_save_pending.take() {
            match render::save_framebuffer_png(0, size.width as i32, size.height as i32, &path) {
                Ok(()) => log!("saved preview to {}", path.display()),
                Err(e) => log!("saving preview failed: {e:#}"),
            }
        }
        let _ = self.surface.swap_buffers(&self.context);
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
        self.simulate_regen(now, dt);
        if self.ship.status.alert.flashing() {
            self.dirty = true; // warning light pulsing
        }
        if self.ship.update(dt) {
            self.dirty = true; // hit flash fading or levels easing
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

            if let Some(path) = self.save_pending.take() {
                self.quilt.save_png(&path)?;
                log!("saved quilt to {}", path.display());
            }
            exit = self.exit_after_save && self.save_pending.is_none() && self.preview_save_pending.is_none();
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
            "pop-out {:.0}%  (focus {:.2})  depthiness {:.2}  model size {:.2}  mirror {}  yaw {:.0}°  pitch {:.0}°",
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

    /// Arrow key → shield face slot in telemetry order (Front, Back, Left, Right).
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
        let Some(v) = snap.vehicle else {
            if self.seated != Some(false) {
                self.seated = Some(false);
                if self.live {
                    log!("not at a vehicle's controls: holding the last ship's state");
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
        let powered = v.shield_generators.unwrap_or(true) && v.shield_emitters.unwrap_or(true);
        let new = status::ShipStatus {
            health: v.health,
            shields: v.shields.map(|(level, faces)| status::Shields { level, faces, powered }),
            alert: match v.shield_annunciator {
                telemetry::Annunciator::Minor { flashing } => status::Alert::Minor { flashing },
                telemetry::Annunciator::Major { flashing } => status::Alert::Major { flashing },
                _ => status::Alert::None,
            },
        };
        if self.ship.apply(new) {
            self.dirty = true;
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

    fn key(&mut self, key: &Key, event_loop: &ActiveEventLoop) -> Result<()> {
        match key {
            Key::Named(NamedKey::Escape) => event_loop.exit(),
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
                        // Cycle the shield layout: 4 faces → 2 → 1 → none → 4. Levels reset.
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
                    "a" | "A" => {
                        self.test_status(|s| s.alert = s.alert.cycle());
                        return Ok(());
                    }
                    "g" | "G" if !self.live => {
                        self.regen_sim = !self.regen_sim;
                        log!("simulated shield regen {}", if self.regen_sim { "on" } else { "off" });
                        return Ok(());
                    }
                    "b" | "B" => {
                        self.bubble_opacity = match self.bubble_opacity {
                            o if o > 0.9 => 0.6,
                            o if o > 0.5 => 0.3,
                            o if o > 0.2 => 1.5,
                            _ => 1.0,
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
            .with_inner_size(LogicalSize::new(270.0, 480.0));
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
        let cpu_mesh = load_model(&self.args.model)?;
        log!(
            "model {}: {} vertices, {} triangles ({:?})",
            self.args.model.display(),
            cpu_mesh.positions.len(),
            cpu_mesh.triangle_count(),
            t.elapsed()
        );
        let mesh = render::Mesh::upload(&cpu_mesh);
        drop(cpu_mesh);
        let program = render::Program::new()?;

        let camera = camera::LkgCamera::new(settings.viewcone, settings.display_aspect);
        // Fit: spinning width within ~85% of the visible half-width, height within ~70%.
        let half_h = camera.visible_half_height();
        let half_w = half_h * settings.display_aspect;
        // Fit the shield bubble (which encloses the hull) rather than the hull itself.
        let bubble = bubble::Bubble::new(mesh.center, mesh.extent * 0.5)?;
        let spin_r = bubble.radii.x.max(bubble.radii.z).max(mesh.radius_xz);
        let fit_scale = (0.75 * half_w / spin_r.max(1e-3)).min(0.65 * half_h / bubble.radii.y.max(1e-3));
        log!(
            "model extent {:?}, spin radius {:.1}, fit scale {:.5}; visible half-size {:.2} x {:.2}",
            mesh.extent, mesh.radius_xz, fit_scale, half_w, half_h
        );

        let quilt = render::Quilt::new(1, 1, 1, 1)?; // replaced below
        let now = Instant::now();
        let mut st = State {
            quilt,
            bubble,
            ship: status::ShipView::new({
                let mut s = status::ShipStatus::full(4);
                s.alert = self.args.alert;
                if let Some(h) = self.args.health {
                    s.health = Some(h);
                }
                if let (Some(f), Some(sh)) = (&self.args.shields, &mut s.shields) {
                    sh.faces = f.clone();
                }
                s
            }),
            bubble_opacity: 1.0,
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
            spinning: self.args.spin,
            mirror: false,
            pop: DEFAULT_POP,
            scene_radius: spin_r * fit_scale,
            depthiness: DEFAULT_DEPTHINESS,
            model_size: DEFAULT_MODEL_SIZE,
            quilt_scale: self.args.quilt_scale,
            dirty: true,
            save_pending: self.args.save_quilt.clone(),
            preview_save_pending: self.args.save_preview.clone(),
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
        let res = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                Ok(())
            }
            WindowEvent::Resized(size) => {
                if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
                    st.surface.resize(&st.context, w, h);
                    st.dirty = true;
                }
                Ok(())
            }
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
