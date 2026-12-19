//! Shield bubble: a shell around the ship (shape in shell.rs, from roomy to
//! close-fitting by the "hug" setting), split into the faces the
//! ship reports (1, 2 or 4: Front, Back, Left, Right). Each face glows by its
//! own level and flashes when it drops. Drawn additively after the ship, with
//! depth test on and depth writes off.

use anyhow::{bail, Result};
use glam::{Mat4, Vec3};
use std::ffi::CString;

const VS: &str = r#"#version 330 core
layout(location = 0) in vec3 aPos;      // model space
layout(location = 1) in vec3 aNormal;   // model space
uniform mat4 uModel;
uniform mat4 uView;
uniform mat4 uProj;
uniform vec3 uCenter;
out vec3 vNormal;
out vec3 vToEye;
out vec3 vDir;
void main() {
    vec4 viewPos = uView * uModel * vec4(aPos, 1.0);
    gl_Position = uProj * viewPos;
    // uModel is rotation x uniform scale (x mirror): fine for normals.
    vNormal = mat3(uView * uModel) * aNormal;
    vToEye = -viewPos.xyz;
    vDir = normalize(aPos - uCenter);
}
"#;

const FS: &str = r#"#version 330 core
in vec3 vNormal;
in vec3 vToEye;
in vec3 vDir;
uniform int uFaceCount;      // 1, 2 or 4
uniform float uLevel[4];     // telemetry order: Front, Back, Left, Right
uniform float uFlash[4];
uniform vec3 uForward;       // model-space nose direction
uniform vec3 uRight;         // model-space starboard direction
uniform float uPowered;      // 0 or 1
uniform float uOpacity;
uniform vec3 uAlertColor;    // shield warning light colour
uniform float uAlert;        // 0..1, pulsed on the CPU when flashing
out vec4 FragColor;

void main() {
    vec3 n = normalize(vNormal);
    vec3 v = normalize(vToEye);
    float facing = abs(dot(n, v));
    float rim = pow(1.0 - facing, 3.0);

    // Horizontal direction from the bubble centre, in ship terms.
    vec2 h = vec2(dot(vDir, uRight), dot(vDir, uForward));
    h = (dot(h, h) > 1e-6) ? normalize(h) : vec2(0.0, 1.0);

    float w[4] = float[4](1.0, 0.0, 0.0, 0.0);
    const float SEAM = 0.10;
    if (uFaceCount == 2) {
        float f = smoothstep(-SEAM, SEAM, h.y);
        w = float[4](f, 1.0 - f, 0.0, 0.0);
    } else if (uFaceCount >= 4) {
        float fb = smoothstep(-SEAM, SEAM, abs(h.y) - abs(h.x));   // 1 = front/back sector
        float f  = smoothstep(-SEAM, SEAM, h.y);                    // front vs back
        float r  = smoothstep(-SEAM, SEAM, h.x);                    // right vs left
        w = float[4](fb * f, fb * (1.0 - f), (1.0 - fb) * (1.0 - r), (1.0 - fb) * r);
    }
    float level = 0.0;
    float flash = 0.0;
    for (int i = 0; i < 4; i++) {
        level += w[i] * uLevel[i];
        flash += w[i] * uFlash[i];
    }
    level = clamp(level, 0.0, 1.0);

    // Colour by strength, matched by eye to the game's shield display
    // (status::shield_rgb8 has the same table for the panel readout):
    // red up to 60 %, orange 60-78 % (warming slightly), most yellow at
    // 80-82 %, then washing out to white by 90 %; red darkens below 30 %.
    vec3 white   = vec3(1.00, 1.00, 1.00);
    vec3 yellow  = vec3(1.00, 0.85, 0.20);
    vec3 orange  = vec3(1.00, 0.45, 0.08);
    vec3 red     = vec3(0.90, 0.08, 0.04);
    vec3 darkred = vec3(0.45, 0.02, 0.01);
    vec3 orange2 = vec3(1.00, 0.55, 0.10);
    vec3 col = level > 0.90 ? white
             : level > 0.82 ? mix(yellow, white, (level - 0.82) / 0.08)
             : level > 0.80 ? yellow
             : level > 0.78 ? mix(orange2, yellow, (level - 0.78) / 0.02)
             : level > 0.62 ? mix(orange, orange2, (level - 0.62) / 0.16)
             : level > 0.58 ? mix(red, orange, (level - 0.58) / 0.04)
             : level > 0.30 ? red
             :                mix(darkred, red, level / 0.30);
    // The shell hugs the hull, so its rim is thin: the body has to carry the
    // colour too. Every face tints the ship it covers by its strength, and a
    // weak or dead face glows red over it rather than fading out.
    // Red glow peaks around 10-25 % and fades out as the face empties,
    // coming back in as it starts to regenerate.
    float present = smoothstep(0.0, 0.12, level);
    float weakness = (1.0 - level) * present;
    // An empty face (no shield there) is just a thin, faint grey line at the
    // silhouette, so "shield gone" reads as gone, not as a weak red shield.
    float thin = pow(1.0 - facing, 8.0);
    float intensity = (rim * (0.6 + 0.9 * level) + 0.35 + 1.1 * weakness) * present
                    + (1.0 - present) * 0.12 * thin;
    col = mix(vec3(0.55, 0.55, 0.60), col, present);

    // Faint seams between faces so the layout reads even at full strength.
    float seam = 0.0;
    if (uFaceCount >= 2) {
        float d = (uFaceCount == 2) ? abs(h.y) : abs(abs(h.y) - abs(h.x));
        seam = (1.0 - smoothstep(0.0, 0.05, d)) * 0.35 * rim;
    }
    intensity += seam * level;

    // Hit: the face brightens and a ring sweeps from its middle to its edges
    // as the flash decays, so you can see which side was hit.
    float ring = 0.0;
    vec2 axes[4] = vec2[4](vec2(0.0, 1.0), vec2(0.0, -1.0), vec2(-1.0, 0.0), vec2(1.0, 0.0));
    float span = (uFaceCount >= 4) ? 0.785 : (uFaceCount == 2 ? 1.571 : 3.142);
    for (int i = 0; i < 4; i++) {
        if (uFlash[i] <= 0.01 || w[i] <= 0.01) continue;
        float a = acos(clamp(dot(h, axes[i]), -1.0, 1.0)) / span;   // 0 middle .. 1 edge
        float r = 1.15 * (1.0 - uFlash[i]);                        // ring position
        ring += w[i] * uFlash[i] * exp(-pow((a - r) * 5.0, 2.0));
    }
    col = mix(col, vec3(1.0), 0.45 * flash);
    intensity += flash * (0.8 * rim + 0.5) + ring * 3.0;

    // Generators off: no special look. The faces follow the strength the game
    // reports, so the shield fades as it drains (uPowered kept for later use).
    vec3 rgb = col * intensity * uOpacity;
    // Warning pulse: a band on the silhouette (outermost rim), over everything.
    float outline = pow(1.0 - facing, 6.0);
    rgb += uAlertColor * uAlert * (2.2 * outline + 0.12 * rim);
    FragColor = vec4(rgb, 1.0);
}
"#;

pub struct Bubble {
    program: u32,
    vao: u32,
    vbo: u32,
    ebo: u32,
    index_count: i32,
    u_model: i32,
    u_view: i32,
    u_proj: i32,
    u_center: i32,
    u_face_count: i32,
    u_level: i32,
    u_flash: i32,
    u_forward: i32,
    u_right: i32,
    u_powered: i32,
    u_opacity: i32,
    u_alert_color: i32,
    u_alert: i32,
    shell: crate::shell::Shell,
    pub hug: f32,
    /// Shell centre (the hull's bounding-box centre), model space.
    pub center: Vec3,
    /// Farthest the shell reaches from the centre: horizontally (any heading,
    /// for spinning) and up/down. For fitting the view.
    pub spin_radius: f32,
    pub half_height: f32,
}

pub struct BubbleParams<'a> {
    pub model: Mat4,
    pub view: Mat4,
    pub proj: Mat4,
    pub faces: &'a [f32],
    pub flash: [f32; 4],
    pub powered: bool,
    /// Model-space nose and starboard directions.
    pub forward: Vec3,
    pub right: Vec3,
    pub opacity: f32,
    /// Shield warning outline: colour and strength (0 = none).
    pub alert_color: Vec3,
    pub alert: f32,
}

impl Bubble {
    /// `positions`: the hull; `center`/`half_extent`: its bounding box in model space.
    pub fn new(positions: &[[f32; 3]], indices: &[u32], center: Vec3, half_extent: Vec3, hug: f32) -> Result<Bubble> {
        let shell = crate::shell::Shell::new(positions, indices, center, half_extent);
        let program = unsafe {
            let vs = crate::render::compile(gl::VERTEX_SHADER, VS)?;
            let fs = crate::render::compile(gl::FRAGMENT_SHADER, FS)?;
            let id = gl::CreateProgram();
            gl::AttachShader(id, vs);
            gl::AttachShader(id, fs);
            gl::LinkProgram(id);
            gl::DeleteShader(vs);
            gl::DeleteShader(fs);
            let mut ok = 0;
            gl::GetProgramiv(id, gl::LINK_STATUS, &mut ok);
            if ok == 0 {
                bail!("bubble shader link failed");
            }
            id
        };
        let loc = |n: &str| unsafe { gl::GetUniformLocation(program, CString::new(n).unwrap().as_ptr()) };
        let (mut vao, mut vbo, mut ebo) = (0, 0, 0);
        unsafe {
            gl::GenVertexArrays(1, &mut vao);
            gl::BindVertexArray(vao);
            gl::GenBuffers(1, &mut vbo);
            gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
            gl::GenBuffers(1, &mut ebo);
            gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ebo);
            gl::VertexAttribPointer(0, 3, gl::FLOAT, gl::FALSE, 24, std::ptr::null());
            gl::EnableVertexAttribArray(0);
            gl::VertexAttribPointer(1, 3, gl::FLOAT, gl::FALSE, 24, 12 as *const _);
            gl::EnableVertexAttribArray(1);
            gl::BindVertexArray(0);
        }
        let mut b = Bubble {
            program,
            vao,
            vbo,
            ebo,
            index_count: 0,
            u_model: loc("uModel"),
            u_view: loc("uView"),
            u_proj: loc("uProj"),
            u_center: loc("uCenter"),
            u_face_count: loc("uFaceCount"),
            u_level: loc("uLevel"),
            u_flash: loc("uFlash"),
            u_forward: loc("uForward"),
            u_right: loc("uRight"),
            u_powered: loc("uPowered"),
            u_opacity: loc("uOpacity"),
            u_alert_color: loc("uAlertColor"),
            u_alert: loc("uAlert"),
            shell,
            hug: -1.0,
            center,
            spin_radius: 0.0,
            half_height: 0.0,
        };
        b.set_hug(hug);
        Ok(b)
    }

    /// Reshapes the shell: 0 = roomier and rounder, 1 = close to the hull.
    pub fn set_hug(&mut self, hug: f32) {
        let hug = hug.clamp(0.0, 1.0);
        if hug == self.hug {
            return;
        }
        self.hug = hug;
        let t0 = std::time::Instant::now();
        let m = self.shell.build(hug);
        let mut data = Vec::with_capacity(m.positions.len() * 6);
        for (p, n) in m.positions.iter().zip(&m.normals) {
            data.extend_from_slice(&[p.x, p.y, p.z, n.x, n.y, n.z]);
        }
        let c = self.center;
        self.spin_radius = m.positions.iter().map(|p| glam::Vec2::new(p.x - c.x, p.z - c.z).length()).fold(0.0, f32::max);
        self.half_height = m.positions.iter().map(|p| (p.y - c.y).abs()).fold(0.0, f32::max);
        self.index_count = m.indices.len() as i32;
        log!("shield shell: hug {:.0}%, {} vertices, {} triangles ({:.0?})", hug * 100.0, m.positions.len(), m.indices.len() / 3, t0.elapsed());
        unsafe {
            gl::BindVertexArray(self.vao);
            gl::BindBuffer(gl::ARRAY_BUFFER, self.vbo);
            gl::BufferData(gl::ARRAY_BUFFER, (data.len() * 4) as isize, data.as_ptr().cast(), gl::STATIC_DRAW);
            gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, self.ebo);
            gl::BufferData(
                gl::ELEMENT_ARRAY_BUFFER,
                (m.indices.len() * 4) as isize,
                m.indices.as_ptr().cast(),
                gl::STATIC_DRAW,
            );
            gl::BindVertexArray(0);
        }
    }

    pub fn draw(&self, p: &BubbleParams) {
        let mut levels = [0f32; 4];
        for (i, l) in p.faces.iter().take(4).enumerate() {
            levels[i] = *l;
        }
        let count = match p.faces.len() {
            0 | 1 => 1,
            2 | 3 => 2,
            _ => 4,
        };
        unsafe {
            gl::UseProgram(self.program);
            gl::BindVertexArray(self.vao);
            gl::Enable(gl::DEPTH_TEST);
            gl::DepthMask(gl::FALSE);
            gl::Enable(gl::BLEND);
            gl::BlendFunc(gl::ONE, gl::ONE);
            gl::Disable(gl::CULL_FACE);
            gl::UniformMatrix4fv(self.u_model, 1, gl::FALSE, p.model.to_cols_array().as_ptr());
            gl::UniformMatrix4fv(self.u_view, 1, gl::FALSE, p.view.to_cols_array().as_ptr());
            gl::UniformMatrix4fv(self.u_proj, 1, gl::FALSE, p.proj.to_cols_array().as_ptr());
            gl::Uniform3f(self.u_center, self.center.x, self.center.y, self.center.z);
            gl::Uniform1i(self.u_face_count, count);
            gl::Uniform1fv(self.u_level, 4, levels.as_ptr());
            gl::Uniform1fv(self.u_flash, 4, p.flash.as_ptr());
            gl::Uniform3f(self.u_forward, p.forward.x, p.forward.y, p.forward.z);
            gl::Uniform3f(self.u_right, p.right.x, p.right.y, p.right.z);
            gl::Uniform1f(self.u_powered, if p.powered { 1.0 } else { 0.0 });
            gl::Uniform1f(self.u_opacity, p.opacity);
            gl::Uniform3f(self.u_alert_color, p.alert_color.x, p.alert_color.y, p.alert_color.z);
            gl::Uniform1f(self.u_alert, p.alert);
            gl::DrawElements(gl::TRIANGLES, self.index_count, gl::UNSIGNED_INT, std::ptr::null());
            gl::DepthMask(gl::TRUE);
            gl::Disable(gl::BLEND);
        }
    }
}

impl Drop for Bubble {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteProgram(self.program);
            gl::DeleteVertexArrays(1, &self.vao);
            gl::DeleteBuffers(1, &self.vbo);
            gl::DeleteBuffers(1, &self.ebo);
        }
    }
}
