use core::ops::{Add, AddAssign, Div, Index, Mul, Neg, Sub};

#[cfg(all(target_arch = "x86", target_feature = "sse2"))]
use core::arch::x86 as simd;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use core::arch::x86_64 as simd;

macro_rules! vector {
    ($(#[$layout:meta])* $name:ident, $len:literal, $($field:ident),+) => {
        $(#[$layout])*
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name {
            $(pub $field: f32),+
        }

        impl $name {
            pub const ZERO: Self = Self::splat(0.0);

            #[inline]
            pub const fn new($($field: f32),+) -> Self {
                Self { $($field),+ }
            }

            #[inline]
            pub const fn splat(value: f32) -> Self {
                Self { $($field: value),+ }
            }

            #[inline]
            pub const fn from_array([$($field),+]: [f32; $len]) -> Self {
                Self { $($field),+ }
            }

            #[inline]
            pub const fn to_array(self) -> [f32; $len] {
                [$(self.$field),+]
            }

        }

        impl From<[f32; $len]> for $name {
            #[inline]
            fn from(value: [f32; $len]) -> Self {
                Self::from_array(value)
            }
        }

        impl From<$name> for [f32; $len] {
            #[inline]
            fn from(value: $name) -> Self {
                value.to_array()
            }
        }

        impl Mul<f32> for $name {
            type Output = Self;
            #[inline]
            fn mul(self, rhs: f32) -> Self {
                self * Self::splat(rhs)
            }
        }

        impl Mul<$name> for f32 {
            type Output = $name;
            #[inline]
            fn mul(self, rhs: $name) -> $name {
                $name::splat(self) * rhs
            }
        }

        impl Div<f32> for $name {
            type Output = Self;
            #[inline]
            fn div(self, rhs: f32) -> Self {
                self / Self::splat(rhs)
            }
        }

        impl AddAssign for $name {
            #[inline]
            fn add_assign(&mut self, rhs: Self) {
                *self = *self + rhs;
            }
        }

        impl Neg for $name {
            type Output = Self;
            #[inline]
            fn neg(self) -> Self {
                Self::new($(-self.$field),+)
            }
        }
    };
}

macro_rules! vector_op {
    ($name:ident, $op:ident, $method:ident, $symbol:tt, $($field:ident),+) => {
        impl $op for $name {
            type Output = Self;
            #[inline]
            fn $method(self, rhs: Self) -> Self {
                Self::new($(self.$field $symbol rhs.$field),+)
            }
        }
    };
}

vector!(
    #[repr(C)]
    Vec2,
    2,
    x,
    y
);
vector!(
    #[repr(C)]
    Vec3,
    3,
    x,
    y,
    z
);
vector!(
    #[repr(C, align(16))]
    Vec4,
    4,
    x,
    y,
    z,
    w
);

macro_rules! small_vector_ops {
    ($name:ident, $($field:ident),+) => {
        vector_op!($name, Add, add, +, $($field),+);
        vector_op!($name, Sub, sub, -, $($field),+);
        vector_op!($name, Mul, mul, *, $($field),+);
        vector_op!($name, Div, div, /, $($field),+);
    };
}
small_vector_ops!(Vec2, x, y);
small_vector_ops!(Vec3, x, y, z);

macro_rules! wide_vector_op {
    ($trait:ident, $method:ident, $op:tt, $intrinsic:ident) => {
        #[cfg(not(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        )))]
        vector_op!(Vec4, $trait, $method, $op, x, y, z, w);

        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        impl $trait for Vec4 {
            type Output = Self;

            #[inline]
            fn $method(self, rhs: Self) -> Self {
                // SAFETY: SSE2 is a compile-time target feature. Both types
                // hold four f32 lanes in the same order and accept every bit pattern.
                unsafe {
                    core::mem::transmute::<simd::__m128, Vec4>(simd::$intrinsic(
                        core::mem::transmute::<Vec4, simd::__m128>(self),
                        core::mem::transmute::<Vec4, simd::__m128>(rhs),
                    ))
                }
            }
        }
    };
}
wide_vector_op!(Add, add, +, _mm_add_ps);
wide_vector_op!(Sub, sub, -, _mm_sub_ps);
wide_vector_op!(Mul, mul, *, _mm_mul_ps);
wide_vector_op!(Div, div, /, _mm_div_ps);

impl Vec2 {
    pub const NEG_Y: Self = Self::new(0.0, -1.0);

    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() & self.y.is_finite()
    }

    #[inline]
    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    #[inline]
    pub fn min(self, rhs: Self) -> Self {
        Self::new(
            if self.x < rhs.x { self.x } else { rhs.x },
            if self.y < rhs.y { self.y } else { rhs.y },
        )
    }

    #[inline]
    pub fn max(self, rhs: Self) -> Self {
        Self::new(
            if self.x > rhs.x { self.x } else { rhs.x },
            if self.y > rhs.y { self.y } else { rhs.y },
        )
    }
}

impl Vec3 {
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() & self.y.is_finite() & self.z.is_finite()
    }

    #[inline]
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs(), self.z.abs())
    }

    #[inline]
    pub fn max_element(self) -> f32 {
        self.x.max(self.y).max(self.z)
    }

    #[inline]
    pub fn abs_diff_eq(self, rhs: Self, tolerance: f32) -> bool {
        let diff = (self - rhs).abs();
        (diff.x <= tolerance) & (diff.y <= tolerance) & (diff.z <= tolerance)
    }

    #[inline]
    pub const fn extend(self, w: f32) -> Vec4 {
        Vec4::new(self.x, self.y, self.z, w)
    }

    #[inline]
    pub const fn truncate(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }

    #[inline]
    pub fn dot(self, rhs: Self) -> f32 {
        (self.x * rhs.x + self.y * rhs.y) + self.z * rhs.z
    }

    #[inline]
    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    #[inline]
    pub fn normalize(self) -> Self {
        self * self.length().recip()
    }

    #[inline]
    pub fn normalize_or_zero(self) -> Self {
        let inv = self.length().recip();
        if inv.is_finite() && inv > 0.0 {
            self * inv
        } else {
            Self::ZERO
        }
    }
}

impl Vec4 {
    pub const X: Self = Self::new(1.0, 0.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0, 0.0);
    pub const W: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    #[inline]
    pub fn is_finite(self) -> bool {
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        {
            // SAFETY: SSE2 is a compile-time target feature and Vec4 has four f32 lanes.
            unsafe {
                let lanes = core::mem::transmute::<Vec4, simd::__m128>(self);
                let abs = simd::_mm_andnot_ps(simd::_mm_set1_ps(-0.0), lanes);
                simd::_mm_movemask_ps(simd::_mm_cmple_ps(abs, simd::_mm_set1_ps(f32::MAX))) == 15
            }
        }
        #[cfg(not(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        )))]
        {
            self.x.is_finite() & self.y.is_finite() & self.z.is_finite() & self.w.is_finite()
        }
    }

    #[inline]
    pub(crate) fn transpose4(rows: [Self; 4]) -> [Self; 4] {
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        {
            // SAFETY: SSE2 is a compile-time target feature and Vec4 has four f32 lanes.
            unsafe {
                let [mut x, mut y, mut z, mut w] =
                    core::mem::transmute::<[Vec4; 4], [simd::__m128; 4]>(rows);
                simd::_MM_TRANSPOSE4_PS(&mut x, &mut y, &mut z, &mut w);
                core::mem::transmute::<[simd::__m128; 4], [Vec4; 4]>([x, y, z, w])
            }
        }
        #[cfg(not(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        )))]
        {
            let [x, y, z, w] = rows;
            [
                Self::new(x.x, y.x, z.x, w.x),
                Self::new(x.y, y.y, z.y, w.y),
                Self::new(x.z, y.z, z.z, w.z),
                Self::new(x.w, y.w, z.w, w.w),
            ]
        }
    }

    #[inline]
    pub(crate) fn broadcast_lanes(self) -> [Self; 4] {
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        {
            // SAFETY: SSE2 is a compile-time target feature and Vec4 has four f32 lanes.
            unsafe {
                let lanes = core::mem::transmute::<Vec4, simd::__m128>(self);
                [
                    core::mem::transmute::<simd::__m128, Vec4>(simd::_mm_shuffle_ps::<0x00>(
                        lanes, lanes,
                    )),
                    core::mem::transmute::<simd::__m128, Vec4>(simd::_mm_shuffle_ps::<0x55>(
                        lanes, lanes,
                    )),
                    core::mem::transmute::<simd::__m128, Vec4>(simd::_mm_shuffle_ps::<0xaa>(
                        lanes, lanes,
                    )),
                    core::mem::transmute::<simd::__m128, Vec4>(simd::_mm_shuffle_ps::<0xff>(
                        lanes, lanes,
                    )),
                ]
            }
        }
        #[cfg(not(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        )))]
        {
            self.to_array().map(Self::splat)
        }
    }

    #[inline]
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs(), self.z.abs(), self.w.abs())
    }

    #[inline]
    pub fn max_element(self) -> f32 {
        self.x.max(self.y).max(self.z.max(self.w))
    }

    #[inline]
    pub fn mul_add(self, rhs: Self, add: Self) -> Self {
        Self::new(
            self.x.mul_add(rhs.x, add.x),
            self.y.mul_add(rhs.y, add.y),
            self.z.mul_add(rhs.z, add.z),
            self.w.mul_add(rhs.w, add.w),
        )
    }

    /// Returns one bit per positive lane, including zero when requested.
    /// NaN lanes are excluded in both modes.
    #[inline]
    pub fn positive_mask(self, include_zero: bool) -> u32 {
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        {
            // SAFETY: SSE2 is a compile-time target feature and Vec4 has four f32 lanes.
            unsafe {
                let lanes = core::mem::transmute::<Vec4, simd::__m128>(self);
                let zero = simd::_mm_setzero_ps();
                let mask = if include_zero {
                    simd::_mm_cmpge_ps(lanes, zero)
                } else {
                    simd::_mm_cmpgt_ps(lanes, zero)
                };
                simd::_mm_movemask_ps(mask) as u32
            }
        }
        #[cfg(not(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        )))]
        {
            let bit = |v: f32| u32::from((v > 0.0) | (include_zero & (v == 0.0)));
            bit(self.x) | (bit(self.y) << 1) | (bit(self.z) << 2) | (bit(self.w) << 3)
        }
    }

    #[inline]
    pub(crate) fn has_zero(self) -> bool {
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        {
            // SAFETY: SSE2 is a compile-time target feature and Vec4 has four f32 lanes.
            unsafe {
                let lanes = core::mem::transmute::<Vec4, simd::__m128>(self);
                simd::_mm_movemask_ps(simd::_mm_cmpeq_ps(lanes, simd::_mm_setzero_ps())) != 0
            }
        }
        #[cfg(not(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        )))]
        {
            (self.x == 0.0) | (self.y == 0.0) | (self.z == 0.0) | (self.w == 0.0)
        }
    }

    #[inline]
    pub const fn truncate(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }

    #[inline]
    pub fn dot(self, rhs: Self) -> f32 {
        let p = self * rhs;
        // Keep the reduction order of the original platform kernels.
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse2"
        ))]
        {
            (p.x + p.z) + (p.y + p.w)
        }
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            (p.x + p.y) + (p.z + p.w)
        }
        #[cfg(not(any(
            all(
                any(target_arch = "x86", target_arch = "x86_64"),
                target_feature = "sse2"
            ),
            all(target_arch = "aarch64", target_feature = "neon")
        )))]
        {
            ((p.x + p.y) + p.z) + p.w
        }
    }

    #[inline]
    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        self * (1.0 - t) + rhs * t
    }
}

impl Index<usize> for Vec4 {
    type Output = f32;

    #[inline]
    fn index(&self, index: usize) -> &f32 {
        match index {
            0 => &self.x,
            1 => &self.y,
            2 => &self.z,
            3 => &self.w,
            _ => panic!("vector index {index} out of bounds"),
        }
    }
}
