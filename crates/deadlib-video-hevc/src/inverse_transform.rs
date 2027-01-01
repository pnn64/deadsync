//! HEVC inverse integer transforms (spec 8.6.4).
//!
//! Implements the inverse 4×4 / 8×8 / 16×16 / 32×32 DCT, the 4×4 luma intra
//! DST, and the DC-only fast paths. Mirrors FFmpeg's `dsp_template.c`
//! `idct_NxN` functions and the underlying butterfly factorization.
//!
//! All transforms operate in-place on a `&mut [i16]` of length `N*N`.
//! The transforms are two-pass (vertical, then horizontal); inside each
//! pass we read a column/row out into a small `i32` buffer, run the 1D
//! inverse transform, scale-and-clip the result, and write back to the
//! same `i16` storage.

/// 32×32 HEVC integer transform matrix (spec 8.6.4.1, FFmpeg `dsp.c`).
/// Each column is a row of the inverse-transform matrix; smaller transforms
/// use a subset of these rows (16-pt = rows 0,2,...,30; 8-pt = rows 0,4,...,28;
/// 4-pt = rows 0,8,16,24).
#[rustfmt::skip]
const TRANSFORM: [[i8; 32]; 32] = [
    [ 64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,
      64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64,  64],
    [ 90,  90,  88,  85,  82,  78,  73,  67,  61,  54,  46,  38,  31,  22,  13,   4,
      -4, -13, -22, -31, -38, -46, -54, -61, -67, -73, -78, -82, -85, -88, -90, -90],
    [ 90,  87,  80,  70,  57,  43,  25,   9,  -9, -25, -43, -57, -70, -80, -87, -90,
     -90, -87, -80, -70, -57, -43, -25,  -9,   9,  25,  43,  57,  70,  80,  87,  90],
    [ 90,  82,  67,  46,  22,  -4, -31, -54, -73, -85, -90, -88, -78, -61, -38, -13,
      13,  38,  61,  78,  88,  90,  85,  73,  54,  31,   4, -22, -46, -67, -82, -90],
    [ 89,  75,  50,  18, -18, -50, -75, -89, -89, -75, -50, -18,  18,  50,  75,  89,
      89,  75,  50,  18, -18, -50, -75, -89, -89, -75, -50, -18,  18,  50,  75,  89],
    [ 88,  67,  31, -13, -54, -82, -90, -78, -46,  -4,  38,  73,  90,  85,  61,  22,
     -22, -61, -85, -90, -73, -38,   4,  46,  78,  90,  82,  54,  13, -31, -67, -88],
    [ 87,  57,   9, -43, -80, -90, -70, -25,  25,  70,  90,  80,  43,  -9, -57, -87,
     -87, -57,  -9,  43,  80,  90,  70,  25, -25, -70, -90, -80, -43,   9,  57,  87],
    [ 85,  46, -13, -67, -90, -73, -22,  38,  82,  88,  54,  -4, -61, -90, -78, -31,
      31,  78,  90,  61,   4, -54, -88, -82, -38,  22,  73,  90,  67,  13, -46, -85],
    [ 83,  36, -36, -83, -83, -36,  36,  83,  83,  36, -36, -83, -83, -36,  36,  83,
      83,  36, -36, -83, -83, -36,  36,  83,  83,  36, -36, -83, -83, -36,  36,  83],
    [ 82,  22, -54, -90, -61,  13,  78,  85,  31, -46, -90, -67,   4,  73,  88,  38,
     -38, -88, -73,  -4,  67,  90,  46, -31, -85, -78, -13,  61,  90,  54, -22, -82],
    [ 80,   9, -70, -87, -25,  57,  90,  43, -43, -90, -57,  25,  87,  70,  -9, -80,
     -80,  -9,  70,  87,  25, -57, -90, -43,  43,  90,  57, -25, -87, -70,   9,  80],
    [ 78,  -4, -82, -73,  13,  85,  67, -22, -88, -61,  31,  90,  54, -38, -90, -46,
      46,  90,  38, -54, -90, -31,  61,  88,  22, -67, -85, -13,  73,  82,   4, -78],
    [ 75, -18, -89, -50,  50,  89,  18, -75, -75,  18,  89,  50, -50, -89, -18,  75,
      75, -18, -89, -50,  50,  89,  18, -75, -75,  18,  89,  50, -50, -89, -18,  75],
    [ 73, -31, -90, -22,  78,  67, -38, -90, -13,  82,  61, -46, -88,  -4,  85,  54,
     -54, -85,   4,  88,  46, -61, -82,  13,  90,  38, -67, -78,  22,  90,  31, -73],
    [ 70, -43, -87,   9,  90,  25, -80, -57,  57,  80, -25, -90,  -9,  87,  43, -70,
     -70,  43,  87,  -9, -90, -25,  80,  57, -57, -80,  25,  90,   9, -87, -43,  70],
    [ 67, -54, -78,  38,  85, -22, -90,   4,  90,  13, -88, -31,  82,  46, -73, -61,
      61,  73, -46, -82,  31,  88, -13, -90,  -4,  90,  22, -85, -38,  78,  54, -67],
    [ 64, -64, -64,  64,  64, -64, -64,  64,  64, -64, -64,  64,  64, -64, -64,  64,
      64, -64, -64,  64,  64, -64, -64,  64,  64, -64, -64,  64,  64, -64, -64,  64],
    [ 61, -73, -46,  82,  31, -88, -13,  90,  -4, -90,  22,  85, -38, -78,  54,  67,
     -67, -54,  78,  38, -85, -22,  90,   4, -90,  13,  88, -31, -82,  46,  73, -61],
    [ 57, -80, -25,  90,  -9, -87,  43,  70, -70, -43,  87,   9, -90,  25,  80, -57,
     -57,  80,  25, -90,   9,  87, -43, -70,  70,  43, -87,  -9,  90, -25, -80,  57],
    [ 54, -85,  -4,  88, -46, -61,  82,  13, -90,  38,  67, -78, -22,  90, -31, -73,
      73,  31, -90,  22,  78, -67, -38,  90, -13, -82,  61,  46, -88,   4,  85, -54],
    [ 50, -89,  18,  75, -75, -18,  89, -50, -50,  89, -18, -75,  75,  18, -89,  50,
      50, -89,  18,  75, -75, -18,  89, -50, -50,  89, -18, -75,  75,  18, -89,  50],
    [ 46, -90,  38,  54, -90,  31,  61, -88,  22,  67, -85,  13,  73, -82,   4,  78,
     -78,  -4,  82, -73, -13,  85, -67, -22,  88, -61, -31,  90, -54, -38,  90, -46],
    [ 43, -90,  57,  25, -87,  70,   9, -80,  80,  -9, -70,  87, -25, -57,  90, -43,
     -43,  90, -57, -25,  87, -70,  -9,  80, -80,   9,  70, -87,  25,  57, -90,  43],
    [ 38, -88,  73,  -4, -67,  90, -46, -31,  85, -78,  13,  61, -90,  54,  22, -82,
      82, -22, -54,  90, -61, -13,  78, -85,  31,  46, -90,  67,   4, -73,  88, -38],
    [ 36, -83,  83, -36, -36,  83, -83,  36,  36, -83,  83, -36, -36,  83, -83,  36,
      36, -83,  83, -36, -36,  83, -83,  36,  36, -83,  83, -36, -36,  83, -83,  36],
    [ 31, -78,  90, -61,   4,  54, -88,  82, -38, -22,  73, -90,  67, -13, -46,  85,
     -85,  46,  13, -67,  90, -73,  22,  38, -82,  88, -54,  -4,  61, -90,  78, -31],
    [ 25, -70,  90, -80,  43,   9, -57,  87, -87,  57,  -9, -43,  80, -90,  70, -25,
     -25,  70, -90,  80, -43,  -9,  57, -87,  87, -57,   9,  43, -80,  90, -70,  25],
    [ 22, -61,  85, -90,  73, -38,  -4,  46, -78,  90, -82,  54, -13, -31,  67, -88,
      88, -67,  31,  13, -54,  82, -90,  78, -46,   4,  38, -73,  90, -85,  61, -22],
    [ 18, -50,  75, -89,  89, -75,  50, -18, -18,  50, -75,  89, -89,  75, -50,  18,
      18, -50,  75, -89,  89, -75,  50, -18, -18,  50, -75,  89, -89,  75, -50,  18],
    [ 13, -38,  61, -78,  88, -90,  85, -73,  54, -31,   4,  22, -46,  67, -82,  90,
     -90,  82, -67,  46, -22,  -4,  31, -54,  73, -85,  90, -88,  78, -61,  38, -13],
    [  9, -25,  43, -57,  70, -80,  87, -90,  90, -87,  80, -70,  57, -43,  25,  -9,
      -9,  25, -43,  57, -70,  80, -87,  90, -90,  87, -80,  70, -57,  43, -25,   9],
    [  4, -13,  22, -31,  38, -46,  54, -61,  67, -73,  78, -82,  85, -88,  90, -90,
      90, -90,  88, -85,  82, -78,  73, -67,  61, -54,  46, -38,  31, -22,  13,  -4],
];

#[inline]
fn clip_i16(v: i32) -> i16 {
    v.clamp(-32768, 32767) as i16
}

// ---- 1D inverse transforms (FFmpeg `TR_4` / `TR_8` / `TR_16` / `TR_32`) ----

/// 4-point inverse DCT butterfly.
fn tr_4(dst: &mut [i32; 4], src: &[i32; 4]) {
    let s0 = src[0];
    let s1 = src[1];
    let s2 = src[2];
    let s3 = src[3];
    let e0 = 64 * s0 + 64 * s2;
    let e1 = 64 * s0 - 64 * s2;
    let o0 = 83 * s1 + 36 * s3;
    let o1 = 36 * s1 - 83 * s3;
    dst[0] = e0 + o0;
    dst[1] = e1 + o1;
    dst[2] = e1 - o1;
    dst[3] = e0 - o0;
}

/// 8-point inverse DCT.
fn tr_8(dst: &mut [i32; 8], src: &[i32; 8]) {
    let mut o = [0i32; 4];
    for (i, slot) in o.iter_mut().enumerate() {
        // j = 1, 3, 5, 7 → use rows 4*j of TRANSFORM (= rows 4, 12, 20, 28).
        for k in 0..4 {
            let j = 2 * k + 1;
            *slot += TRANSFORM[4 * j][i] as i32 * src[j];
        }
    }
    let even_in = [src[0], src[2], src[4], src[6]];
    let mut e = [0i32; 4];
    tr_4(&mut e, &even_in);
    for i in 0..4 {
        dst[i] = e[i] + o[i];
        dst[7 - i] = e[i] - o[i];
    }
}

/// 16-point inverse DCT.
fn tr_16(dst: &mut [i32; 16], src: &[i32; 16]) {
    let mut o = [0i32; 8];
    for (i, slot) in o.iter_mut().enumerate() {
        // j = 1, 3, ..., 15 → rows 2*j (= 2, 6, 10, 14, 18, 22, 26, 30).
        for k in 0..8 {
            let j = 2 * k + 1;
            *slot += TRANSFORM[2 * j][i] as i32 * src[j];
        }
    }
    let even_in = [
        src[0], src[2], src[4], src[6], src[8], src[10], src[12], src[14],
    ];
    let mut e = [0i32; 8];
    tr_8(&mut e, &even_in);
    for i in 0..8 {
        dst[i] = e[i] + o[i];
        dst[15 - i] = e[i] - o[i];
    }
}

/// 32-point inverse DCT.
fn tr_32(dst: &mut [i32; 32], src: &[i32; 32]) {
    let mut o = [0i32; 16];
    for (i, slot) in o.iter_mut().enumerate() {
        // j = 1, 3, ..., 31 → rows j directly.
        for k in 0..16 {
            let j = 2 * k + 1;
            *slot += TRANSFORM[j][i] as i32 * src[j];
        }
    }
    let mut even_in = [0i32; 16];
    for i in 0..16 {
        even_in[i] = src[2 * i];
    }
    let mut e = [0i32; 16];
    tr_16(&mut e, &even_in);
    for i in 0..16 {
        dst[i] = e[i] + o[i];
        dst[31 - i] = e[i] - o[i];
    }
}

// ---- Two-pass inverse DCT for square blocks ---------------------------------

/// Apply the two-pass inverse DCT (vertical then horizontal) of size `N`
/// in-place on a `N×N` `i16` block.
///
/// `bit_depth` controls the second-pass right shift (`20 - bit_depth`).
/// Reads/writes are done in row-major order with stride `N`.
#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse2"))))]
macro_rules! impl_idct {
    ($fn_name:ident, $size:expr, $tr_fn:ident) => {
        fn $fn_name(coeffs: &mut [i16], bit_depth: u32) {
            // Pass 1: vertical (each column of the block).
            for col in 0..$size {
                let mut col_in = [0i32; $size];
                for row in 0..$size {
                    col_in[row] = coeffs[row * $size + col] as i32;
                }
                let mut col_out = [0i32; $size];
                $tr_fn(&mut col_out, &col_in);
                let shift = 7u32;
                let add = 1i32 << (shift - 1);
                for row in 0..$size {
                    coeffs[row * $size + col] = clip_i16((col_out[row] + add) >> shift);
                }
            }
            // Pass 2: horizontal (each row of the block).
            for row in 0..$size {
                let mut row_in = [0i32; $size];
                for col in 0..$size {
                    row_in[col] = coeffs[row * $size + col] as i32;
                }
                let mut row_out = [0i32; $size];
                $tr_fn(&mut row_out, &row_in);
                let shift = 20u32.saturating_sub(bit_depth);
                let add = 1i32 << (shift.max(1) - 1);
                for col in 0..$size {
                    coeffs[row * $size + col] = clip_i16((row_out[col] + add) >> shift);
                }
            }
        }
    };
}

#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse2"))))]
impl_idct!(idct_4x4_scalar, 4, tr_4);

fn idct_4x4(coeffs: &mut [i16], bit_depth: u32) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        assert!(coeffs.len() >= 16);
        // SAFETY: SSE2 is baseline on x86_64 and coeffs.len() >= 16 is asserted above.
        unsafe { idct_4x4_sse2(coeffs, bit_depth) };
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    idct_4x4_scalar(coeffs, bit_depth);
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn idct_4x4_sse2(coeffs: &mut [i16], bit_depth: u32) {
    use core::arch::x86_64::*;

    let tr4_4lanes = |s0: __m128i, s1: __m128i, s2: __m128i, s3: __m128i| {
        let s0_64 = _mm_slli_epi32::<6>(s0);
        let s2_64 = _mm_slli_epi32::<6>(s2);
        let e0 = _mm_add_epi32(s0_64, s2_64);
        let e1 = _mm_sub_epi32(s0_64, s2_64);
        // 83*x = 16*(4*x + x) + (2*x + x), 36*x = 4*(8*x + x).
        let mul83 = |x: __m128i| {
            let x3 = _mm_add_epi32(x, _mm_slli_epi32::<1>(x));
            let x5 = _mm_add_epi32(x, _mm_slli_epi32::<2>(x));
            _mm_add_epi32(_mm_slli_epi32::<4>(x5), x3)
        };
        let mul36 = |x: __m128i| _mm_slli_epi32::<2>(_mm_add_epi32(_mm_slli_epi32::<3>(x), x));
        let o0 = _mm_add_epi32(mul83(s1), mul36(s3));
        let o1 = _mm_sub_epi32(mul36(s1), mul83(s3));
        (
            _mm_add_epi32(e0, o0),
            _mm_add_epi32(e1, o1),
            _mm_sub_epi32(e1, o1),
            _mm_sub_epi32(e0, o0),
        )
    };

    let ptr = coeffs.as_mut_ptr();
    // SAFETY: Caller asserted coeffs.len() >= 16 (two 128-bit chunks).
    let in01 = unsafe { _mm_loadu_si128(ptr.cast()) };
    let in23 = unsafe { _mm_loadu_si128(ptr.add(8).cast()) };
    let s0 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(in01, in01));
    let s1 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(in01, in01));
    let s2 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(in23, in23));
    let s3 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(in23, in23));

    // Pass 1: vertical (4 columns in parallel), shift 7, clip to i16.
    let (r0, r1, r2, r3) = tr4_4lanes(s0, s1, s2, s3);
    let v64 = _mm_set1_epi32(64);
    let r0 = _mm_srai_epi32::<7>(_mm_add_epi32(r0, v64));
    let r1 = _mm_srai_epi32::<7>(_mm_add_epi32(r1, v64));
    let r2 = _mm_srai_epi32::<7>(_mm_add_epi32(r2, v64));
    let r3 = _mm_srai_epi32::<7>(_mm_add_epi32(r3, v64));
    let p01 = _mm_packs_epi32(r0, r1);
    let p23 = _mm_packs_epi32(r2, r3);

    // 4x4 i16 transpose so each vector holds one column across all 4 rows.
    let t0 = _mm_unpacklo_epi16(p01, p23);
    let t1 = _mm_unpackhi_epi16(p01, p23);
    let c01 = _mm_unpacklo_epi16(t0, t1);
    let c23 = _mm_unpackhi_epi16(t0, t1);
    let v0 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(c01, c01));
    let v1 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(c01, c01));
    let v2 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(c23, c23));
    let v3 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(c23, c23));

    // Pass 2: horizontal (4 rows in parallel), shift (20 - bit_depth), clip to i16.
    let (h0, h1, h2, h3) = tr4_4lanes(v0, v1, v2, v3);
    let shift = 20u32.saturating_sub(bit_depth);
    let add = 1i32 << (shift.max(1) - 1);
    let vadd = _mm_set1_epi32(add);
    let vshift = _mm_cvtsi32_si128(shift as i32);
    let h0 = _mm_sra_epi32(_mm_add_epi32(h0, vadd), vshift);
    let h1 = _mm_sra_epi32(_mm_add_epi32(h1, vadd), vshift);
    let h2 = _mm_sra_epi32(_mm_add_epi32(h2, vadd), vshift);
    let h3 = _mm_sra_epi32(_mm_add_epi32(h3, vadd), vshift);
    let q01 = _mm_packs_epi32(h0, h1);
    let q23 = _mm_packs_epi32(h2, h3);

    // Transpose back to row-major and store all 16 i16 samples.
    let u0 = _mm_unpacklo_epi16(q01, q23);
    let u1 = _mm_unpackhi_epi16(q01, q23);
    let out01 = _mm_unpacklo_epi16(u0, u1);
    let out23 = _mm_unpackhi_epi16(u0, u1);
    // SAFETY: Caller asserted coeffs.len() >= 16.
    unsafe {
        _mm_storeu_si128(ptr.cast(), out01);
        _mm_storeu_si128(ptr.add(8).cast(), out23);
    }
}

// The butterfly versions of the larger sizes are the reference for the
// zero-skipping matrix versions below, which decoding uses.
#[cfg(test)]
impl_idct!(idct_8x8, 8, tr_8);
#[cfg(test)]
impl_idct!(idct_16x16, 16, tr_16);
#[cfg(test)]
impl_idct!(idct_32x32, 32, tr_32);

// ---- Zero-skipping inverse DCT (8x8 to 32x32) -------------------------------

/// The left half of the `N`-point inverse transform matrix:
/// `m[k][i] = TRANSFORM[k * 32 / N][i]`, the weight of input `k` in output
/// `i < N / 2`. Output `N - 1 - i` has the same weights for even `k` and
/// negated ones for odd `k` (the DCT's even/odd symmetry, which the
/// butterflies exploit too).
const fn half_matrix<const N: usize, const H: usize>() -> [[i32; H]; N] {
    let mut m = [[0i32; H]; N];
    let mut k = 0;
    while k < N {
        let mut i = 0;
        while i < H {
            m[k][i] = TRANSFORM[k * (32 / N)][i] as i32;
            i += 1;
        }
        k += 1;
    }
    m
}

const HALF_8: [[i32; 4]; 8] = half_matrix::<8, 4>();
const HALF_16: [[i32; 8]; 16] = half_matrix::<16, 8>();
const HALF_32: [[i32; 16]; 32] = half_matrix::<32, 16>();

/// Two-pass inverse DCT as even/odd matrix products that skip the zero
/// rows and columns outside the coded region (`nz_cols` x `nz_rows`), as
/// FFmpeg's `col_limit` does. Bit-identical to the butterfly version: the
/// 1-D transform is exact integer arithmetic either way, and the rounding
/// and clipping points are the same.
///
/// Both passes run in fixed-width lanes LLVM vectorises: the column pass
/// over 8 adjacent columns at a time (rows of the block are contiguous),
/// the row pass over the `N / 2` outputs of each half of a row.
macro_rules! impl_idct_skip {
    ($fn_name:ident, $n:expr, $h:expr, $m:ident) => {
        // Not inlined: three large kernels would bloat the dispatch.
        #[inline(never)]
        fn $fn_name(coeffs: &mut [i16], bit_depth: u32, nz_cols: usize, nz_rows: usize) {
            const N: usize = $n;
            const H: usize = $h;
            const L: usize = 8;
            let coeffs: &mut [i16; N * N] = (&mut coeffs[..N * N]).try_into().unwrap();
            let (nz_cols, nz_rows) = (nz_cols.clamp(1, N), nz_rows.clamp(1, N));

            // Pass 1: vertical. Columns at or past nz_cols are zero in and
            // out, so only the chunks covering 0..nz_cols run.
            for c0 in (0..nz_cols).step_by(L) {
                let mut inp = [[0i32; L]; N];
                for (k, row) in inp.iter_mut().enumerate().take(nz_rows) {
                    for (l, v) in row.iter_mut().enumerate() {
                        *v = coeffs[k * N + c0 + l] as i32;
                    }
                }
                for i in 0..H {
                    let (mut e, mut o) = ([0i32; L], [0i32; L]);
                    for k in (0..nz_rows).step_by(2) {
                        let (we, wo) = ($m[k][i], $m[k + 1][i]);
                        let (re, ro) = (&inp[k], &inp[k + 1]);
                        for l in 0..L {
                            e[l] += we * re[l];
                            o[l] += wo * ro[l];
                        }
                    }
                    for l in 0..L {
                        coeffs[i * N + c0 + l] = clip_i16((e[l] + o[l] + 64) >> 7);
                        coeffs[(N - 1 - i) * N + c0 + l] = clip_i16((e[l] - o[l] + 64) >> 7);
                    }
                }
            }

            // Pass 2: horizontal, every row; inputs past nz_cols are zero.
            let shift = 20u32.saturating_sub(bit_depth);
            let add = 1i32 << (shift.max(1) - 1);
            for row in coeffs.chunks_exact_mut(N) {
                let (mut e, mut o) = ([0i32; H], [0i32; H]);
                for k in (0..nz_cols).step_by(2) {
                    let (ce, co) = (row[k] as i32, row[k + 1] as i32);
                    let (me, mo) = (&$m[k], &$m[k + 1]);
                    for j in 0..H {
                        e[j] += me[j] * ce;
                        o[j] += mo[j] * co;
                    }
                }
                for j in 0..H {
                    row[j] = clip_i16((e[j] + o[j] + add) >> shift);
                    row[N - 1 - j] = clip_i16((e[j] - o[j] + add) >> shift);
                }
            }
        }
    };
}

impl_idct_skip!(idct_8x8_skip_scalar, 8, 4, HALF_8);
impl_idct_skip!(idct_16x16_skip_scalar, 16, 8, HALF_16);
impl_idct_skip!(idct_32x32_skip_scalar, 32, 16, HALF_32);

fn idct_8x8_skip(coeffs: &mut [i16], bit_depth: u32, nz_cols: usize, nz_rows: usize) {
    #[cfg(target_arch = "x86_64")]
    if crate::cpu_features::have_avx2() {
        let block: &mut [i16; 64] = (&mut coeffs[..64]).try_into().unwrap();
        // SAFETY: AVX2 verified by runtime feature cache.
        unsafe { idct_8x8_skip_avx2(block, bit_depth, nz_cols, nz_rows) };
        return;
    }
    idct_8x8_skip_scalar(coeffs, bit_depth, nz_cols, nz_rows);
}

fn idct_16x16_skip(coeffs: &mut [i16], bit_depth: u32, nz_cols: usize, nz_rows: usize) {
    #[cfg(target_arch = "x86_64")]
    if crate::cpu_features::have_avx2() {
        let block: &mut [i16; 256] = (&mut coeffs[..256]).try_into().unwrap();
        // SAFETY: AVX2 verified by runtime feature cache.
        unsafe { idct_16x16_skip_avx2(block, bit_depth, nz_cols, nz_rows) };
        return;
    }
    idct_16x16_skip_scalar(coeffs, bit_depth, nz_cols, nz_rows);
}

fn idct_32x32_skip(coeffs: &mut [i16], bit_depth: u32, nz_cols: usize, nz_rows: usize) {
    #[cfg(target_arch = "x86_64")]
    if crate::cpu_features::have_avx2() {
        let block: &mut [i16; 1024] = (&mut coeffs[..1024]).try_into().unwrap();
        // SAFETY: AVX2 verified by runtime feature cache.
        unsafe { idct_32x32_skip_avx2(block, bit_depth, nz_cols, nz_rows) };
        return;
    }
    idct_32x32_skip_scalar(coeffs, bit_depth, nz_cols, nz_rows);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::needless_range_loop)]
unsafe fn idct_vertical_avx2<const N: usize, const H: usize>(
    coeffs: &mut [i16],
    half: &[[i32; H]; N],
    nz_cols: usize,
    nz_rows: usize,
) {
    use core::arch::x86_64::*;
    let ptr = coeffs.as_mut_ptr();
    let v64 = _mm256_set1_epi32(64);
    for c0 in (0..nz_cols).step_by(8) {
        let mut inp = [_mm256_setzero_si256(); N];
        for (k, slot) in inp.iter_mut().enumerate().take(nz_rows) {
            // SAFETY: k < N and c0 + 8 <= N since N is a multiple of 8 and c0 < nz_cols <= N.
            let v128 = unsafe { _mm_loadu_si128(ptr.add(k * N + c0).cast()) };
            *slot = _mm256_cvtepi16_epi32(v128);
        }
        for i in 0..H {
            let mut e = _mm256_setzero_si256();
            let mut o = _mm256_setzero_si256();
            for k in (0..nz_rows).step_by(2) {
                let we = _mm256_set1_epi32(half[k][i]);
                let wo = _mm256_set1_epi32(half[k + 1][i]);
                e = _mm256_add_epi32(e, _mm256_mullo_epi32(we, inp[k]));
                o = _mm256_add_epi32(o, _mm256_mullo_epi32(wo, inp[k + 1]));
            }
            let top = _mm256_srai_epi32::<7>(_mm256_add_epi32(_mm256_add_epi32(e, o), v64));
            let bot = _mm256_srai_epi32::<7>(_mm256_add_epi32(_mm256_sub_epi32(e, o), v64));
            let packed = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(top, bot));
            // SAFETY: i < H < N, N - 1 - i < N, and c0 + 8 <= N.
            unsafe {
                _mm_storeu_si128(ptr.add(i * N + c0).cast(), _mm256_castsi256_si128(packed));
                _mm_storeu_si128(
                    ptr.add((N - 1 - i) * N + c0).cast(),
                    _mm256_extracti128_si256::<1>(packed),
                );
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn idct_8x8_skip_avx2(
    coeffs: &mut [i16; 64],
    bit_depth: u32,
    nz_cols: usize,
    nz_rows: usize,
) {
    use core::arch::x86_64::*;
    let (nz_cols, nz_rows) = (nz_cols.clamp(1, 8), nz_rows.clamp(1, 8));
    // SAFETY: coeffs has length 64 = 8 * 8.
    unsafe { idct_vertical_avx2::<8, 4>(coeffs, &HALF_8, nz_cols, nz_rows) };

    let shift = 20u32.saturating_sub(bit_depth);
    let vadd = _mm_set1_epi32(1i32 << (shift.max(1) - 1));
    let vshift = _mm_cvtsi32_si128(shift as i32);
    for row in coeffs.chunks_exact_mut(8) {
        let mut e = _mm_setzero_si128();
        let mut o = _mm_setzero_si128();
        for k in (0..nz_cols).step_by(2) {
            let ce = _mm_set1_epi32(row[k] as i32);
            let co = _mm_set1_epi32(row[k + 1] as i32);
            // SAFETY: HALF_8[k] and HALF_8[k + 1] each contain 4 i32s (16 bytes).
            let me = unsafe { _mm_loadu_si128(HALF_8[k].as_ptr().cast()) };
            let mo = unsafe { _mm_loadu_si128(HALF_8[k + 1].as_ptr().cast()) };
            e = _mm_add_epi32(e, _mm_mullo_epi32(me, ce));
            o = _mm_add_epi32(o, _mm_mullo_epi32(mo, co));
        }
        let lo = _mm_sra_epi32(_mm_add_epi32(_mm_add_epi32(e, o), vadd), vshift);
        let hi_rev = _mm_sra_epi32(_mm_add_epi32(_mm_sub_epi32(e, o), vadd), vshift);
        let hi = _mm_shuffle_epi32::<0x1B>(hi_rev);
        let packed = _mm_packs_epi32(lo, hi);
        // SAFETY: row has exact length 8 i16s (16 bytes).
        unsafe { _mm_storeu_si128(row.as_mut_ptr().cast(), packed) };
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn idct_16x16_skip_avx2(
    coeffs: &mut [i16; 256],
    bit_depth: u32,
    nz_cols: usize,
    nz_rows: usize,
) {
    use core::arch::x86_64::*;
    let (nz_cols, nz_rows) = (nz_cols.clamp(1, 16), nz_rows.clamp(1, 16));
    // SAFETY: coeffs has length 256 = 16 * 16.
    unsafe { idct_vertical_avx2::<16, 8>(coeffs, &HALF_16, nz_cols, nz_rows) };

    let shift = 20u32.saturating_sub(bit_depth);
    let vadd = _mm256_set1_epi32(1i32 << (shift.max(1) - 1));
    let vshift = _mm_cvtsi32_si128(shift as i32);
    for row in coeffs.chunks_exact_mut(16) {
        let mut e = _mm256_setzero_si256();
        let mut o = _mm256_setzero_si256();
        for k in (0..nz_cols).step_by(2) {
            let ce = _mm256_set1_epi32(row[k] as i32);
            let co = _mm256_set1_epi32(row[k + 1] as i32);
            // SAFETY: HALF_16[k] and HALF_16[k + 1] each contain 8 i32s (32 bytes).
            let me = unsafe { _mm256_loadu_si256(HALF_16[k].as_ptr().cast()) };
            let mo = unsafe { _mm256_loadu_si256(HALF_16[k + 1].as_ptr().cast()) };
            e = _mm256_add_epi32(e, _mm256_mullo_epi32(me, ce));
            o = _mm256_add_epi32(o, _mm256_mullo_epi32(mo, co));
        }
        let lo = _mm256_sra_epi32(_mm256_add_epi32(_mm256_add_epi32(e, o), vadd), vshift);
        let hi_rev = _mm256_sra_epi32(_mm256_add_epi32(_mm256_sub_epi32(e, o), vadd), vshift);
        let hi_swapped = _mm256_permute2x128_si256::<0x01>(hi_rev, hi_rev);
        let hi = _mm256_shuffle_epi32::<0x1B>(hi_swapped);
        let packed = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(lo, hi));
        // SAFETY: row has exact length 16 i16s (32 bytes).
        unsafe { _mm256_storeu_si256(row.as_mut_ptr().cast(), packed) };
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn idct_32x32_skip_avx2(
    coeffs: &mut [i16; 1024],
    bit_depth: u32,
    nz_cols: usize,
    nz_rows: usize,
) {
    use core::arch::x86_64::*;
    let (nz_cols, nz_rows) = (nz_cols.clamp(1, 32), nz_rows.clamp(1, 32));
    // SAFETY: coeffs has length 1024 = 32 * 32.
    unsafe { idct_vertical_avx2::<32, 16>(coeffs, &HALF_32, nz_cols, nz_rows) };

    let shift = 20u32.saturating_sub(bit_depth);
    let vadd = _mm256_set1_epi32(1i32 << (shift.max(1) - 1));
    let vshift = _mm_cvtsi32_si128(shift as i32);
    for row in coeffs.chunks_exact_mut(32) {
        let mut e0 = _mm256_setzero_si256();
        let mut e1 = _mm256_setzero_si256();
        let mut o0 = _mm256_setzero_si256();
        let mut o1 = _mm256_setzero_si256();
        for k in (0..nz_cols).step_by(2) {
            let ce = _mm256_set1_epi32(row[k] as i32);
            let co = _mm256_set1_epi32(row[k + 1] as i32);
            // SAFETY: HALF_32[k] and HALF_32[k + 1] each contain 16 i32s (64 bytes).
            let me0 = unsafe { _mm256_loadu_si256(HALF_32[k].as_ptr().cast()) };
            let me1 = unsafe { _mm256_loadu_si256(HALF_32[k].as_ptr().add(8).cast()) };
            let mo0 = unsafe { _mm256_loadu_si256(HALF_32[k + 1].as_ptr().cast()) };
            let mo1 = unsafe { _mm256_loadu_si256(HALF_32[k + 1].as_ptr().add(8).cast()) };
            e0 = _mm256_add_epi32(e0, _mm256_mullo_epi32(me0, ce));
            e1 = _mm256_add_epi32(e1, _mm256_mullo_epi32(me1, ce));
            o0 = _mm256_add_epi32(o0, _mm256_mullo_epi32(mo0, co));
            o1 = _mm256_add_epi32(o1, _mm256_mullo_epi32(mo1, co));
        }
        let lo0 = _mm256_sra_epi32(_mm256_add_epi32(_mm256_add_epi32(e0, o0), vadd), vshift);
        let lo1 = _mm256_sra_epi32(_mm256_add_epi32(_mm256_add_epi32(e1, o1), vadd), vshift);
        let hi0_rev = _mm256_sra_epi32(_mm256_add_epi32(_mm256_sub_epi32(e1, o1), vadd), vshift);
        let hi1_rev = _mm256_sra_epi32(_mm256_add_epi32(_mm256_sub_epi32(e0, o0), vadd), vshift);
        let hi0 = _mm256_shuffle_epi32::<0x1B>(_mm256_permute2x128_si256::<0x01>(hi0_rev, hi0_rev));
        let hi1 = _mm256_shuffle_epi32::<0x1B>(_mm256_permute2x128_si256::<0x01>(hi1_rev, hi1_rev));
        let packed_lo = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(lo0, lo1));
        let packed_hi = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(hi0, hi1));
        // SAFETY: row has exact length 32 i16s (64 bytes).
        unsafe {
            _mm256_storeu_si256(row.as_mut_ptr().cast(), packed_lo);
            _mm256_storeu_si256(row.as_mut_ptr().add(16).cast(), packed_hi);
        }
    }
}

// ---- DC-only fast path ------------------------------------------------------

/// Inverse DCT for blocks where only the DC coefficient is non-zero
/// (FFmpeg `idct_NxN_dc`). The fast path skips the matrix multiply entirely.
fn idct_dc(coeffs: &mut [i16], log2_size: u8, bit_depth: u32) {
    let shift = 14u32.saturating_sub(bit_depth);
    let add = 1i32 << (shift.max(1) - 1);
    let dc = (((coeffs[0] as i32 + 1) >> 1) + add) >> shift;
    let dc = clip_i16(dc);
    let n = 1usize << log2_size;
    coeffs[..n * n].fill(dc);
}

// ---- 4×4 luma intra DST (spec 8.6.4.2 / FFmpeg `transform_4x4_luma`) -------

/// 1D inverse 4×4 DST butterfly used for intra luma 4×4 blocks.
fn tr_4x4_luma(dst: &mut [i32; 4], src: &[i32; 4]) {
    let c0 = src[0] + src[2];
    let c1 = src[2] + src[3];
    let c2 = src[0] - src[3];
    let c3 = 74 * src[1];
    dst[2] = 74 * (src[0] - src[2] + src[3]);
    dst[0] = 29 * c0 + 55 * c1 + c3;
    dst[1] = 55 * c2 - 29 * c1 + c3;
    dst[3] = 55 * c0 + 29 * c2 - c3;
}

#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse2"))))]
fn transform_4x4_luma_scalar(coeffs: &mut [i16], bit_depth: u32) {
    // Pass 1: vertical
    for col in 0..4 {
        let col_in = [
            coeffs[col] as i32,
            coeffs[4 + col] as i32,
            coeffs[8 + col] as i32,
            coeffs[12 + col] as i32,
        ];
        let mut col_out = [0i32; 4];
        tr_4x4_luma(&mut col_out, &col_in);
        let shift = 7u32;
        let add = 1i32 << (shift - 1);
        for row in 0..4 {
            coeffs[row * 4 + col] = clip_i16((col_out[row] + add) >> shift);
        }
    }
    // Pass 2: horizontal
    for row in 0..4 {
        let row_in = [
            coeffs[row * 4] as i32,
            coeffs[row * 4 + 1] as i32,
            coeffs[row * 4 + 2] as i32,
            coeffs[row * 4 + 3] as i32,
        ];
        let mut row_out = [0i32; 4];
        tr_4x4_luma(&mut row_out, &row_in);
        let shift = 20u32.saturating_sub(bit_depth);
        let add = 1i32 << (shift.max(1) - 1);
        for col in 0..4 {
            coeffs[row * 4 + col] = clip_i16((row_out[col] + add) >> shift);
        }
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn transform_4x4_luma_sse2(coeffs: &mut [i16], bit_depth: u32) {
    use core::arch::x86_64::*;

    let dst4_4lanes = |s0: __m128i, s1: __m128i, s2: __m128i, s3: __m128i| {
        // 29*x = 32*x - 3*x, 55*x = 64*x - 9*x, 74*x = 64*x + 8*x + 2*x.
        let mul29 = |x: __m128i| {
            let x3 = _mm_add_epi32(x, _mm_slli_epi32::<1>(x));
            _mm_sub_epi32(_mm_slli_epi32::<5>(x), x3)
        };
        let mul55 = |x: __m128i| {
            let x9 = _mm_add_epi32(x, _mm_slli_epi32::<3>(x));
            _mm_sub_epi32(_mm_slli_epi32::<6>(x), x9)
        };
        let mul74 = |x: __m128i| {
            _mm_add_epi32(
                _mm_add_epi32(_mm_slli_epi32::<6>(x), _mm_slli_epi32::<3>(x)),
                _mm_slli_epi32::<1>(x),
            )
        };
        let c0 = _mm_add_epi32(s0, s2);
        let c1 = _mm_add_epi32(s2, s3);
        let c2 = _mm_sub_epi32(s0, s3);
        let c3 = mul74(s1);
        let d0 = _mm_add_epi32(_mm_add_epi32(mul29(c0), mul55(c1)), c3);
        let d1 = _mm_add_epi32(_mm_sub_epi32(mul55(c2), mul29(c1)), c3);
        let d2 = mul74(_mm_add_epi32(_mm_sub_epi32(s0, s2), s3));
        let d3 = _mm_sub_epi32(_mm_add_epi32(mul55(c0), mul29(c2)), c3);
        (d0, d1, d2, d3)
    };

    let ptr = coeffs.as_mut_ptr();
    // SAFETY: Caller asserted coeffs.len() >= 16.
    let in01 = unsafe { _mm_loadu_si128(ptr.cast()) };
    let in23 = unsafe { _mm_loadu_si128(ptr.add(8).cast()) };
    let s0 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(in01, in01));
    let s1 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(in01, in01));
    let s2 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(in23, in23));
    let s3 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(in23, in23));

    // Pass 1: vertical.
    let (r0, r1, r2, r3) = dst4_4lanes(s0, s1, s2, s3);
    let v64 = _mm_set1_epi32(64);
    let r0 = _mm_srai_epi32::<7>(_mm_add_epi32(r0, v64));
    let r1 = _mm_srai_epi32::<7>(_mm_add_epi32(r1, v64));
    let r2 = _mm_srai_epi32::<7>(_mm_add_epi32(r2, v64));
    let r3 = _mm_srai_epi32::<7>(_mm_add_epi32(r3, v64));
    let p01 = _mm_packs_epi32(r0, r1);
    let p23 = _mm_packs_epi32(r2, r3);

    // Transpose 4x4 i16.
    let t0 = _mm_unpacklo_epi16(p01, p23);
    let t1 = _mm_unpackhi_epi16(p01, p23);
    let c01 = _mm_unpacklo_epi16(t0, t1);
    let c23 = _mm_unpackhi_epi16(t0, t1);
    let v0 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(c01, c01));
    let v1 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(c01, c01));
    let v2 = _mm_srai_epi32::<16>(_mm_unpacklo_epi16(c23, c23));
    let v3 = _mm_srai_epi32::<16>(_mm_unpackhi_epi16(c23, c23));

    // Pass 2: horizontal.
    let (h0, h1, h2, h3) = dst4_4lanes(v0, v1, v2, v3);
    let shift = 20u32.saturating_sub(bit_depth);
    let add = 1i32 << (shift.max(1) - 1);
    let vadd = _mm_set1_epi32(add);
    let vshift = _mm_cvtsi32_si128(shift as i32);
    let h0 = _mm_sra_epi32(_mm_add_epi32(h0, vadd), vshift);
    let h1 = _mm_sra_epi32(_mm_add_epi32(h1, vadd), vshift);
    let h2 = _mm_sra_epi32(_mm_add_epi32(h2, vadd), vshift);
    let h3 = _mm_sra_epi32(_mm_add_epi32(h3, vadd), vshift);
    let q01 = _mm_packs_epi32(h0, h1);
    let q23 = _mm_packs_epi32(h2, h3);

    // Transpose back and store.
    let u0 = _mm_unpacklo_epi16(q01, q23);
    let u1 = _mm_unpackhi_epi16(q01, q23);
    let out01 = _mm_unpacklo_epi16(u0, u1);
    let out23 = _mm_unpackhi_epi16(u0, u1);
    // SAFETY: Caller asserted coeffs.len() >= 16.
    unsafe {
        _mm_storeu_si128(ptr.cast(), out01);
        _mm_storeu_si128(ptr.add(8).cast(), out23);
    }
}

#[allow(dead_code)]
pub fn transform_4x4_luma(coeffs: &mut [i16], bit_depth: u32) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        assert!(coeffs.len() >= 16);
        // SAFETY: SSE2 is baseline on x86_64 and coeffs.len() >= 16 is asserted above.
        unsafe { transform_4x4_luma_sse2(coeffs, bit_depth) };
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    transform_4x4_luma_scalar(coeffs, bit_depth);
}

// ---- Extended precision -----------------------------------------------------

/// One 1D inverse transform of size `n` (DST for the 4-point intra luma
/// case), on `i32` samples.
fn tr_1d(n: usize, dst_4x4: bool, out: &mut [i32], inp: &[i32]) {
    macro_rules! run {
        ($f:ident, $size:expr) => {{
            let mut i = [0i32; $size];
            i.copy_from_slice(inp);
            let mut o = [0i32; $size];
            $f(&mut o, &i);
            out.copy_from_slice(&o);
        }};
    }
    match n {
        4 if dst_4x4 => run!(tr_4x4_luma, 4),
        4 => run!(tr_4, 4),
        8 => run!(tr_8, 8),
        16 => run!(tr_16, 16),
        _ => run!(tr_32, 32),
    }
}

/// Inverse transform with extended_precision_processing_flag (spec 8.6.4.2):
/// coefficients may exceed 16 bits (`|c| <= 1 << log2_range`), the
/// intermediate after the first stage is clipped to that range, and the
/// second-stage shift is `log2_range + 5 - BitDepth` (`20 - BitDepth`
/// when the range is 15). Returns the residual.
pub fn inverse_transform_ext(
    coeffs: &[i32],
    log2_size: u8,
    bit_depth: u32,
    log2_range: u32,
    dst_4x4: bool,
) -> Vec<i16> {
    let n = 1usize << log2_size;
    let (min, max) = (-(1i64 << log2_range), (1i64 << log2_range) - 1);
    let mut tmp = vec![0i32; n * n];
    let (mut col_in, mut col_out) = (vec![0i32; n], vec![0i32; n]);
    for col in 0..n {
        for row in 0..n {
            col_in[row] = coeffs[row * n + col];
        }
        tr_1d(n, dst_4x4, &mut col_out, &col_in);
        for row in 0..n {
            tmp[row * n + col] = ((col_out[row] as i64 + 64) >> 7).clamp(min, max) as i32;
        }
    }
    let shift = log2_range + 5 - bit_depth;
    let add = 1i64 << (shift - 1);
    let mut out = vec![0i16; n * n];
    let mut row_out = vec![0i32; n];
    for row in 0..n {
        tr_1d(n, dst_4x4, &mut row_out, &tmp[row * n..(row + 1) * n]);
        for col in 0..n {
            out[row * n + col] = ((row_out[col] as i64 + add) >> shift).clamp(-32768, 32767) as i16;
        }
    }
    out
}

// ---- Top-level dispatch -----------------------------------------------------

/// Apply the inverse transform appropriate for `log2_size` and the residual's
/// last-significant-coefficient position. When the only non-zero coefficient
/// is the DC, takes the `idct_dc` fast path.
///
/// `is_luma_intra_4x4` selects the 4×4 intra luma DST instead of the DCT
/// (HEVC spec 8.6.4.2).
///
/// `(nz_cols, nz_rows)` bounds the non-zero coefficients (see
/// `ResidualBlock::nz_cols`); the larger transforms skip what lies outside.
pub fn apply_inverse_transform(
    coeffs: &mut [i16],
    log2_size: u8,
    last_sig_x: u32,
    last_sig_y: u32,
    (nz_cols, nz_rows): (u8, u8),
    bit_depth: u32,
    is_luma_intra_4x4: bool,
) {
    let max_xy = last_sig_x.max(last_sig_y);
    if max_xy == 0 && !is_luma_intra_4x4 {
        idct_dc(coeffs, log2_size, bit_depth);
        return;
    }
    if log2_size == 2 && is_luma_intra_4x4 {
        transform_4x4_luma(coeffs, bit_depth);
        return;
    }
    match log2_size {
        2 => idct_4x4(coeffs, bit_depth),
        3 => idct_8x8_skip(coeffs, bit_depth, nz_cols as usize, nz_rows as usize),
        4 => idct_16x16_skip(coeffs, bit_depth, nz_cols as usize, nz_rows as usize),
        5 => idct_32x32_skip(coeffs, bit_depth, nz_cols as usize, nz_rows as usize),
        _ => panic!("invalid log2_size for inverse transform: {log2_size}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The zero-skipping matrix transforms match the butterflies exactly
    /// for random coefficients confined to random coefficient-group
    /// bounds, at every bit depth (including values that clip).
    #[test]
    fn skip_transforms_match_butterflies() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        type Reference = fn(&mut [i16], u32);
        type Kernel = fn(&mut [i16], u32, usize, usize);
        let cases: [(usize, Reference, Kernel); 3] = [
            (8, idct_8x8, idct_8x8_skip),
            (16, idct_16x16, idct_16x16_skip),
            (32, idct_32x32, idct_32x32_skip),
        ];
        for (n, reference, skip) in cases {
            for iter in 0..400 {
                let cols = 4 * (1 + rnd() as usize % (n / 4));
                let rows = 4 * (1 + rnd() as usize % (n / 4));
                let mut block = vec![0i16; n * n];
                for y in 0..rows {
                    for x in 0..cols {
                        if rnd() % 3 == 0 {
                            // Mostly small levels, sometimes full range.
                            block[y * n + x] = if iter % 4 == 0 {
                                rnd() as i16
                            } else {
                                (rnd() % 512) as i16 - 256
                            };
                        }
                    }
                }
                for bd in [8, 10, 12] {
                    let (mut a, mut b) = (block.clone(), block.clone());
                    reference(&mut a, bd);
                    skip(&mut b, bd, cols, rows);
                    assert_eq!(a, b, "{n}x{n} bounds {cols}x{rows} bit depth {bd}");
                }
            }
        }
    }

    /// Pure DC input → pure DC output.
    #[test]
    fn test_idct_dc_16x16_negative() {
        // From our fixture: dequantized DC = -204, expect -2 per pixel.
        let mut coeffs = vec![0i16; 256];
        coeffs[0] = -204;
        idct_dc(&mut coeffs, 4, 8);
        assert!(coeffs.iter().all(|&c| c == -2));
    }

    /// Round-trip: feeding the full IDCT a block with only a DC coefficient
    /// must produce the same constant value as the DC fast path.
    #[test]
    fn test_idct_full_matches_dc_path_for_dc_only_block() {
        let mut a = vec![0i16; 256];
        let mut b = vec![0i16; 256];
        a[0] = -204;
        b[0] = -204;
        idct_dc(&mut a, 4, 8);
        idct_16x16(&mut b, 8);
        assert_eq!(
            a, b,
            "full 16x16 IDCT should match DC fast path on DC-only input"
        );
    }

    /// Verify 4x4 DST against direct matrix multiplication.
    /// The HEVC 4x4 DST matrix (spec 8.6.4.2) is:
    ///   { 29, 55, 74, 84 }
    ///   { 74, 74,  0,-74 }
    ///   { 84,-29,-74, 55 }
    ///   { 55,-84, 74,-29 }
    /// The inverse DST: x = M^T * C * M (with appropriate scaling).
    #[test]
    fn test_dst_4x4_matrix_verify() {
        // DST matrix rows
        let m: [[i32; 4]; 4] = [
            [29, 55, 74, 84],
            [74, 74, 0, -74],
            [84, -29, -74, 55],
            [55, -84, 74, -29],
        ];

        // Input: single coefficient at (0,0)
        let input_coeff: i16 = 100;
        let mut coeffs = vec![0i16; 16];
        coeffs[0] = input_coeff;

        // Our DST
        let mut our_result = coeffs.clone();
        transform_4x4_luma(&mut our_result, 8);

        // Matrix multiplication: inverse = M^T * C * M / (128 * 4096)
        // Actually, the two-pass inverse DST with shifts 7 and 12 is:
        // Pass 1 (cols): tmp[i][j] = (sum_k M[k][i]*C[k][j] + 64) >> 7
        //   (M transposed applied to columns)
        // Pass 2 (rows): out[i][j] = (sum_k M[k][j]*tmp[i][k] + 2048) >> 12
        //   (M transposed applied to rows)
        let mut tmp = [[0i32; 4]; 4];
        for j in 0..4 {
            for i in 0..4 {
                let mut s = 0i32;
                for k in 0..4 {
                    s += m[k][i] * coeffs[k * 4 + j] as i32;
                }
                tmp[i][j] = (s + 64) >> 7;
            }
        }
        let mut expected = vec![0i16; 16];
        for i in 0..4 {
            for j in 0..4 {
                let mut s = 0i32;
                for k in 0..4 {
                    s += m[k][j] * tmp[i][k];
                }
                expected[i * 4 + j] = ((s + 2048) >> 12).clamp(-32768, 32767) as i16;
            }
        }

        assert_eq!(
            our_result, expected,
            "DST butterfly output doesn't match matrix multiplication\nOurs: {:?}\nExpected: {:?}",
            our_result, expected
        );

        // Also test with coefficient at (1,2) = row 2, col 1
        let mut coeffs2 = vec![0i16; 16];
        coeffs2[2 * 4 + 1] = 200;
        let mut our_result2 = coeffs2.clone();
        transform_4x4_luma(&mut our_result2, 8);

        let mut tmp2 = [[0i32; 4]; 4];
        for j in 0..4 {
            for i in 0..4 {
                let mut s = 0i32;
                for k in 0..4 {
                    s += m[k][i] * coeffs2[k * 4 + j] as i32;
                }
                tmp2[i][j] = (s + 64) >> 7;
            }
        }
        let mut expected2 = vec![0i16; 16];
        for i in 0..4 {
            for j in 0..4 {
                let mut s = 0i32;
                for k in 0..4 {
                    s += m[k][j] * tmp2[i][k];
                }
                expected2[i * 4 + j] = ((s + 2048) >> 12).clamp(-32768, 32767) as i16;
            }
        }
        assert_eq!(
            our_result2, expected2,
            "DST non-DC test failed\nOurs: {:?}\nExpected: {:?}",
            our_result2, expected2
        );
    }

    #[test]
    fn idct_4x4_and_dst_4x4_match_scalar() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for iter in 0..400 {
            let mut block = [0i16; 16];
            for slot in &mut block {
                *slot = if iter % 4 == 0 {
                    rnd() as i16
                } else {
                    (rnd() % 512) as i16 - 256
                };
            }
            for bd in [8, 10, 12] {
                let (mut a, mut b) = (block, block);
                idct_4x4_scalar(&mut a, bd);
                idct_4x4(&mut b, bd);
                assert_eq!(a, b, "idct_4x4 mismatch iter {iter} bd {bd}");

                let (mut c, mut d) = (block, block);
                transform_4x4_luma_scalar(&mut c, bd);
                transform_4x4_luma(&mut d, bd);
                assert_eq!(c, d, "dst_4x4 mismatch iter {iter} bd {bd}");
            }
        }
    }
}
