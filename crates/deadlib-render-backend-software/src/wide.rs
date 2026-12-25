//! Eight pixels at a time for the raster loops that fill byte attachments.
//!
//! Each loop does the arithmetic of the scalar loop it stands in for, in the
//! same order and with the same rounding, so both give the same bytes. Inputs
//! that could overflow or turn into NaN are left to the scalar loops.

#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

use super::{
    DepthRows, PreparedTriangle, RasterSetup, ScreenVertex, ScreenVertexColor,
    ScreenVertexTexColor, Texels, U8_TO_F32, owns_edge, raster_bounds,
};
use deadlib_render_core::{BlendMode, SamplerDesc, SamplerFilter, SamplerWrap};

/// First and last column, first and last row, and the row the attachment starts with.
type Bounds = (i32, i32, i32, i32, i32);

const LANES: usize = 8;
/// Eight pixels next to each other.
type Block = [u32; LANES];
/// Bounds positions, texture coordinates and colors. Products of a few of them stay finite.
const LIMIT: f32 = 65_536.0;
/// Narrower or smaller shapes take the scalar loop: the least width and area of
/// sprites, and the least columns and pixels in the box of mesh triangles.
const MIN_SPRITE: [f32; 2] = [1.75, 5.0];
pub(super) const MIN_COLORED: [i32; 2] = [4, 17];
pub(super) const MIN_TEXTURED: [i32; 2] = [6, 30];
/// How many rows ahead the pixels of narrow shapes are fetched. Every row of
/// those is in another cache line, which no processor foresees.
const AHEAD: i32 = 6;
/// Quads from this width on are split into the parts on both sides of their diagonal.
const WIDE: i32 = 48;

/// Which corners a [`Corners`] value takes: those of the first triangle, of the
/// second one, or of whichever covers the pixel.
const FIRST: u8 = 0;
const SECOND: u8 = 1;
const EITHER: u8 = 2;

pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
}

fn bounded(values: impl IntoIterator<Item = f32>) -> bool {
    values.into_iter().all(|value| value.abs() <= LIMIT)
}

/// Whether a triangle's box has at least that many columns and pixels.
#[inline]
pub(super) const fn worth((min_x, max_x, min_y, max_y, _): Bounds, min: [i32; 2]) -> bool {
    let columns = max_x - min_x + 1;
    columns >= min[0] && columns.saturating_mul(max_y - min_y + 1) >= min[1]
}

/// The pixels of a stripe.
struct Target<'a> {
    words: &'a mut [u32],
    width: usize,
}

impl<'a> Target<'a> {
    fn new(words: &'a mut [u32], width: usize, bounds: Bounds) -> Option<Self> {
        let (min_x, max_x, min_y, max_y, first_row) = bounds;
        let rows = words.len() / width.max(1);
        let fits = words.len() >= LANES
            && width < 1 << 23
            && (0..=max_x).contains(&min_x)
            && (max_x as usize) < width
            && (first_row..=max_y).contains(&min_y)
            && ((max_y - first_row) as usize) < rows;
        fits.then_some(Self { words, width })
    }
}

/// The edge functions of one triangle.
#[derive(Clone, Copy)]
struct Triangle {
    from: [[f32; 2]; 2],
    along: [[f32; 2]; 2],
    inv_denom: f32,
    owned: [__m256; 3],
}

impl Triangle {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn new([a, b, c]: [[f32; 2]; 3], inv_denom: f32) -> Self {
        let owned = |from: [f32; 2], to: [f32; 2]| {
            let owned = owns_edge(from[0], from[1], to[0], to[1], inv_denom);
            _mm256_castsi256_ps(_mm256_set1_epi32(-i32::from(owned)))
        };
        Self {
            from: [b, c],
            along: [[c[0] - b[0], c[1] - b[1]], [a[0] - c[0], a[1] - c[1]]],
            inv_denom,
            owned: [owned(b, c), owned(c, a), owned(a, b)],
        }
    }

    /// The part of the edge functions that a row shares.
    #[inline(always)]
    fn row(&self, py: f32) -> [f32; 2] {
        std::array::from_fn(|i| -((py - self.from[i][1]) * self.along[i][0]))
    }

    /// The weights of the corners at eight pixels.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn weights(&self, row: [f32; 2], px: __m256) -> [__m256; 3] {
        let edge = |i: usize| {
            let dx = _mm256_sub_ps(px, _mm256_set1_ps(self.from[i][0]));
            let along = _mm256_set1_ps(self.along[i][1]);
            let edge = _mm256_fmadd_ps(dx, along, _mm256_set1_ps(row[i]));
            _mm256_mul_ps(edge, _mm256_set1_ps(self.inv_denom))
        };
        let (w0, w1) = (edge(0), edge(1));
        let w2 = _mm256_sub_ps(_mm256_sub_ps(_mm256_set1_ps(1.0), w0), w1);
        [w0, w1, w2]
    }

    /// The weights at one pixel.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn weights_at(&self, row: [f32; 2], px: f32) -> [f32; 3] {
        let edge =
            |i: usize| (px - self.from[i][0]).mul_add(self.along[i][1], row[i]) * self.inv_denom;
        let (w0, w1) = (edge(0), edge(1));
        [w0, w1, 1.0 - w0 - w1]
    }

    /// The weights at eight pixels, and which pixels are covered.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn weigh(&self, row: [f32; 2], px: __m256) -> ([__m256; 3], __m256) {
        let w = self.weights(row, px);
        let covered = |i: usize| {
            let zero = _mm256_setzero_ps();
            let on_edge = _mm256_and_ps(_mm256_cmp_ps::<_CMP_EQ_OQ>(w[i], zero), self.owned[i]);
            _mm256_or_ps(_mm256_cmp_ps::<_CMP_GT_OQ>(w[i], zero), on_edge)
        };
        let inside = _mm256_and_ps(_mm256_and_ps(covered(0), covered(1)), covered(2));
        (w, inside)
    }
}

/// A value at the corners of a triangle, or of the two triangles of a quad.
#[derive(Clone, Copy)]
struct Corners {
    first: [f32; 3],
    second: [f32; 3],
}

impl Corners {
    const fn one(corners: [f32; 3]) -> Self {
        Self {
            first: corners,
            second: corners,
        }
    }

    const fn quad([a, b, c, d]: [f32; 4]) -> Self {
        Self {
            first: [a, b, c],
            second: [a, c, d],
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn at<const SIDE: u8>(&self, w: [__m256; 3], second: __m256) -> __m256 {
        interpolate::<SIDE>(|i| self.first[i], |i| self.second[i], w, second)
    }
}

/// Weighs the values at the corners of the triangles.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn interpolate<const SIDE: u8>(
    first: impl Fn(usize) -> f32,
    second: impl Fn(usize) -> f32,
    w: [__m256; 3],
    in_second: __m256,
) -> __m256 {
    let corner = |i: usize| match SIDE {
        SECOND => _mm256_set1_ps(second(i)),
        EITHER if i > 0 => _mm256_blendv_ps(
            _mm256_set1_ps(first(i)),
            _mm256_set1_ps(second(i)),
            in_second,
        ),
        _ => _mm256_set1_ps(first(i)),
    };
    let sum = _mm256_fmadd_ps(corner(0), w[0], _mm256_mul_ps(corner(1), w[1]));
    _mm256_fmadd_ps(corner(2), w[2], sum)
}

/// The texels of a byte image.
struct Picture<'a> {
    texels: &'a [[u8; 4]],
    size: [i32; 2],
    repeat: bool,
}

impl<'a> Picture<'a> {
    fn new(image: Texels<'a>, wrap: SamplerWrap) -> Option<Self> {
        let texels = image.bytes.as_chunks::<4>().0;
        let count = image.width.checked_mul(image.height)?;
        let fits = image.half.is_empty()
            && (1..=1 << 20).contains(&image.width)
            && (1..=1 << 20).contains(&image.height)
            && count <= texels.len()
            && i32::try_from(count).is_ok();
        fits.then(|| Self {
            texels: &texels[..count],
            size: [image.width as i32, image.height as i32],
            repeat: wrap == SamplerWrap::Repeat,
        })
    }

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn wrap(&self, value: __m256) -> __m256 {
        let (zero, one) = (_mm256_setzero_ps(), _mm256_set1_ps(1.0));
        if self.repeat {
            let whole = _mm256_round_ps::<{ _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC }>(value);
            let fract = _mm256_sub_ps(value, whole);
            let below = _mm256_cmp_ps::<_CMP_LT_OQ>(fract, zero);
            _mm256_add_ps(fract, _mm256_and_ps(below, one))
        } else {
            _mm256_min_ps(_mm256_max_ps(value, zero), one)
        }
    }

    /// Puts texel positions one step outside of the picture back into it.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn inside(&self, position: __m256i, axis: usize) -> __m256i {
        let size = _mm256_set1_epi32(self.size[axis]);
        let last = _mm256_set1_epi32(self.size[axis] - 1);
        let mut position = position;
        if self.repeat {
            let below = _mm256_and_si256(_mm256_srai_epi32::<31>(position), size);
            position = _mm256_add_epi32(position, below);
            let above = _mm256_and_si256(_mm256_cmpgt_epi32(position, last), size);
            position = _mm256_sub_epi32(position, above);
        }
        _mm256_max_epi32(_mm256_min_epi32(position, last), _mm256_setzero_si256())
    }

    /// Reads the texels at `row + columns`.
    ///
    /// # Safety
    /// Every sum has to be the index of a texel.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn gather(&self, row: usize, columns: __m256i) -> __m256i {
        // SAFETY: the caller chose texels of the picture.
        unsafe {
            debug_assert!({
                let mut at = [0_i32; LANES];
                _mm256_storeu_si256(at.as_mut_ptr().cast(), columns);
                at.iter()
                    .all(|&at| at >= 0 && row + (at as usize) < self.texels.len())
            });
            _mm256_i32gather_epi32::<4>(self.texels.as_ptr().add(row).cast(), columns)
        }
    }

    /// Reads the texels at `row + columns` and the ones to their right.
    ///
    /// # Safety
    /// All of them have to be in the picture.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn pairs(&self, row: usize, columns: &[i32; LANES]) -> [__m256i; 2] {
        // One load for two texels, as gathers are slow on many processors.
        let four = |lanes: [usize; 4]| {
            let [a, b, c, d] = lanes.map(|lane| {
                let at = row + columns[lane] as usize;
                debug_assert!(columns[lane] >= 0 && at + 1 < self.texels.len());
                // SAFETY: the caller chose texels of the picture.
                unsafe { self.texels.as_ptr().add(at) }
            });
            // SAFETY: as above, for this texel and the next one.
            unsafe {
                let two = |low: *const [u8; 4], high: *const [u8; 4]| {
                    let low = _mm_castsi128_pd(_mm_loadl_epi64(low.cast()));
                    _mm_blend_pd::<0b10>(low, _mm_loaddup_pd(high.cast()))
                };
                _mm256_castpd_ps(_mm256_setr_m128d(two(a, b), two(c, d)))
            }
        };
        let (near, far) = (four([0, 1, 4, 5]), four([2, 3, 6, 7]));
        [
            _mm256_castps_si256(_mm256_shuffle_ps::<0b10_00_10_00>(near, far)),
            _mm256_castps_si256(_mm256_shuffle_ps::<0b11_01_11_01>(near, far)),
        ]
    }

    /// Reads eight texels from `start` on.
    ///
    /// # Safety
    /// They have to be in the picture.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn texels(&self, start: usize) -> __m256i {
        debug_assert!(start + LANES <= self.texels.len());
        // SAFETY: the caller chose texels of the picture.
        unsafe { _mm256_loadu_si256(self.texels.as_ptr().add(start).cast()) }
    }

    /// Reads two columns of texels from two rows, for bilinear filtering.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn block(&self, rows: [__m256i; 2], columns: [__m256i; 2]) -> [__m256i; 4] {
        let (x0, x1) = (self.inside(columns[0], 0), self.inside(columns[1], 0));
        let (y0, y1) = (self.inside(rows[0], 1), self.inside(rows[1], 1));
        let width = self.size[0];
        let first = _mm256_broadcastd_epi32(_mm256_castsi256_si128(rows[0]));
        let same = _mm256_cmpeq_epi32(rows[0], first);
        if _mm256_movemask_epi8(same) != -1 {
            let width = _mm256_set1_epi32(width);
            let (y0, y1) = (_mm256_mullo_epi32(y0, width), _mm256_mullo_epi32(y1, width));
            // SAFETY: `inside` gave columns and rows of the picture.
            return unsafe {
                [
                    self.gather(0, _mm256_add_epi32(y0, x0)),
                    self.gather(0, _mm256_add_epi32(y0, x1)),
                    self.gather(0, _mm256_add_epi32(y1, x0)),
                    self.gather(0, _mm256_add_epi32(y1, x1)),
                ]
            };
        }
        let start =
            |y: __m256i| _mm_cvtsi128_si32(_mm256_castsi256_si128(y)) as usize * width as usize;
        let (y0, y1) = (start(y0), start(y1));
        // Neighboring pixels often need the same few texels. When they are
        // within eight of each other, one load has them all.
        let ends = _mm256_setr_epi32(7, 0, 0, 0, 0, 0, 0, 0);
        let left = |x: __m256i| {
            let last = _mm256_castsi256_si128(_mm256_permutevar8x32_epi32(x, ends));
            _mm_min_epi32(_mm256_castsi256_si128(x), last)
        };
        let (l0, l1) = (left(x0), left(x1));
        let near0 = _mm256_sub_epi32(x0, _mm256_broadcastd_epi32(l0));
        let near1 = _mm256_sub_epi32(x1, _mm256_broadcastd_epi32(l1));
        let (l0, l1) = (
            _mm_cvtsi128_si32(l0) as usize,
            _mm_cvtsi128_si32(l1) as usize,
        );
        let far = _mm256_or_si256(near0, near1);
        if _mm256_testz_si256(far, _mm256_set1_epi32(!7)) != 0
            && y0.max(y1) + l0.max(l1) + LANES <= self.texels.len()
        {
            // SAFETY: the texels end within the picture.
            let load = |start: usize, near: __m256i| unsafe {
                _mm256_permutevar8x32_epi32(self.texels(start), near)
            };
            return [
                load(y0 + l0, near0),
                load(y0 + l1, near1),
                load(y1 + l0, near0),
                load(y1 + l1, near1),
            ];
        }
        let next = _mm256_cmpeq_epi32(_mm256_add_epi32(x0, _mm256_set1_epi32(1)), x1);
        if _mm256_movemask_epi8(next) == -1 {
            let mut columns = [0; LANES];
            store_columns(&mut columns, x0);
            // SAFETY: `inside` gave columns and rows of the picture, and `x1`
            // has the columns after those in `x0`.
            let [[a, b], [c, d]] = unsafe { [self.pairs(y0, &columns), self.pairs(y1, &columns)] };
            return [a, b, c, d];
        }
        // SAFETY: `inside` gave columns and rows of the picture.
        unsafe {
            [
                self.gather(y0, x0),
                self.gather(y0, x1),
                self.gather(y1, x0),
                self.gather(y1, x1),
            ]
        }
    }

    /// Positions between the texels that bilinear filtering mixes.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn between(&self, u: __m256, v: __m256) -> [__m256; 2] {
        let half = _mm256_set1_ps(-0.5);
        let width = _mm256_set1_ps(self.size[0] as f32);
        let height = _mm256_set1_ps(self.size[1] as f32);
        [
            _mm256_fmadd_ps(self.wrap(u), width, half),
            _mm256_fmadd_ps(self.wrap(v), height, half),
        ]
    }

    /// The four texels around positions, and how much the right and lower ones count.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn around(&self, [x, y]: [__m256; 2]) -> ([__m256i; 4], [__m256; 2]) {
        let (x0, y0) = (_mm256_floor_ps(x), _mm256_floor_ps(y));
        let pair = |at: __m256| {
            let at = _mm256_cvttps_epi32(at);
            [at, _mm256_add_epi32(at, _mm256_set1_epi32(1))]
        };
        let texels = self.block(pair(y0), pair(x0));
        (texels, [_mm256_sub_ps(x, x0), _mm256_sub_ps(y, y0)])
    }

    /// Samples like `sample_tex_nearest` and `sample_tex_linear`. Also tells
    /// which pixels have any texel that is not fully transparent.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn sample<const LINEAR: bool, const MASK: bool, const OPAQUE: bool>(
        &self,
        u: __m256,
        v: __m256,
        wanted: __m256,
    ) -> Option<([__m256; 4], __m256)> {
        if LINEAR {
            let (texels, parts) = self.around(self.between(u, v));
            if OPAQUE {
                return Some((mix::<MASK, OPAQUE>(texels, parts), wanted));
            }
            let any = any(texels);
            let alpha = _mm256_and_si256(any, _mm256_set1_epi32(ALPHA));
            let clear = _mm256_cmpeq_epi32(alpha, _mm256_setzero_si256());
            let seen = _mm256_andnot_ps(_mm256_castsi256_ps(clear), wanted);
            if _mm256_movemask_ps(seen) == 0 {
                return None;
            }
            return Some((mix::<MASK, OPAQUE>(texels, parts), seen));
        }
        let at = |value: __m256, axis: usize| {
            let size = _mm256_set1_ps(self.size[axis] as f32);
            self.inside(
                _mm256_cvttps_epi32(_mm256_mul_ps(self.wrap(value), size)),
                axis,
            )
        };
        let row = _mm256_mullo_epi32(at(v, 1), _mm256_set1_epi32(self.size[0]));
        // SAFETY: `inside` gave columns and rows of the picture.
        let texels = unsafe { self.gather(0, _mm256_add_epi32(row, at(u, 0))) };
        let mut colors = [_mm256_set1_ps(1.0); 4];
        for (i, color) in colors.iter_mut().enumerate() {
            if !(if i == 3 { OPAQUE } else { MASK }) {
                *color = channel(texels, i);
            }
        }
        Some((colors, wanted))
    }

    /// How many texels from `column` on have the bits of `texel` under `bits`
    /// in all of `rows`. Looks no further than `end`, rounded up to eight texels.
    ///
    /// # Safety
    /// `rows` have to be in the picture.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn alike(
        &self,
        rows: std::ops::RangeInclusive<usize>,
        column: usize,
        end: usize,
        texel: i32,
        bits: i32,
    ) -> usize {
        let width = self.size[0] as usize;
        let (texel, bits) = (_mm256_set1_epi32(texel), _mm256_set1_epi32(bits));
        let mut from = column;
        while from < end.min(width) {
            // The last texels of a row are read again with those before them.
            let load = if from + LANES <= width {
                from
            } else if width >= LANES {
                width - LANES
            } else {
                break;
            };
            let mut other = _mm256_setzero_si256();
            for row in rows.clone() {
                // SAFETY: the caller chose rows of the picture, and the columns
                // end at its width.
                let texels = unsafe { self.texels(row * width + load) };
                other = _mm256_or_si256(other, _mm256_xor_si256(texels, texel));
            }
            let same = _mm256_cmpeq_epi32(_mm256_and_si256(other, bits), _mm256_setzero_si256());
            let other = !_mm256_movemask_ps(_mm256_castsi256_ps(same)) as u32 & 255;
            let other = other >> (from - load);
            if other != 0 {
                return from + other.trailing_zeros() as usize - column;
            }
            from = load + LANES;
        }
        from.max(column) - column
    }
}

/// The alpha bits of a texel.
const ALPHA: i32 = 0xff00_0000_u32 as i32;

#[inline]
#[target_feature(enable = "avx2,fma")]
fn any(texels: [__m256i; 4]) -> __m256i {
    _mm256_or_si256(
        _mm256_or_si256(texels[0], texels[1]),
        _mm256_or_si256(texels[2], texels[3]),
    )
}

/// One channel of eight texels.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn channel(texels: __m256i, channel: usize) -> __m256 {
    let low = _mm256_set1_epi32(255);
    let byte = match channel {
        0 => _mm256_and_si256(texels, low),
        1 => _mm256_and_si256(_mm256_srli_epi32::<8>(texels), low),
        2 => _mm256_and_si256(_mm256_srli_epi32::<16>(texels), low),
        _ => _mm256_srli_epi32::<24>(texels),
    };
    _mm256_mul_ps(_mm256_cvtepi32_ps(byte), _mm256_set1_ps(U8_TO_F32))
}

/// Mixes the four texels around each pixel. Channels that a mask or an opaque
/// picture does not have are 1.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn mix<const MASK: bool, const OPAQUE: bool>(
    texels: [__m256i; 4],
    [right, lower]: [__m256; 2],
) -> [__m256; 4] {
    let lerp = |a: __m256, b: __m256, t: __m256| _mm256_fmadd_ps(_mm256_sub_ps(b, a), t, a);
    let mixed = |i: usize| {
        let top = lerp(channel(texels[0], i), channel(texels[1], i), right);
        let bottom = lerp(channel(texels[2], i), channel(texels[3], i), right);
        lerp(top, bottom, lower)
    };
    let mut colors = [_mm256_set1_ps(1.0); 4];
    if !OPAQUE {
        colors[3] = mixed(3);
        // Shapes often have one color, and only their alpha changes. Mixing a
        // value with itself gives that value.
        let other = _mm256_or_si256(
            _mm256_or_si256(
                _mm256_xor_si256(texels[0], texels[1]),
                _mm256_xor_si256(texels[0], texels[2]),
            ),
            _mm256_xor_si256(texels[0], texels[3]),
        );
        if !MASK && _mm256_testz_si256(other, _mm256_set1_epi32(!ALPHA)) != 0 {
            for (i, color) in colors.iter_mut().enumerate().take(3) {
                *color = channel(texels[0], i);
            }
            return colors;
        }
    }
    if !MASK {
        for (i, color) in colors.iter_mut().enumerate().take(3) {
            *color = mixed(i);
        }
    }
    colors
}

/// Whole blocks of a row that lie in one triangle.
#[derive(Clone, Copy)]
struct Run<'a> {
    triangle: &'a Triangle,
    /// What [`Triangle::row`] gave for the row.
    row: [f32; 2],
    /// The first column, and the index of its pixel.
    start: i32,
    index: usize,
}

impl Run<'_> {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn weights(&self, block: usize) -> [__m256; 3] {
        let start = _mm256_set1_ps((self.start + (block * LANES) as i32) as f32);
        self.triangle
            .weights(self.row, _mm256_add_ps(start, centers()))
    }
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn centers() -> __m256 {
    _mm256_setr_ps(0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5)
}

/// Gives the pixels of a triangle or a quad their colors.
trait Paint {
    /// The colors at the weights of the covered pixels, and which of them to draw.
    unsafe fn paint<const SIDE: u8>(
        &mut self,
        index: usize,
        w: [__m256; 3],
        second: __m256,
        covered: __m256,
    ) -> Option<([__m256; 4], __m256)>;

    /// Draws the blocks of a run.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn run<const SIDE: u8>(&mut self, blocks: &mut [Block], run: Run<'_>, ink: Ink) {
        let all = _mm256_castsi256_ps(_mm256_set1_epi32(-1));
        for (block, place) in blocks.iter_mut().enumerate() {
            // SAFETY: this has the same features.
            unsafe {
                let w = run.weights(block);
                let index = run.index + block * LANES;
                if let Some((colors, drawn)) = self.paint::<SIDE>(index, w, all, all)
                    && ink.mode != BlendMode::NoEffect
                {
                    ink.put(place, colors, drawn);
                }
            }
        }
    }
}

/// How colors get into an attachment. `solid` colors replace what is there.
#[derive(Clone, Copy)]
struct Ink {
    mode: BlendMode,
    solid: bool,
}

impl Ink {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn put(self, place: &mut Block, colors: [__m256; 4], drawn: __m256) {
        let old = load(place);
        let new = if self.solid {
            pack(colors)
        } else {
            blend(old, colors, self.mode)
        };
        store(
            place,
            _mm256_blendv_epi8(old, new, _mm256_castps_si256(drawn)),
        );
    }

    /// Gives whole blocks one color.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn cover(self, blocks: &mut [Block], color: [f32; 4]) {
        let colors = [
            _mm256_set1_ps(color[0]),
            _mm256_set1_ps(color[1]),
            _mm256_set1_ps(color[2]),
            _mm256_set1_ps(color[3]),
        ];
        if self.solid || (self.mode == BlendMode::Alpha && color[3] >= 1.0) {
            let new = pack(colors);
            for block in blocks {
                store(block, new);
            }
            return;
        }
        // What is there is often the same over many pixels.
        let Some(first) = blocks.first() else {
            return;
        };
        let mut old = load(first);
        let mut new = blend(old, colors, self.mode);
        for block in blocks {
            let next = load(block);
            let other = _mm256_xor_si256(next, old);
            if _mm256_testz_si256(other, other) == 0 {
                old = next;
                new = blend(old, colors, self.mode);
            }
            store(block, new);
        }
    }
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn load(block: &Block) -> __m256i {
    // SAFETY: a block is as large as the vector.
    unsafe { _mm256_loadu_si256(block.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn store_columns(columns: &mut [i32; LANES], values: __m256i) {
    // SAFETY: the array is as large as the vector.
    unsafe { _mm256_storeu_si256(columns.as_mut_ptr().cast(), values) }
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn load_depth(block: &[f32; LANES]) -> __m256 {
    // SAFETY: a block is as large as the vector.
    unsafe { _mm256_loadu_ps(block.as_ptr()) }
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn store_depth(block: &mut [f32; LANES], depths: __m256) {
    // SAFETY: a block is as large as the vector.
    unsafe { _mm256_storeu_ps(block.as_mut_ptr(), depths) }
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn store(block: &mut Block, pixels: __m256i) {
    // SAFETY: a block is as large as the vector.
    unsafe { _mm256_storeu_si256(block.as_mut_ptr().cast(), pixels) }
}

/// The bytes that `pack_rgba` gives for colors in range.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn pack([r, g, b, a]: [__m256; 4]) -> __m256i {
    let byte = |value: __m256| {
        let scaled = _mm256_fmadd_ps(value, _mm256_set1_ps(255.0), _mm256_set1_ps(0.5));
        _mm256_cvttps_epi32(scaled)
    };
    let blue_green = _mm256_packs_epi32(byte(b), byte(g));
    let red_alpha = _mm256_packs_epi32(byte(r), byte(a));
    let planes = _mm256_packus_epi16(blue_green, red_alpha);
    let words = _mm256_setr_epi8(
        0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15, 0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10,
        14, 3, 7, 11, 15,
    );
    _mm256_shuffle_epi8(planes, words)
}

/// Blends like `byte_writer`.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn blend(words: __m256i, colors: [__m256; 4], mode: BlendMode) -> __m256i {
    let one = _mm256_set1_ps(1.0);
    let low = _mm256_set1_epi32(255);
    let unit = |byte: __m256i| _mm256_mul_ps(_mm256_cvtepi32_ps(byte), _mm256_set1_ps(U8_TO_F32));
    let old = [
        unit(_mm256_and_si256(_mm256_srli_epi32::<16>(words), low)),
        unit(_mm256_and_si256(_mm256_srli_epi32::<8>(words), low)),
        unit(_mm256_and_si256(words, low)),
        unit(_mm256_srli_epi32::<24>(words)),
    ];
    let mut new = colors;
    for color in &mut new {
        *color = _mm256_min_ps(_mm256_max_ps(*color, _mm256_setzero_ps()), one);
    }
    let alpha = new[3];
    let rest = _mm256_sub_ps(one, alpha);
    let mut out = old;
    for i in 0..3 {
        out[i] = match mode {
            BlendMode::NoEffect => old[i],
            BlendMode::Alpha => _mm256_fmadd_ps(new[i], alpha, _mm256_mul_ps(old[i], rest)),
            BlendMode::Add => _mm256_fmadd_ps(new[i], alpha, old[i]),
            BlendMode::Multiply => _mm256_mul_ps(new[i], old[i]),
            BlendMode::Subtract => _mm256_fmsub_ps(old[i], rest, _mm256_mul_ps(new[i], alpha)),
        };
    }
    out[3] = if mode == BlendMode::Subtract {
        _mm256_fmsub_ps(old[3], rest, alpha)
    } else {
        _mm256_add_ps(alpha, _mm256_mul_ps(old[3], rest))
    };
    pack(out)
}

/// Goes through the pixels within `bounds`.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn fill<const QUAD: bool>(
    target: Target<'_>,
    bounds: Bounds,
    triangles: &[Triangle; 2],
    ink: Ink,
    paint: &mut impl Paint,
) {
    let (min_x, max_x, min_y, max_y, first_row) = bounds;
    let Target { words, width } = target;
    let split = QUAD && max_x - min_x >= WIDE - 1 && upright(triangles);
    let blocks = (max_x - min_x + 1) / LANES as i32;
    let narrow = max_x - min_x < 2 * LANES as i32;
    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let start = (y - first_row) as usize * width;
        let rows = [triangles[0].row(py), triangles[1].row(py)];
        let mut x = min_x;
        if narrow
            && y + AHEAD <= max_y
            && let Some(ahead) = words.get(start + min_x as usize + AHEAD as usize * width)
        {
            _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(ahead).cast());
        }
        // SAFETY: this has the same features.
        unsafe {
            if split {
                // The pixels next to the diagonal are left to the loop that
                // tests each one.
                let [_, [from, _]] = triangles[0].from;
                let cross = from - rows[0][1] / triangles[0].along[1][1] - 0.5 - min_x as f32;
                let cross = cross.clamp(-16.0, (max_x - min_x) as f32 + 16.0).floor() as i32;
                let left = ((cross - 1) >> 3).clamp(0, blocks);
                let right = ((cross + 9) >> 3).clamp(left, blocks);
                for (from, to) in [(0, left), (right, blocks)] {
                    let [from, to] = [from, to].map(|block| min_x + block * LANES as i32);
                    let run = |side: usize| Run {
                        triangle: &triangles[side],
                        row: rows[side],
                        start: from,
                        index: start + from as usize,
                    };
                    let Some(side) = side(triangles, rows, from, to) else {
                        continue;
                    };
                    tested::<QUAD>(words, start, x, from - 1, triangles, rows, ink, paint);
                    let pixels = &mut words[start + from as usize..start + to as usize];
                    let blocks = pixels.as_chunks_mut::<LANES>().0;
                    if side == 0 {
                        paint.run::<FIRST>(blocks, run(0), ink);
                    } else {
                        paint.run::<SECOND>(blocks, run(1), ink);
                    }
                    x = to;
                }
            }
            tested::<QUAD>(words, start, x, max_x, triangles, rows, ink, paint);
        }
    }
}

/// Whether the triangles are the halves of an upright rectangle.
fn upright([first, second]: &[Triangle; 2]) -> bool {
    let ([one, back], [two, three]) = (first.along, second.along);
    let halves = |x: usize, y: usize| {
        one[x] == 0.0 && two[y] == 0.0 && three[x] == 0.0 && back[y] == -one[y] && back[x] == two[x]
    };
    halves(0, 1) || halves(1, 0)
}

/// Which triangle has all of the pixels in `from..to`, if the other has none.
///
/// As computed, the first two weights only rise or only fall along a row, and
/// so does the last one if either of them stays the same. So what holds at both
/// ends holds in between. In an upright rectangle that leaves out one weight,
/// the last of a first triangle that starts with a horizontal edge. It stays the
/// same along a row but for rounding, which is far below the margin.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn side(triangles: &[Triangle; 2], rows: [[f32; 2]; 2], from: i32, to: i32) -> Option<usize> {
    const MARGIN: f32 = 1.0 / 65_536.0;
    if from >= to {
        return None;
    }
    let ends = [from as f32 + 0.5, to as f32 - 0.5];
    let at = |side: usize, end: usize| triangles[side].weights_at(rows[side], ends[end]);
    let first = [at(0, 0), at(0, 1)];
    let second = [at(1, 0), at(1, 1)];
    let inside = |[a, b]: [[f32; 3]; 2]| a.into_iter().chain(b).all(|weight| weight > MARGIN);
    if inside(first) && second[0][2] < 0.0 && second[1][2] < 0.0 {
        Some(0)
    } else if inside(second) && first[0][1] < 0.0 && first[1][1] < 0.0 {
        Some(1)
    } else {
        None
    }
}

/// Draws the covered pixels from column `x` to `max_x` of the row that starts at `start`.
#[allow(clippy::too_many_arguments)]
#[inline]
#[target_feature(enable = "avx2,fma")]
fn tested<const QUAD: bool>(
    words: &mut [u32],
    start: usize,
    mut x: i32,
    max_x: i32,
    triangles: &[Triangle; 2],
    rows: [[f32; 2]; 2],
    ink: Ink,
    paint: &mut impl Paint,
) {
    let lanes = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
    while x <= max_x {
        let index = start + x as usize;
        // Step back and leave the pixels before `x` alone close to the end of
        // the attachment, or where that saves a cache line.
        let mut back = (index + LANES).saturating_sub(words.len());
        let line = (words.as_ptr().addr() / size_of::<u32>() + index) % (2 * LANES);
        let over = line.saturating_sub(LANES);
        if over + ((max_x - x) as usize) < LANES {
            back = back.max(over.min(index));
        }
        let index = index - back;
        let column = x - back as i32;
        let left = max_x - column;
        x = column + LANES as i32;
        let px = _mm256_add_ps(_mm256_set1_ps(column as f32), centers());
        let Some(place) = words[index..].first_chunk_mut::<LANES>() else {
            return;
        };
        // SAFETY: this has the same features.
        unsafe {
            let (mut w, mut covered) = triangles[0].weigh(rows[0], px);
            let (mut other, mut second) = (w, _mm256_setzero_ps());
            if QUAD {
                (other, second) = triangles[1].weigh(rows[1], px);
            }
            if back > 0 || left < LANES as i32 - 1 {
                let first = _mm256_set1_epi32(back as i32 - 1);
                let end = _mm256_set1_epi32(left + 1);
                let inside = _mm256_castsi256_ps(_mm256_and_si256(
                    _mm256_cmpgt_epi32(lanes, first),
                    _mm256_cmpgt_epi32(end, lanes),
                ));
                covered = _mm256_and_ps(covered, inside);
                second = _mm256_and_ps(second, inside);
            }
            // Rounding can put a pixel in both triangles. Then one is drawn
            // after the other.
            let mut again = QUAD && _mm256_testz_ps(covered, second) == 0;
            let after = second;
            if again {
                second = _mm256_setzero_ps();
            } else if QUAD {
                for i in 0..3 {
                    w[i] = _mm256_blendv_ps(w[i], other[i], second);
                }
                covered = _mm256_or_ps(covered, second);
            }
            loop {
                if _mm256_movemask_ps(covered) != 0 {
                    let painted = if QUAD {
                        paint.paint::<EITHER>(index, w, second, covered)
                    } else {
                        paint.paint::<FIRST>(index, w, second, covered)
                    };
                    if let Some((colors, drawn)) = painted
                        && ink.mode != BlendMode::NoEffect
                    {
                        ink.put(place, colors, drawn);
                    }
                }
                if !again {
                    break;
                }
                again = false;
                (w, second, covered) = (other, after, after);
            }
        }
    }
}

/// The same color everywhere.
struct Flat([f32; 4]);

impl Paint for Flat {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn paint<const SIDE: u8>(
        &mut self,
        _index: usize,
        _w: [__m256; 3],
        _second: __m256,
        covered: __m256,
    ) -> Option<([__m256; 4], __m256)> {
        let [r, g, b, a] = self.0;
        let colors = [
            _mm256_set1_ps(r),
            _mm256_set1_ps(g),
            _mm256_set1_ps(b),
            _mm256_set1_ps(a),
        ];
        Some((colors, covered))
    }

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn run<const SIDE: u8>(&mut self, blocks: &mut [Block], _run: Run<'_>, ink: Ink) {
        ink.cover(blocks, self.0);
    }
}

/// A tinted texture, as `shade_sprite_pixel` draws it.
struct Sprite<'a, const LINEAR: bool, const MASK: bool, const OPAQUE: bool> {
    picture: &'a Picture<'a>,
    uv: [Corners; 2],
    tint: [f32; 4],
    multiply: bool,
    /// How many texels a pixel is wide, or 0 if they are not in line.
    step: f32,
    /// More than the texel positions of a row can be off.
    margin: f32,
}

impl<const LINEAR: bool, const MASK: bool, const OPAQUE: bool> Sprite<'_, LINEAR, MASK, OPAQUE> {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn tinted(&self, mut colors: [__m256; 4]) -> [__m256; 4] {
        for (i, (color, tint)) in colors.iter_mut().zip(self.tint).enumerate() {
            let tint = _mm256_set1_ps(tint);
            let plain = if i == 3 { OPAQUE } else { MASK };
            *color = if plain {
                tint
            } else {
                _mm256_mul_ps(*color, tint)
            };
        }
        colors
    }

    /// How many of the next blocks take nothing but texels that look like
    /// `texel`. `x` and `y` are the texel positions of the pixel before them.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn ahead(&self, x: f32, y: f32, blocks: usize, texel: i32, bits: i32) -> usize {
        let Self {
            picture,
            step,
            margin,
            ..
        } = self;
        if blocks == 0 || *step <= 0.0 || x < *margin {
            return 0;
        }
        let last = picture.size[1] - 1;
        let mut top = (y - margin).floor() as i32;
        let mut bottom = (y + margin).floor() as i32 + 1;
        if picture.repeat {
            if top < 0 || bottom > last {
                return 0;
            }
        } else {
            (top, bottom) = (top.clamp(0, last), bottom.clamp(0, last));
        }
        let column = (x - margin) as usize;
        let end = ((blocks * LANES) as f32).mul_add(*step, x) + 3.0;
        // SAFETY: `top` and `bottom` are rows of the picture.
        let alike = unsafe {
            let rows = top as usize..=bottom as usize;
            picture.alike(rows, column, end as usize, texel, bits)
        };
        // The texel to the right of a position counts as well.
        let room = (column + alike) as f32 - 1.0 - margin - x;
        ((room / step) as usize / LANES).min(blocks)
    }
}

impl<const LINEAR: bool, const MASK: bool, const OPAQUE: bool> Paint
    for Sprite<'_, LINEAR, MASK, OPAQUE>
{
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn paint<const SIDE: u8>(
        &mut self,
        _index: usize,
        w: [__m256; 3],
        second: __m256,
        covered: __m256,
    ) -> Option<([__m256; 4], __m256)> {
        let (u, v) = (
            self.uv[0].at::<SIDE>(w, second),
            self.uv[1].at::<SIDE>(w, second),
        );
        let sampled = self.picture.sample::<LINEAR, MASK, OPAQUE>(u, v, covered);
        // A mask that multiplies also draws where it is transparent.
        let (colors, seen) = match sampled {
            Some(sampled) => sampled,
            None if MASK && self.multiply => ([_mm256_setzero_ps(); 4], covered),
            None => return None,
        };
        let colors = self.tinted(colors);
        let drawn = if self.multiply {
            if MASK { covered } else { seen }
        } else {
            let clear = _mm256_cmp_ps::<_CMP_EQ_OQ>(colors[3], _mm256_setzero_ps());
            _mm256_andnot_ps(clear, covered)
        };
        Some((colors, drawn))
    }

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn run<const SIDE: u8>(&mut self, blocks: &mut [Block], run: Run<'_>, ink: Ink) {
        let all = _mm256_castsi256_ps(_mm256_set1_epi32(-1));
        let mut block = 0;
        while let [place, ahead @ ..] = &mut blocks[block..] {
            let w = run.weights(block);
            if !LINEAR {
                // SAFETY: this has the same features.
                let painted = unsafe { self.paint::<SIDE>(0, w, all, all) };
                if let Some((colors, drawn)) = painted {
                    ink.put(place, colors, drawn);
                }
                block += 1;
                continue;
            }
            let (u, v) = (self.uv[0].at::<SIDE>(w, all), self.uv[1].at::<SIDE>(w, all));
            let position = self.picture.between(u, v);
            let (texels, parts) = self.picture.around(position);
            let any = any(texels);
            let clear = !OPAQUE && _mm256_testz_si256(any, _mm256_set1_epi32(ALPHA)) != 0;
            let bits = match (clear || MASK, OPAQUE) {
                (true, _) => ALPHA,
                (false, true) => !ALPHA,
                (false, false) => !0,
            };
            let texel = _mm256_broadcastd_epi32(_mm256_castsi256_si128(texels[0]));
            let other = _mm256_or_si256(
                _mm256_or_si256(
                    _mm256_xor_si256(texels[0], texel),
                    _mm256_xor_si256(texels[1], texel),
                ),
                _mm256_or_si256(
                    _mm256_xor_si256(texels[2], texel),
                    _mm256_xor_si256(texels[3], texel),
                ),
            );
            if clear || _mm256_testz_si256(other, _mm256_set1_epi32(bits)) != 0 {
                // The same color in the whole block, and maybe beyond it.
                let last = |value: __m256| {
                    let high = _mm256_extractf128_ps::<1>(value);
                    _mm_cvtss_f32(_mm_shuffle_ps::<3>(high, high))
                };
                let texel = _mm256_cvtsi256_si32(texel);
                let [x, y] = position.map(last);
                let alike = 1 + self.ahead(x, y, ahead.len(), texel, bits);
                let color: [f32; 4] = std::array::from_fn(|i| {
                    let plain = if i == 3 { OPAQUE } else { MASK };
                    let byte = f32::from(texel.to_le_bytes()[i]) * U8_TO_F32;
                    if plain {
                        self.tint[i]
                    } else {
                        byte * self.tint[i]
                    }
                });
                let hidden = if self.multiply {
                    clear && !MASK
                } else {
                    color[3] == 0.0
                };
                if !hidden {
                    ink.cover(&mut blocks[block..block + alike], color);
                }
                block += alike;
                continue;
            }
            block += 1;
            let colors = self.tinted(mix::<MASK, OPAQUE>(texels, parts));
            let drawn = if self.multiply {
                if MASK || OPAQUE {
                    all
                } else {
                    let alpha = _mm256_and_si256(any, _mm256_set1_epi32(ALPHA));
                    let clear = _mm256_cmpeq_epi32(alpha, _mm256_setzero_si256());
                    _mm256_xor_ps(_mm256_castsi256_ps(clear), all)
                }
            } else {
                _mm256_cmp_ps::<_CMP_NEQ_UQ>(colors[3], _mm256_setzero_ps())
            };
            ink.put(place, colors, drawn);
        }
    }
}

/// A mesh triangle with a color at each corner.
struct Colored {
    color: [Corners; 4],
    multiply: bool,
}

impl Paint for Colored {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn paint<const SIDE: u8>(
        &mut self,
        _index: usize,
        w: [__m256; 3],
        second: __m256,
        covered: __m256,
    ) -> Option<([__m256; 4], __m256)> {
        let mut colors = [_mm256_setzero_ps(); 4];
        for (color, corners) in colors.iter_mut().zip(&self.color) {
            *color = corners.at::<SIDE>(w, second);
        }
        let drawn = if self.multiply {
            covered
        } else {
            let clear = _mm256_cmp_ps::<_CMP_EQ_OQ>(colors[3], _mm256_setzero_ps());
            _mm256_andnot_ps(clear, covered)
        };
        Some((colors, drawn))
    }
}

/// The corners of a mesh triangle, or of the two triangles of a quad.
#[derive(Clone, Copy)]
struct Halves<'a> {
    first: &'a [ScreenVertexTexColor; 3],
    second: &'a [ScreenVertexTexColor; 3],
}

impl Halves<'_> {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn at<const SIDE: u8>(
        self,
        value: impl Fn(&ScreenVertexTexColor) -> f32,
        w: [__m256; 3],
        second: __m256,
    ) -> __m256 {
        interpolate::<SIDE>(
            |i| value(&self.first[i]),
            |i| value(&self.second[i]),
            w,
            second,
        )
    }
}

/// Mesh triangles with a texture and a color at each corner. With `EVEN` all
/// corners have the same color.
struct Textured<'a, 'd, const LINEAR: bool, const MASK: bool, const OPAQUE: bool, const EVEN: bool>
{
    picture: &'a Picture<'a>,
    corners: Halves<'a>,
    /// Whether some depth may be out of range.
    clip: bool,
    depth: &'d mut DepthRows<'a>,
}

impl<const LINEAR: bool, const MASK: bool, const OPAQUE: bool, const EVEN: bool> Paint
    for Textured<'_, '_, LINEAR, MASK, OPAQUE, EVEN>
{
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn paint<const SIDE: u8>(
        &mut self,
        index: usize,
        w: [__m256; 3],
        second: __m256,
        covered: __m256,
    ) -> Option<([__m256; 4], __m256)> {
        let corners = self.corners;
        let (mut colors, seen) = if MASK && OPAQUE {
            ([_mm256_set1_ps(1.0); 4], covered)
        } else {
            let u = corners.at::<SIDE>(|v| v.u, w, second);
            let v = corners.at::<SIDE>(|v| v.v, w, second);
            self.picture.sample::<LINEAR, MASK, OPAQUE>(u, v, covered)?
        };
        let corner = |i: usize| {
            if EVEN {
                corners.at::<FIRST>(|v| v.color[i], w, second)
            } else {
                corners.at::<SIDE>(|v| v.color[i], w, second)
            }
        };
        let alpha = if OPAQUE {
            corner(3)
        } else {
            _mm256_mul_ps(colors[3], corner(3))
        };
        let least = _mm256_set1_ps(1.0 / 256.0);
        let mut drawn = _mm256_and_ps(seen, _mm256_cmp_ps::<_CMP_GT_OQ>(alpha, least));
        let tested = !self.depth.pixels.is_empty();
        if self.clip || tested {
            let z = corners.at::<SIDE>(|v| v.z, w, second);
            let near = _mm256_cmp_ps::<_CMP_GE_OQ>(z, _mm256_setzero_ps());
            let far = _mm256_cmp_ps::<_CMP_LE_OQ>(z, _mm256_set1_ps(1.0));
            drawn = _mm256_and_ps(drawn, _mm256_and_ps(near, far));
            if tested {
                let place = self.depth.pixels[index..].first_chunk_mut::<LANES>()?;
                let stored = load_depth(place);
                if self.depth.mode.tests() {
                    let passes = if self.depth.mode.on_fail() {
                        _mm256_cmp_ps::<_CMP_NLE_UQ>(z, stored)
                    } else {
                        _mm256_cmp_ps::<_CMP_NGT_UQ>(z, stored)
                    };
                    drawn = _mm256_and_ps(drawn, passes);
                }
                if self.depth.mode.writes() {
                    let new = _mm256_blendv_ps(stored, z, drawn);
                    store_depth(place, new);
                }
            }
        }
        if _mm256_movemask_ps(drawn) == 0 {
            return None;
        }
        for (i, color) in colors.iter_mut().enumerate().take(3) {
            *color = if MASK {
                corner(i)
            } else {
                _mm256_mul_ps(*color, corner(i))
            };
        }
        colors[3] = alpha;
        Some((colors, drawn))
    }
}

/// Whether blocks pay off for a sprite. One color pays off in a single column.
#[inline]
pub(super) fn worth_for_sprite(
    vertices: &[ScreenVertex; 4],
    inv_denom: f32,
    image: Texels<'_>,
) -> bool {
    // The denominator is the area of the parallelogram that a triangle halves.
    inv_denom.abs() <= 1.0 / MIN_SPRITE[1]
        && ((vertices[2].x - vertices[0].x).abs() >= MIN_SPRITE[0] || image.bytes.len() == 4)
}

/// Draws a sprite unless its input needs the scalar loop. Tells whether it did.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(super) fn sprite(
    words: &mut [u32],
    size: [usize; 2],
    stripe: [usize; 2],
    vertices: &[ScreenVertex; 4],
    inv_denom: [Option<f32>; 2],
    tint: [f32; 4],
    [mask, opaque]: [bool; 2],
    mode: BlendMode,
    image: Texels<'_>,
    sampler: SamplerDesc,
) -> bool {
    if !available() {
        return false;
    }
    let bounds = |[a, b, c]: [usize; 3]| {
        let [a, b, c] = [vertices[a], vertices[b], vertices[c]];
        raster_bounds(
            a.x.min(b.x).min(c.x),
            a.x.max(b.x).max(c.x),
            a.y.min(b.y).min(c.y),
            a.y.max(b.y).max(c.y),
            size[0],
            size[1],
            stripe[0],
            stripe[1],
        )
    };
    let corners = [[0, 1, 2], [0, 2, 3]];
    let parts: [Option<(Bounds, f32)>; 2] =
        std::array::from_fn(|i| Some((bounds(corners[i])?, inv_denom[i]?)));
    if !bounded(vertices.iter().flat_map(|v| [v.x, v.y, v.u, v.v])) || !bounded(tint) {
        return false;
    }
    let Some(picture) = Picture::new(image, sampler.wrap) else {
        return false;
    };
    let linear = sampler.filter == SamplerFilter::Linear;
    let multiply = mode == BlendMode::Multiply;
    if mode == BlendMode::NoEffect {
        return true;
    }
    // One texel, or a mask without holes, gives the same color everywhere.
    let flat = picture.texels.len() == 1 || (mask && opaque);
    let flat = if flat {
        let texel = picture.texels[0].map(|byte| f32::from(byte) * U8_TO_F32);
        let alpha = if opaque { 1.0 } else { texel[3] } * tint[3];
        let hidden = if mask || !linear {
            false
        } else {
            !opaque && texel[3] == 0.0
        };
        if hidden || (alpha == 0.0 && !multiply) {
            return true;
        }
        let color = |i: usize| if mask { tint[i] } else { texel[i] * tint[i] };
        Some([color(0), color(1), color(2), alpha])
    } else if opaque && tint[3] == 0.0 && !multiply {
        return true;
    } else {
        None
    };
    let solid = mode == BlendMode::Alpha
        && match flat {
            Some(color) => color[3] >= 1.0,
            None => opaque && tint[3] >= 1.0,
        };
    if parts
        .iter()
        .flatten()
        .any(|&(bounds, _)| Target::new(words, size[0], bounds).is_none())
    {
        return false;
    }
    let ink = Ink { mode, solid };
    let uv = [vertices.map(|v| v.u), vertices.map(|v| v.v)];
    let in_line = uv[0][0] == uv[0][3]
        && uv[0][1] == uv[0][2]
        && uv[1][0] == uv[1][1]
        && uv[1][2] == uv[1][3];
    let texels = uv[0][0].abs().max(uv[0][1].abs()) * picture.size[0] as f32;
    let lines = uv[1][0].abs().max(uv[1][2].abs()) * picture.size[1] as f32;
    let margin = 1e-5_f32.mul_add(texels.max(lines), 1.0 / 16.0);
    let step = if in_line && margin < 0.5 {
        (uv[0][1] - uv[0][0]) / (vertices[1].x - vertices[0].x) * picture.size[0] as f32
    } else {
        0.0
    };
    let mut draw = |quad: bool, bounds: Bounds, corners: [[usize; 3]; 2], inv_denom: [f32; 2]| {
        let Some(target) = Target::new(words, size[0], bounds) else {
            return;
        };
        let triangle = |i: usize| {
            let at = corners[i].map(|corner| [vertices[corner].x, vertices[corner].y]);
            // SAFETY: `available` found AVX2 and FMA.
            unsafe { Triangle::new(at, inv_denom[i]) }
        };
        let triangles = [triangle(0), triangle(1)];
        // SAFETY: as above.
        unsafe {
            if let Some(color) = flat {
                let mut paint = Flat(color);
                let fill = if quad {
                    fill_flat::<true>
                } else {
                    fill_flat::<false>
                };
                fill(target, bounds, &triangles, ink, &mut paint);
                return;
            }
            let uv = uv.map(|uv| {
                if quad {
                    Corners::quad(uv)
                } else {
                    Corners::one(corners[0].map(|corner| uv[corner]))
                }
            });
            macro_rules! paint {
                ($linear:literal, $mask:literal, $opaque:literal) => {{
                    let picture = &picture;
                    let mut paint = Sprite::<$linear, $mask, $opaque> {
                        picture,
                        uv,
                        tint,
                        multiply,
                        step,
                        margin,
                    };
                    let fill = if quad {
                        fill_sprite::<true, $linear, $mask, $opaque>
                    } else {
                        fill_sprite::<false, $linear, $mask, $opaque>
                    };
                    fill(target, bounds, &triangles, ink, &mut paint)
                }};
            }
            match (linear, mask, opaque) {
                (true, false, false) => paint!(true, false, false),
                (true, false, true) => paint!(true, false, true),
                (true, true, _) => paint!(true, true, false),
                (false, false, false) => paint!(false, false, false),
                (false, false, true) => paint!(false, false, true),
                (false, true, _) => paint!(false, true, false),
            }
        }
    };
    match parts {
        [Some((first, a)), Some((second, b))] if first == second => {
            draw(true, first, corners, [a, b]);
        }
        _ => {
            for (part, corners) in parts.into_iter().zip(corners) {
                if let Some((bounds, inv_denom)) = part {
                    draw(false, bounds, [corners; 2], [inv_denom; 2]);
                }
            }
        }
    }
    true
}

#[target_feature(enable = "avx2,fma")]
fn fill_flat<const QUAD: bool>(
    target: Target<'_>,
    bounds: Bounds,
    triangles: &[Triangle; 2],
    ink: Ink,
    paint: &mut Flat,
) {
    fill::<QUAD>(target, bounds, triangles, ink, paint)
}

#[target_feature(enable = "avx2,fma")]
fn fill_sprite<const QUAD: bool, const LINEAR: bool, const MASK: bool, const OPAQUE: bool>(
    target: Target<'_>,
    bounds: Bounds,
    triangles: &[Triangle; 2],
    ink: Ink,
    paint: &mut Sprite<'_, LINEAR, MASK, OPAQUE>,
) {
    fill::<QUAD>(target, bounds, triangles, ink, paint)
}

/// Draws a triangle with colored corners unless it needs the scalar loop.
pub(super) fn colored(
    words: &mut [u32],
    width: usize,
    bounds: Bounds,
    vertices: &[ScreenVertexColor; 3],
    inv_denom: f32,
    mode: BlendMode,
) -> bool {
    if !available() {
        return false;
    }
    let Some(target) = Target::new(words, width, bounds) else {
        return false;
    };
    // SAFETY: `available` found AVX2 and FMA.
    unsafe { fill_colored(target, bounds, vertices, inv_denom, mode) }
}

#[target_feature(enable = "avx2,fma")]
fn fill_colored(
    target: Target<'_>,
    bounds: Bounds,
    vertices: &[ScreenVertexColor; 3],
    inv_denom: f32,
    mode: BlendMode,
) -> bool {
    let mut fits = true;
    for v in vertices {
        fits &= bounded([v.x, v.y]) & bounded(v.color);
    }
    if !fits {
        return false;
    }
    let [a, b, c] = vertices;
    let triangle = Triangle::new([[a.x, a.y], [b.x, b.y], [c.x, c.y]], inv_denom);
    let corners = |i: usize| Corners::one([a.color[i], b.color[i], c.color[i]]);
    let mut paint = Colored {
        color: [corners(0), corners(1), corners(2), corners(3)],
        multiply: mode == BlendMode::Multiply,
    };
    let ink = Ink { mode, solid: false };
    fill::<false>(target, bounds, &[triangle; 2], ink, &mut paint);
    true
}

/// Whether two triangles cover the same box and start at the same corner, as
/// the halves of a quad do.
fn halves_of_quad(
    first: &PreparedTriangle<ScreenVertexTexColor>,
    second: &PreparedTriangle<ScreenVertexTexColor>,
) -> bool {
    let bounds = |setup: RasterSetup| [setup.min_x, setup.max_x, setup.min_y, setup.max_y];
    let corner = |triangle: &PreparedTriangle<ScreenVertexTexColor>| {
        let corner = &triangle.vertices[0];
        [corner.x, corner.y, corner.z, corner.u, corner.v]
    };
    bounds(first.setup) == bounds(second.setup)
        && corner(first) == corner(second)
        && first.vertices[0].color == second.vertices[0].color
}

/// Draws textured mesh triangles up to one that needs the scalar loop, and
/// tells how many. The halves of a quad are drawn together.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(super) fn textured<const LINEAR: bool, const MASK: bool, const OPAQUE: bool>(
    words: &mut [u32],
    width: usize,
    stripe: [usize; 2],
    triangles: &[PreparedTriangle<ScreenVertexTexColor>],
    image: Texels<'_>,
    wrap: SamplerWrap,
    mode: BlendMode,
    depth: &mut DepthRows<'_>,
) -> usize {
    let depth_fits =
        depth.pixels.is_empty() || (!depth.unorm16 && depth.pixels.len() >= words.len());
    if !available() || !depth_fits {
        return 0;
    }
    let Some(picture) = Picture::new(image, wrap) else {
        return 0;
    };
    let mut drawn = 0;
    while let Some(first) = triangles.get(drawn) {
        let Some(bounds) = first.setup.stripe_bounds(stripe[0], stripe[1]) else {
            drawn += 1;
            continue;
        };
        if !worth(bounds, MIN_TEXTURED) {
            break;
        }
        let Some(target) = Target::new(words, width, bounds) else {
            break;
        };
        let second = triangles.get(drawn + 1);
        let second = second.filter(|second| halves_of_quad(first, second));
        // SAFETY: `available` found AVX2 and FMA.
        let done = unsafe {
            fill_mesh::<LINEAR, MASK, OPAQUE>(target, bounds, first, second, &picture, mode, depth)
        };
        if !done {
            break;
        }
        drawn += 1 + usize::from(second.is_some());
    }
    drawn
}

/// Draws a triangle, or the two of a quad, unless they need the scalar loop.
#[target_feature(enable = "avx2,fma")]
fn fill_mesh<const LINEAR: bool, const MASK: bool, const OPAQUE: bool>(
    target: Target<'_>,
    bounds: Bounds,
    first: &PreparedTriangle<ScreenVertexTexColor>,
    second: Option<&PreparedTriangle<ScreenVertexTexColor>>,
    picture: &Picture<'_>,
    mode: BlendMode,
    depth: &mut DepthRows<'_>,
) -> bool {
    let quad = second.is_some();
    let second = second.unwrap_or(first);
    let color = first.vertices[0].color;
    // Weights add up to one but for rounding, so depths next to the ends of the
    // range may leave it.
    let (mut fits, mut clip, mut even) = (true, false, true);
    for v in first.vertices.iter().chain(&second.vertices) {
        fits &= bounded([v.x, v.y, v.z, v.u, v.v]) & bounded(v.color);
        clip |= !(0.001..=0.999).contains(&v.z);
        even &= v.color == color;
    }
    if !fits {
        return false;
    }
    let half = |triangle: &PreparedTriangle<ScreenVertexTexColor>| {
        let [a, b, c] = &triangle.vertices;
        Triangle::new(
            [[a.x, a.y], [b.x, b.y], [c.x, c.y]],
            triangle.setup.inv_denom,
        )
    };
    let halves = [half(first), half(second)];
    let ink = Ink { mode, solid: false };
    let depth = &mut DepthRows {
        pixels: &mut *depth.pixels,
        ..*depth
    };
    macro_rules! paint {
        ($even:literal) => {{
            let mut paint = Textured::<LINEAR, MASK, OPAQUE, $even> {
                picture,
                corners: Halves {
                    first: &first.vertices,
                    second: &second.vertices,
                },
                clip,
                depth,
            };
            if quad {
                fill::<true>(target, bounds, &halves, ink, &mut paint);
            } else {
                fill::<false>(target, bounds, &halves, ink, &mut paint);
            }
        }};
    }
    if even {
        paint!(true);
    } else {
        paint!(false);
    }
    true
}
