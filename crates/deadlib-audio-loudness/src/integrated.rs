// K-weighting coefficients and gating behavior adapted from ebur128 0.1.11.
// Copyright (c) 2011 Jan KokemÃ¼ller
// Copyright (c) 2020 Sebastian DrÃ¶ge <sebastian@centricular.com>
// MIT license: see THIRD_PARTY_LICENSES.txt.

use std::mem::MaybeUninit;

const ABSOLUTE_GATE: f64 = 1.172_465_304_582_298_1e-7;
const SCALE: f64 = 1.0 / 32768.0;
const INLINE_HISTORY: usize = 5000;

#[inline]
const fn active_channels(channels: usize) -> usize {
    match channels {
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5..=8 => 5,
        _ => unreachable!(),
    }
}

#[derive(Clone, Copy)]
enum Kernel {
    Scalar,
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    Sse2,
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    Avx,
}

impl Kernel {
    fn detect() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            if std::is_x86_feature_detected!("avx") {
                return Self::Avx;
            }
            if std::is_x86_feature_detected!("sse2") {
                return Self::Sse2;
            }
        }
        Self::Scalar
    }
}

/// Running energy sums of the 400 ms gates that end within one pass over the
/// audio ring, for mono and stereo.
///
/// The ring holds four 100 ms segments, and the reference adds every gate in
/// ring order, starting at slot 0 even when the gate wraps. The gate that ends
/// with segment k therefore adds the new segments 0..=k and then the previous
/// pass's segments k + 1..4. The first part is shared by all later gates of the
/// pass. The second part is added as the slots are read and overwritten, so the
/// filter loop computes all four sums at once, each in the reference's order.
#[derive(Clone, Copy)]
struct Gates {
    /// Sum of this pass's slots so far.
    current: [f64; 2],
    /// Gates 0..pending have ended and still lack the slots from `index` on.
    ended: [[f64; 2]; 3],
    pending: usize,
}

impl Gates {
    const EMPTY: Self = Self {
        current: [0.0; 2],
        ended: [[0.0; 2]; 3],
        pending: 0,
    };

    /// Pass the old value of a slot about to be overwritten to the ended gates.
    #[inline(always)]
    fn read<const PENDING: usize, const C: usize>(&mut self, old: [f64; C]) {
        for sum in &mut self.ended[..PENDING] {
            for (sum, old) in sum.iter_mut().zip(old) {
                *sum += old;
            }
        }
    }

    #[inline(always)]
    fn write<const C: usize>(&mut self, new: [f64; C]) {
        for (sum, new) in self.current.iter_mut().zip(new) {
            *sum += new;
        }
    }
}

/// Call a filter kernel specialized for the number of pending gates.
macro_rules! with_pending {
    ($pending:expr, $($path:ident)::+ ($($arg:expr),* $(,)?)) => {
        match $pending {
            0 => $($path)::+::<0>($($arg),*),
            1 => $($path)::+::<1>($($arg),*),
            2 => $($path)::+::<2>($($arg),*),
            3 => $($path)::+::<3>($($arg),*),
            _ => unreachable!("a pass over the ring has three earlier gates"),
        }
    };
}

pub(crate) struct Integrated {
    channels: usize,
    active: usize,
    kernel: Kernel,
    a: [f64; 5],
    b: [f64; 5],
    // State stored per active channel index (0..active):
    //   1ch: [0]
    //   2ch: [0, 1]
    //   3ch: [0, 1, 2]
    //   4ch: [0, 1, 2, 3]
    //   5ch: [0, 1, 2, 3, 4]
    // 6..8ch: [0, 1, 2, 4, 5] (dead weight-0 channels are skipped)
    state: [[f64; 4]; 5],
    // Single uninitialized allocation holding:
    // - [0..audio_len]: squared filtered samples `v * v` in packed SIMD layout:
    //     1ch: `stride` scalars
    //     2ch: `stride` `[f64; 2]` pairs
    //     3ch: `stride` `[f64; 2]` pairs (ch 0,1) + `stride` scalars (ch 2)
    //     4ch: `stride` `[f64; 4]` quads
    //   5..8ch: `stride` `[f64; 4]` quads (active 0..4) + `stride` scalars (active 4)
    // - [audio_len..audio_len + INLINE_HISTORY]: inline gated-block history.
    // Every audio slot is written before any gate reads it, and every history
    // slot `< history_len.min(INLINE_HISTORY)` is initialized on push.
    storage: Box<[MaybeUninit<f64>]>,
    audio_len: usize,
    stride: usize,
    step: usize,
    index: usize,
    needed: usize,
    zero_frames: usize,
    // Present for mono and stereo when the ring is exactly one gate long.
    gates: Option<Gates>,
    history_len: usize,
    history_overflow: Vec<f64>,
}

fn coefficients(rate: f64) -> ([f64; 5], [f64; 5]) {
    let k = (std::f64::consts::PI * 1681.974450955533 / rate).tan();
    let q = 0.7071752369554196;
    let vh = 10.0_f64.powf(3.999843853973347 / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let pb = [
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
    ];
    let pa = [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
    let k = (std::f64::consts::PI * 38.13547087602444 / rate).tan();
    let q = 0.5003270373238773;
    let ra = [
        1.0,
        2.0 * (k * k - 1.0) / (1.0 + k / q + k * k),
        (1.0 - k / q + k * k) / (1.0 + k / q + k * k),
    ];
    let rb = [1.0, -2.0, 1.0];
    let convolve = |p: [f64; 3], r: [f64; 3]| {
        [
            p[0] * r[0],
            p[0] * r[1] + p[1] * r[0],
            p[0] * r[2] + p[1] * r[1] + p[2] * r[0],
            p[1] * r[2] + p[2] * r[1],
            p[2] * r[2],
        ]
    };
    (convolve(pa, ra), convolve(pb, rb))
}

// Same thread-local denormal mode as the reference on SSE2. Restore the
// caller's exact MXCSR even during unwinding. On other targets the filter
// clears subnormal states at processing boundaries, as ebur128 does.
#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "sse2"
))]
mod ftz {
    #[cfg(target_arch = "x86")]
    #[allow(deprecated)]
    use std::arch::x86::{_MM_FLUSH_ZERO_ON, _mm_getcsr, _mm_setcsr};
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    use std::arch::x86_64::{_MM_FLUSH_ZERO_ON, _mm_getcsr, _mm_setcsr};
    pub(super) struct Guard(Option<u32>);
    impl Guard {
        #[inline]
        #[allow(deprecated)]
        pub(super) fn new() -> Self {
            // SAFETY: SSE2 is a compile-time requirement; this changes only
            // the current thread and the guard restores the register.
            unsafe {
                let csr = _mm_getcsr();
                if csr & _MM_FLUSH_ZERO_ON != 0 {
                    Self(None)
                } else {
                    _mm_setcsr(csr | _MM_FLUSH_ZERO_ON);
                    Self(Some(csr))
                }
            }
        }
    }
    impl Drop for Guard {
        #[inline]
        #[allow(deprecated)]
        fn drop(&mut self) {
            if let Some(csr) = self.0 {
                // SAFETY: this is the original MXCSR value of the current thread.
                unsafe { _mm_setcsr(csr) }
            }
        }
    }
    pub(super) const ACTIVE: bool = true;
}

#[cfg(not(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "sse2"
)))]
mod ftz {
    pub(super) struct Guard;
    impl Guard {
        #[inline]
        pub(super) fn new() -> Self {
            Self
        }
    }
    pub(super) const ACTIVE: bool = false;
}

#[inline]
fn flush_subnormals(state: &mut [[f64; 4]; 5], active: usize) {
    if !ftz::ACTIVE {
        for ch in &mut state[..active] {
            for s in ch {
                if s.abs() < f64::MIN_POSITIVE {
                    *s = 0.0;
                }
            }
        }
    }
}

#[inline]
fn state_is_exact_zero(state: &[[f64; 4]; 5], active: usize) -> bool {
    let mut bits = 0u64;
    for ch in &state[..active] {
        bits |= ch[0].to_bits() | ch[1].to_bits() | ch[2].to_bits() | ch[3].to_bits();
    }
    bits == 0
}

#[inline]
fn pcm_is_all_zero(pcm: &[i16]) -> bool {
    // SAFETY: i16 has no padding or invalid bit patterns; align_to::<u64>
    // yields valid prefix/middle/suffix slices within pcm.
    let (prefix, words, suffix) = unsafe { pcm.align_to::<u64>() };
    for &s in prefix {
        if s != 0 {
            return false;
        }
    }
    for &w in words {
        if w != 0 {
            return false;
        }
    }
    for &s in suffix {
        if s != 0 {
            return false;
        }
    }
    true
}

#[inline]
fn filter_one_scalar(sample: i16, state: &mut [f64; 4], a: &[f64; 5], b: &[f64; 5]) -> f64 {
    let [s1, s2, s3, s4] = *state;
    let s0 = f64::from(sample) * SCALE - a[1] * s1 - a[2] * s2 - a[3] * s3 - a[4] * s4;
    let v = b[0] * s0 + b[1] * s1 + b[2] * s2 + b[3] * s3 + b[4] * s4;
    *state = [s0, s1, s2, s3];
    v * v
}

/// # Safety
/// `dst` must have `pcm.len()` writable elements, initialized if PENDING > 0.
unsafe fn filter_1ch_scalar<const PENDING: usize>(
    pcm: &[i16],
    dst: *mut f64,
    state: &mut [[f64; 4]; 5],
    a: &[f64; 5],
    b: &[f64; 5],
    gates: &mut Gates,
) {
    let mut s = state[0];
    let mut g = *gates;
    for (i, &sample) in pcm.iter().enumerate() {
        let v2 = filter_one_scalar(sample, &mut s, a, b);
        // SAFETY: i < pcm.len(), and the caller guarantees the slots.
        unsafe {
            let slot = dst.add(i);
            if PENDING > 0 {
                g.read::<PENDING, 1>([slot.read()]);
            }
            slot.write(v2);
        }
        g.write([v2]);
    }
    state[0] = s;
    *gates = g;
}

/// # Safety
/// `dst` must have `pcm.len()` writable elements, initialized if PENDING > 0.
unsafe fn filter_2ch_scalar<const PENDING: usize>(
    pcm: &[i16],
    dst: *mut f64,
    state: &mut [[f64; 4]; 5],
    a: &[f64; 5],
    b: &[f64; 5],
    gates: &mut Gates,
) {
    let mut sl = state[0];
    let mut sr = state[1];
    let mut g = *gates;
    for (i, frame) in pcm.as_chunks::<2>().0.iter().enumerate() {
        let vl = filter_one_scalar(frame[0], &mut sl, a, b);
        let vr = filter_one_scalar(frame[1], &mut sr, a, b);
        // SAFETY: i < frames, and the caller guarantees the slots.
        unsafe {
            let slot = dst.add(i * 2).cast::<[f64; 2]>();
            if PENDING > 0 {
                g.read::<PENDING, 2>(slot.read());
            }
            slot.write([vl, vr]);
        }
        g.write([vl, vr]);
    }
    state[0] = sl;
    state[1] = sr;
    *gates = g;
}

fn filter_3ch_scalar(
    pcm: &[i16],
    dst_pair: *mut f64,
    dst_single: *mut f64,
    state: &mut [[f64; 4]; 5],
    a: &[f64; 5],
    b: &[f64; 5],
) {
    let mut s0 = state[0];
    let mut s1 = state[1];
    let mut s2 = state[2];
    for (i, frame) in pcm.as_chunks::<3>().0.iter().enumerate() {
        let v0 = filter_one_scalar(frame[0], &mut s0, a, b);
        let v1 = filter_one_scalar(frame[1], &mut s1, a, b);
        let v2 = filter_one_scalar(frame[2], &mut s2, a, b);
        // SAFETY: caller guarantees `dst_pair` has `frames * 2` and `dst_single` has `frames` elements.
        unsafe {
            dst_pair.add(i * 2).write(v0);
            dst_pair.add(i * 2 + 1).write(v1);
            dst_single.add(i).write(v2);
        }
    }
    state[0] = s0;
    state[1] = s1;
    state[2] = s2;
}

fn filter_4ch_scalar(
    pcm: &[i16],
    dst_quad: *mut f64,
    state: &mut [[f64; 4]; 5],
    a: &[f64; 5],
    b: &[f64; 5],
) {
    let mut s = [state[0], state[1], state[2], state[3]];
    for (i, frame) in pcm.as_chunks::<4>().0.iter().enumerate() {
        for ch in 0..4 {
            let v2 = filter_one_scalar(frame[ch], &mut s[ch], a, b);
            // SAFETY: caller guarantees `dst_quad` has `frames * 4` writable elements.
            unsafe { dst_quad.add(i * 4 + ch).write(v2) };
        }
    }
    state[0..4].copy_from_slice(&s);
}

fn filter_5active_scalar<const C: usize, const I3: usize, const I4: usize>(
    pcm: &[i16],
    dst_quad: *mut f64,
    dst_single: *mut f64,
    state: &mut [[f64; 4]; 5],
    a: &[f64; 5],
    b: &[f64; 5],
) {
    let mut s = *state;
    let map = [0, 1, 2, I3, I4];
    for (i, frame) in pcm.as_chunks::<C>().0.iter().enumerate() {
        for k in 0..4 {
            let v2 = filter_one_scalar(frame[map[k]], &mut s[k], a, b);
            // SAFETY: caller guarantees `dst_quad` has `frames * 4` writable elements.
            unsafe { dst_quad.add(i * 4 + k).write(v2) };
        }
        let v4 = filter_one_scalar(frame[map[4]], &mut s[4], a, b);
        // SAFETY: caller guarantees `dst_single` has `frames` writable elements.
        unsafe { dst_single.add(i).write(v4) };
    }
    *state = s;
}

#[inline]
unsafe fn sum_1ch_range_scalar(ptr: *const f64, len: usize, mut sum: f64) -> f64 {
    let mut i = 0;
    while i + 4 <= len {
        // SAFETY: i + 4 <= len and caller guarantees ptr..ptr+len is initialized.
        unsafe {
            sum += *ptr.add(i);
            sum += *ptr.add(i + 1);
            sum += *ptr.add(i + 2);
            sum += *ptr.add(i + 3);
        }
        i += 4;
    }
    while i < len {
        // SAFETY: i < len and ptr..ptr+len is initialized.
        sum += unsafe { *ptr.add(i) };
        i += 1;
    }
    sum
}

#[inline]
unsafe fn sum_2ch_range_scalar(ptr: *const f64, len: usize, mut sum: [f64; 2]) -> [f64; 2] {
    for i in 0..len {
        // SAFETY: i < len and caller guarantees ptr..ptr+len*2 is initialized.
        unsafe {
            sum[0] += *ptr.add(i * 2);
            sum[1] += *ptr.add(i * 2 + 1);
        }
    }
    sum
}

#[inline]
unsafe fn sum_4ch_range_scalar(ptr: *const f64, len: usize, mut sum: [f64; 4]) -> [f64; 4] {
    for i in 0..len {
        // SAFETY: i < len and caller guarantees ptr..ptr+len*4 is initialized.
        unsafe {
            let p = ptr.add(i * 4);
            sum[0] += *p;
            sum[1] += *p.add(1);
            sum[2] += *p.add(2);
            sum[3] += *p.add(3);
        }
    }
    sum
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod x86 {
    use super::{Gates, SCALE};
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    // Exact non-FMA IEEE-754 step on a 2-channel __m128d vector.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    unsafe fn step_2ch_sse2(
        x: __m128d,
        s1: __m128d,
        s2: __m128d,
        s3: __m128d,
        s4: __m128d,
        a1: __m128d,
        a2: __m128d,
        a3: __m128d,
        a4: __m128d,
        b0: __m128d,
        b1: __m128d,
        b2: __m128d,
        b3: __m128d,
        b4: __m128d,
        scale: __m128d,
    ) -> (__m128d, __m128d) {
        // SAFETY: caller ensures SSE2 (or AVX) target feature is active.
        unsafe {
            let scaled = _mm_mul_pd(x, scale);
            let t1 = _mm_sub_pd(scaled, _mm_mul_pd(a1, s1));
            let t2 = _mm_sub_pd(t1, _mm_mul_pd(a2, s2));
            let t3 = _mm_sub_pd(t2, _mm_mul_pd(a3, s3));
            let s0 = _mm_sub_pd(t3, _mm_mul_pd(a4, s4));
            let v1 = _mm_add_pd(_mm_mul_pd(b0, s0), _mm_mul_pd(b1, s1));
            let v2 = _mm_add_pd(v1, _mm_mul_pd(b2, s2));
            let v3 = _mm_add_pd(v2, _mm_mul_pd(b3, s3));
            let v = _mm_add_pd(v3, _mm_mul_pd(b4, s4));
            (s0, _mm_mul_pd(v, v))
        }
    }

    // Exact non-FMA IEEE-754 step on a 4-channel __m256d vector (AVX, no FMA).
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    unsafe fn step_4ch_avx(
        x: __m256d,
        s1: __m256d,
        s2: __m256d,
        s3: __m256d,
        s4: __m256d,
        a1: __m256d,
        a2: __m256d,
        a3: __m256d,
        a4: __m256d,
        b0: __m256d,
        b1: __m256d,
        b2: __m256d,
        b3: __m256d,
        b4: __m256d,
        scale: __m256d,
    ) -> (__m256d, __m256d) {
        // SAFETY: caller ensures AVX target feature is active.
        unsafe {
            let scaled = _mm256_mul_pd(x, scale);
            let t1 = _mm256_sub_pd(scaled, _mm256_mul_pd(a1, s1));
            let t2 = _mm256_sub_pd(t1, _mm256_mul_pd(a2, s2));
            let t3 = _mm256_sub_pd(t2, _mm256_mul_pd(a3, s3));
            let s0 = _mm256_sub_pd(t3, _mm256_mul_pd(a4, s4));
            let v1 = _mm256_add_pd(_mm256_mul_pd(b0, s0), _mm256_mul_pd(b1, s1));
            let v2 = _mm256_add_pd(v1, _mm256_mul_pd(b2, s2));
            let v3 = _mm256_add_pd(v2, _mm256_mul_pd(b3, s3));
            let v = _mm256_add_pd(v3, _mm256_mul_pd(b4, s4));
            (s0, _mm256_mul_pd(v, v))
        }
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn step_1ch_scalar(
        sample: i16,
        s1: f64,
        s2: f64,
        s3: f64,
        s4: f64,
        a1: f64,
        a2: f64,
        a3: f64,
        a4: f64,
        b0: f64,
        b1: f64,
        b2: f64,
        b3: f64,
        b4: f64,
    ) -> (f64, f64) {
        let s0 = f64::from(sample) * SCALE - a1 * s1 - a2 * s2 - a3 * s3 - a4 * s4;
        let v = b0 * s0 + b1 * s1 + b2 * s2 + b3 * s3 + b4 * s4;
        (s0, v * v)
    }

    // 1ch AVX kernel: 3-operand VEX scalar FP eliminates SSE2 register copies
    // and 4x unrolling eliminates state-rotation moves.
    #[target_feature(enable = "avx")]
    pub(super) unsafe fn filter_1ch_avx<const PENDING: usize>(
        pcm: &[i16],
        dst: *mut f64,
        state: &mut [[f64; 4]; 5],
        a: &[f64; 5],
        b: &[f64; 5],
        gates: &mut Gates,
    ) {
        let [mut s1, mut s2, mut s3, mut s4] = state[0];
        let [_, a1, a2, a3, a4] = *a;
        let [b0, b1, b2, b3, b4] = *b;
        let mut g = *gates;
        // SAFETY (each call): the slot is within the len elements of dst, which
        // the caller has initialized if PENDING > 0.
        let mut store = |slot: *mut f64, v: f64| unsafe {
            if PENDING > 0 {
                g.read::<PENDING, 1>([slot.read()]);
            }
            slot.write(v);
            g.write([v]);
        };
        let len = pcm.len();
        let src = pcm.as_ptr();
        let mut i = 0;
        while i + 4 <= len {
            // SAFETY: i + 4 <= len; caller guarantees dst has len writable elements.
            unsafe {
                let (n0, v0) = step_1ch_scalar(
                    *src.add(i),
                    s1,
                    s2,
                    s3,
                    s4,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                store(dst.add(i), v0);
                let (n1, v1) = step_1ch_scalar(
                    *src.add(i + 1),
                    n0,
                    s1,
                    s2,
                    s3,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                store(dst.add(i + 1), v1);
                let (n2, v2) = step_1ch_scalar(
                    *src.add(i + 2),
                    n1,
                    n0,
                    s1,
                    s2,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                store(dst.add(i + 2), v2);
                let (n3, v3) = step_1ch_scalar(
                    *src.add(i + 3),
                    n2,
                    n1,
                    n0,
                    s1,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                store(dst.add(i + 3), v3);
                s1 = n3;
                s2 = n2;
                s3 = n1;
                s4 = n0;
            }
            i += 4;
        }
        while i < len {
            // SAFETY: i < len; caller guarantees dst has len writable elements.
            unsafe {
                let (s0, v2) = step_1ch_scalar(
                    *src.add(i),
                    s1,
                    s2,
                    s3,
                    s4,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                store(dst.add(i), v2);
                s4 = s3;
                s3 = s2;
                s2 = s1;
                s1 = s0;
            }
            i += 1;
        }
        state[0] = [s1, s2, s3, s4];
        *gates = g;
    }

    macro_rules! def_filter_2ch {
        ($name:ident, $feature:literal) => {
            #[target_feature(enable = $feature)]
            pub(super) unsafe fn $name<const PENDING: usize>(
                pcm: &[i16],
                dst: *mut f64,
                state: &mut [[f64; 4]; 5],
                a: &[f64; 5],
                b: &[f64; 5],
                gates: &mut Gates,
            ) {
                // SAFETY: target feature is enabled by attribute; dst has frames*2 elements.
                unsafe {
                    let mut s1 = _mm_set_pd(state[1][0], state[0][0]);
                    let mut s2 = _mm_set_pd(state[1][1], state[0][1]);
                    let mut s3 = _mm_set_pd(state[1][2], state[0][2]);
                    let mut s4 = _mm_set_pd(state[1][3], state[0][3]);
                    let a1 = _mm_set1_pd(a[1]);
                    let a2 = _mm_set1_pd(a[2]);
                    let a3 = _mm_set1_pd(a[3]);
                    let a4 = _mm_set1_pd(a[4]);
                    let b0 = _mm_set1_pd(b[0]);
                    let b1 = _mm_set1_pd(b[1]);
                    let b2 = _mm_set1_pd(b[2]);
                    let b3 = _mm_set1_pd(b[3]);
                    let b4 = _mm_set1_pd(b[4]);
                    let scale = _mm_set1_pd(SCALE);

                    let mut current = _mm_loadu_pd(gates.current.as_ptr());
                    let mut ended = [_mm_setzero_pd(); PENDING];
                    for (sum, ended) in ended.iter_mut().zip(&gates.ended) {
                        *sum = _mm_loadu_pd(ended.as_ptr());
                    }
                    let mut store = |slot: *mut f64, v: __m128d| {
                        if PENDING > 0 {
                            let old = _mm_loadu_pd(slot);
                            for sum in &mut ended {
                                *sum = _mm_add_pd(*sum, old);
                            }
                        }
                        _mm_storeu_pd(slot, v);
                        current = _mm_add_pd(current, v);
                    };

                    let frames = pcm.len() / 2;
                    let src = pcm.as_ptr();
                    let mut i = 0;
                    while i + 4 <= frames {
                        let raw = _mm_loadu_si128(src.add(i * 2).cast::<__m128i>());
                        let lo = _mm_srai_epi32(_mm_unpacklo_epi16(raw, raw), 16);
                        let hi = _mm_srai_epi32(_mm_unpackhi_epi16(raw, raw), 16);

                        let x0 = _mm_cvtepi32_pd(lo);
                        let x1 = _mm_cvtepi32_pd(_mm_srli_si128(lo, 8));
                        let x2 = _mm_cvtepi32_pd(hi);
                        let x3 = _mm_cvtepi32_pd(_mm_srli_si128(hi, 8));

                        let (n0, v0) = step_2ch_sse2(
                            x0, s1, s2, s3, s4, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                        );
                        store(dst.add(i * 2), v0);
                        let (n1, v1) = step_2ch_sse2(
                            x1, n0, s1, s2, s3, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                        );
                        store(dst.add(i * 2 + 2), v1);
                        let (n2, v2) = step_2ch_sse2(
                            x2, n1, n0, s1, s2, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                        );
                        store(dst.add(i * 2 + 4), v2);
                        let (n3, v3) = step_2ch_sse2(
                            x3, n2, n1, n0, s1, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                        );
                        store(dst.add(i * 2 + 6), v3);

                        s1 = n3;
                        s2 = n2;
                        s3 = n1;
                        s4 = n0;
                        i += 4;
                    }
                    while i < frames {
                        let x =
                            _mm_set_pd(f64::from(*src.add(i * 2 + 1)), f64::from(*src.add(i * 2)));
                        let (s0, v2) = step_2ch_sse2(
                            x, s1, s2, s3, s4, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                        );
                        store(dst.add(i * 2), v2);
                        s4 = s3;
                        s3 = s2;
                        s2 = s1;
                        s1 = s0;
                        i += 1;
                    }
                    _mm_storeu_pd(gates.current.as_mut_ptr(), current);
                    for (sum, ended) in ended.iter().zip(&mut gates.ended) {
                        _mm_storeu_pd(ended.as_mut_ptr(), *sum);
                    }
                    let mut tmp = [[0.0f64; 2]; 4];
                    _mm_storeu_pd(tmp[0].as_mut_ptr(), s1);
                    _mm_storeu_pd(tmp[1].as_mut_ptr(), s2);
                    _mm_storeu_pd(tmp[2].as_mut_ptr(), s3);
                    _mm_storeu_pd(tmp[3].as_mut_ptr(), s4);
                    state[0] = [tmp[0][0], tmp[1][0], tmp[2][0], tmp[3][0]];
                    state[1] = [tmp[0][1], tmp[1][1], tmp[2][1], tmp[3][1]];
                }
            }
        };
    }

    def_filter_2ch!(filter_2ch_sse2, "sse2");
    def_filter_2ch!(filter_2ch_avx, "avx");

    // 3ch: ch 0,1 in __m128d + ch 2 in scalar overlapped in the same loop.
    macro_rules! def_filter_3ch {
        ($name:ident, $feature:literal) => {
            #[target_feature(enable = $feature)]
            pub(super) unsafe fn $name(
                pcm: &[i16],
                dst_pair: *mut f64,
                dst_single: *mut f64,
                state: &mut [[f64; 4]; 5],
                a: &[f64; 5],
                b: &[f64; 5],
            ) {
                // SAFETY: target feature enabled; dst buffers sized for frames.
                unsafe {
                    let mut s1 = _mm_set_pd(state[1][0], state[0][0]);
                    let mut s2 = _mm_set_pd(state[1][1], state[0][1]);
                    let mut s3 = _mm_set_pd(state[1][2], state[0][2]);
                    let mut s4 = _mm_set_pd(state[1][3], state[0][3]);
                    let [mut c1, mut c2, mut c3, mut c4] = state[2];
                    let a1v = _mm_set1_pd(a[1]);
                    let a2v = _mm_set1_pd(a[2]);
                    let a3v = _mm_set1_pd(a[3]);
                    let a4v = _mm_set1_pd(a[4]);
                    let b0v = _mm_set1_pd(b[0]);
                    let b1v = _mm_set1_pd(b[1]);
                    let b2v = _mm_set1_pd(b[2]);
                    let b3v = _mm_set1_pd(b[3]);
                    let b4v = _mm_set1_pd(b[4]);
                    let scalev = _mm_set1_pd(SCALE);
                    let [_, a1, a2, a3, a4] = *a;
                    let [b0, b1, b2, b3, b4] = *b;

                    let frames = pcm.len() / 3;
                    let src = pcm.as_ptr();
                    for i in 0..frames {
                        let base = i * 3;
                        let x01 =
                            _mm_set_pd(f64::from(*src.add(base + 1)), f64::from(*src.add(base)));
                        let (s0, v01) = step_2ch_sse2(
                            x01, s1, s2, s3, s4, a1v, a2v, a3v, a4v, b0v, b1v, b2v, b3v, b4v,
                            scalev,
                        );
                        let (c0, v2) = step_1ch_scalar(
                            *src.add(base + 2),
                            c1,
                            c2,
                            c3,
                            c4,
                            a1,
                            a2,
                            a3,
                            a4,
                            b0,
                            b1,
                            b2,
                            b3,
                            b4,
                        );
                        _mm_storeu_pd(dst_pair.add(i * 2), v01);
                        dst_single.add(i).write(v2);
                        s4 = s3;
                        s3 = s2;
                        s2 = s1;
                        s1 = s0;
                        c4 = c3;
                        c3 = c2;
                        c2 = c1;
                        c1 = c0;
                    }
                    let mut tmp = [[0.0f64; 2]; 4];
                    _mm_storeu_pd(tmp[0].as_mut_ptr(), s1);
                    _mm_storeu_pd(tmp[1].as_mut_ptr(), s2);
                    _mm_storeu_pd(tmp[2].as_mut_ptr(), s3);
                    _mm_storeu_pd(tmp[3].as_mut_ptr(), s4);
                    state[0] = [tmp[0][0], tmp[1][0], tmp[2][0], tmp[3][0]];
                    state[1] = [tmp[0][1], tmp[1][1], tmp[2][1], tmp[3][1]];
                    state[2] = [c1, c2, c3, c4];
                }
            }
        };
    }

    def_filter_3ch!(filter_3ch_sse2, "sse2");
    def_filter_3ch!(filter_3ch_avx, "avx");

    // 4ch AVX: all 4 channels in one __m256d vector!
    #[target_feature(enable = "avx")]
    pub(super) unsafe fn filter_4ch_avx(
        pcm: &[i16],
        dst_quad: *mut f64,
        state: &mut [[f64; 4]; 5],
        a: &[f64; 5],
        b: &[f64; 5],
    ) {
        // SAFETY: AVX enabled; dst_quad has frames * 4 writable elements.
        unsafe {
            let mut s1 = _mm256_set_pd(state[3][0], state[2][0], state[1][0], state[0][0]);
            let mut s2 = _mm256_set_pd(state[3][1], state[2][1], state[1][1], state[0][1]);
            let mut s3 = _mm256_set_pd(state[3][2], state[2][2], state[1][2], state[0][2]);
            let mut s4 = _mm256_set_pd(state[3][3], state[2][3], state[1][3], state[0][3]);
            let a1 = _mm256_set1_pd(a[1]);
            let a2 = _mm256_set1_pd(a[2]);
            let a3 = _mm256_set1_pd(a[3]);
            let a4 = _mm256_set1_pd(a[4]);
            let b0 = _mm256_set1_pd(b[0]);
            let b1 = _mm256_set1_pd(b[1]);
            let b2 = _mm256_set1_pd(b[2]);
            let b3 = _mm256_set1_pd(b[3]);
            let b4 = _mm256_set1_pd(b[4]);
            let scale = _mm256_set1_pd(SCALE);

            let frames = pcm.len() / 4;
            let src = pcm.as_ptr();
            let mut i = 0;
            while i + 2 <= frames {
                let raw = _mm_loadu_si128(src.add(i * 4).cast::<__m128i>());
                let lo = _mm_srai_epi32(_mm_unpacklo_epi16(raw, raw), 16);
                let hi = _mm_srai_epi32(_mm_unpackhi_epi16(raw, raw), 16);
                let x0 = _mm256_cvtepi32_pd(lo);
                let x1 = _mm256_cvtepi32_pd(hi);

                let (n0, v0) = step_4ch_avx(
                    x0, s1, s2, s3, s4, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                );
                _mm256_storeu_pd(dst_quad.add(i * 4), v0);
                let (n1, v1) = step_4ch_avx(
                    x1, n0, s1, s2, s3, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                );
                _mm256_storeu_pd(dst_quad.add(i * 4 + 4), v1);

                s4 = s2;
                s3 = s1;
                s2 = n0;
                s1 = n1;
                i += 2;
            }
            if i < frames {
                let raw = _mm_loadl_epi64(src.add(i * 4).cast::<__m128i>());
                let lo = _mm_srai_epi32(_mm_unpacklo_epi16(raw, raw), 16);
                let x = _mm256_cvtepi32_pd(lo);
                let (s0, v2) =
                    step_4ch_avx(x, s1, s2, s3, s4, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale);
                _mm256_storeu_pd(dst_quad.add(i * 4), v2);
                s4 = s3;
                s3 = s2;
                s2 = s1;
                s1 = s0;
            }
            let mut tmp = [[0.0f64; 4]; 4];
            _mm256_storeu_pd(tmp[0].as_mut_ptr(), s1);
            _mm256_storeu_pd(tmp[1].as_mut_ptr(), s2);
            _mm256_storeu_pd(tmp[2].as_mut_ptr(), s3);
            _mm256_storeu_pd(tmp[3].as_mut_ptr(), s4);
            for ch in 0..4 {
                state[ch] = [tmp[0][ch], tmp[1][ch], tmp[2][ch], tmp[3][ch]];
            }
        }
    }

    // 4ch SSE2 fallback: two independent __m128d pairs overlapped in one loop.
    #[target_feature(enable = "sse2")]
    pub(super) unsafe fn filter_4ch_sse2(
        pcm: &[i16],
        dst_quad: *mut f64,
        state: &mut [[f64; 4]; 5],
        a: &[f64; 5],
        b: &[f64; 5],
    ) {
        // SAFETY: SSE2 enabled; dst_quad has frames * 4 writable elements.
        unsafe {
            let mut l1 = _mm_set_pd(state[1][0], state[0][0]);
            let mut l2 = _mm_set_pd(state[1][1], state[0][1]);
            let mut l3 = _mm_set_pd(state[1][2], state[0][2]);
            let mut l4 = _mm_set_pd(state[1][3], state[0][3]);
            let mut h1 = _mm_set_pd(state[3][0], state[2][0]);
            let mut h2 = _mm_set_pd(state[3][1], state[2][1]);
            let mut h3 = _mm_set_pd(state[3][2], state[2][2]);
            let mut h4 = _mm_set_pd(state[3][3], state[2][3]);
            let a1 = _mm_set1_pd(a[1]);
            let a2 = _mm_set1_pd(a[2]);
            let a3 = _mm_set1_pd(a[3]);
            let a4 = _mm_set1_pd(a[4]);
            let b0 = _mm_set1_pd(b[0]);
            let b1 = _mm_set1_pd(b[1]);
            let b2 = _mm_set1_pd(b[2]);
            let b3 = _mm_set1_pd(b[3]);
            let b4 = _mm_set1_pd(b[4]);
            let scale = _mm_set1_pd(SCALE);

            let frames = pcm.len() / 4;
            let src = pcm.as_ptr();
            for i in 0..frames {
                let raw = _mm_loadl_epi64(src.add(i * 4).cast::<__m128i>());
                let w = _mm_srai_epi32(_mm_unpacklo_epi16(raw, raw), 16);
                let xl = _mm_cvtepi32_pd(w);
                let xh = _mm_cvtepi32_pd(_mm_srli_si128(w, 8));
                let (l0, vl) = step_2ch_sse2(
                    xl, l1, l2, l3, l4, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                );
                let (h0, vh) = step_2ch_sse2(
                    xh, h1, h2, h3, h4, a1, a2, a3, a4, b0, b1, b2, b3, b4, scale,
                );
                _mm_storeu_pd(dst_quad.add(i * 4), vl);
                _mm_storeu_pd(dst_quad.add(i * 4 + 2), vh);
                l4 = l3;
                l3 = l2;
                l2 = l1;
                l1 = l0;
                h4 = h3;
                h3 = h2;
                h2 = h1;
                h1 = h0;
            }
            let mut tl = [[0.0f64; 2]; 4];
            let mut th = [[0.0f64; 2]; 4];
            _mm_storeu_pd(tl[0].as_mut_ptr(), l1);
            _mm_storeu_pd(tl[1].as_mut_ptr(), l2);
            _mm_storeu_pd(tl[2].as_mut_ptr(), l3);
            _mm_storeu_pd(tl[3].as_mut_ptr(), l4);
            _mm_storeu_pd(th[0].as_mut_ptr(), h1);
            _mm_storeu_pd(th[1].as_mut_ptr(), h2);
            _mm_storeu_pd(th[2].as_mut_ptr(), h3);
            _mm_storeu_pd(th[3].as_mut_ptr(), h4);
            state[0] = [tl[0][0], tl[1][0], tl[2][0], tl[3][0]];
            state[1] = [tl[0][1], tl[1][1], tl[2][1], tl[3][1]];
            state[2] = [th[0][0], th[1][0], th[2][0], th[3][0]];
            state[3] = [th[0][1], th[1][1], th[2][1], th[3][1]];
        }
    }

    // 5..8ch AVX: 4 active channels in __m256d + 5th active channel in scalar overlapped!
    #[target_feature(enable = "avx")]
    pub(super) unsafe fn filter_5active_avx<const C: usize, const I3: usize, const I4: usize>(
        pcm: &[i16],
        dst_quad: *mut f64,
        dst_single: *mut f64,
        state: &mut [[f64; 4]; 5],
        a: &[f64; 5],
        b: &[f64; 5],
    ) {
        // SAFETY: AVX enabled; dst buffers sized for frames.
        unsafe {
            let mut s1 = _mm256_set_pd(state[3][0], state[2][0], state[1][0], state[0][0]);
            let mut s2 = _mm256_set_pd(state[3][1], state[2][1], state[1][1], state[0][1]);
            let mut s3 = _mm256_set_pd(state[3][2], state[2][2], state[1][2], state[0][2]);
            let mut s4 = _mm256_set_pd(state[3][3], state[2][3], state[1][3], state[0][3]);
            let [mut c1, mut c2, mut c3, mut c4] = state[4];
            let a1v = _mm256_set1_pd(a[1]);
            let a2v = _mm256_set1_pd(a[2]);
            let a3v = _mm256_set1_pd(a[3]);
            let a4v = _mm256_set1_pd(a[4]);
            let b0v = _mm256_set1_pd(b[0]);
            let b1v = _mm256_set1_pd(b[1]);
            let b2v = _mm256_set1_pd(b[2]);
            let b3v = _mm256_set1_pd(b[3]);
            let b4v = _mm256_set1_pd(b[4]);
            let scalev = _mm256_set1_pd(SCALE);
            let [_, a1, a2, a3, a4] = *a;
            let [b0, b1, b2, b3, b4] = *b;

            let frames = pcm.len() / C;
            let src = pcm.as_ptr();
            for i in 0..frames {
                let base = i * C;
                let x4 = if I3 == 3 {
                    let raw = _mm_loadl_epi64(src.add(base).cast::<__m128i>());
                    let w = _mm_srai_epi32(_mm_unpacklo_epi16(raw, raw), 16);
                    _mm256_cvtepi32_pd(w)
                } else {
                    let w = _mm_set_epi32(
                        i32::from(*src.add(base + I3)),
                        i32::from(*src.add(base + 2)),
                        i32::from(*src.add(base + 1)),
                        i32::from(*src.add(base)),
                    );
                    _mm256_cvtepi32_pd(w)
                };
                let (s0, v4) = step_4ch_avx(
                    x4, s1, s2, s3, s4, a1v, a2v, a3v, a4v, b0v, b1v, b2v, b3v, b4v, scalev,
                );
                let (c0, v1) = step_1ch_scalar(
                    *src.add(base + I4),
                    c1,
                    c2,
                    c3,
                    c4,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                _mm256_storeu_pd(dst_quad.add(i * 4), v4);
                dst_single.add(i).write(v1);
                s4 = s3;
                s3 = s2;
                s2 = s1;
                s1 = s0;
                c4 = c3;
                c3 = c2;
                c2 = c1;
                c1 = c0;
            }
            let mut tmp = [[0.0f64; 4]; 4];
            _mm256_storeu_pd(tmp[0].as_mut_ptr(), s1);
            _mm256_storeu_pd(tmp[1].as_mut_ptr(), s2);
            _mm256_storeu_pd(tmp[2].as_mut_ptr(), s3);
            _mm256_storeu_pd(tmp[3].as_mut_ptr(), s4);
            for ch in 0..4 {
                state[ch] = [tmp[0][ch], tmp[1][ch], tmp[2][ch], tmp[3][ch]];
            }
            state[4] = [c1, c2, c3, c4];
        }
    }

    // 5..8ch SSE2 fallback: two __m128d pairs + 1 scalar overlapped!
    #[target_feature(enable = "sse2")]
    pub(super) unsafe fn filter_5active_sse2<const C: usize, const I3: usize, const I4: usize>(
        pcm: &[i16],
        dst_quad: *mut f64,
        dst_single: *mut f64,
        state: &mut [[f64; 4]; 5],
        a: &[f64; 5],
        b: &[f64; 5],
    ) {
        // SAFETY: SSE2 enabled; dst buffers sized for frames.
        unsafe {
            let mut l1 = _mm_set_pd(state[1][0], state[0][0]);
            let mut l2 = _mm_set_pd(state[1][1], state[0][1]);
            let mut l3 = _mm_set_pd(state[1][2], state[0][2]);
            let mut l4 = _mm_set_pd(state[1][3], state[0][3]);
            let mut h1 = _mm_set_pd(state[3][0], state[2][0]);
            let mut h2 = _mm_set_pd(state[3][1], state[2][1]);
            let mut h3 = _mm_set_pd(state[3][2], state[2][2]);
            let mut h4 = _mm_set_pd(state[3][3], state[2][3]);
            let [mut c1, mut c2, mut c3, mut c4] = state[4];
            let a1v = _mm_set1_pd(a[1]);
            let a2v = _mm_set1_pd(a[2]);
            let a3v = _mm_set1_pd(a[3]);
            let a4v = _mm_set1_pd(a[4]);
            let b0v = _mm_set1_pd(b[0]);
            let b1v = _mm_set1_pd(b[1]);
            let b2v = _mm_set1_pd(b[2]);
            let b3v = _mm_set1_pd(b[3]);
            let b4v = _mm_set1_pd(b[4]);
            let scalev = _mm_set1_pd(SCALE);
            let [_, a1, a2, a3, a4] = *a;
            let [b0, b1, b2, b3, b4] = *b;

            let frames = pcm.len() / C;
            let src = pcm.as_ptr();
            for i in 0..frames {
                let base = i * C;
                let xl = _mm_set_pd(f64::from(*src.add(base + 1)), f64::from(*src.add(base)));
                let xh = _mm_set_pd(
                    f64::from(*src.add(base + I3)),
                    f64::from(*src.add(base + 2)),
                );
                let (l0, vl) = step_2ch_sse2(
                    xl, l1, l2, l3, l4, a1v, a2v, a3v, a4v, b0v, b1v, b2v, b3v, b4v, scalev,
                );
                let (h0, vh) = step_2ch_sse2(
                    xh, h1, h2, h3, h4, a1v, a2v, a3v, a4v, b0v, b1v, b2v, b3v, b4v, scalev,
                );
                let (c0, v1) = step_1ch_scalar(
                    *src.add(base + I4),
                    c1,
                    c2,
                    c3,
                    c4,
                    a1,
                    a2,
                    a3,
                    a4,
                    b0,
                    b1,
                    b2,
                    b3,
                    b4,
                );
                _mm_storeu_pd(dst_quad.add(i * 4), vl);
                _mm_storeu_pd(dst_quad.add(i * 4 + 2), vh);
                dst_single.add(i).write(v1);
                l4 = l3;
                l3 = l2;
                l2 = l1;
                l1 = l0;
                h4 = h3;
                h3 = h2;
                h2 = h1;
                h1 = h0;
                c4 = c3;
                c3 = c2;
                c2 = c1;
                c1 = c0;
            }
            let mut tl = [[0.0f64; 2]; 4];
            let mut th = [[0.0f64; 2]; 4];
            _mm_storeu_pd(tl[0].as_mut_ptr(), l1);
            _mm_storeu_pd(tl[1].as_mut_ptr(), l2);
            _mm_storeu_pd(tl[2].as_mut_ptr(), l3);
            _mm_storeu_pd(tl[3].as_mut_ptr(), l4);
            _mm_storeu_pd(th[0].as_mut_ptr(), h1);
            _mm_storeu_pd(th[1].as_mut_ptr(), h2);
            _mm_storeu_pd(th[2].as_mut_ptr(), h3);
            _mm_storeu_pd(th[3].as_mut_ptr(), h4);
            state[0] = [tl[0][0], tl[1][0], tl[2][0], tl[3][0]];
            state[1] = [tl[0][1], tl[1][1], tl[2][1], tl[3][1]];
            state[2] = [th[0][0], th[1][0], th[2][0], th[3][0]];
            state[3] = [th[0][1], th[1][1], th[2][1], th[3][1]];
            state[4] = [c1, c2, c3, c4];
        }
    }

    // Sequential SIMD energy summation: exact lane-wise left-to-right IEEE-754 order!
    #[target_feature(enable = "sse2")]
    pub(super) unsafe fn sum_2ch_sse2(ptr: *const f64, len: usize, init: [f64; 2]) -> [f64; 2] {
        // SAFETY: SSE2 enabled; ptr..ptr+len*2 initialized.
        unsafe {
            let mut sum = _mm_loadu_pd(init.as_ptr());
            let mut i = 0;
            while i + 4 <= len {
                let p = ptr.add(i * 2);
                sum = _mm_add_pd(sum, _mm_loadu_pd(p));
                sum = _mm_add_pd(sum, _mm_loadu_pd(p.add(2)));
                sum = _mm_add_pd(sum, _mm_loadu_pd(p.add(4)));
                sum = _mm_add_pd(sum, _mm_loadu_pd(p.add(6)));
                i += 4;
            }
            while i < len {
                sum = _mm_add_pd(sum, _mm_loadu_pd(ptr.add(i * 2)));
                i += 1;
            }
            let mut out = [0.0f64; 2];
            _mm_storeu_pd(out.as_mut_ptr(), sum);
            out
        }
    }

    #[target_feature(enable = "avx")]
    pub(super) unsafe fn sum_2ch_avx(ptr: *const f64, len: usize, init: [f64; 2]) -> [f64; 2] {
        // SAFETY: AVX enabled; ptr..ptr+len*2 initialized.
        unsafe {
            let mut sum = _mm_loadu_pd(init.as_ptr());
            let mut i = 0;
            while i + 4 <= len {
                let p = ptr.add(i * 2);
                sum = _mm_add_pd(sum, _mm_loadu_pd(p));
                sum = _mm_add_pd(sum, _mm_loadu_pd(p.add(2)));
                sum = _mm_add_pd(sum, _mm_loadu_pd(p.add(4)));
                sum = _mm_add_pd(sum, _mm_loadu_pd(p.add(6)));
                i += 4;
            }
            while i < len {
                sum = _mm_add_pd(sum, _mm_loadu_pd(ptr.add(i * 2)));
                i += 1;
            }
            let mut out = [0.0f64; 2];
            _mm_storeu_pd(out.as_mut_ptr(), sum);
            out
        }
    }

    #[target_feature(enable = "avx")]
    pub(super) unsafe fn sum_3ch_avx(
        ptr_pair: *const f64,
        ptr_single: *const f64,
        len: usize,
        init: [f64; 3],
    ) -> [f64; 3] {
        // SAFETY: AVX enabled; buffers initialized for `len` frames.
        unsafe {
            let mut s01 = _mm_loadu_pd(init.as_ptr());
            let mut s2 = init[2];
            let mut i = 0;
            while i + 4 <= len {
                let p = ptr_pair.add(i * 2);
                let q = ptr_single.add(i);
                s01 = _mm_add_pd(s01, _mm_loadu_pd(p));
                s2 += *q;
                s01 = _mm_add_pd(s01, _mm_loadu_pd(p.add(2)));
                s2 += *q.add(1);
                s01 = _mm_add_pd(s01, _mm_loadu_pd(p.add(4)));
                s2 += *q.add(2);
                s01 = _mm_add_pd(s01, _mm_loadu_pd(p.add(6)));
                s2 += *q.add(3);
                i += 4;
            }
            while i < len {
                s01 = _mm_add_pd(s01, _mm_loadu_pd(ptr_pair.add(i * 2)));
                s2 += *ptr_single.add(i);
                i += 1;
            }
            let mut out = [0.0f64; 3];
            _mm_storeu_pd(out.as_mut_ptr(), s01);
            out[2] = s2;
            out
        }
    }

    #[target_feature(enable = "sse2")]
    pub(super) unsafe fn sum_3ch_sse2(
        ptr_pair: *const f64,
        ptr_single: *const f64,
        len: usize,
        init: [f64; 3],
    ) -> [f64; 3] {
        // SAFETY: SSE2 enabled; buffers initialized for `len` frames.
        unsafe {
            let mut s01 = _mm_loadu_pd(init.as_ptr());
            let mut s2 = init[2];
            for i in 0..len {
                s01 = _mm_add_pd(s01, _mm_loadu_pd(ptr_pair.add(i * 2)));
                s2 += *ptr_single.add(i);
            }
            let mut out = [0.0f64; 3];
            _mm_storeu_pd(out.as_mut_ptr(), s01);
            out[2] = s2;
            out
        }
    }

    #[target_feature(enable = "avx")]
    pub(super) unsafe fn sum_4ch_avx(ptr: *const f64, len: usize, init: [f64; 4]) -> [f64; 4] {
        // SAFETY: AVX enabled; ptr..ptr+len*4 initialized.
        unsafe {
            let mut sum = _mm256_loadu_pd(init.as_ptr());
            let mut i = 0;
            while i + 4 <= len {
                let p = ptr.add(i * 4);
                sum = _mm256_add_pd(sum, _mm256_loadu_pd(p));
                sum = _mm256_add_pd(sum, _mm256_loadu_pd(p.add(4)));
                sum = _mm256_add_pd(sum, _mm256_loadu_pd(p.add(8)));
                sum = _mm256_add_pd(sum, _mm256_loadu_pd(p.add(12)));
                i += 4;
            }
            while i < len {
                sum = _mm256_add_pd(sum, _mm256_loadu_pd(ptr.add(i * 4)));
                i += 1;
            }
            let mut out = [0.0f64; 4];
            _mm256_storeu_pd(out.as_mut_ptr(), sum);
            out
        }
    }

    #[target_feature(enable = "sse2")]
    pub(super) unsafe fn sum_4ch_sse2(ptr: *const f64, len: usize, init: [f64; 4]) -> [f64; 4] {
        // SAFETY: SSE2 enabled; ptr..ptr+len*4 initialized.
        unsafe {
            let mut lo = _mm_loadu_pd(init.as_ptr());
            let mut hi = _mm_loadu_pd(init.as_ptr().add(2));
            for i in 0..len {
                let p = ptr.add(i * 4);
                lo = _mm_add_pd(lo, _mm_loadu_pd(p));
                hi = _mm_add_pd(hi, _mm_loadu_pd(p.add(2)));
            }
            let mut out = [0.0f64; 4];
            _mm_storeu_pd(out.as_mut_ptr(), lo);
            _mm_storeu_pd(out.as_mut_ptr().add(2), hi);
            out
        }
    }

    #[target_feature(enable = "avx")]
    pub(super) unsafe fn sum_5ch_avx(
        ptr_quad: *const f64,
        ptr_single: *const f64,
        len: usize,
        init: [f64; 5],
    ) -> [f64; 5] {
        // SAFETY: AVX enabled; buffers initialized for `len` frames.
        unsafe {
            let mut s03 = _mm256_loadu_pd(init.as_ptr());
            let mut s4 = init[4];
            let mut i = 0;
            while i + 4 <= len {
                let p = ptr_quad.add(i * 4);
                let q = ptr_single.add(i);
                s03 = _mm256_add_pd(s03, _mm256_loadu_pd(p));
                s4 += *q;
                s03 = _mm256_add_pd(s03, _mm256_loadu_pd(p.add(4)));
                s4 += *q.add(1);
                s03 = _mm256_add_pd(s03, _mm256_loadu_pd(p.add(8)));
                s4 += *q.add(2);
                s03 = _mm256_add_pd(s03, _mm256_loadu_pd(p.add(12)));
                s4 += *q.add(3);
                i += 4;
            }
            while i < len {
                s03 = _mm256_add_pd(s03, _mm256_loadu_pd(ptr_quad.add(i * 4)));
                s4 += *ptr_single.add(i);
                i += 1;
            }
            let mut out = [0.0f64; 5];
            _mm256_storeu_pd(out.as_mut_ptr(), s03);
            out[4] = s4;
            out
        }
    }

    #[target_feature(enable = "sse2")]
    pub(super) unsafe fn sum_5ch_sse2(
        ptr_quad: *const f64,
        ptr_single: *const f64,
        len: usize,
        init: [f64; 5],
    ) -> [f64; 5] {
        // SAFETY: SSE2 enabled; buffers initialized for `len` frames.
        unsafe {
            let mut lo = _mm_loadu_pd(init.as_ptr());
            let mut hi = _mm_loadu_pd(init.as_ptr().add(2));
            let mut s4 = init[4];
            for i in 0..len {
                let p = ptr_quad.add(i * 4);
                lo = _mm_add_pd(lo, _mm_loadu_pd(p));
                hi = _mm_add_pd(hi, _mm_loadu_pd(p.add(2)));
                s4 += *ptr_single.add(i);
            }
            let mut out = [0.0f64; 5];
            _mm_storeu_pd(out.as_mut_ptr(), lo);
            _mm_storeu_pd(out.as_mut_ptr().add(2), hi);
            out[4] = s4;
            out
        }
    }
}

/// The reference retains NaN blocks (unordered with the absolute gate) and
/// returns NaN for their relative gate.
#[inline]
fn passes_absolute_gate(energy: f64) -> bool {
    energy >= ABSOLUTE_GATE || energy.is_nan()
}

impl Integrated {
    pub(crate) fn new(channels: usize, rate: u32) -> Self {
        let (a, b) = coefficients(rate as f64);
        let step = (rate as usize + 5) / 10;
        // ebur128 rounds its 400 ms storage up to a whole 100 ms step;
        // very low artificial rates can round below four steps. Ensure
        // enough storage even there, instead of panicking on a valid input.
        let stride = ((rate as usize * 400 / 1000).div_ceil(step) * step).max(step * 4);
        let active = active_channels(channels);
        let audio_len = stride * active;
        Self {
            channels,
            active,
            kernel: Kernel::detect(),
            a,
            b,
            state: [[0.0; 4]; 5],
            storage: Box::new_uninit_slice(audio_len + INLINE_HISTORY),
            audio_len,
            stride,
            step,
            index: 0,
            needed: step * 4,
            zero_frames: 0,
            gates: (channels <= 2 && stride == step * 4).then_some(Gates::EMPTY),
            history_len: 0,
            history_overflow: Vec::new(),
        }
    }

    #[inline]
    fn push_gate(&mut self, energy: f64) {
        if passes_absolute_gate(energy) {
            self.push_history(energy);
        }
    }

    /// Add the next `frames` ring slots to the pending gates before the slots
    /// are overwritten without running a filter kernel.
    fn read_gate_slots(&mut self, frames: usize) {
        if let Some(mut gates) = self.gates
            && gates.pending != 0
        {
            self.add_slots(&mut gates, frames);
            self.gates = Some(gates);
        }
    }

    /// Add ring slots `index..index + frames` to the pending gates.
    fn add_slots(&self, gates: &mut Gates, frames: usize) {
        debug_assert!(gates.pending != 0 && self.index + frames <= self.stride);
        let base = self.storage.as_ptr().cast::<f64>();
        let ended = &mut gates.ended[..gates.pending];
        for i in self.index..self.index + frames {
            for sum in ended.iter_mut() {
                // SAFETY: i < stride, and a gate is pending only after the first
                // pass has written the whole ring.
                unsafe {
                    if self.active == 1 {
                        sum[0] += *base.add(i);
                    } else {
                        sum[0] += *base.add(i * 2);
                        sum[1] += *base.add(i * 2 + 1);
                    }
                }
            }
        }
    }

    /// The energies of gates that have ended but are not in the history yet.
    fn pending_energies(&self) -> ([f64; 3], usize) {
        let mut energies = [0.0; 3];
        let mut count = 0;
        if let Some(mut gates) = self.gates
            && gates.pending != 0
        {
            let _guard = ftz::Guard::new();
            self.add_slots(&mut gates, self.stride - self.index);
            for sum in &gates.ended[..gates.pending] {
                let energy = (sum[0] + sum[1]) / self.stride as f64;
                if passes_absolute_gate(energy) {
                    energies[count] = energy;
                    count += 1;
                }
            }
        }
        (energies, count)
    }

    #[inline]
    fn push_history(&mut self, energy: f64) {
        if self.history_len < INLINE_HISTORY {
            self.storage[self.audio_len + self.history_len].write(energy);
        } else {
            self.history_overflow.push(energy);
        }
        self.history_len += 1;
    }

    #[inline]
    fn zero_audio_range(&mut self, start: usize, frames: usize) {
        let base = self.storage.as_mut_ptr().cast::<f64>();
        // SAFETY: start + frames <= stride and storage covers stride * active elements.
        unsafe {
            match self.active {
                1 => base.add(start).write_bytes(0, frames),
                2 => base.add(start * 2).write_bytes(0, frames * 2),
                3 => {
                    base.add(start * 2).write_bytes(0, frames * 2);
                    base.add(self.stride * 2 + start).write_bytes(0, frames);
                }
                4 => base.add(start * 4).write_bytes(0, frames * 4),
                5 => {
                    base.add(start * 4).write_bytes(0, frames * 4);
                    base.add(self.stride * 4 + start).write_bytes(0, frames);
                }
                _ => unreachable!(),
            }
        }
    }

    pub(crate) fn add(&mut self, pcm: &[i16]) {
        let _guard = ftz::Guard::new();
        match self.channels {
            1 => self.process::<1>(pcm),
            2 => self.process::<2>(pcm),
            3 => self.process::<3>(pcm),
            4 => self.process::<4>(pcm),
            5 => self.process::<5>(pcm),
            6 => self.process::<6>(pcm),
            7 => self.process::<7>(pcm),
            8 => self.process::<8>(pcm),
            _ => unreachable!("validated channel count"),
        }
    }

    fn process<const C: usize>(&mut self, mut pcm: &[i16]) {
        let block = self.step * 4;
        while !pcm.is_empty() {
            let frames = (pcm.len() / C).min(self.needed);
            let (current, rest) = pcm.split_at(frames * C);
            pcm = rest;
            debug_assert!(self.index + frames <= self.stride);

            if state_is_exact_zero(&self.state, self.active) && pcm_is_all_zero(current) {
                // After a silent gate, a ring of one gate holds only zeros.
                if self.gates.is_none() || self.zero_frames < block {
                    self.read_gate_slots(frames);
                    self.zero_audio_range(self.index, frames);
                }
                self.zero_frames = (self.zero_frames + frames).min(block);
            } else {
                self.zero_frames = 0;
                self.filter_chunk::<C>(current);
                flush_subnormals(&mut self.state, self.active);
            }

            self.index += frames;
            self.needed -= frames;
            if self.needed == 0 {
                if let Some(gates) = &mut self.gates {
                    if self.index < self.stride {
                        gates.ended[gates.pending] = gates.current;
                        gates.pending += 1;
                    } else {
                        let done = std::mem::replace(gates, Gates::EMPTY);
                        for &sum in &done.ended[..done.pending] {
                            self.push_gate((sum[0] + sum[1]) / block as f64);
                        }
                        self.push_gate((done.current[0] + done.current[1]) / block as f64);
                    }
                } else if self.zero_frames < block {
                    let energy = self.block_energy::<C>(block);
                    self.push_gate(energy);
                }
                if self.index == self.stride {
                    self.index = 0;
                }
                self.needed = self.step;
            }
        }
    }

    #[inline]
    fn filter_chunk<const C: usize>(&mut self, current: &[i16]) {
        let base = self.storage.as_mut_ptr().cast::<f64>();
        let idx = self.index;
        let stride = self.stride;
        match C {
            1 | 2 => {
                // Rings longer than a gate discard these sums.
                let mut gates = self.gates.unwrap_or(Gates::EMPTY);
                let (state, a, b) = (&mut self.state, &self.a, &self.b);
                // SAFETY: (idx + frames) * C <= stride * C == audio_len. Gates are
                // pending only after the first pass has initialized the ring.
                unsafe {
                    let dst = base.add(idx * C);
                    match (C, self.kernel) {
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        (1, Kernel::Avx) => with_pending!(
                            gates.pending,
                            x86::filter_1ch_avx(current, dst, state, a, b, &mut gates)
                        ),
                        (1, _) => with_pending!(
                            gates.pending,
                            filter_1ch_scalar(current, dst, state, a, b, &mut gates)
                        ),
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        (_, Kernel::Avx) => with_pending!(
                            gates.pending,
                            x86::filter_2ch_avx(current, dst, state, a, b, &mut gates)
                        ),
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        (_, Kernel::Sse2) => with_pending!(
                            gates.pending,
                            x86::filter_2ch_sse2(current, dst, state, a, b, &mut gates)
                        ),
                        (_, Kernel::Scalar) => with_pending!(
                            gates.pending,
                            filter_2ch_scalar(current, dst, state, a, b, &mut gates)
                        ),
                    }
                }
                if self.gates.is_some() {
                    self.gates = Some(gates);
                }
            }
            3 => {
                // SAFETY: pair plane [0..stride*2], single plane [stride*2..stride*3].
                let (dst_pair, dst_single) =
                    unsafe { (base.add(idx * 2), base.add(stride * 2 + idx)) };
                match self.kernel {
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Avx => unsafe {
                        x86::filter_3ch_avx(
                            current,
                            dst_pair,
                            dst_single,
                            &mut self.state,
                            &self.a,
                            &self.b,
                        )
                    },
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Sse2 => unsafe {
                        x86::filter_3ch_sse2(
                            current,
                            dst_pair,
                            dst_single,
                            &mut self.state,
                            &self.a,
                            &self.b,
                        )
                    },
                    Kernel::Scalar => filter_3ch_scalar(
                        current,
                        dst_pair,
                        dst_single,
                        &mut self.state,
                        &self.a,
                        &self.b,
                    ),
                }
            }
            4 => {
                // SAFETY: (idx + frames) * 4 <= stride * 4 == audio_len.
                let dst = unsafe { base.add(idx * 4) };
                match self.kernel {
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Avx => unsafe {
                        x86::filter_4ch_avx(current, dst, &mut self.state, &self.a, &self.b)
                    },
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Sse2 => unsafe {
                        x86::filter_4ch_sse2(current, dst, &mut self.state, &self.a, &self.b)
                    },
                    Kernel::Scalar => {
                        filter_4ch_scalar(current, dst, &mut self.state, &self.a, &self.b)
                    }
                }
            }
            5 => {
                // SAFETY: quad plane [0..stride*4], single plane [stride*4..stride*5].
                let (dst_quad, dst_single) =
                    unsafe { (base.add(idx * 4), base.add(stride * 4 + idx)) };
                match self.kernel {
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Avx => unsafe {
                        x86::filter_5active_avx::<5, 3, 4>(
                            current,
                            dst_quad,
                            dst_single,
                            &mut self.state,
                            &self.a,
                            &self.b,
                        )
                    },
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Sse2 => unsafe {
                        x86::filter_5active_sse2::<5, 3, 4>(
                            current,
                            dst_quad,
                            dst_single,
                            &mut self.state,
                            &self.a,
                            &self.b,
                        )
                    },
                    Kernel::Scalar => filter_5active_scalar::<5, 3, 4>(
                        current,
                        dst_quad,
                        dst_single,
                        &mut self.state,
                        &self.a,
                        &self.b,
                    ),
                }
            }
            6..=8 => {
                // SAFETY: quad plane [0..stride*4], single plane [stride*4..stride*5].
                let (dst_quad, dst_single) =
                    unsafe { (base.add(idx * 4), base.add(stride * 4 + idx)) };
                match self.kernel {
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Avx => unsafe {
                        x86::filter_5active_avx::<C, 4, 5>(
                            current,
                            dst_quad,
                            dst_single,
                            &mut self.state,
                            &self.a,
                            &self.b,
                        )
                    },
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    Kernel::Sse2 => unsafe {
                        x86::filter_5active_sse2::<C, 4, 5>(
                            current,
                            dst_quad,
                            dst_single,
                            &mut self.state,
                            &self.a,
                            &self.b,
                        )
                    },
                    Kernel::Scalar => filter_5active_scalar::<C, 4, 5>(
                        current,
                        dst_quad,
                        dst_single,
                        &mut self.state,
                        &self.a,
                        &self.b,
                    ),
                }
            }
            _ => unreachable!(),
        }
    }

    #[inline]
    fn block_energy<const C: usize>(&self, block: usize) -> f64 {
        let base = self.storage.as_ptr().cast::<f64>();
        let stride = self.stride;
        let idx = self.index;
        // Exact same two-segment wrap order as ebur128: [0..idx] then [stride-block+idx..stride],
        // or single contiguous [idx-block..idx].
        let (r1_start, r1_len, r2_start, r2_len) = if idx < block {
            let tail_start = stride - block + idx;
            (0, idx, tail_start, stride - tail_start)
        } else {
            (idx - block, block, 0, 0)
        };
        let energy = match C {
            1 => {
                // SAFETY: all slots in the active 400 ms window were written prior to gating.
                unsafe {
                    let s = sum_1ch_range_scalar(base.add(r1_start), r1_len, 0.0);
                    if r2_len != 0 {
                        sum_1ch_range_scalar(base.add(r2_start), r2_len, s)
                    } else {
                        s
                    }
                }
            }
            2 => {
                // SAFETY: all slots in the active 400 ms window were written prior to gating.
                let sum = unsafe {
                    let mut sum = [0.0; 2];
                    match self.kernel {
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Avx => {
                            sum = x86::sum_2ch_avx(base.add(r1_start * 2), r1_len, sum);
                            if r2_len != 0 {
                                sum = x86::sum_2ch_avx(base.add(r2_start * 2), r2_len, sum);
                            }
                        }
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Sse2 => {
                            sum = x86::sum_2ch_sse2(base.add(r1_start * 2), r1_len, sum);
                            if r2_len != 0 {
                                sum = x86::sum_2ch_sse2(base.add(r2_start * 2), r2_len, sum);
                            }
                        }
                        Kernel::Scalar => {
                            sum = sum_2ch_range_scalar(base.add(r1_start * 2), r1_len, sum);
                            if r2_len != 0 {
                                sum = sum_2ch_range_scalar(base.add(r2_start * 2), r2_len, sum);
                            }
                        }
                    }
                    sum
                };
                sum[0] + sum[1]
            }
            3 => {
                // SAFETY: all slots in the active 400 ms window were written prior to gating.
                let sum = unsafe {
                    let p2 = base.add(stride * 2);
                    let mut sum = [0.0; 3];
                    match self.kernel {
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Avx => {
                            sum = x86::sum_3ch_avx(
                                base.add(r1_start * 2),
                                p2.add(r1_start),
                                r1_len,
                                sum,
                            );
                            if r2_len != 0 {
                                sum = x86::sum_3ch_avx(
                                    base.add(r2_start * 2),
                                    p2.add(r2_start),
                                    r2_len,
                                    sum,
                                );
                            }
                        }
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Sse2 => {
                            sum = x86::sum_3ch_sse2(
                                base.add(r1_start * 2),
                                p2.add(r1_start),
                                r1_len,
                                sum,
                            );
                            if r2_len != 0 {
                                sum = x86::sum_3ch_sse2(
                                    base.add(r2_start * 2),
                                    p2.add(r2_start),
                                    r2_len,
                                    sum,
                                );
                            }
                        }
                        Kernel::Scalar => {
                            let s01 =
                                sum_2ch_range_scalar(base.add(r1_start * 2), r1_len, [0.0; 2]);
                            let s01 = if r2_len != 0 {
                                sum_2ch_range_scalar(base.add(r2_start * 2), r2_len, s01)
                            } else {
                                s01
                            };
                            let s2 = sum_1ch_range_scalar(p2.add(r1_start), r1_len, 0.0);
                            let s2 = if r2_len != 0 {
                                sum_1ch_range_scalar(p2.add(r2_start), r2_len, s2)
                            } else {
                                s2
                            };
                            sum = [s01[0], s01[1], s2];
                        }
                    }
                    sum
                };
                (sum[0] + sum[1]) + sum[2]
            }
            4 => {
                // SAFETY: all slots in the active 400 ms window were written prior to gating.
                let sum = unsafe {
                    let mut sum = [0.0; 4];
                    match self.kernel {
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Avx => {
                            sum = x86::sum_4ch_avx(base.add(r1_start * 4), r1_len, sum);
                            if r2_len != 0 {
                                sum = x86::sum_4ch_avx(base.add(r2_start * 4), r2_len, sum);
                            }
                        }
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Sse2 => {
                            sum = x86::sum_4ch_sse2(base.add(r1_start * 4), r1_len, sum);
                            if r2_len != 0 {
                                sum = x86::sum_4ch_sse2(base.add(r2_start * 4), r2_len, sum);
                            }
                        }
                        Kernel::Scalar => {
                            sum = sum_4ch_range_scalar(base.add(r1_start * 4), r1_len, sum);
                            if r2_len != 0 {
                                sum = sum_4ch_range_scalar(base.add(r2_start * 4), r2_len, sum);
                            }
                        }
                    }
                    sum
                };
                ((sum[0] + sum[1]) + sum[2] * 1.41) + sum[3] * 1.41
            }
            5..=8 => {
                // SAFETY: all slots in the active 400 ms window were written prior to gating.
                let sum = unsafe {
                    let p4 = base.add(stride * 4);
                    let mut sum = [0.0; 5];
                    match self.kernel {
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Avx => {
                            sum = x86::sum_5ch_avx(
                                base.add(r1_start * 4),
                                p4.add(r1_start),
                                r1_len,
                                sum,
                            );
                            if r2_len != 0 {
                                sum = x86::sum_5ch_avx(
                                    base.add(r2_start * 4),
                                    p4.add(r2_start),
                                    r2_len,
                                    sum,
                                );
                            }
                        }
                        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                        Kernel::Sse2 => {
                            sum = x86::sum_5ch_sse2(
                                base.add(r1_start * 4),
                                p4.add(r1_start),
                                r1_len,
                                sum,
                            );
                            if r2_len != 0 {
                                sum = x86::sum_5ch_sse2(
                                    base.add(r2_start * 4),
                                    p4.add(r2_start),
                                    r2_len,
                                    sum,
                                );
                            }
                        }
                        Kernel::Scalar => {
                            let s03 =
                                sum_4ch_range_scalar(base.add(r1_start * 4), r1_len, [0.0; 4]);
                            let s03 = if r2_len != 0 {
                                sum_4ch_range_scalar(base.add(r2_start * 4), r2_len, s03)
                            } else {
                                s03
                            };
                            let s4 = sum_1ch_range_scalar(p4.add(r1_start), r1_len, 0.0);
                            let s4 = if r2_len != 0 {
                                sum_1ch_range_scalar(p4.add(r2_start), r2_len, s4)
                            } else {
                                s4
                            };
                            sum = [s03[0], s03[1], s03[2], s03[3], s4];
                        }
                    }
                    sum
                };
                (((sum[0] + sum[1]) + sum[2]) + sum[3] * 1.41) + sum[4] * 1.41
            }
            _ => unreachable!(),
        };
        energy / block as f64
    }

    pub(crate) fn loudness(&self) -> f64 {
        let (pending, pending_len) = self.pending_energies();
        let len = self.history_len + pending_len;
        if len == 0 {
            return f64::NEG_INFINITY;
        }
        let inline_len = self.history_len.min(INLINE_HISTORY);
        // SAFETY: push_history initializes every inline slot < inline_len.
        let inline = unsafe {
            std::slice::from_raw_parts(
                self.storage.as_ptr().add(self.audio_len).cast::<f64>(),
                inline_len,
            )
        };
        let energies = [inline, &self.history_overflow, &pending[..pending_len]];
        let mut sum = 0.0;
        for part in energies {
            for &energy in part {
                sum += energy;
            }
        }
        if sum.is_nan() {
            return f64::NAN;
        }
        let threshold = (sum / len as f64) * 0.1;
        let mut count = 0usize;
        let mut gated = 0.0;
        for part in energies {
            for &energy in part {
                if energy >= threshold {
                    count += 1;
                    gated += energy;
                }
            }
        }
        if count == 0 {
            return f64::NEG_INFINITY;
        }
        10.0 * (gated / count as f64).log10() - 0.691
    }
}

#[cfg(feature = "reference-tests")]
#[cfg(test)]
mod tests {
    use super::*;
    use ebur128::{EbuR128, Mode};

    fn check_kernel(kernel: Kernel) {
        for channels in 1..=8 {
            for rate in [8_000, 44_100, 48_000, 48_004] {
                let mut integrated = Integrated::new(channels, rate);
                integrated.kernel = kernel;
                let mut reference = EbuR128::new(channels as u32, rate, Mode::I).unwrap();
                let mut state = 0x5c3e_91ab_1234_7789u64;
                let step = (rate as usize + 5) / 10;
                let frames = step * 7 + 19;
                let mut pcm = Vec::with_capacity(frames * channels);
                for f in 0..frames {
                    for ch in 0..channels {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        // Include initial silence, full-scale noise, and quiet/silent middle segments.
                        let sample = if f < step || (f >= step * 3 && f < step * 4) {
                            0
                        } else if f == step * 2 && ch == 0 {
                            i16::MIN
                        } else {
                            (state as i16) / (ch as i16 + 1)
                        };
                        pcm.push(sample);
                    }
                }
                let mut pos = 0;
                let chunks = [1, 7, 16, 127, 513, 2048];
                let mut ci = 0;
                while pos < pcm.len() {
                    let end = (pos + chunks[ci % chunks.len()] * channels).min(pcm.len());
                    integrated.add(&pcm[pos..end]);
                    reference.add_frames_i16(&pcm[pos..end]).unwrap();
                    assert_eq!(
                        integrated.loudness().to_bits(),
                        reference.loudness_global().unwrap().to_bits(),
                        "rate={rate} channels={channels} pos={pos}"
                    );
                    pos = end;
                    ci += 1;
                }
            }
        }
    }

    #[test]
    fn scalar_matches_reference() {
        check_kernel(Kernel::Scalar);
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn sse2_matches_reference() {
        if std::is_x86_feature_detected!("sse2") {
            check_kernel(Kernel::Sse2);
        }
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn avx_matches_reference() {
        if std::is_x86_feature_detected!("avx") {
            check_kernel(Kernel::Avx);
        }
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    /// Summing each gate from the ring is the reference's own procedure, and is
    /// still used for rings longer than a gate. Compare the running sums with it.
    #[test]
    fn running_gate_sums_match_whole_gate_sums() {
        let mut kernels = vec![Kernel::Scalar];
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            if std::is_x86_feature_detected!("sse2") {
                kernels.push(Kernel::Sse2);
            }
            if std::is_x86_feature_detected!("avx") {
                kernels.push(Kernel::Avx);
            }
        }
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        for kernel in kernels {
            for channels in [1, 2] {
                let mut running = Integrated::new(channels, 8000);
                let mut whole = Integrated::new(channels, 8000);
                assert!(running.gates.is_some());
                whole.gates = None;
                running.kernel = kernel;
                whole.kernel = kernel;
                for packet in 0..400 {
                    // Silence long enough to clear the ring, quiet and loud noise.
                    let (frames, shift) = match packet % 50 {
                        20 => (9000, 16),
                        n if n % 7 == 0 => (next(2500) + 1, 16),
                        n => (next(900) + 1, n % 13),
                    };
                    let pcm: Vec<i16> = (0..frames * channels)
                        .map(|_| ((next(65536) as i32 - 32768) >> shift) as i16)
                        .map(|sample| if shift == 16 { 0 } else { sample })
                        .collect();
                    running.add(&pcm);
                    whole.add(&pcm);
                    // A query in the middle of a pass must not disturb it.
                    assert_eq!(
                        running.loudness().to_bits(),
                        whole.loudness().to_bits(),
                        "channels={channels} packet={packet}"
                    );
                }
                assert!(whole.history_len > 100);
            }
        }
    }
}
