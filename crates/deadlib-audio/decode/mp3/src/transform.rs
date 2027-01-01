use super::tables;
use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::sync::LazyLock;

static DCT_9: LazyLock<[[[f64; 4]; 2]; 4]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let angle = PI * (i as f64 + 0.5) / 9.0;
        [
            std::array::from_fn(|k| (angle * (2 * k + 2) as f64).cos()),
            std::array::from_fn(|k| (angle * (2 * k + 1) as f64).cos()),
        ]
    })
});

// Lee's DCT-II decomposition. Split symmetric inputs into even and odd
// frequency coefficients. Adjacent odd terms combine by the cosine sum identity.
#[inline(always)]
fn dct_split<const N: usize, const HALF: usize>(
    input: &[f64; N],
    weights: &[f64; HALF],
    inner: impl Fn(&[f64; HALF]) -> [f64; HALF],
) -> [f64; N] {
    let even = inner(&std::array::from_fn(|i| input[i] + input[N - 1 - i]));
    let odd = inner(&std::array::from_fn(|i| {
        (input[i] - input[N - 1 - i]) * weights[i]
    }));
    let mut output = [0.0; N];
    for (i, (&even, pair)) in even.iter().zip(odd.windows(2)).enumerate() {
        output[2 * i] = even;
        output[2 * i + 1] = pair[0] + pair[1];
    }
    output[N - 2] = even[HALF - 1];
    output[N - 1] = odd[HALF - 1];
    output
}

#[inline(always)]
fn dct2(input: &[f64; 2]) -> [f64; 2] {
    [input[0] + input[1], (input[0] - input[1]) * FRAC_1_SQRT_2]
}

#[inline(always)]
fn dct4(input: &[f64; 4]) -> [f64; 4] {
    dct_split(input, &tables::DCT_WEIGHTS_4, dct2)
}

#[inline(always)]
fn dct8(input: &[f64; 8]) -> [f64; 8] {
    dct_split(input, &tables::DCT_WEIGHTS_8, dct4)
}

#[inline(always)]
fn dct16(input: &[f64; 16]) -> [f64; 16] {
    dct_split(input, &tables::DCT_WEIGHTS_16, dct8)
}

#[inline(always)]
pub(super) fn synthesis(input: &[f64; 32], output: &mut [f64; 64]) {
    let dct = dct_split(input, &tables::DCT_WEIGHTS_32, dct16);
    // The MPEG matrix reads DCT-II coefficients 16..80. Extend the
    // computed 0..32 range using cosine reflection and periodicity.
    output[..16].copy_from_slice(&dct[16..]);
    output[16] = 0.0;
    for (destination, sample) in output[17..48].iter_mut().zip(dct[1..].iter().rev()) {
        *destination = -*sample;
    }
    for (destination, sample) in output[48..].iter_mut().zip(dct) {
        *destination = -sample;
    }
}

#[inline(always)]
fn dct9(input: &[f64; 9], coefficients: &[[[f64; 4]; 2]; 4]) -> [f64; 9] {
    // Pair the four mirrored samples. The center contributes only to
    // even coefficients, with alternating sign and unit magnitude.
    let center = input[4];
    let mut dc = center;
    let mut even = [-center, center, -center, center];
    let mut odd = [0.0; 4];
    for (i, [even_weights, odd_weights]) in coefficients.iter().enumerate() {
        let sum = input[i] + input[8 - i];
        let difference = input[i] - input[8 - i];
        dc += sum;
        for k in 0..4 {
            even[k] += sum * even_weights[k];
            odd[k] += difference * odd_weights[k];
        }
    }
    [
        dc, odd[0], even[0], odd[1], even[1], odd[2], even[2], odd[3], even[3],
    ]
}

pub(super) fn imdct_long(input: &[f64; 18], window: &[f64; 36], output: &mut [f64; 36]) {
    // Scaling the input then adding adjacent DCT-II outputs gives DCT-IV.
    let coefficients = &*DCT_9;
    let scaled: [f64; 18] = std::array::from_fn(|i| input[i] * tables::DCT_WEIGHTS_36[i]);
    let dct = dct_split(&scaled, &tables::DCT_WEIGHTS_18, |half| {
        dct9(half, coefficients)
    });
    let mut dct_iv = [0.0; 18];
    for (value, pair) in dct_iv.iter_mut().zip(dct.windows(2)) {
        *value = pair[0] + pair[1];
    }
    dct_iv[17] = dct[17];

    // Unfold the 18 unique values into the 36-sample inverse MDCT.
    for (destination, sample) in output[..9].iter_mut().zip(&dct_iv[9..]) {
        *destination = *sample;
    }
    for (destination, sample) in output[9..27].iter_mut().zip(dct_iv.iter().rev()) {
        *destination = -*sample;
    }
    for (destination, sample) in output[27..].iter_mut().zip(dct_iv) {
        *destination = -sample;
    }
    for (value, &weight) in output.iter_mut().zip(window) {
        *value *= weight;
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
pub(super) mod avx {
    use super::{DCT_9, FRAC_1_SQRT_2, tables};
    use core::arch::x86_64::*;
    use core::ops::{Add, Mul, Sub};

    #[derive(Clone, Copy)]
    pub(crate) struct F64x4(pub(crate) __m256d);

    impl F64x4 {
        #[inline(always)]
        pub(crate) unsafe fn zero() -> Self {
            Self(unsafe { _mm256_setzero_pd() })
        }
        #[inline(always)]
        pub(crate) unsafe fn neg(self) -> Self {
            Self(unsafe { _mm256_xor_pd(self.0, _mm256_set1_pd(-0.0)) })
        }
        #[inline(always)]
        pub(crate) unsafe fn scale(self, s: f64) -> Self {
            Self(unsafe { _mm256_mul_pd(self.0, _mm256_set1_pd(s)) })
        }
    }

    impl Add for F64x4 {
        type Output = Self;
        #[inline(always)]
        fn add(self, rhs: Self) -> Self {
            // SAFETY: Only constructed and used inside `#[target_feature(enable = "avx")]`.
            Self(unsafe { _mm256_add_pd(self.0, rhs.0) })
        }
    }
    impl Sub for F64x4 {
        type Output = Self;
        #[inline(always)]
        fn sub(self, rhs: Self) -> Self {
            // SAFETY: Only constructed and used inside `#[target_feature(enable = "avx")]`.
            Self(unsafe { _mm256_sub_pd(self.0, rhs.0) })
        }
    }
    impl Mul for F64x4 {
        type Output = Self;
        #[inline(always)]
        fn mul(self, rhs: Self) -> Self {
            // SAFETY: Only constructed and used inside `#[target_feature(enable = "avx")]`.
            Self(unsafe { _mm256_mul_pd(self.0, rhs.0) })
        }
    }

    #[derive(Clone, Copy)]
    struct F64x2(__m128d);

    impl F64x2 {
        #[inline(always)]
        unsafe fn scale(self, s: f64) -> Self {
            Self(unsafe { _mm_mul_pd(self.0, _mm_set1_pd(s)) })
        }
    }
    impl Add for F64x2 {
        type Output = Self;
        #[inline(always)]
        fn add(self, rhs: Self) -> Self {
            Self(unsafe { _mm_add_pd(self.0, rhs.0) })
        }
    }
    impl Sub for F64x2 {
        type Output = Self;
        #[inline(always)]
        fn sub(self, rhs: Self) -> Self {
            Self(unsafe { _mm_sub_pd(self.0, rhs.0) })
        }
    }

    /// 4x4 `f64` matrix transpose using pure AVX1 instructions.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn transpose4x4(
        r0: __m256d,
        r1: __m256d,
        r2: __m256d,
        r3: __m256d,
    ) -> [__m256d; 4] {
        let t0 = _mm256_unpacklo_pd(r0, r1);
        let t1 = _mm256_unpackhi_pd(r0, r1);
        let t2 = _mm256_unpacklo_pd(r2, r3);
        let t3 = _mm256_unpackhi_pd(r2, r3);
        [
            _mm256_permute2f128_pd::<0x20>(t0, t2),
            _mm256_permute2f128_pd::<0x20>(t1, t3),
            _mm256_permute2f128_pd::<0x31>(t0, t2),
            _mm256_permute2f128_pd::<0x31>(t1, t3),
        ]
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct_split_x4<const N: usize, const HALF: usize>(
        input: &[F64x4; N],
        weights: &[f64; HALF],
        inner: impl Fn(&[F64x4; HALF]) -> [F64x4; HALF],
    ) -> [F64x4; N] {
        let even = inner(&std::array::from_fn(|i| input[i] + input[N - 1 - i]));
        let odd = inner(&std::array::from_fn(|i| unsafe {
            (input[i] - input[N - 1 - i]).scale(weights[i])
        }));
        let mut output = [unsafe { F64x4::zero() }; N];
        for (i, (&e, pair)) in even.iter().zip(odd.windows(2)).enumerate() {
            output[2 * i] = e;
            output[2 * i + 1] = pair[0] + pair[1];
        }
        output[N - 2] = even[HALF - 1];
        output[N - 1] = odd[HALF - 1];
        output
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct2_x4(input: &[F64x4; 2]) -> [F64x4; 2] {
        [
            input[0] + input[1],
            unsafe { (input[0] - input[1]).scale(FRAC_1_SQRT_2) },
        ]
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct4_x4(input: &[F64x4; 4]) -> [F64x4; 4] {
        unsafe { dct_split_x4(input, &tables::DCT_WEIGHTS_4, |x| dct2_x4(x)) }
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct8_x4(input: &[F64x4; 8]) -> [F64x4; 8] {
        unsafe { dct_split_x4(input, &tables::DCT_WEIGHTS_8, |x| dct4_x4(x)) }
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct16_x4(input: &[F64x4; 16]) -> [F64x4; 16] {
        unsafe { dct_split_x4(input, &tables::DCT_WEIGHTS_16, |x| dct8_x4(x)) }
    }

    /// Four 32-point Lee DCT-II transforms in parallel (lanes 0..3 = slots 0..3).
    /// Bit-for-bit IEEE-754 identical to four calls to scalar `transform::synthesis`.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn synthesis_dct32_x4(input: &[[f64; 32]; 4]) -> [[f64; 32]; 4] {
        let mut cols = [unsafe { F64x4::zero() }; 32];
        for blk in 0..8 {
            let off = blk * 4;
            let [c0, c1, c2, c3] = unsafe {
                transpose4x4(
                    _mm256_loadu_pd(input[0].as_ptr().add(off)),
                    _mm256_loadu_pd(input[1].as_ptr().add(off)),
                    _mm256_loadu_pd(input[2].as_ptr().add(off)),
                    _mm256_loadu_pd(input[3].as_ptr().add(off)),
                )
            };
            cols[off] = F64x4(c0);
            cols[off + 1] = F64x4(c1);
            cols[off + 2] = F64x4(c2);
            cols[off + 3] = F64x4(c3);
        }
        let dct = unsafe { dct_split_x4(&cols, &tables::DCT_WEIGHTS_32, |x| dct16_x4(x)) };
        let mut out = [[0.0f64; 32]; 4];
        for blk in 0..8 {
            let off = blk * 4;
            let [r0, r1, r2, r3] = unsafe {
                transpose4x4(
                    dct[off].0,
                    dct[off + 1].0,
                    dct[off + 2].0,
                    dct[off + 3].0,
                )
            };
            unsafe {
                _mm256_storeu_pd(out[0].as_mut_ptr().add(off), r0);
                _mm256_storeu_pd(out[1].as_mut_ptr().add(off), r1);
                _mm256_storeu_pd(out[2].as_mut_ptr().add(off), r2);
                _mm256_storeu_pd(out[3].as_mut_ptr().add(off), r3);
            }
        }
        out
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct_split_x2<const N: usize, const HALF: usize>(
        input: &[F64x2; N],
        weights: &[f64; HALF],
        inner: impl Fn(&[F64x2; HALF]) -> [F64x2; HALF],
    ) -> [F64x2; N] {
        let even = inner(&std::array::from_fn(|i| input[i] + input[N - 1 - i]));
        let odd = inner(&std::array::from_fn(|i| unsafe {
            (input[i] - input[N - 1 - i]).scale(weights[i])
        }));
        let mut output = [F64x2(_mm_setzero_pd()); N];
        for (i, (&e, pair)) in even.iter().zip(odd.windows(2)).enumerate() {
            output[2 * i] = e;
            output[2 * i + 1] = pair[0] + pair[1];
        }
        output[N - 2] = even[HALF - 1];
        output[N - 1] = odd[HALF - 1];
        output
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct2_x2(input: &[F64x2; 2]) -> [F64x2; 2] {
        [
            input[0] + input[1],
            unsafe { (input[0] - input[1]).scale(FRAC_1_SQRT_2) },
        ]
    }
    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct4_x2(input: &[F64x2; 4]) -> [F64x2; 4] {
        unsafe { dct_split_x2(input, &tables::DCT_WEIGHTS_4, |x| dct2_x2(x)) }
    }
    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct8_x2(input: &[F64x2; 8]) -> [F64x2; 8] {
        unsafe { dct_split_x2(input, &tables::DCT_WEIGHTS_8, |x| dct4_x2(x)) }
    }
    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct16_x2(input: &[F64x2; 16]) -> [F64x2; 16] {
        unsafe { dct_split_x2(input, &tables::DCT_WEIGHTS_16, |x| dct8_x2(x)) }
    }

    /// Two 32-point Lee DCT-II transforms in parallel for the 2-slot granule tail.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn synthesis_dct32_x2(input: &[[f64; 32]; 2]) -> [[f64; 32]; 2] {
        let mut cols = [F64x2(_mm_setzero_pd()); 32];
        for blk in 0..16 {
            let off = blk * 2;
            unsafe {
                let a = _mm_loadu_pd(input[0].as_ptr().add(off));
                let b = _mm_loadu_pd(input[1].as_ptr().add(off));
                cols[off] = F64x2(_mm_unpacklo_pd(a, b));
                cols[off + 1] = F64x2(_mm_unpackhi_pd(a, b));
            }
        }
        let dct = unsafe { dct_split_x2(&cols, &tables::DCT_WEIGHTS_32, |x| dct16_x2(x)) };
        let mut out = [[0.0f64; 32]; 2];
        for blk in 0..16 {
            let off = blk * 2;
            unsafe {
                let a = dct[off].0;
                let b = dct[off + 1].0;
                _mm_storeu_pd(out[0].as_mut_ptr().add(off), _mm_unpacklo_pd(a, b));
                _mm_storeu_pd(out[1].as_mut_ptr().add(off), _mm_unpackhi_pd(a, b));
            }
        }
        out
    }

    /// Unfold a 32-value DCT-II output into a 64-value synthesis ring block using AVX.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn unfold_synthesis_avx(dct: &[f64; 32], output: &mut [f64; 64]) {
        let neg = _mm256_set1_pd(-0.0);
        // output[0..16] = dct[16..32]
        for i in 0..4 {
            let off = i * 4;
            unsafe {
                let v = _mm256_loadu_pd(dct.as_ptr().add(16 + off));
                _mm256_storeu_pd(output.as_mut_ptr().add(off), v);
            }
        }
        output[16] = 0.0;
        // output[17..48] = -dct[31..=1] (31 values: 7x4 + 3)
        let mut dst = 17usize;
        let mut src = 28usize;
        for _ in 0..7 {
            unsafe {
                let v = _mm256_loadu_pd(dct.as_ptr().add(src));
                let sw = _mm256_permute_pd::<0x5>(v);
                let rev = _mm256_permute2f128_pd::<0x01>(sw, sw);
                _mm256_storeu_pd(output.as_mut_ptr().add(dst), _mm256_xor_pd(rev, neg));
            }
            dst += 4;
            src -= 4;
        }
        output[45] = -dct[3];
        output[46] = -dct[2];
        output[47] = -dct[1];
        // output[48..64] = -dct[0..16]
        for i in 0..4 {
            let off = i * 4;
            unsafe {
                let v = _mm256_loadu_pd(dct.as_ptr().add(off));
                _mm256_storeu_pd(output.as_mut_ptr().add(48 + off), _mm256_xor_pd(v, neg));
            }
        }
    }

    #[inline]
    #[target_feature(enable = "avx")]
    unsafe fn dct9_x4(input: &[F64x4; 9], coefficients: &[[[f64; 4]; 2]; 4]) -> [F64x4; 9] {
        let center = input[4];
        let neg_center = unsafe { center.neg() };
        let mut dc = center;
        let mut even = [neg_center, center, neg_center, center];
        let mut odd = [unsafe { F64x4::zero() }; 4];
        for (i, [even_weights, odd_weights]) in coefficients.iter().enumerate() {
            let sum = input[i] + input[8 - i];
            let diff = input[i] - input[8 - i];
            dc = dc + sum;
            for k in 0..4 {
                even[k] = even[k] + unsafe { sum.scale(even_weights[k]) };
                odd[k] = odd[k] + unsafe { diff.scale(odd_weights[k]) };
            }
        }
        [
            dc, odd[0], even[0], odd[1], even[1], odd[2], even[2], odd[3], even[3],
        ]
    }

    /// Load & transpose 4 bands x 18 frequency lines into 18 4-band AVX vectors.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn load_4_bands(bands: &[[f64; 18]; 4]) -> [F64x4; 18] {
        let mut cols = [unsafe { F64x4::zero() }; 18];
        for blk in 0..4 {
            let off = blk * 4;
            let [c0, c1, c2, c3] = unsafe {
                transpose4x4(
                    _mm256_loadu_pd(bands[0].as_ptr().add(off)),
                    _mm256_loadu_pd(bands[1].as_ptr().add(off)),
                    _mm256_loadu_pd(bands[2].as_ptr().add(off)),
                    _mm256_loadu_pd(bands[3].as_ptr().add(off)),
                )
            };
            cols[off] = F64x4(c0);
            cols[off + 1] = F64x4(c1);
            cols[off + 2] = F64x4(c2);
            cols[off + 3] = F64x4(c3);
        }
        // Remaining 2 lines (16, 17) across 4 bands.
        unsafe {
            let a = _mm_loadu_pd(bands[0].as_ptr().add(16));
            let b = _mm_loadu_pd(bands[1].as_ptr().add(16));
            let c = _mm_loadu_pd(bands[2].as_ptr().add(16));
            let d = _mm_loadu_pd(bands[3].as_ptr().add(16));
            let lo01 = _mm_unpacklo_pd(a, b);
            let hi01 = _mm_unpackhi_pd(a, b);
            let lo23 = _mm_unpacklo_pd(c, d);
            let hi23 = _mm_unpackhi_pd(c, d);
            cols[16] = F64x4(_mm256_insertf128_pd::<1>(_mm256_castpd128_pd256(lo01), lo23));
            cols[17] = F64x4(_mm256_insertf128_pd::<1>(_mm256_castpd128_pd256(hi01), hi23));
        }
        cols
    }

    /// Four long-block IMDCTs in parallel (lanes 0..3 = 4 consecutive subbands).
    /// Produces 36 time-domain vectors `[0..18]` (current) and `[18..36]` (overlap).
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn imdct_long_x4(
        input: &[F64x4; 18],
        window: &[f64; 36],
        output: &mut [F64x4; 36],
    ) {
        let coefficients = &*DCT_9;
        let scaled: [F64x4; 18] =
            std::array::from_fn(|i| unsafe { input[i].scale(tables::DCT_WEIGHTS_36[i]) });
        let dct = unsafe {
            dct_split_x4(&scaled, &tables::DCT_WEIGHTS_18, |half| {
                dct9_x4(half, coefficients)
            })
        };
        let mut dct_iv = [unsafe { F64x4::zero() }; 18];
        for (value, pair) in dct_iv.iter_mut().zip(dct.windows(2)) {
            *value = pair[0] + pair[1];
        }
        dct_iv[17] = dct[17];

        for i in 0..9 {
            output[i] = unsafe { dct_iv[9 + i].scale(window[i]) };
        }
        for i in 0..18 {
            output[9 + i] = unsafe { dct_iv[17 - i].neg().scale(window[9 + i]) };
        }
        for i in 0..9 {
            output[27 + i] = unsafe { dct_iv[i].neg().scale(window[27 + i]) };
        }
    }

    /// Four short-block IMDCTs in parallel (lanes 0..3 = 4 consecutive subbands).
    /// Bit-for-bit IEEE-754 identical to scalar short-block IMDCT in `Hybrid::process`.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn imdct_short_x4(input: &[F64x4; 18], output: &mut [F64x4; 36]) {
        let zero = unsafe { F64x4::zero() };
        for v in output.iter_mut() {
            *v = zero;
        }
        for window in 0..3 {
            let base = 6 + 6 * window;
            let s0 = input[window];
            let s1 = input[3 + window];
            let s2 = input[6 + window];
            let s3 = input[9 + window];
            let s4 = input[12 + window];
            let s5 = input[15 + window];
            for n in 0..12 {
                let row = &tables::IMDCT_SHORT[n];
                // Keep exact left-to-right IEEE-754 summation order (`0.0 + s0*c0 + s1*c1 + ...`).
                let mut value = zero;
                value = value + unsafe { s0.scale(row[0]) };
                value = value + unsafe { s1.scale(row[1]) };
                value = value + unsafe { s2.scale(row[2]) };
                value = value + unsafe { s3.scale(row[3]) };
                value = value + unsafe { s4.scale(row[4]) };
                value = value + unsafe { s5.scale(row[5]) };
                output[base + n] = output[base + n] + unsafe { value.scale(tables::WINDOW_SHORT[n]) };
            }
        }
    }

    /// AVX antialiasing butterflies across all `1..=aliases` subband boundaries.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(crate) unsafe fn antialias_avx(input: &mut [f64; 576], aliases: usize) {
        let ptr = input.as_mut_ptr();
        unsafe {
            let cs0 = _mm256_loadu_pd(tables::ALIAS_CS.as_ptr());
            let cs1 = _mm256_loadu_pd(tables::ALIAS_CS.as_ptr().add(4));
            let ca0 = _mm256_loadu_pd(tables::ALIAS_CA.as_ptr());
            let ca1 = _mm256_loadu_pd(tables::ALIAS_CA.as_ptr().add(4));
            for boundary in 1..=aliases {
                let b = 18 * boundary;
                // n = 0..4: up = [b-1, b-2, b-3, b-4], down = [b, b+1, b+2, b+3]
                let up0_raw = _mm256_loadu_pd(ptr.add(b - 4));
                let up0_sw = _mm256_permute_pd::<0x5>(up0_raw);
                let up0 = _mm256_permute2f128_pd::<0x01>(up0_sw, up0_sw);
                let dn0 = _mm256_loadu_pd(ptr.add(b));
                let new_up0 = _mm256_sub_pd(_mm256_mul_pd(up0, cs0), _mm256_mul_pd(dn0, ca0));
                let new_dn0 = _mm256_add_pd(_mm256_mul_pd(dn0, cs0), _mm256_mul_pd(up0, ca0));
                let new_up0_sw = _mm256_permute_pd::<0x5>(new_up0);
                _mm256_storeu_pd(
                    ptr.add(b - 4),
                    _mm256_permute2f128_pd::<0x01>(new_up0_sw, new_up0_sw),
                );
                _mm256_storeu_pd(ptr.add(b), new_dn0);

                // n = 4..8: up = [b-5, b-6, b-7, b-8], down = [b+4, b+5, b+6, b+7]
                let up1_raw = _mm256_loadu_pd(ptr.add(b - 8));
                let up1_sw = _mm256_permute_pd::<0x5>(up1_raw);
                let up1 = _mm256_permute2f128_pd::<0x01>(up1_sw, up1_sw);
                let dn1 = _mm256_loadu_pd(ptr.add(b + 4));
                let new_up1 = _mm256_sub_pd(_mm256_mul_pd(up1, cs1), _mm256_mul_pd(dn1, ca1));
                let new_dn1 = _mm256_add_pd(_mm256_mul_pd(dn1, cs1), _mm256_mul_pd(up1, ca1));
                let new_up1_sw = _mm256_permute_pd::<0x5>(new_up1);
                _mm256_storeu_pd(
                    ptr.add(b - 8),
                    _mm256_permute2f128_pd::<0x01>(new_up1_sw, new_up1_sw),
                );
                _mm256_storeu_pd(ptr.add(b + 4), new_dn1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PI, imdct_long, synthesis};

    #[test]
    fn factorized_transforms_match_direct_mpeg_equations() {
        for basis in 0..32 {
            let input = std::array::from_fn(|i| if i == basis { 1.0 } else { 0.0 });
            let mut actual = [0.0; 64];
            synthesis(&input, &mut actual);
            for (i, sample) in actual.into_iter().enumerate() {
                let expected = (PI / 64.0 * ((16 + i) * (2 * basis + 1)) as f64).cos();
                assert!((sample - expected).abs() < 1e-12, "synthesis {basis}, {i}");
            }
        }
        for basis in 0..18 {
            let input = std::array::from_fn(|i| if i == basis { 1.0 } else { 0.0 });
            let mut actual = [0.0; 36];
            imdct_long(&input, &[1.0; 36], &mut actual);
            for (i, sample) in actual.into_iter().enumerate() {
                let expected = (PI / 72.0 * ((2 * i + 19) * (2 * basis + 1)) as f64).cos();
                assert!((sample - expected).abs() < 1e-12, "IMDCT {basis}, {i}");
            }
        }
    }
}
