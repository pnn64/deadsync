use crate::{Vec2, Vec3, Vec4};
use core::ops::{Mul, MulAssign};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat2 {
    pub x_axis: Vec2,
    pub y_axis: Vec2,
}

impl Mat2 {
    #[inline]
    pub fn from_angle(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self {
            x_axis: Vec2::new(cos, sin),
            y_axis: Vec2::new(-sin, cos),
        }
    }

    #[inline]
    pub const fn from_diagonal(diagonal: Vec2) -> Self {
        Self {
            x_axis: Vec2::new(diagonal.x, 0.0),
            y_axis: Vec2::new(0.0, diagonal.y),
        }
    }

    #[inline]
    pub const fn from_cols_array(&[xx, xy, yx, yy]: &[f32; 4]) -> Self {
        Self {
            x_axis: Vec2::new(xx, xy),
            y_axis: Vec2::new(yx, yy),
        }
    }

    #[inline]
    pub const fn to_cols_array(self) -> [f32; 4] {
        [self.x_axis.x, self.x_axis.y, self.y_axis.x, self.y_axis.y]
    }

    #[inline]
    pub fn is_finite(&self) -> bool {
        self.x_axis.is_finite() & self.y_axis.is_finite()
    }
}

impl Mul<Vec2> for Mat2 {
    type Output = Vec2;

    #[inline]
    fn mul(self, v: Vec2) -> Vec2 {
        self.x_axis * v.x + self.y_axis * v.y
    }
}

impl Mul for Mat2 {
    type Output = Self;

    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self {
            x_axis: self * rhs.x_axis,
            y_axis: self * rhs.y_axis,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3 {
    pub x_axis: Vec3,
    pub y_axis: Vec3,
    pub z_axis: Vec3,
}

impl Mat3 {
    #[inline]
    pub const fn from_cols(x_axis: Vec3, y_axis: Vec3, z_axis: Vec3) -> Self {
        Self {
            x_axis,
            y_axis,
            z_axis,
        }
    }

    #[inline]
    pub fn determinant(self) -> f32 {
        self.x_axis.dot(self.y_axis.cross(self.z_axis))
    }
}

impl Mul<Vec3> for Mat3 {
    type Output = Vec3;

    #[inline]
    fn mul(self, v: Vec3) -> Vec3 {
        (self.x_axis * v.x + self.y_axis * v.y) + self.z_axis * v.z
    }
}

/// A column-major 4×4 matrix with four contiguous, 16-byte-aligned columns.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    pub x_axis: Vec4,
    pub y_axis: Vec4,
    pub z_axis: Vec4,
    pub w_axis: Vec4,
}

// Both the singleton and slice lane views rely on this representation.
const _: () = {
    use core::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Vec4>() == 16);
    assert!(offset_of!(Vec4, x) == 0);
    assert!(offset_of!(Vec4, y) == 4);
    assert!(offset_of!(Vec4, z) == 8);
    assert!(offset_of!(Vec4, w) == 12);
    assert!(size_of::<Mat4>() == 64);
    assert!(align_of::<Mat4>() >= align_of::<f32>());
    assert!(offset_of!(Mat4, x_axis) == 0);
    assert!(offset_of!(Mat4, y_axis) == 16);
    assert!(offset_of!(Mat4, z_axis) == 32);
    assert!(offset_of!(Mat4, w_axis) == 48);
};

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const ZERO: Self = Self::from_cols(Vec4::ZERO, Vec4::ZERO, Vec4::ZERO, Vec4::ZERO);
    pub const IDENTITY: Self = Self::from_cols(Vec4::X, Vec4::Y, Vec4::Z, Vec4::W);

    #[inline]
    pub const fn from_cols(x_axis: Vec4, y_axis: Vec4, z_axis: Vec4, w_axis: Vec4) -> Self {
        Self {
            x_axis,
            y_axis,
            z_axis,
            w_axis,
        }
    }

    #[inline]
    pub const fn from_cols_array(
        &[
            xx,
            xy,
            xz,
            xw,
            yx,
            yy,
            yz,
            yw,
            zx,
            zy,
            zz,
            zw,
            wx,
            wy,
            wz,
            ww,
        ]: &[f32; 16],
    ) -> Self {
        Self::from_cols(
            Vec4::new(xx, xy, xz, xw),
            Vec4::new(yx, yy, yz, yw),
            Vec4::new(zx, zy, zz, zw),
            Vec4::new(wx, wy, wz, ww),
        )
    }

    #[inline]
    pub const fn from_cols_array_2d(&[x, y, z, w]: &[[f32; 4]; 4]) -> Self {
        Self::from_cols(
            Vec4::from_array(x),
            Vec4::from_array(y),
            Vec4::from_array(z),
            Vec4::from_array(w),
        )
    }

    #[inline]
    pub const fn to_cols_array_2d(self) -> [[f32; 4]; 4] {
        [
            self.x_axis.to_array(),
            self.y_axis.to_array(),
            self.z_axis.to_array(),
            self.w_axis.to_array(),
        ]
    }

    #[inline]
    pub const fn to_cols_array(self) -> [f32; 16] {
        *self.as_cols_array()
    }

    #[inline]
    const fn as_cols_array(&self) -> &[f32; 16] {
        // SAFETY: Mat4 and Vec4 use repr(C). Every column is exactly four
        // initialized f32 lanes, with no gaps between columns.
        unsafe { &*core::ptr::from_ref(self).cast() }
    }

    /// Views consecutive column-major matrices as contiguous arrays of lanes.
    #[inline]
    pub fn slice_as_cols_arrays(matrices: &[Self]) -> &[[f32; 16]] {
        // SAFETY: the layout assertions below establish that each Mat4 is
        // exactly sixteen contiguous f32 values and has sufficient alignment.
        unsafe { core::slice::from_raw_parts(matrices.as_ptr().cast(), matrices.len()) }
    }

    #[inline]
    pub const fn from_translation(translation: Vec3) -> Self {
        Self::from_cols(Vec4::X, Vec4::Y, Vec4::Z, translation.extend(1.0))
    }

    #[inline]
    pub const fn from_scale(scale: Vec3) -> Self {
        Self::from_cols(
            Vec4::new(scale.x, 0.0, 0.0, 0.0),
            Vec4::new(0.0, scale.y, 0.0, 0.0),
            Vec4::new(0.0, 0.0, scale.z, 0.0),
            Vec4::W,
        )
    }

    #[inline]
    pub fn from_rotation_x(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::from_cols(
            Vec4::X,
            Vec4::new(0.0, cos, sin, 0.0),
            Vec4::new(0.0, -sin, cos, 0.0),
            Vec4::W,
        )
    }

    #[inline]
    pub fn from_rotation_y(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::from_cols(
            Vec4::new(cos, 0.0, -sin, 0.0),
            Vec4::Y,
            Vec4::new(sin, 0.0, cos, 0.0),
            Vec4::W,
        )
    }

    #[inline]
    pub fn from_rotation_z(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::from_cols(
            Vec4::new(cos, sin, 0.0, 0.0),
            Vec4::new(-sin, cos, 0.0, 0.0),
            Vec4::Z,
            Vec4::W,
        )
    }

    /// Right-handed orthographic projection with OpenGL's [-1, 1] depth range.
    #[inline]
    pub fn orthographic_rh_gl(
        left: f32,
        right: f32,
        bottom: f32,
        top: f32,
        near: f32,
        far: f32,
    ) -> Self {
        let x = (right - left).recip();
        let y = (top - bottom).recip();
        let z = (far - near).recip();
        Self::from_cols(
            Vec4::new(x + x, 0.0, 0.0, 0.0),
            Vec4::new(0.0, y + y, 0.0, 0.0),
            Vec4::new(0.0, 0.0, -2.0 * z, 0.0),
            Vec4::new(
                -(left + right) * x,
                -(top + bottom) * y,
                -(far + near) * z,
                1.0,
            ),
        )
    }

    /// Right-handed off-axis perspective projection with OpenGL depth.
    #[inline]
    pub fn frustum_rh_gl(
        left: f32,
        right: f32,
        bottom: f32,
        top: f32,
        near: f32,
        far: f32,
    ) -> Self {
        let x = (right - left).recip();
        let y = (top - bottom).recip();
        let z = (far - near).recip();
        let twice_near = 2.0 * near;
        Self::from_cols(
            Vec4::new(twice_near * x, 0.0, 0.0, 0.0),
            Vec4::new(0.0, twice_near * y, 0.0, 0.0),
            Vec4::new(
                (right + left) * x,
                (top + bottom) * y,
                -(far + near) * z,
                -1.0,
            ),
            Vec4::new(0.0, 0.0, -(2.0 * far * near) * z, 0.0),
        )
    }

    /// Right-handed view matrix with -Z forward.
    #[inline]
    pub fn look_at_rh(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let forward = (target - eye).normalize();
        let right = forward.cross(up).normalize();
        let up = right.cross(forward);
        Self::from_cols(
            Vec4::new(right.x, up.x, -forward.x, 0.0),
            Vec4::new(right.y, up.y, -forward.y, 0.0),
            Vec4::new(right.z, up.z, -forward.z, 0.0),
            Vec4::new(-eye.dot(right), -eye.dot(up), eye.dot(forward), 1.0),
        )
    }

    #[inline]
    pub fn row(&self, n: usize) -> Vec4 {
        match n {
            0 => Vec4::new(self.x_axis.x, self.y_axis.x, self.z_axis.x, self.w_axis.x),
            1 => Vec4::new(self.x_axis.y, self.y_axis.y, self.z_axis.y, self.w_axis.y),
            2 => Vec4::new(self.x_axis.z, self.y_axis.z, self.z_axis.z, self.w_axis.z),
            3 => Vec4::new(self.x_axis.w, self.y_axis.w, self.z_axis.w, self.w_axis.w),
            _ => panic!("matrix row {n} out of bounds"),
        }
    }

    #[inline]
    pub fn transpose(&self) -> Self {
        let [x, y, z, w] = Vec4::transpose4(self.columns());
        Self::from_cols(x, y, z, w)
    }

    #[inline]
    pub fn is_finite(&self) -> bool {
        self.x_axis.is_finite()
            & self.y_axis.is_finite()
            & self.z_axis.is_finite()
            & self.w_axis.is_finite()
    }

    #[inline]
    fn linear(&self, v: Vec3) -> Vec4 {
        (self.x_axis * v.x + self.y_axis * v.y) + self.z_axis * v.z
    }

    /// Applies an affine transform, including translation.
    #[inline]
    pub fn transform_point3(&self, v: Vec3) -> Vec3 {
        (self.linear(v) + self.w_axis).truncate()
    }

    /// Applies the linear part of an affine transform.
    #[inline]
    pub fn transform_vector3(&self, v: Vec3) -> Vec3 {
        self.linear(v).truncate()
    }

    /// Applies a homogeneous point transform and divides by the resulting W.
    #[inline]
    pub fn project_point3(&self, v: Vec3) -> Vec3 {
        let point = self.linear(v) + self.w_axis;
        (point / point.w).truncate()
    }

    /// Applies a homogeneous transform without performing a perspective divide.
    #[inline]
    pub fn mul_vec4(&self, vector: Vec4) -> Vec4 {
        *self * vector
    }

    /// Projects four coplanar points at once when only their screen X and Y
    /// are needed. Each SIMD lane holds one point. A zero clip W rejects the
    /// whole quad, including a W of negative zero.
    #[inline]
    pub fn project_quad_xy(&self, x: Vec4, y: Vec4, z: f32) -> Option<(Vec4, Vec4)> {
        let w = ((x * self.x_axis.w + y * self.y_axis.w) + Vec4::splat(z * self.z_axis.w))
            + Vec4::splat(self.w_axis.w);
        if w.has_zero() {
            return None;
        }
        let cx = ((x * self.x_axis.x + y * self.y_axis.x) + Vec4::splat(z * self.z_axis.x))
            + Vec4::splat(self.w_axis.x);
        let cy = ((x * self.x_axis.y + y * self.y_axis.y) + Vec4::splat(z * self.z_axis.y))
            + Vec4::splat(self.w_axis.y);
        Some((cx / w, cy / w))
    }

    /// Returns the inverse, with non-finite results for singular matrices.
    pub fn inverse(&self) -> Self {
        let [x, y, z, w] = self.transpose().columns();
        let factors = |r: Vec4| {
            (
                Vec4::new(r.z, r.z, r.y, r.y),
                Vec4::new(r.w, r.w, r.w, r.z),
                Vec4::new(r.y, r.x, r.x, r.x),
            )
        };
        let (lx, hx, ax) = factors(x);
        let (ly, hy, ay) = factors(y);
        let (lz, hz, az) = factors(z);
        let (lw, hw, aw) = factors(w);
        let m23 = lz * hw - hz * lw;
        let m13 = ly * hw - hy * lw;
        let m12 = ly * hz - hy * lz;
        let m03 = lx * hw - hx * lw;
        let m02 = lx * hz - hx * lz;
        let m01 = lx * hy - hx * ly;
        let even = Vec4::new(1.0, -1.0, 1.0, -1.0);
        let odd = -even;
        let ix = (ay * m23 - az * m13 + aw * m12) * even;
        let iy = (ax * m23 - az * m03 + aw * m02) * odd;
        let iz = (ax * m13 - ay * m03 + aw * m01) * even;
        let iw = (ax * m12 - ay * m02 + az * m01) * odd;
        let det = self.x_axis.dot(Vec4::new(ix.x, iy.x, iz.x, iw.x));
        let scale = det.recip();
        Self::from_cols(ix * scale, iy * scale, iz * scale, iw * scale)
    }

    #[inline]
    const fn columns(self) -> [Vec4; 4] {
        [self.x_axis, self.y_axis, self.z_axis, self.w_axis]
    }

    /// Computes `self * transform * self.inverse()` in f64 before rounding
    /// the result to f32. Used where perspective depth and W nearly cancel.
    pub fn conjugate_precise(self, transform: Self) -> Self {
        let basis = self.to_cols_array_2d().map(|col| col.map(f64::from));
        let transform = transform.to_cols_array_2d().map(|col| col.map(f64::from));
        let adj = adjugate_f64(basis);
        let x = basis[0];
        let det = ((x[0] * adj[0][0] + x[1] * adj[1][0]) + x[2] * adj[2][0]) + x[3] * adj[3][0];
        let scale = det.recip();
        let inverse = adj.map(|col| col.map(|v| v * scale));
        Self::from_cols_array_2d(
            &mul_f64(mul_f64(basis, transform), inverse).map(|c| c.map(|v| v as f32)),
        )
    }
}

impl AsRef<[f32; 16]> for Mat4 {
    #[inline]
    fn as_ref(&self) -> &[f32; 16] {
        self.as_cols_array()
    }
}

impl Mul<Vec4> for Mat4 {
    type Output = Vec4;

    #[inline]
    fn mul(self, v: Vec4) -> Vec4 {
        let [x, y, z, w] = v.broadcast_lanes();
        ((self.x_axis * x + self.y_axis * y) + self.z_axis * z) + self.w_axis * w
    }
}

impl Mul for Mat4 {
    type Output = Self;

    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self::from_cols(
            self * rhs.x_axis,
            self * rhs.y_axis,
            self * rhs.z_axis,
            self * rhs.w_axis,
        )
    }
}

impl MulAssign for Mat4 {
    #[inline]
    fn mul_assign(&mut self, rhs: Self) {
        *self = *self * rhs;
    }
}

#[inline(always)]
fn mul_f64(a: [[f64; 4]; 4], b: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    b.map(|[x, y, z, w]| {
        core::array::from_fn(|i| ((a[0][i] * x + a[1][i] * y) + a[2][i] * z) + a[3][i] * w)
    })
}

// Reuse the six groups of 2×2 minors across the signed cofactor expansions.
#[inline(always)]
fn adjugate_f64([x, y, z, w]: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let minor = |i: usize, j: usize| {
        let zw = z[i] * w[j] - z[j] * w[i];
        [zw, zw, y[i] * w[j] - y[j] * w[i], y[i] * z[j] - y[j] * z[i]]
    };
    let m23 = minor(2, 3);
    let m13 = minor(1, 3);
    let m12 = minor(1, 2);
    let m03 = minor(0, 3);
    let m02 = minor(0, 2);
    let m01 = minor(0, 1);
    let a = |i| [y[i], x[i], x[i], x[i]];
    let [a0, a1, a2, a3] = [a(0), a(1), a(2), a(3)];
    let column = |a: [f64; 4],
                  b: [f64; 4],
                  c: [f64; 4],
                  p: [f64; 4],
                  q: [f64; 4],
                  r: [f64; 4],
                  sign: f64| {
        let signs = [sign, -sign, sign, -sign];
        core::array::from_fn(|i| ((a[i] * p[i] - b[i] * q[i]) + c[i] * r[i]) * signs[i])
    };
    [
        column(a1, a2, a3, m23, m13, m12, 1.0),
        column(a0, a2, a3, m23, m03, m02, -1.0),
        column(a0, a1, a3, m13, m03, m01, 1.0),
        column(a0, a1, a2, m12, m02, m01, -1.0),
    ]
}
