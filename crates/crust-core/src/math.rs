//! Euclidean geometry primitives, 4x4 matrices, bounding boxes, and AutoCAD OCS math.

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// Threshold used by AutoCAD's Arbitrary Axis Algorithm (`1 / 64`).
const ARBITRARY_AXIS_THRESHOLD: f64 = 1.0 / 64.0;

/// 2D Cartesian point.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

impl Point2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn distance(self, other: Self) -> f64 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
        )
    }

    #[inline]
    pub const fn to_3d(self, z: f64) -> Point3 {
        Point3::new(self.x, self.y, z)
    }
}

impl From<(f64, f64)> for Point2 {
    fn from((x, y): (f64, f64)) -> Self {
        Self { x, y }
    }
}

impl From<[f64; 2]> for Point2 {
    fn from([x, y]: [f64; 2]) -> Self {
        Self { x, y }
    }
}

/// 2D vector alias / wrapper for clarity in APIs.
pub type Vec2 = Point2;

/// 3D Cartesian point.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Point3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    #[inline]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn distance(self, other: Self) -> f64 {
        (self - other).length()
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
            self.z + (other.z - self.z) * t,
        )
    }

    #[inline]
    pub const fn xy(self) -> Point2 {
        Point2::new(self.x, self.y)
    }

    #[inline]
    pub const fn to_vec3(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }
}

impl From<(f64, f64, f64)> for Point3 {
    fn from((x, y, z): (f64, f64, f64)) -> Self {
        Self { x, y, z }
    }
}

impl From<[f64; 3]> for Point3 {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self { x, y, z }
    }
}

/// 3D vector.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Default for Vec3 {
    fn default() -> Self {
        Self::Z_AXIS
    }
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const X_AXIS: Self = Self {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Y_AXIS: Self = Self {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    pub const Z_AXIS: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    #[inline]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    #[inline]
    pub fn cross(self, other: Self) -> Self {
        Self {
            x: self.y * other.z - self.z * other.y,
            y: self.z * other.x - self.x * other.z,
            z: self.x * other.y - self.y * other.x,
        }
    }

    #[inline]
    pub fn length_sq(self) -> f64 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    #[inline]
    pub fn normalized(self) -> Option<Self> {
        let len = self.length();
        if len > 1e-15 && len.is_finite() {
            Some(Self::new(self.x / len, self.y / len, self.z / len))
        } else {
            None
        }
    }

    #[inline]
    pub fn normalized_or_z(self) -> Self {
        self.normalized().unwrap_or(Self::Z_AXIS)
    }

    #[inline]
    pub const fn to_point3(self) -> Point3 {
        Point3::new(self.x, self.y, self.z)
    }

    #[inline]
    pub fn is_default_z(self) -> bool {
        (self.x.abs() < 1e-12) && (self.y.abs() < 1e-12) && ((self.z - 1.0).abs() < 1e-12)
    }
}

impl From<(f64, f64, f64)> for Vec3 {
    fn from((x, y, z): (f64, f64, f64)) -> Self {
        Self { x, y, z }
    }
}

impl From<[f64; 3]> for Vec3 {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self { x, y, z }
    }
}

impl Add<Vec3> for Point3 {
    type Output = Point3;
    fn add(self, rhs: Vec3) -> Point3 {
        Point3::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl AddAssign<Vec3> for Point3 {
    fn add_assign(&mut self, rhs: Vec3) {
        self.x += rhs.x;
        self.y += rhs.y;
        self.z += rhs.z;
    }
}

impl Sub<Point3> for Point3 {
    type Output = Vec3;
    fn sub(self, rhs: Point3) -> Vec3 {
        Vec3::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl Sub<Vec3> for Point3 {
    type Output = Point3;
    fn sub(self, rhs: Vec3) -> Point3 {
        Point3::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl Add<Vec3> for Vec3 {
    type Output = Vec3;
    fn add(self, rhs: Vec3) -> Vec3 {
        Vec3::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl Sub<Vec3> for Vec3 {
    type Output = Vec3;
    fn sub(self, rhs: Vec3) -> Vec3 {
        Vec3::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl SubAssign<Vec3> for Vec3 {
    fn sub_assign(&mut self, rhs: Vec3) {
        self.x -= rhs.x;
        self.y -= rhs.y;
        self.z -= rhs.z;
    }
}

impl Mul<f64> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f64) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

/// 4x4 row-major homogeneous transformation matrix.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mat4 {
    pub m: [[f64; 4]; 4],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// Creates a matrix from row-major `[f64; 16]`.
    pub const fn from_row_major(v: [f64; 16]) -> Self {
        Self {
            m: [
                [v[0], v[1], v[2], v[3]],
                [v[4], v[5], v[6], v[7]],
                [v[8], v[9], v[10], v[11]],
                [v[12], v[13], v[14], v[15]],
            ],
        }
    }

    /// Returns the 16 elements in row-major order.
    pub const fn to_row_major(self) -> [f64; 16] {
        [
            self.m[0][0],
            self.m[0][1],
            self.m[0][2],
            self.m[0][3],
            self.m[1][0],
            self.m[1][1],
            self.m[1][2],
            self.m[1][3],
            self.m[2][0],
            self.m[2][1],
            self.m[2][2],
            self.m[2][3],
            self.m[3][0],
            self.m[3][1],
            self.m[3][2],
            self.m[3][3],
        ]
    }

    /// Translation matrix.
    pub const fn translation(tx: f64, ty: f64, tz: f64) -> Self {
        Self {
            m: [
                [1.0, 0.0, 0.0, tx],
                [0.0, 1.0, 0.0, ty],
                [0.0, 0.0, 1.0, tz],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Non-uniform scaling matrix.
    pub const fn scale(sx: f64, sy: f64, sz: f64) -> Self {
        Self {
            m: [
                [sx, 0.0, 0.0, 0.0],
                [0.0, sy, 0.0, 0.0],
                [0.0, 0.0, sz, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Uniform scaling matrix.
    pub const fn uniform_scale(s: f64) -> Self {
        Self::scale(s, s, s)
    }

    /// Rotation around the X axis (radians).
    pub fn rotation_x(angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self {
            m: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, c, -s, 0.0],
                [0.0, s, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Rotation around the Y axis (radians).
    pub fn rotation_y(angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self {
            m: [
                [c, 0.0, s, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [-s, 0.0, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Rotation around the Z axis (radians).
    pub fn rotation_z(angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self {
            m: [
                [c, -s, 0.0, 0.0],
                [s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Rotation around an arbitrary axis vector by `angle` radians (Rodrigues formula).
    pub fn rotation_axis_angle(axis: Vec3, angle: f64) -> Self {
        let a = axis.normalized_or_z();
        let (s, c) = angle.sin_cos();
        let t = 1.0 - c;
        Self {
            m: [
                [
                    t * a.x * a.x + c,
                    t * a.x * a.y - s * a.z,
                    t * a.x * a.z + s * a.y,
                    0.0,
                ],
                [
                    t * a.x * a.y + s * a.z,
                    t * a.y * a.y + c,
                    t * a.y * a.z - s * a.x,
                    0.0,
                ],
                [
                    t * a.x * a.z - s * a.y,
                    t * a.y * a.z + s * a.x,
                    t * a.z * a.z + c,
                    0.0,
                ],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Matrix multiplication `self * rhs` (delegates to `*` operator).
    pub fn concat(self, rhs: Self) -> Self {
        let mut out = [[0.0f64; 4]; 4];
        for (r, out_row) in out.iter_mut().enumerate() {
            for (c, cell) in out_row.iter_mut().enumerate() {
                *cell = self.m[r][0] * rhs.m[0][c]
                    + self.m[r][1] * rhs.m[1][c]
                    + self.m[r][2] * rhs.m[2][c]
                    + self.m[r][3] * rhs.m[3][c];
            }
        }
        Self { m: out }
    }

    /// Transforms a 3D point (applies rotation, scaling, and translation).
    pub fn transform_point(self, p: Point3) -> Point3 {
        let w = self.m[3][0] * p.x + self.m[3][1] * p.y + self.m[3][2] * p.z + self.m[3][3];
        let inv_w = if w.abs() > 1e-15 && (w - 1.0).abs() > 1e-15 {
            1.0 / w
        } else {
            1.0
        };
        Point3::new(
            (self.m[0][0] * p.x + self.m[0][1] * p.y + self.m[0][2] * p.z + self.m[0][3]) * inv_w,
            (self.m[1][0] * p.x + self.m[1][1] * p.y + self.m[1][2] * p.z + self.m[1][3]) * inv_w,
            (self.m[2][0] * p.x + self.m[2][1] * p.y + self.m[2][2] * p.z + self.m[2][3]) * inv_w,
        )
    }

    /// Transforms a direction vector (ignores translation).
    pub fn transform_vector(self, v: Vec3) -> Vec3 {
        Vec3::new(
            self.m[0][0] * v.x + self.m[0][1] * v.y + self.m[0][2] * v.z,
            self.m[1][0] * v.x + self.m[1][1] * v.y + self.m[1][2] * v.z,
            self.m[2][0] * v.x + self.m[2][1] * v.y + self.m[2][2] * v.z,
        )
    }

    /// Computes the inverse of this 4x4 matrix via Gauss-Jordan elimination, if invertible.
    pub fn inverse(self) -> Option<Self> {
        let mut aug = [[0.0f64; 8]; 4];
        for r in 0..4 {
            for c in 0..4 {
                aug[r][c] = self.m[r][c];
                aug[r][c + 4] = if r == c { 1.0 } else { 0.0 };
            }
        }
        for col in 0..4 {
            let mut pivot_row = col;
            let mut max_val = aug[col][col].abs();
            for (r, row) in aug.iter().enumerate().skip(col + 1) {
                if row[col].abs() > max_val {
                    max_val = row[col].abs();
                    pivot_row = r;
                }
            }
            if max_val < 1e-14 {
                return None;
            }
            if pivot_row != col {
                aug.swap(pivot_row, col);
            }
            let piv = aug[col][col];
            for val in &mut aug[col] {
                *val /= piv;
            }
            for r in 0..4 {
                if r != col {
                    let factor = aug[r][col];
                    if factor != 0.0 {
                        let piv_row = aug[col];
                        for (c, val) in aug[r].iter_mut().enumerate() {
                            *val -= factor * piv_row[c];
                        }
                    }
                }
            }
        }
        let mut inv = [[0.0f64; 4]; 4];
        for r in 0..4 {
            inv[r].copy_from_slice(&aug[r][4..8]);
        }
        Some(Self { m: inv })
    }
}

impl Mul<Mat4> for Mat4 {
    type Output = Mat4;
    fn mul(self, rhs: Mat4) -> Mat4 {
        self.concat(rhs)
    }
}

/// AutoCAD Object Coordinate System (OCS) derived using the Arbitrary Axis Algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ocs {
    pub x_axis: Vec3,
    pub y_axis: Vec3,
    pub z_axis: Vec3,
}

impl Default for Ocs {
    fn default() -> Self {
        Self {
            x_axis: Vec3::X_AXIS,
            y_axis: Vec3::Y_AXIS,
            z_axis: Vec3::Z_AXIS,
        }
    }
}

impl Ocs {
    /// Computes an AutoCAD OCS basis from an extrusion (normal) vector using the
    /// Arbitrary Axis Algorithm (`1/64` threshold against World Y and World Z axes).
    pub fn from_normal(extrusion: Vec3) -> Self {
        let az = extrusion.normalized_or_z();
        let ax = if az.x.abs() < ARBITRARY_AXIS_THRESHOLD && az.y.abs() < ARBITRARY_AXIS_THRESHOLD {
            Vec3::Y_AXIS.cross(az).normalized_or_z()
        } else {
            Vec3::Z_AXIS.cross(az).normalized_or_z()
        };
        let ay = az.cross(ax).normalized_or_z();
        Self {
            x_axis: ax,
            y_axis: ay,
            z_axis: az,
        }
    }

    /// Converts an OCS point to World Coordinate System (WCS).
    #[inline]
    pub fn ocs_to_wcs(self, p: Point3) -> Point3 {
        Point3::new(
            p.x * self.x_axis.x + p.y * self.y_axis.x + p.z * self.z_axis.x,
            p.x * self.x_axis.y + p.y * self.y_axis.y + p.z * self.z_axis.y,
            p.x * self.x_axis.z + p.y * self.y_axis.z + p.z * self.z_axis.z,
        )
    }

    /// Converts a WCS point to OCS (orthogonal projection onto the basis vectors).
    #[inline]
    pub fn wcs_to_ocs(self, p: Point3) -> Point3 {
        let v = p.to_vec3();
        Point3::new(v.dot(self.x_axis), v.dot(self.y_axis), v.dot(self.z_axis))
    }

    /// Returns the 4x4 matrix mapping OCS points into WCS.
    pub const fn to_mat4(self) -> Mat4 {
        Mat4 {
            m: [
                [self.x_axis.x, self.y_axis.x, self.z_axis.x, 0.0],
                [self.x_axis.y, self.y_axis.y, self.z_axis.y, 0.0],
                [self.x_axis.z, self.y_axis.z, self.z_axis.z, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }
}

/// 2D axis-aligned bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox2 {
    pub min: Point2,
    pub max: Point2,
}

impl BoundingBox2 {
    pub fn from_point(p: Point2) -> Self {
        Self { min: p, max: p }
    }

    pub fn expand(&mut self, p: Point2) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
    }

    pub fn width(self) -> f64 {
        self.max.x - self.min.x
    }

    pub fn height(self) -> f64 {
        self.max.y - self.min.y
    }
}

/// 3D axis-aligned bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox3 {
    pub min: Point3,
    pub max: Point3,
}

impl BoundingBox3 {
    pub const fn new(min: Point3, max: Point3) -> Self {
        Self { min, max }
    }

    pub const fn from_point(p: Point3) -> Self {
        Self { min: p, max: p }
    }

    pub fn from_points(pts: impl IntoIterator<Item = Point3>) -> Option<Self> {
        let mut iter = pts.into_iter();
        let first = iter.next()?;
        let mut bbox = Self::from_point(first);
        for p in iter {
            bbox.expand(p);
        }
        Some(bbox)
    }

    pub fn expand(&mut self, p: Point3) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.min.z = self.min.z.min(p.z);
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
        self.max.z = self.max.z.max(p.z);
    }

    pub fn merge(&mut self, other: Self) {
        self.expand(other.min);
        self.expand(other.max);
    }

    pub fn union(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(mut x), Some(y)) => {
                x.merge(y);
                Some(x)
            }
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        }
    }

    pub fn center(self) -> Point3 {
        self.min.lerp(self.max, 0.5)
    }

    pub fn size(self) -> Vec3 {
        self.max - self.min
    }

    pub fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    pub fn contains(self, p: Point3) -> bool {
        p.x >= self.min.x
            && p.x <= self.max.x
            && p.y >= self.min.y
            && p.y <= self.max.y
            && p.z >= self.min.z
            && p.z <= self.max.z
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocs_arbitrary_axis_matches_autocad_rules() {
        let ocs = Ocs::from_normal(Vec3::Z_AXIS);
        assert_eq!(ocs.x_axis, Vec3::X_AXIS);
        assert_eq!(ocs.y_axis, Vec3::Y_AXIS);
        assert_eq!(ocs.z_axis, Vec3::Z_AXIS);

        // Tilted extrusion round-trips OCS <-> WCS
        let n = Vec3::new(1.0, 2.0, 3.0);
        let tilted = Ocs::from_normal(n);
        let p = Point3::new(4.5, -2.0, 7.25);
        let wcs = tilted.ocs_to_wcs(p);
        let back = tilted.wcs_to_ocs(wcs);
        assert!(p.distance(back) < 1e-12);
    }

    #[test]
    fn mat4_inverse_roundtrip() {
        let m = Mat4::translation(10.0, -5.0, 3.0)
            * Mat4::rotation_z(0.75)
            * Mat4::scale(2.0, 3.0, 0.5);
        let inv = m.inverse().expect("matrix must be invertible");
        let p = Point3::new(7.0, -11.0, 2.5);
        let back = inv.transform_point(m.transform_point(p));
        assert!(p.distance(back) < 1e-12);
    }
}
