//! Shape of the shield shell: a smooth offset surface around the hull.
//!
//! Every point of the shell sits about the same small distance from the nearest
//! part of the hull, so it follows the ship's silhouette (slim along the
//! fuselage, thin over wings, rounded at the tips) instead of ballooning out
//! from the centre, and it can't pinch in where the hull is thin. Built on a
//! voxel grid:
//! 1. mark the hull's surface (triangles sampled finer than a voxel);
//! 2. distance from every voxel to the hull (exact Euclidean distance transform);
//! 3. the outside is everything reachable from the grid's edge without coming
//!    closer to the hull than the clearance, so hollow insides never get a shell;
//! 4. a field that is 0 at the clearance, blurred a little to round it off;
//! 5. its zero surface, extracted with surface nets; normals from the field.
//! The "hug" setting trades clearance and rounding: 0 = roomier and rounder,
//! 1 = close and crisp.
//!
//! Pure maths (glam only) so the bubble_fit example can include it.

use glam::Vec3;

/// Grid cells along the ship's longest axis (before padding).
const CELLS_ALONG: f32 = 128.0;
/// Clearance from the hull, as a fraction of the longest half-extent, at hug 0 and 1.
const CLEARANCE_LOOSE: f32 = 0.28;
const CLEARANCE_CLOSE: f32 = 0.028;
/// Rounding (Gaussian blur of the field, in cells) at hug 0 and 1.
const BLUR_LOOSE: f32 = 4.0;
const BLUR_CLOSE: f32 = 0.8;

const INF: f32 = 1e20;

pub struct Shell {
    origin: Vec3,
    cell: f32,
    dims: [usize; 3],
    /// Distance from each grid point to the hull, world units.
    dist: Vec<f32>,
    longest: f32,
}

/// A built shell surface plus its field (for inside/outside tests).
pub struct ShellMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub indices: Vec<u32>,
    field: Vec<f32>,
    origin: Vec3,
    cell: f32,
    dims: [usize; 3],
}

/// Squared 1-D distance transform (Felzenszwalb & Huttenlocher). `f`: 0 at
/// sites, INF elsewhere (or previous squared distances).
fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k: isize = -1;
    for q in 0..n {
        if f[q] >= INF {
            continue;
        }
        let fq = f[q] + (q * q) as f32;
        loop {
            if k < 0 {
                k = 0;
                v[0] = q;
                z[0] = -INF;
                z[1] = INF;
                break;
            }
            let p = v[k as usize];
            let s = (fq - (f[p] + (p * p) as f32)) / (2.0 * (q - p) as f32);
            if s <= z[k as usize] {
                k -= 1;
                continue;
            }
            k += 1;
            v[k as usize] = q;
            z[k as usize] = s;
            z[k as usize + 1] = INF;
            break;
        }
    }
    if k < 0 {
        d.iter_mut().for_each(|x| *x = INF);
        return;
    }
    let mut k = 0usize;
    for (q, dq) in d.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        *dq = (q as f32 - p as f32).powi(2) + f[p];
    }
}

/// Applies `op` to every line of a 3-D grid along `axis`.
fn for_lines(dims: [usize; 3], axis: usize, data: &mut [f32], mut op: impl FnMut(&[f32], &mut [f32])) {
    let [nx, ny, nz] = dims;
    let n = dims[axis];
    let stride = [1, nx, nx * ny][axis];
    let (a, b) = match axis {
        0 => (ny, nz),
        1 => (nx, nz),
        _ => (nx, ny),
    };
    let mut line = vec![0f32; n];
    let mut out = vec![0f32; n];
    for i in 0..a {
        for j in 0..b {
            let start = match axis {
                0 => nx * (i + ny * j),
                1 => i + nx * ny * j,
                _ => i + nx * j,
            };
            for t in 0..n {
                line[t] = data[start + t * stride];
            }
            op(&line, &mut out);
            for t in 0..n {
                data[start + t * stride] = out[t];
            }
        }
    }
    let _ = nz;
}

fn gaussian_blur(dims: [usize; 3], data: &mut [f32], sigma: f32) {
    if sigma <= 0.0 {
        return;
    }
    let r = (2.5 * sigma).ceil() as isize;
    let kernel: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let total: f32 = kernel.iter().sum();
    let kernel: Vec<f32> = kernel.iter().map(|k| k / total).collect();
    for axis in 0..3 {
        for_lines(dims, axis, data, |src, dst| {
            let n = src.len() as isize;
            for (q, d) in dst.iter_mut().enumerate() {
                let mut acc = 0.0;
                for (ki, k) in kernel.iter().enumerate() {
                    let t = (q as isize + ki as isize - r).clamp(0, n - 1);
                    acc += k * src[t as usize];
                }
                *d = acc;
            }
        });
    }
}

impl Shell {
    /// `positions`/`indices`: the hull; `center`/`half_extent`: its bounding box.
    pub fn new(positions: &[[f32; 3]], indices: &[u32], center: Vec3, half_extent: Vec3) -> Shell {
        let longest = half_extent.max_element().max(1e-6);
        let cell = 2.0 * longest / CELLS_ALONG;
        // Room for the loosest clearance plus the blur.
        let pad = ((CLEARANCE_LOOSE * longest / cell) + 3.0 * BLUR_LOOSE + 3.0).ceil() as usize;
        let lo = center - half_extent - Vec3::splat(pad as f32 * cell);
        let dims: [usize; 3] =
            std::array::from_fn(|i| ((2.0 * half_extent[i] / cell).ceil() as usize) + 2 * pad + 1);
        let [nx, ny, _] = dims;
        let total = dims[0] * dims[1] * dims[2];

        // 1. Mark the hull surface: sample each triangle finer than a cell.
        let mut g = vec![INF; total];
        let mut mark = |p: Vec3| {
            let q = ((p - lo) / cell).round();
            let (i, j, k) = (q.x as usize, q.y as usize, q.z as usize);
            if i < dims[0] && j < dims[1] && k < dims[2] {
                g[i + nx * (j + ny * k)] = 0.0;
            }
        };
        for p in positions {
            mark(Vec3::from(*p));
        }
        for t in indices.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(positions[i as usize]));
            let e = (b - a).length().max((c - a).length()).max((c - b).length());
            let n = (e / (0.7 * cell)).ceil() as usize;
            if n <= 1 {
                continue; // vertices already marked
            }
            for u in 0..=n {
                for w in 0..=(n - u) {
                    mark(a + (b - a) * (u as f32 / n as f32) + (c - a) * (w as f32 / n as f32));
                }
            }
        }

        // 2. Exact Euclidean distance (squared, in cells), one axis at a time.
        let maxn = *dims.iter().max().unwrap();
        let (mut v, mut z) = (vec![0usize; maxn], vec![0f32; maxn + 1]);
        for axis in 0..3 {
            for_lines(dims, axis, &mut g, |src, dst| edt_1d(src, dst, &mut v, &mut z));
        }
        let dist = g.iter().map(|d2| if *d2 >= INF { INF } else { d2.sqrt() * cell }).collect();
        Shell { origin: lo, cell, dims, dist, longest }
    }

    /// Clearance (world units) and blur (cells) for a hug value.
    fn params(&self, hug: f32) -> (f32, f32) {
        let h = hug.clamp(0.0, 1.0);
        let c = (CLEARANCE_LOOSE + (CLEARANCE_CLOSE - CLEARANCE_LOOSE) * h) * self.longest;
        let s = BLUR_LOOSE + (BLUR_CLOSE - BLUR_LOOSE) * h;
        (c, s)
    }

    pub fn build(&self, hug: f32) -> ShellMesh {
        let (clear, sigma) = self.params(hug);
        let dims = self.dims;
        let [nx, ny, nz] = dims;
        let idx = |i: usize, j: usize, k: usize| i + nx * (j + ny * k);

        // 3. Outside: reachable from the grid's edge while staying beyond the clearance.
        let mut outside = vec![false; self.dist.len()];
        let mut stack = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let edge = i == 0 || j == 0 || k == 0 || i == nx - 1 || j == ny - 1 || k == nz - 1;
                    if edge && self.dist[idx(i, j, k)] > clear {
                        outside[idx(i, j, k)] = true;
                        stack.push((i, j, k));
                    }
                }
            }
        }
        while let Some((i, j, k)) = stack.pop() {
            let mut visit = |i: usize, j: usize, k: usize| {
                let n = idx(i, j, k);
                if !outside[n] && self.dist[n] > clear {
                    outside[n] = true;
                    stack.push((i, j, k));
                }
            };
            if i > 0 {
                visit(i - 1, j, k);
            }
            if i + 1 < nx {
                visit(i + 1, j, k);
            }
            if j > 0 {
                visit(i, j - 1, k);
            }
            if j + 1 < ny {
                visit(i, j + 1, k);
            }
            if k > 0 {
                visit(i, j, k - 1);
            }
            if k + 1 < nz {
                visit(i, j, k + 1);
            }
        }

        // 4. Field: + outside, - inside, 0 at the clearance (cells); then round it off.
        let cl = clear / self.cell;
        let mut f: Vec<f32> = self
            .dist
            .iter()
            .zip(&outside)
            .map(|(d, out)| {
                let d = (d / self.cell).min(1e6);
                if *out {
                    d - cl
                } else {
                    (d - cl).clamp(-cl, 0.0)
                }
            })
            .collect();
        gaussian_blur(dims, &mut f, sigma);

        // 5. Surface nets: one vertex per cell the surface passes through.
        let cidx = |i: usize, j: usize, k: usize| i + (nx - 1) * (j + (ny - 1) * k);
        let mut vert_of = vec![u32::MAX; (nx - 1) * (ny - 1) * (nz - 1)];
        let mut positions = Vec::new();
        const CORNERS: [[usize; 3]; 8] =
            [[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0], [0, 0, 1], [1, 0, 1], [0, 1, 1], [1, 1, 1]];
        const EDGES: [[usize; 2]; 12] =
            [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
        let corner = |c: usize| Vec3::new(CORNERS[c][0] as f32, CORNERS[c][1] as f32, CORNERS[c][2] as f32);
        for k in 0..nz - 1 {
            for j in 0..ny - 1 {
                for i in 0..nx - 1 {
                    let vals: [f32; 8] = CORNERS.map(|c| f[idx(i + c[0], j + c[1], k + c[2])]);
                    let neg = vals.iter().filter(|v| **v < 0.0).count();
                    if neg == 0 || neg == 8 {
                        continue;
                    }
                    let mut sum = Vec3::ZERO;
                    let mut n = 0;
                    for [a, b] in EDGES {
                        let (va, vb) = (vals[a], vals[b]);
                        if (va < 0.0) != (vb < 0.0) {
                            let t = va / (va - vb);
                            sum += corner(a) + (corner(b) - corner(a)) * t;
                            n += 1;
                        }
                    }
                    vert_of[cidx(i, j, k)] = positions.len() as u32;
                    positions.push(self.origin + (Vec3::new(i as f32, j as f32, k as f32) + sum / n as f32) * self.cell);
                }
            }
        }
        // A quad for every grid edge the surface crosses, joining the 4 cells around it.
        let mut indices = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let a = f[idx(i, j, k)];
                    for axis in 0..3 {
                        let (ni, nj, nk) = match axis {
                            0 => (i + 1, j, k),
                            1 => (i, j + 1, k),
                            _ => (i, j, k + 1),
                        };
                        if ni >= nx || nj >= ny || nk >= nz {
                            continue;
                        }
                        let b = f[idx(ni, nj, nk)];
                        if (a < 0.0) == (b < 0.0) {
                            continue;
                        }
                        let cells: [(isize, isize, isize); 4] = match axis {
                            0 => [(0, -1, -1), (0, 0, -1), (0, 0, 0), (0, -1, 0)],
                            1 => [(-1, 0, -1), (0, 0, -1), (0, 0, 0), (-1, 0, 0)],
                            _ => [(-1, -1, 0), (0, -1, 0), (0, 0, 0), (-1, 0, 0)],
                        };
                        let mut q = [0u32; 4];
                        let mut ok = true;
                        for (n, (di, dj, dk)) in cells.iter().enumerate() {
                            let (ci, cj, ck) = (i as isize + di, j as isize + dj, k as isize + dk);
                            if ci < 0
                                || cj < 0
                                || ck < 0
                                || ci >= nx as isize - 1
                                || cj >= ny as isize - 1
                                || ck >= nz as isize - 1
                            {
                                ok = false;
                                break;
                            }
                            q[n] = vert_of[cidx(ci as usize, cj as usize, ck as usize)];
                            if q[n] == u32::MAX {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            indices.extend_from_slice(&[q[0], q[1], q[2], q[0], q[2], q[3]]);
                        }
                    }
                }
            }
        }

        let mut mesh =
            ShellMesh { positions, normals: Vec::new(), indices, field: f, origin: self.origin, cell: self.cell, dims };
        mesh.normals = mesh.positions.iter().map(|p| mesh.gradient(*p).normalize_or(Vec3::Y)).collect();
        mesh
    }
}

impl ShellMesh {
    /// Field value at a point (trilinear): > 0 outside the shell, < 0 inside, in cells.
    pub fn field_at(&self, p: Vec3) -> f32 {
        let [nx, ny, nz] = self.dims;
        let max = Vec3::new((nx - 2) as f32, (ny - 2) as f32, (nz - 2) as f32);
        let g = ((p - self.origin) / self.cell).clamp(Vec3::ZERO, max);
        let (i, j, k) = (g.x.floor() as usize, g.y.floor() as usize, g.z.floor() as usize);
        let t = g - Vec3::new(i as f32, j as f32, k as f32);
        let at = |di: usize, dj: usize, dk: usize| self.field[(i + di) + nx * ((j + dj) + ny * (k + dk))];
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let x00 = lerp(at(0, 0, 0), at(1, 0, 0), t.x);
        let x10 = lerp(at(0, 1, 0), at(1, 1, 0), t.x);
        let x01 = lerp(at(0, 0, 1), at(1, 0, 1), t.x);
        let x11 = lerp(at(0, 1, 1), at(1, 1, 1), t.x);
        lerp(lerp(x00, x10, t.y), lerp(x01, x11, t.y), t.z)
    }

    fn gradient(&self, p: Vec3) -> Vec3 {
        let h = 0.5 * self.cell;
        Vec3::new(
            self.field_at(p + Vec3::X * h) - self.field_at(p - Vec3::X * h),
            self.field_at(p + Vec3::Y * h) - self.field_at(p - Vec3::Y * h),
            self.field_at(p + Vec3::Z * h) - self.field_at(p - Vec3::Z * h),
        )
    }

    /// How far outside the shell a point is, world units (<= 0: inside).
    #[allow(dead_code)] // used by tests and the bubble_fit example
    pub fn outside_by(&self, p: Vec3) -> f32 {
        self.field_at(p) * self.cell
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat ship: a long body plus thin swept wings, as triangles.
    fn ship() -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut p: Vec<[f32; 3]> = Vec::new();
        let mut idx = Vec::new();
        let mut quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| {
            let n = p.len() as u32;
            p.extend_from_slice(&[a, b, c, d]);
            idx.extend_from_slice(&[n, n + 1, n + 2, n, n + 2, n + 3]);
        };
        // Body: a box 0.3 wide, 0.2 tall, 2 long.
        let (w, h, l) = (0.15, 0.1, 1.0);
        quad([-w, h, -l], [w, h, -l], [w, h, l], [-w, h, l]);
        quad([-w, -h, -l], [w, -h, -l], [w, -h, l], [-w, -h, l]);
        quad([-w, -h, -l], [-w, h, -l], [-w, h, l], [-w, -h, l]);
        quad([w, -h, -l], [w, h, -l], [w, h, l], [w, -h, l]);
        // Wings: flat, swept back, tips at x = +-1.
        quad([w, 0.0, -0.2], [1.0, 0.0, 0.5], [1.0, 0.0, 0.7], [w, 0.0, 0.6]);
        quad([-w, 0.0, -0.2], [-1.0, 0.0, 0.5], [-1.0, 0.0, 0.7], [-w, 0.0, 0.6]);
        (p, idx)
    }

    #[test]
    fn hull_inside_and_shell_follows_silhouette() {
        let (p, idx) = ship();
        let shell = Shell::new(&p, &idx, Vec3::ZERO, Vec3::new(1.0, 0.1, 1.0));
        for hug in [0.0, 0.5, 1.0] {
            let m = shell.build(hug);
            assert!(!m.indices.is_empty());
            for q in &p {
                assert!(m.outside_by(Vec3::from(*q)) < 0.0, "hug {hug}: {q:?} outside");
            }
            // Over the middle of a wing the shell stays close to the wing, not
            // ballooned up (and no pinch: the body is covered too).
            let over_wing = m
                .positions
                .iter()
                .filter(|v| (v.x - 0.6).abs() < 0.05 && (v.z - 0.4).abs() < 0.1 && v.y > 0.0)
                .map(|v| v.y)
                .fold(f32::MAX, f32::min);
            // Clearance plus a little rounding: limits scale with the setting.
            let (clear, _) = shell.params(hug);
            assert!(over_wing < clear + 0.08, "hug {hug}: shell {over_wing} above the wing (clearance {clear})");
            let far = m.positions.iter().map(|v| v.x.abs()).fold(0.0, f32::max);
            assert!(far < 1.0 + clear + 0.08, "hug {hug}: shell reaches x {far}");
            // Off the wings (beside the nose) there's no shell far out.
            assert!(m.outside_by(Vec3::new(0.8, 0.0, -0.9)) > 0.0, "hug {hug}: ballooned beside the nose");
        }
    }
}
