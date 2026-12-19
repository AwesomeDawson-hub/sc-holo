//! Plain OpenGL 3.3: unlit "hologram" shader, one mesh, one quilt framebuffer.
//! No shadows, post-processing or MSAA.

use anyhow::{bail, Result};
use glam::{Mat4, Vec3};
use std::ffi::CString;

const VS: &str = r#"#version 330 core
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec3 aNormal;
uniform mat4 uModel;
uniform mat4 uView;
uniform mat4 uProj;
out vec3 vNormal;
out vec3 vToEye;
out float vHeight;
void main() {
    vec4 world = uModel * vec4(aPos, 1.0);
    vec4 viewPos = uView * world;
    gl_Position = uProj * viewPos;
    vNormal = mat3(uView * uModel) * aNormal;
    vToEye = -viewPos.xyz;
    vHeight = aPos.y;
}
"#;

const FS: &str = r#"#version 330 core
in vec3 vNormal;
in vec3 vToEye;
in float vHeight;
uniform vec3 uColor;
uniform float uScanDensity;
out vec4 FragColor;
void main() {
    vec3 n = normalize(vNormal);
    vec3 v = normalize(vToEye);
    float facing = abs(dot(n, v));
    float rim = pow(1.0 - facing, 2.2);
    // Soft scanlines in model space (they move with the ship, so no extra redraws).
    // Kept coarse and smooth: thin hard-edged lines alias and shimmer in small views.
    float scan = 0.93 + 0.07 * sin(vHeight * uScanDensity * 6.2831853);
    float intensity = (0.10 + 0.22 * facing + 1.15 * rim) * scan;
    FragColor = vec4(uColor * intensity, 1.0);
}
"#;

pub struct Mesh {
    vao: u32,
    vbo: u32,
    ebo: u32,
    index_count: i32,
    /// Centre of the bounding box (model space).
    pub center: Vec3,
    /// Largest distance from the centre in the XZ plane (spin radius).
    pub radius_xz: f32,
    pub half_height: f32,
    pub extent: Vec3,
}

/// Area-weighted smooth vertex normals.
fn vertex_normals(pos: &[[f32; 3]], idx: &[u32]) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; pos.len()];
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let (pa, pb, pc) = (Vec3::from(pos[a]), Vec3::from(pos[b]), Vec3::from(pos[c]));
        let fnrm = (pb - pa).cross(pc - pa);
        n[a] += fnrm;
        n[b] += fnrm;
        n[c] += fnrm;
    }
    for v in &mut n {
        *v = v.normalize_or(Vec3::Y);
    }
    n
}

impl Mesh {
    pub fn upload(m: &ctm::Mesh) -> Mesh {
        let normals = vertex_normals(&m.positions, &m.indices);
        let mut data = Vec::with_capacity(m.positions.len() * 6);
        for (p, n) in m.positions.iter().zip(&normals) {
            data.extend_from_slice(&[p[0], p[1], p[2], n.x, n.y, n.z]);
        }
        let (lo, hi) = m.bounds();
        let (lo, hi) = (Vec3::from(lo), Vec3::from(hi));
        let center = (lo + hi) * 0.5;
        let radius_xz = m
            .positions
            .iter()
            .map(|p| ((p[0] - center.x).powi(2) + (p[2] - center.z).powi(2)).sqrt())
            .fold(0.0f32, f32::max);

        let (mut vao, mut vbo, mut ebo) = (0, 0, 0);
        unsafe {
            gl::GenVertexArrays(1, &mut vao);
            gl::BindVertexArray(vao);
            gl::GenBuffers(1, &mut vbo);
            gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
            gl::BufferData(
                gl::ARRAY_BUFFER,
                (data.len() * 4) as isize,
                data.as_ptr().cast(),
                gl::STATIC_DRAW,
            );
            gl::GenBuffers(1, &mut ebo);
            gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ebo);
            gl::BufferData(
                gl::ELEMENT_ARRAY_BUFFER,
                (m.indices.len() * 4) as isize,
                m.indices.as_ptr().cast(),
                gl::STATIC_DRAW,
            );
            gl::VertexAttribPointer(0, 3, gl::FLOAT, gl::FALSE, 24, std::ptr::null());
            gl::EnableVertexAttribArray(0);
            gl::VertexAttribPointer(1, 3, gl::FLOAT, gl::FALSE, 24, 12 as *const _);
            gl::EnableVertexAttribArray(1);
            gl::BindVertexArray(0);
        }
        Mesh {
            vao,
            vbo,
            ebo,
            index_count: m.indices.len() as i32,
            center,
            radius_xz,
            half_height: (hi.y - lo.y) * 0.5,
            extent: hi - lo,
        }
    }
}

impl Drop for Mesh {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteVertexArrays(1, &self.vao);
            gl::DeleteBuffers(1, &self.vbo);
            gl::DeleteBuffers(1, &self.ebo);
        }
    }
}

pub struct Program {
    id: u32,
    u_model: i32,
    u_view: i32,
    u_proj: i32,
    u_color: i32,
    u_scan: i32,
}

pub(crate) unsafe fn compile(kind: u32, src: &str) -> Result<u32> {
    let s = gl::CreateShader(kind);
    let c = CString::new(src).unwrap();
    gl::ShaderSource(s, 1, &c.as_ptr(), std::ptr::null());
    gl::CompileShader(s);
    let mut ok = 0;
    gl::GetShaderiv(s, gl::COMPILE_STATUS, &mut ok);
    if ok == 0 {
        let mut log = vec![0u8; 4096];
        let mut len = 0;
        gl::GetShaderInfoLog(s, log.len() as i32, &mut len, log.as_mut_ptr().cast());
        bail!("shader compile: {}", String::from_utf8_lossy(&log[..len as usize]));
    }
    Ok(s)
}

impl Program {
    pub fn new() -> Result<Program> {
        unsafe {
            let vs = compile(gl::VERTEX_SHADER, VS)?;
            let fs = compile(gl::FRAGMENT_SHADER, FS)?;
            let id = gl::CreateProgram();
            gl::AttachShader(id, vs);
            gl::AttachShader(id, fs);
            gl::LinkProgram(id);
            gl::DeleteShader(vs);
            gl::DeleteShader(fs);
            let mut ok = 0;
            gl::GetProgramiv(id, gl::LINK_STATUS, &mut ok);
            if ok == 0 {
                bail!("shader link failed");
            }
            let loc = |n: &str| gl::GetUniformLocation(id, CString::new(n).unwrap().as_ptr());
            Ok(Program {
                id,
                u_model: loc("uModel"),
                u_view: loc("uView"),
                u_proj: loc("uProj"),
                u_color: loc("uColor"),
                u_scan: loc("uScanDensity"),
            })
        }
    }
}

pub struct Quilt {
    pub fbo: u32,
    pub texture: u32,
    depth: u32,
    pub width: i32,
    pub height: i32,
    pub tile_w: i32,
    pub tile_h: i32,
    pub vx: i32,
    pub vy: i32,
}

impl Quilt {
    pub fn new(width: i32, height: i32, vx: i32, vy: i32) -> Result<Quilt> {
        let tile_w = width / vx;
        let tile_h = height / vy;
        let (w, h) = (tile_w * vx, tile_h * vy);
        let (mut fbo, mut texture, mut depth) = (0, 0, 0);
        unsafe {
            gl::GenTextures(1, &mut texture);
            gl::BindTexture(gl::TEXTURE_2D, texture);
            gl::TexImage2D(gl::TEXTURE_2D, 0, gl::RGBA8 as i32, w, h, 0, gl::RGBA, gl::UNSIGNED_BYTE, std::ptr::null());
            gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as i32);
            gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR as i32);
            gl::BindTexture(gl::TEXTURE_2D, 0);
            gl::GenRenderbuffers(1, &mut depth);
            gl::BindRenderbuffer(gl::RENDERBUFFER, depth);
            gl::RenderbufferStorage(gl::RENDERBUFFER, gl::DEPTH_COMPONENT24, w, h);
            gl::BindRenderbuffer(gl::RENDERBUFFER, 0);
            gl::GenFramebuffers(1, &mut fbo);
            gl::BindFramebuffer(gl::FRAMEBUFFER, fbo);
            gl::FramebufferTexture2D(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, texture, 0);
            gl::FramebufferRenderbuffer(gl::FRAMEBUFFER, gl::DEPTH_ATTACHMENT, gl::RENDERBUFFER, depth);
            let status = gl::CheckFramebufferStatus(gl::FRAMEBUFFER);
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            if status != gl::FRAMEBUFFER_COMPLETE {
                bail!("quilt framebuffer incomplete: 0x{status:x}");
            }
        }
        Ok(Quilt { fbo, texture, depth, width: w, height: h, tile_w, tile_h, vx, vy })
    }

    /// Reads the quilt back and writes a top-down PNG (row 0 = top of the GL texture).
    pub fn save_png(&self, path: &std::path::Path) -> Result<()> {
        save_framebuffer_png(self.fbo, self.width, self.height, path)
    }
}

/// Reads a framebuffer (0 = the window's back buffer) and writes a top-down PNG.
pub fn save_framebuffer_png(fbo: u32, width: i32, height: i32, path: &std::path::Path) -> Result<()> {
    save_framebuffer_region_png(fbo, 0, 0, width, height, path)
}

/// Saves a rectangle of a framebuffer (GL coordinates, origin bottom-left) as PNG.
pub fn save_framebuffer_region_png(fbo: u32, x: i32, y: i32, width: i32, height: i32, path: &std::path::Path) -> Result<()> {
    let (w, h) = (width as usize, height as usize);
    let mut px = vec![0u8; w * h * 4];
    unsafe {
        gl::BindFramebuffer(gl::FRAMEBUFFER, fbo);
        gl::PixelStorei(gl::PACK_ALIGNMENT, 1);
        gl::ReadPixels(x, y, width, height, gl::RGBA, gl::UNSIGNED_BYTE, px.as_mut_ptr().cast());
        gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
    }
    let mut flipped = vec![0u8; px.len()];
    for y in 0..h {
        let src = &px[y * w * 4..(y + 1) * w * 4];
        flipped[(h - 1 - y) * w * 4..(h - y) * w * 4].copy_from_slice(src);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&flipped)?;
    Ok(())
}

impl Drop for Quilt {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteFramebuffers(1, &self.fbo);
            gl::DeleteTextures(1, &self.texture);
            gl::DeleteRenderbuffers(1, &self.depth);
        }
    }
}

pub struct DrawParams {
    pub model: Mat4,
    pub view: Mat4,
    pub proj: Mat4,
    pub color: Vec3,
    pub scan_density: f32,
}

pub fn begin_scene(program: &Program, mesh: &Mesh) {
    unsafe {
        // The egui painter shares this context and leaves its own state behind.
        gl::Disable(gl::SCISSOR_TEST);
        gl::Disable(gl::FRAMEBUFFER_SRGB);
        gl::ColorMask(gl::TRUE, gl::TRUE, gl::TRUE, gl::TRUE);
        gl::DepthMask(gl::TRUE);
        gl::Enable(gl::DEPTH_TEST);
        gl::DepthFunc(gl::LEQUAL);
        gl::Disable(gl::CULL_FACE);
        gl::Disable(gl::BLEND);
        gl::ClearColor(0.0, 0.0, 0.0, 1.0);
        gl::UseProgram(program.id);
        gl::BindVertexArray(mesh.vao);
    }
}

pub fn draw(program: &Program, mesh: &Mesh, p: &DrawParams) {
    unsafe {
        // Opaque hull pass; the bubble pass changes blend/depth state.
        gl::UseProgram(program.id);
        gl::BindVertexArray(mesh.vao);
        gl::Disable(gl::BLEND);
        gl::DepthMask(gl::TRUE);
        gl::UniformMatrix4fv(program.u_model, 1, gl::FALSE, p.model.to_cols_array().as_ptr());
        gl::UniformMatrix4fv(program.u_view, 1, gl::FALSE, p.view.to_cols_array().as_ptr());
        gl::UniformMatrix4fv(program.u_proj, 1, gl::FALSE, p.proj.to_cols_array().as_ptr());
        gl::Uniform3f(program.u_color, p.color.x, p.color.y, p.color.z);
        gl::Uniform1f(program.u_scan, p.scan_density);
        gl::DrawElements(gl::TRIANGLES, mesh.index_count, gl::UNSIGNED_INT, std::ptr::null());
    }
}
