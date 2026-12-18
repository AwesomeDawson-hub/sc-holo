//! Shield bubble: an ellipsoid shell around the ship, split into the faces the
//! ship reports (1, 2 or 4: Front, Back, Left, Right). Each face glows by its
//! own level and flashes when it drops. Drawn additively after the ship, with
//! depth test on and depth writes off.

use anyhow::{bail, Result};
use glam::{Mat4, Vec3};
use std::ffi::CString;

const VS: &str = r#"#version 330 core
layout(location = 0) in vec3 aPos;      // unit sphere
uniform mat4 uModel;
uniform mat4 uView;
uniform mat4 uProj;
uniform vec3 uCenter;
uniform vec3 uRadii;
out vec3 vNormal;
out vec3 vToEye;
out vec3 vDir;
void main() {
    vec3 p = uCenter + aPos * uRadii;
    vec4 viewPos = uView * uModel * vec4(p, 1.0);
    gl_Position = uProj * viewPos;
    vNormal = mat3(uView * uModel) * normalize(aPos / uRadii);
    vToEye = -viewPos.xyz;
    vDir = aPos;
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

    vec3 full = vec3(0.35, 0.62, 1.00);
    vec3 weak = vec3(1.00, 0.28, 0.20);
    vec3 col = mix(weak, full, smoothstep(0.05, 0.6, level));
    // Bright rim, faint body; a depleted face keeps a dim red outline.
    float intensity = rim * (0.10 + 0.90 * level) + 0.025 * level;
    if (level < 0.02) intensity = 0.10 * rim;

    // Faint seams between faces so the layout reads even at full strength.
    float seam = 0.0;
    if (uFaceCount >= 2) {
        float d = (uFaceCount == 2) ? abs(h.y) : abs(abs(h.y) - abs(h.x));
        seam = (1.0 - smoothstep(0.0, 0.05, d)) * 0.35 * rim;
    }
    intensity += seam * level;

    col = mix(col, vec3(1.0), 0.7 * flash);
    intensity += flash * (0.55 * rim + 0.10);

    if (uPowered < 0.5) {
        col = vec3(0.45, 0.45, 0.50);
        intensity = 0.06 * rim;
    }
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
    u_radii: i32,
    u_face_count: i32,
    u_level: i32,
    u_flash: i32,
    u_forward: i32,
    u_right: i32,
    u_powered: i32,
    u_opacity: i32,
    u_alert_color: i32,
    u_alert: i32,
    /// Ellipsoid centre and radii in model space.
    pub center: Vec3,
    pub radii: Vec3,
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

fn unit_sphere(stacks: u32, slices: u32) -> (Vec<f32>, Vec<u32>) {
    let mut v = Vec::new();
    let mut idx = Vec::new();
    for i in 0..=stacks {
        let phi = std::f32::consts::PI * i as f32 / stacks as f32;
        for j in 0..=slices {
            let th = std::f32::consts::TAU * j as f32 / slices as f32;
            v.extend_from_slice(&[phi.sin() * th.cos(), phi.cos(), phi.sin() * th.sin()]);
        }
    }
    let row = slices + 1;
    for i in 0..stacks {
        for j in 0..slices {
            let a = i * row + j;
            let b = a + row;
            idx.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    (v, idx)
}

impl Bubble {
    /// `center`/`half_extent`: the ship's bounding box in model space.
    pub fn new(center: Vec3, half_extent: Vec3) -> Result<Bubble> {
        // Hug the hull with some clearance, but keep flat ships from getting a
        // pancake bubble: no axis shorter than 40% of the longest.
        let longest = half_extent.max_element();
        let radii = (half_extent * 1.18).max(Vec3::splat(0.40 * longest * 1.18));

        let (verts, idx) = unit_sphere(40, 80);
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
            gl::BufferData(gl::ARRAY_BUFFER, (verts.len() * 4) as isize, verts.as_ptr().cast(), gl::STATIC_DRAW);
            gl::GenBuffers(1, &mut ebo);
            gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ebo);
            gl::BufferData(gl::ELEMENT_ARRAY_BUFFER, (idx.len() * 4) as isize, idx.as_ptr().cast(), gl::STATIC_DRAW);
            gl::VertexAttribPointer(0, 3, gl::FLOAT, gl::FALSE, 12, std::ptr::null());
            gl::EnableVertexAttribArray(0);
            gl::BindVertexArray(0);
        }
        Ok(Bubble {
            program,
            vao,
            vbo,
            ebo,
            index_count: idx.len() as i32,
            u_model: loc("uModel"),
            u_view: loc("uView"),
            u_proj: loc("uProj"),
            u_center: loc("uCenter"),
            u_radii: loc("uRadii"),
            u_face_count: loc("uFaceCount"),
            u_level: loc("uLevel"),
            u_flash: loc("uFlash"),
            u_forward: loc("uForward"),
            u_right: loc("uRight"),
            u_powered: loc("uPowered"),
            u_opacity: loc("uOpacity"),
            u_alert_color: loc("uAlertColor"),
            u_alert: loc("uAlert"),
            center,
            radii,
        })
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
            gl::Uniform3f(self.u_radii, self.radii.x, self.radii.y, self.radii.z);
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
