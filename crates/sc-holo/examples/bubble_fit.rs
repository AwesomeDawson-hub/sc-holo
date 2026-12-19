//! How well the shield shell fits each downloaded model (models/ships): for the
//! roomiest shape (hug 0), the middle (0.5) and the closest (1): how near the
//! hull comes to poking out, the share of hull vertices outside, and the
//! shell's width / height (fractions of the half-length).
//!
//!   cargo run --release -p sc-holo --example bubble_fit

#[path = "../src/shell.rs"]
#[allow(dead_code)]
mod shell;

use glam::Vec3;

fn main() {
    let mut rows = Vec::new();
    for entry in std::fs::read_dir("models/ships").expect("models/ships") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("ctm") {
            continue;
        }
        let Ok(mesh) = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| ctm::decode(&b).map_err(|e| e.to_string())) else {
            continue;
        };
        let (lo, hi) = mesh.bounds();
        let c = (Vec3::from(lo) + Vec3::from(hi)) * 0.5;
        let half = (Vec3::from(hi) - Vec3::from(lo)) * 0.5;
        let t0 = std::time::Instant::now();
        let s = shell::Shell::new(&mesh.positions, &mesh.indices, c, half);
        let mut cols = Vec::new();
        for hug in [0.0, 0.5, 1.0] {
            let m = s.build(hug);
            let q: Vec<f32> = mesh.positions.iter().map(|p| m.outside_by(Vec3::from(*p))).collect();
            let longest = half.max_element();
            let worst = q.iter().cloned().fold(f32::MIN, f32::max) / longest; // >0: pokes out
            let out = q.iter().filter(|v| **v > 0.0).count() as f32 / q.len() as f32 * 100.0;
            let spin = m.positions.iter().map(|p| glam::Vec2::new(p.x - c.x, p.z - c.z).length()).fold(0.0, f32::max) / longest;
            let tall = m.positions.iter().map(|p| (p.y - c.y).abs()).fold(0.0, f32::max) / longest;
            cols.push((worst, out, spin, tall));
        }
        let ms = t0.elapsed().as_millis();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        rows.push((name, cols, ms));
    }
    rows.sort_by(|a, b| b.1[2].0.total_cmp(&a.1[2].0));
    println!("worst: hull point nearest to poking out, as a fraction of the half-length (<0: inside)");
    println!("{:<45} {:>22} {:>22} {:>22}", "model", "hug 0 worst out% w/h", "hug .5", "hug 1");
    for (name, c, ms) in rows {
        let f = |i: usize| format!("{:+.2} {:5.2}% {:.2}/{:.2}", c[i].0, c[i].1, c[i].2, c[i].3);
        println!("{name:<45} {:>22} {:>22} {:>22}  {ms} ms", f(0), f(1), f(2));
    }
}
