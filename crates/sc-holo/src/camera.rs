//! Port of `LKGCamera.hpp` from Looking-Glass/bridge-sdk-samples.
//!
//! Matrices are built exactly like the sample (column-major arrays, same
//! off-axis shift) so the quilt convention matches what Bridge expects.

use glam::{Mat4, Vec3};

pub struct LkgCamera {
    /// Half-height of the focal plane (sample: 10).
    pub size: f32,
    /// Degrees (sample: 14).
    pub fov: f32,
    /// Degrees from leftmost to rightmost view; from Bridge.
    pub viewcone: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
}

impl LkgCamera {
    pub fn new(viewcone: f32, aspect: f32) -> Self {
        let mut c = Self { size: 10.0, fov: 14.0, viewcone, aspect, near: 0.1, far: 100.0 };
        // The sample uses 0.1..100. With the camera ~40 units away that wastes most
        // of the depth buffer and close-together surfaces flicker (z-fighting).
        // The model always sits within a few units of the focal plane.
        let d = c.distance();
        c.near = d - 12.0;
        c.far = d + 12.0;
        c
    }

    /// Note: the sample uses tan(fov), not tan(fov/2), here. Kept as-is.
    pub fn distance(&self) -> f32 {
        self.size / self.fov.to_radians().tan()
    }

    pub fn camera_offset(&self) -> f32 {
        self.distance() * self.viewcone.to_radians().tan()
    }

    /// Half-height of what is visible at the focal plane (the projection uses fov/2).
    pub fn visible_half_height(&self) -> f32 {
        self.distance() * (self.fov.to_radians() / 2.0).tan()
    }

    /// Distance from the camera of the zero-parallax plane (what appears at the
    /// display surface) when `focus` is 0. Close to `distance()`, but not equal:
    /// the sample's offset compensation uses tan(fov) where the projection uses
    /// tan(fov/2).
    pub fn base_plane_distance(&self) -> f32 {
        let f = 1.0 / (self.fov.to_radians() / 2.0).tan();
        f * self.size / 2.0
    }

    /// The `focus` value that puts the zero-parallax plane `plane_dist` from the
    /// camera. Derived from `view_projection`: per view, the disparity of a point
    /// at view depth D is proportional to (f/a)·m·co/D − 2·m·co/(size·a) + focus.
    /// Content nearer than the plane floats in front of the display.
    pub fn focus_for_plane(&self, offset_mult: f32, plane_dist: f32) -> f32 {
        let f = 1.0 / (self.fov.to_radians() / 2.0).tan();
        let mco = offset_mult * self.camera_offset();
        2.0 * mco / (self.size * self.aspect) - (f / self.aspect) * mco / plane_dist.max(1e-3)
    }

    /// `computeViewProjectionMatrices`. `invert` flips the up vector (the sample
    /// uses `true` for quilt tiles and `false` for the 2D preview).
    pub fn view_projection(&self, normalized_view: f32, invert: bool, offset_mult: f32, focus: f32) -> (Mat4, Mat4) {
        let offset = -(normalized_view - 0.5) * offset_mult * self.camera_offset();
        let up = if invert { Vec3::new(0.0, -1.0, 0.0) } else { Vec3::Y };
        let view = self.view_matrix(up, offset);

        let mut p = self.projection_matrix().to_cols_array();
        let frustum_shift = (normalized_view - 0.5) * focus;
        p[8] += offset * 2.0 / (self.size * self.aspect) + frustum_shift;
        (view, Mat4::from_cols_array(&p))
    }

    fn view_matrix(&self, up: Vec3, offset: f32) -> Mat4 {
        let f = Vec3::Z;
        let u = up.normalize();
        let s = f.cross(u).normalize();
        let u = s.cross(f);
        let mut m = [0f32; 16];
        m[0] = s.x;
        m[1] = u.x;
        m[2] = -f.x;
        m[4] = s.y;
        m[5] = u.y;
        m[6] = -f.y;
        m[8] = s.z;
        m[9] = u.z;
        m[10] = -f.z;
        m[12] = offset;
        m[14] = -self.distance();
        m[15] = 1.0;
        Mat4::from_cols_array(&m)
    }

    fn projection_matrix(&self) -> Mat4 {
        let f = 1.0 / (self.fov.to_radians() / 2.0).tan();
        let (n, fp) = (self.near, self.far);
        let mut m = [0f32; 16];
        m[0] = f / self.aspect;
        m[5] = f;
        m[10] = (fp + n) / (n - fp);
        m[11] = -1.0;
        m[14] = 2.0 * fp * n / (n - fp);
        Mat4::from_cols_array(&m)
    }
}
