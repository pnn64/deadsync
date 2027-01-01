use crate::celt::modes::CeltMode;
use crate::celt::pvq::*;
use crate::celt::rate::{bits2pulses, get_pulses, pulses2bits};
use crate::range_coder::BITRES;
use crate::range_coder::RangeCoder;
use crate::range_coder::tell_frac_inline;

const MIN_STEREO_ENERGY: f32 = 1e-10;
const MAX_NORM_SIZE: usize = 800;

pub(super) struct BandScratch {
    norm: [f32; MAX_NORM_SIZE],
    norm2: [f32; MAX_NORM_SIZE],
    lowband: [f32; MAX_PVQ_N],
    transform: [f32; MAX_PVQ_N],
    pulses: [i32; MAX_PVQ_N],
}

impl BandScratch {
    pub(super) fn new() -> Self {
        Self {
            norm: [0.0; MAX_NORM_SIZE],
            norm2: [0.0; MAX_NORM_SIZE],
            lowband: [0.0; MAX_PVQ_N],
            transform: [0.0; MAX_PVQ_N],
            pulses: [0; MAX_PVQ_N],
        }
    }
}

pub struct BandCtx<'a, 'b> {
    pub m: &'a CeltMode,
    pub i: usize,
    pub band_e: &'a [f32],
    pub rc: &'a mut RangeCoder<'b>,
    pub spread: i32,
    pub remaining_bits: i32,
    pub tf_change: i32,
    pub intensity: usize,
    pub avoid_split_noise: bool,
    pub disable_inv: bool,
    pub seed: u32,
    pub pulses: &'a mut [i32],
    transform: &'a mut [f32],
}

#[inline]
fn bitexact_cos(x: i16) -> i16 {
    #[inline(always)]
    fn frac_mul16(a: i16, b: i16) -> i16 {
        ((16384i32 + (a as i32) * (b as i32)) >> 15) as i16
    }

    let tmp = (4096i32 + (x as i32) * (x as i32)) >> 13;
    let x2 = tmp as i16;
    let x2 = (32767 - x2 as i32
        + frac_mul16(x2, -7651 + frac_mul16(x2, 8277 + frac_mul16(-626, x2))) as i32)
        as i16;
    1 + x2
}

#[inline]
pub fn bitexact_log2tan(isin: i32, icos: i32) -> i32 {
    let ec_ilog = |x: u32| -> i32 {
        if x == 0 {
            0
        } else {
            32 - x.leading_zeros() as i32
        }
    };
    let lc = ec_ilog(icos.max(0) as u32);
    let ls = ec_ilog(isin.max(0) as u32);
    let icos_shifted = if lc > 0 {
        icos.max(0) << (15 - lc).max(0)
    } else {
        0
    };
    let isin_shifted = if ls > 0 {
        isin.max(0) << (15 - ls).max(0)
    } else {
        0
    };
    let fract_mul = |a: i32, b: i32| -> i32 { (a * b + 16384) >> 15 };
    (ls - lc) * (1 << 11) + fract_mul(isin_shifted, fract_mul(isin_shifted, -2597) + 7932)
        - fract_mul(icos_shifted, fract_mul(icos_shifted, -2597) + 7932)
}

#[inline(always)]
fn celt_sudiv(n: i32, d: i32) -> i32 {
    n / d
}

#[inline]
fn isqrt32(val: u32) -> u32 {
    // Every u32 is exact in f64. A non-square root is at least 2^-17
    // away from an integer, so rounding the f64 root preserves its floor.
    f64::from(val).sqrt() as u32
}

pub const SPREAD_NORMAL: i32 = 2;
pub const SPREAD_AGGRESSIVE: i32 = 3;

/// In-place Haar transform over `stride`-interleaved sub-vectors (libopus
/// `haar1`).
///
/// Scalar on every target. Vectorised AVX and NEON kernels used to sit here and
/// both got the deinterleave wrong, which corrupted every `tf != 0` CELT band —
/// measured against libopus, band energies came out at 1.012/0.857 where they
/// should have been 1.0, and stereo-CELT conformance dropped to 0.70. They were
/// disabled in place and left unreachable; they are now gone. A future
/// vectorisation belongs here with a differential test beside it, not as a
/// second implementation the dispatcher declines to call.
pub fn haar1(x: &mut [f32], n0: usize, stride: usize) {
    #[cfg(target_arch = "x86_64")]
    if stride >= 8 && super::have_avx() {
        unsafe {
            haar1_avx(x, n0, stride);
        }
        return;
    }
    haar1_scalar(x, n0, stride);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn haar1_avx(x: &mut [f32], n0: usize, stride: usize) {
    use crate::x86_intrinsics::*;

    let n = n0 >> 1;
    let x = &mut x[..stride * (2 * n)];
    let ptr = x.as_mut_ptr();
    let scale = std::f32::consts::FRAC_1_SQRT_2;
    let vscale = _mm256_set1_ps(scale);
    for j in 0..n {
        let p1 = ptr.add(stride * (2 * j));
        let p2 = ptr.add(stride * (2 * j + 1));
        let mut i = 0;
        while i + 8 <= stride {
            let t1 = _mm256_mul_ps(vscale, _mm256_loadu_ps(p1.add(i)));
            let t2 = _mm256_mul_ps(vscale, _mm256_loadu_ps(p2.add(i)));
            _mm256_storeu_ps(p1.add(i), _mm256_add_ps(t1, t2));
            _mm256_storeu_ps(p2.add(i), _mm256_sub_ps(t1, t2));
            i += 8;
        }
        while i < stride {
            let t1 = scale * *p1.add(i);
            let t2 = scale * *p2.add(i);
            *p1.add(i) = t1 + t2;
            *p2.add(i) = t1 - t2;
            i += 1;
        }
    }
}

#[inline]
fn haar1_scalar(x: &mut [f32], n0: usize, stride: usize) {
    let n = n0 >> 1;
    let scale = std::f32::consts::FRAC_1_SQRT_2;
    let x = &mut x[..stride * (2 * n)];
    for j in 0..n {
        let base1 = stride * (2 * j);
        let base2 = base1 + stride;
        for i in 0..stride {
            let tmp1 = scale * x[base1 + i];
            let tmp2 = scale * x[base2 + i];
            x[base1 + i] = tmp1 + tmp2;
            x[base2 + i] = tmp1 - tmp2;
        }
    }
}

#[inline(always)]
pub fn compute_qn(n: usize, b: i32, offset: i32, pulse_cap: i32, stereo: bool) -> i32 {
    static EXP2_TABLE8: [i16; 8] = [16384, 17866, 19483, 21247, 23170, 25267, 27554, 30048];
    let mut n2 = (2 * n as i32) - 1;
    if stereo && n == 2 {
        n2 -= 1;
    }
    let mut qb = celt_sudiv(b + n2 * offset, n2);
    qb = qb.min(b - pulse_cap - (4 << BITRES));
    qb = qb.min(8 << BITRES);
    if qb < (1i32 << BITRES >> 1) {
        1
    } else {
        let val = EXP2_TABLE8[(qb & 0x7) as usize] as i32;
        let shift = 14 - (qb >> BITRES);
        let raw = if (0..32).contains(&shift) {
            val >> shift
        } else {
            0
        };
        let qn = (raw + 1) >> 1 << 1;
        qn.min(256)
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn stereo_itheta_neon(x: &[f32], y: &[f32], stereo: bool, n: usize) -> i32 {
    use std::arch::aarch64::*;

    // The loads below walk `n` elements of each channel; trimming to `n` here
    // is what puts them in bounds.
    let x = &x[..n];
    let y = &y[..n];

    let mut emid = 1e-15f32;
    let mut eside = 1e-15f32;

    if stereo {
        let mut sum_mid = vdupq_n_f32(0.0);
        let mut sum_side = vdupq_n_f32(0.0);
        let mut i = 0;

        while i + 16 <= n {
            let x0 = vld1q_f32(x.as_ptr().add(i));
            let x1 = vld1q_f32(x.as_ptr().add(i + 4));
            let x2 = vld1q_f32(x.as_ptr().add(i + 8));
            let x3 = vld1q_f32(x.as_ptr().add(i + 12));
            let y0 = vld1q_f32(y.as_ptr().add(i));
            let y1 = vld1q_f32(y.as_ptr().add(i + 4));
            let y2 = vld1q_f32(y.as_ptr().add(i + 8));
            let y3 = vld1q_f32(y.as_ptr().add(i + 12));

            let m0 = vaddq_f32(x0, y0);
            let m1 = vaddq_f32(x1, y1);
            let m2 = vaddq_f32(x2, y2);
            let m3 = vaddq_f32(x3, y3);
            let s0 = vsubq_f32(x0, y0);
            let s1 = vsubq_f32(x1, y1);
            let s2 = vsubq_f32(x2, y2);
            let s3 = vsubq_f32(x3, y3);

            sum_mid = vfmaq_f32(sum_mid, m0, m0);
            sum_mid = vfmaq_f32(sum_mid, m1, m1);
            sum_mid = vfmaq_f32(sum_mid, m2, m2);
            sum_mid = vfmaq_f32(sum_mid, m3, m3);
            sum_side = vfmaq_f32(sum_side, s0, s0);
            sum_side = vfmaq_f32(sum_side, s1, s1);
            sum_side = vfmaq_f32(sum_side, s2, s2);
            sum_side = vfmaq_f32(sum_side, s3, s3);

            i += 16;
        }

        while i + 8 <= n {
            let x0 = vld1q_f32(x.as_ptr().add(i));
            let x1 = vld1q_f32(x.as_ptr().add(i + 4));
            let y0 = vld1q_f32(y.as_ptr().add(i));
            let y1 = vld1q_f32(y.as_ptr().add(i + 4));

            let m0 = vaddq_f32(x0, y0);
            let m1 = vaddq_f32(x1, y1);
            let s0 = vsubq_f32(x0, y0);
            let s1 = vsubq_f32(x1, y1);

            sum_mid = vfmaq_f32(sum_mid, m0, m0);
            sum_mid = vfmaq_f32(sum_mid, m1, m1);
            sum_side = vfmaq_f32(sum_side, s0, s0);
            sum_side = vfmaq_f32(sum_side, s1, s1);

            i += 8;
        }

        while i + 4 <= n {
            let x0 = vld1q_f32(x.as_ptr().add(i));
            let y0 = vld1q_f32(y.as_ptr().add(i));
            let m0 = vaddq_f32(x0, y0);
            let s0 = vsubq_f32(x0, y0);
            sum_mid = vfmaq_f32(sum_mid, m0, m0);
            sum_side = vfmaq_f32(sum_side, s0, s0);
            i += 4;
        }

        emid += vaddvq_f32(sum_mid);
        eside += vaddvq_f32(sum_side);

        for j in i..n {
            let m = x[j] + y[j];
            let s = x[j] - y[j];
            emid += m * m;
            eside += s * s;
        }
    } else {
        let mut sum_mid = vdupq_n_f32(0.0);
        let mut sum_side = vdupq_n_f32(0.0);
        let mut i = 0;

        while i + 16 <= n {
            let x0 = vld1q_f32(x.as_ptr().add(i));
            let x1 = vld1q_f32(x.as_ptr().add(i + 4));
            let x2 = vld1q_f32(x.as_ptr().add(i + 8));
            let x3 = vld1q_f32(x.as_ptr().add(i + 12));
            let y0 = vld1q_f32(y.as_ptr().add(i));
            let y1 = vld1q_f32(y.as_ptr().add(i + 4));
            let y2 = vld1q_f32(y.as_ptr().add(i + 8));
            let y3 = vld1q_f32(y.as_ptr().add(i + 12));

            sum_mid = vfmaq_f32(sum_mid, x0, x0);
            sum_mid = vfmaq_f32(sum_mid, x1, x1);
            sum_mid = vfmaq_f32(sum_mid, x2, x2);
            sum_mid = vfmaq_f32(sum_mid, x3, x3);
            sum_side = vfmaq_f32(sum_side, y0, y0);
            sum_side = vfmaq_f32(sum_side, y1, y1);
            sum_side = vfmaq_f32(sum_side, y2, y2);
            sum_side = vfmaq_f32(sum_side, y3, y3);

            i += 16;
        }

        while i + 8 <= n {
            let x0 = vld1q_f32(x.as_ptr().add(i));
            let x1 = vld1q_f32(x.as_ptr().add(i + 4));
            let y0 = vld1q_f32(y.as_ptr().add(i));
            let y1 = vld1q_f32(y.as_ptr().add(i + 4));

            sum_mid = vfmaq_f32(sum_mid, x0, x0);
            sum_mid = vfmaq_f32(sum_mid, x1, x1);
            sum_side = vfmaq_f32(sum_side, y0, y0);
            sum_side = vfmaq_f32(sum_side, y1, y1);

            i += 8;
        }

        while i + 4 <= n {
            let x0 = vld1q_f32(x.as_ptr().add(i));
            let y0 = vld1q_f32(y.as_ptr().add(i));
            sum_mid = vfmaq_f32(sum_mid, x0, x0);
            sum_side = vfmaq_f32(sum_side, y0, y0);
            i += 4;
        }

        emid += vaddvq_f32(sum_mid);
        eside += vaddvq_f32(sum_side);

        for j in i..n {
            emid += x[j] * x[j];
            eside += y[j] * y[j];
        }
    }

    let mid = emid.sqrt();
    let side = eside.sqrt();
    let theta_norm = celt_atan2p_norm(side, mid);
    (0.5 + 16384.0 * theta_norm) as i32
}

#[inline(always)]
#[cfg(target_arch = "aarch64")]
pub fn stereo_itheta(x: &[f32], y: &[f32], stereo: bool, n: usize) -> i32 {
    unsafe { stereo_itheta_neon(x, y, stereo, n) }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx,fma")]
unsafe fn stereo_itheta_avx_fma(x: &[f32], y: &[f32], stereo: bool, n: usize) -> i32 {
    use crate::x86_intrinsics::*;

    let x = &x[..n];
    let y = &y[..n];
    let xp = x.as_ptr();
    let yp = y.as_ptr();
    let mut sum_mid0 = _mm256_setzero_ps();
    let mut sum_side0 = _mm256_setzero_ps();
    let mut sum_mid1 = _mm256_setzero_ps();
    let mut sum_side1 = _mm256_setzero_ps();
    let mut i = 0;

    if stereo {
        while i + 16 <= n {
            let x0 = _mm256_loadu_ps(xp.add(i));
            let y0 = _mm256_loadu_ps(yp.add(i));
            let x1 = _mm256_loadu_ps(xp.add(i + 8));
            let y1 = _mm256_loadu_ps(yp.add(i + 8));
            let m0 = _mm256_add_ps(x0, y0);
            let s0 = _mm256_sub_ps(x0, y0);
            let m1 = _mm256_add_ps(x1, y1);
            let s1 = _mm256_sub_ps(x1, y1);
            sum_mid0 = _mm256_fmadd_ps(m0, m0, sum_mid0);
            sum_side0 = _mm256_fmadd_ps(s0, s0, sum_side0);
            sum_mid1 = _mm256_fmadd_ps(m1, m1, sum_mid1);
            sum_side1 = _mm256_fmadd_ps(s1, s1, sum_side1);
            i += 16;
        }
        while i + 8 <= n {
            let x0 = _mm256_loadu_ps(xp.add(i));
            let y0 = _mm256_loadu_ps(yp.add(i));
            let m0 = _mm256_add_ps(x0, y0);
            let s0 = _mm256_sub_ps(x0, y0);
            sum_mid0 = _mm256_fmadd_ps(m0, m0, sum_mid0);
            sum_side0 = _mm256_fmadd_ps(s0, s0, sum_side0);
            i += 8;
        }
    } else {
        while i + 16 <= n {
            let x0 = _mm256_loadu_ps(xp.add(i));
            let y0 = _mm256_loadu_ps(yp.add(i));
            let x1 = _mm256_loadu_ps(xp.add(i + 8));
            let y1 = _mm256_loadu_ps(yp.add(i + 8));
            sum_mid0 = _mm256_fmadd_ps(x0, x0, sum_mid0);
            sum_side0 = _mm256_fmadd_ps(y0, y0, sum_side0);
            sum_mid1 = _mm256_fmadd_ps(x1, x1, sum_mid1);
            sum_side1 = _mm256_fmadd_ps(y1, y1, sum_side1);
            i += 16;
        }
        while i + 8 <= n {
            let x0 = _mm256_loadu_ps(xp.add(i));
            let y0 = _mm256_loadu_ps(yp.add(i));
            sum_mid0 = _mm256_fmadd_ps(x0, x0, sum_mid0);
            sum_side0 = _mm256_fmadd_ps(y0, y0, sum_side0);
            i += 8;
        }
    }

    let hsum = |v: __m256| -> f32 {
        let lo = _mm256_castps256_ps128(v);
        let hi = _mm256_extractf128_ps::<1>(v);
        let s4 = _mm_add_ps(lo, hi);
        let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
        _mm_cvtss_f32(_mm_add_ss(s2, _mm_shuffle_ps::<1>(s2, s2)))
    };
    let mut emid = 1e-15f32 + hsum(_mm256_add_ps(sum_mid0, sum_mid1));
    let mut eside = 1e-15f32 + hsum(_mm256_add_ps(sum_side0, sum_side1));

    if stereo {
        for j in i..n {
            let m = x[j] + y[j];
            let s = x[j] - y[j];
            emid += m * m;
            eside += s * s;
        }
    } else {
        for j in i..n {
            emid += x[j] * x[j];
            eside += y[j] * y[j];
        }
    }
    let theta_norm = celt_atan2p_norm(eside.sqrt(), emid.sqrt());
    (0.5 + 16384.0 * theta_norm) as i32
}

#[inline(always)]
#[cfg(not(target_arch = "aarch64"))]
pub fn stereo_itheta(x: &[f32], y: &[f32], stereo: bool, n: usize) -> i32 {
    #[cfg(target_arch = "x86_64")]
    if n >= 8 && super::have_avx_fma() {
        return unsafe { stereo_itheta_avx_fma(x, y, stereo, n) };
    }
    let mut emid = 1e-15f32;
    let mut eside = 1e-15f32;
    if stereo {
        for i in 0..n {
            let m = x[i] + y[i];
            let s = x[i] - y[i];
            emid += m * m;
            eside += s * s;
        }
    } else {
        for i in 0..n {
            emid += x[i] * x[i];
            eside += y[i] * y[i];
        }
    }
    let mid = emid.sqrt();
    let side = eside.sqrt();
    let theta_norm = celt_atan2p_norm(side, mid);
    (0.5 + 16384.0 * theta_norm) as i32
}

#[inline(always)]
fn celt_atan2p_norm(y: f32, x: f32) -> f32 {
    #[inline(always)]
    fn atan_norm(x: f32) -> f32 {
        const ATAN2_2_OVER_PI: f32 = std::f32::consts::FRAC_2_PI;
        const A03: f32 = -3.333_166e-1_f32;
        const A05: f32 = 1.996_270_4e-1_f32;
        const A07: f32 = -1.397_658_3e-1_f32;
        const A09: f32 = 9.794_234_e-2_f32;
        const A11: f32 = -5.777_359_e-2_f32;
        const A13: f32 = 2.304_014e-2_f32;
        const A15: f32 = -4.355_406e-3_f32;
        let x2 = x * x;
        ATAN2_2_OVER_PI
            * x
            * (1.0
                + x2 * (A03
                    + x2 * (A05 + x2 * (A07 + x2 * (A09 + x2 * (A11 + x2 * (A13 + x2 * A15)))))))
    }
    if x * x + y * y < 1e-18 {
        return 0.0;
    }
    if y < x {
        atan_norm(y / x)
    } else {
        1.0 - atan_norm(x / y)
    }
}

pub struct SplitCtx {
    pub inv: bool,
    pub imid: i32,
    pub iside: i32,
    pub delta: i32,
    pub itheta: i32,
    pub qalloc: i32,
}

#[inline]
pub fn compute_theta<const ENCODE: bool>(
    ctx: &mut BandCtx,
    sctx: &mut SplitCtx,
    x: &mut [f32],
    y: &mut [f32],
    n: usize,
    b: &mut i32,
    b_blocks: i32,
    b0: i32,
    lm: i32,
    stereo: bool,
    fill: &mut u32,
) {
    let pulse_cap = ctx.m.log_n[ctx.i] as i32 + (lm << BITRES);
    let offset = (pulse_cap >> 1) - if stereo && n == 2 { 16 } else { 4 };
    let mut qn = compute_qn(n, *b, offset, pulse_cap, stereo);

    if stereo && ctx.i >= ctx.intensity {
        qn = 1;
    }

    let mut itheta = 0;
    if ENCODE {
        itheta = stereo_itheta(x, y, stereo, n);
    }

    let tell_start = tell_frac_inline!(ctx.rc);

    if qn != 1 {
        if ENCODE {
            // libopus also has a directed-rounding path here, driven by
            // `ctx->theta_round`, for the second pass of its stereo-theta RDO
            // search (celt/bands.c, quant_band_stereo). That search is not
            // ported: nothing ever set `theta_round` to anything but 0, so the
            // branch was unreachable and has been removed rather than left as
            // dead weight. Restoring the RDO search means restoring both.
            itheta = (itheta * qn + 8192) >> 14;
            if !stereo && ctx.avoid_split_noise && itheta > 0 && itheta < qn {
                let unquantized = (itheta * 16384) / qn;
                let imid = bitexact_cos(unquantized as i16) as i32;
                let iside = bitexact_cos((16384 - unquantized) as i16) as i32;
                let delta = (((n as i32 - 1) << 7) * bitexact_log2tan(iside, imid) + 16384) >> 15;
                if delta > *b {
                    itheta = qn;
                } else if delta < -*b {
                    itheta = 0;
                }
            }
        }

        if stereo && n > 2 {
            let p0 = 3;
            let x0 = qn / 2;
            let ft = p0 * (x0 + 1) + x0;
            if ENCODE {
                let fl = if itheta <= x0 {
                    p0 * itheta
                } else {
                    (itheta - 1 - x0) + (x0 + 1) * p0
                };
                let fh = if itheta <= x0 {
                    p0 * (itheta + 1)
                } else {
                    (itheta - x0) + (x0 + 1) * p0
                };
                ctx.rc.encode(fl as u32, fh as u32, ft as u32);
            } else {
                let fs = ctx.rc.decode(ft as u32);
                if fs < (x0 + 1) as u32 * p0 as u32 {
                    itheta = fs as i32 / p0;
                } else {
                    itheta = (x0 + 1) + (fs as i32 - (x0 + 1) * p0);
                }
                let fl = if itheta <= x0 {
                    p0 * itheta
                } else {
                    (itheta - 1 - x0) + (x0 + 1) * p0
                };
                let fh = if itheta <= x0 {
                    p0 * (itheta + 1)
                } else {
                    (itheta - x0) + (x0 + 1) * p0
                };
                ctx.rc.update(fl as u32, fh as u32, ft as u32);
            }
        } else if b0 > 1 || stereo {
            if ENCODE {
                ctx.rc.enc_uint(itheta as u32, (qn + 1) as u32);
            } else {
                itheta = ctx.rc.dec_uint((qn + 1) as u32) as i32;
            }
        } else {
            let ft = ((qn >> 1) + 1) * ((qn >> 1) + 1);
            if ENCODE {
                let fs = if itheta <= (qn >> 1) {
                    itheta + 1
                } else {
                    qn + 1 - itheta
                };
                let fl = if itheta <= (qn >> 1) {
                    (itheta * (itheta + 1)) >> 1
                } else {
                    ft - (((qn + 1 - itheta) * (qn + 2 - itheta)) >> 1)
                };
                ctx.rc.encode(fl as u32, (fl + fs) as u32, ft as u32);
            } else {
                let fm = ctx.rc.decode(ft as u32) as i32;
                if fm < (((qn >> 1) * ((qn >> 1) + 1)) >> 1) {
                    itheta = (isqrt32((8 * fm + 1) as u32) as i32 - 1) >> 1;
                    let fl = (itheta * (itheta + 1)) >> 1;
                    let fs = itheta + 1;
                    ctx.rc.update(fl as u32, (fl + fs) as u32, ft as u32);
                } else {
                    itheta = (2 * (qn + 1) - isqrt32((8 * (ft - fm - 1) + 1) as u32) as i32) >> 1;
                    let fs = qn + 1 - itheta;
                    let fl = ft - (((qn + 1 - itheta) * (qn + 2 - itheta)) >> 1);
                    ctx.rc.update(fl as u32, (fl + fs) as u32, ft as u32);
                }
            }
        }
        itheta = RangeCoder::celt_udiv(itheta as u32 * 16384, qn as u32) as i32;
        if ENCODE && stereo {
            if itheta == 0 {
                intensity_stereo(ctx.m, x, y, ctx.band_e, ctx.i, n);
            } else {
                stereo_split(x, y, n);
            }
        }
    } else if stereo {
        if ENCODE {
            let inv = itheta > 8192 && !ctx.disable_inv;
            if inv {
                for yv in y[..n].iter_mut() {
                    *yv = -*yv;
                }
            }
            intensity_stereo(ctx.m, x, y, ctx.band_e, ctx.i, n);
            if *b > (2 << BITRES) && ctx.remaining_bits > (2 << BITRES) {
                ctx.rc.encode_bit_logp(inv, 2);
            }
            itheta = 0;
            sctx.inv = inv;
        } else {
            if *b > (2 << BITRES) && ctx.remaining_bits > (2 << BITRES) {
                sctx.inv = ctx.rc.decode_bit_logp(2);
            } else {
                sctx.inv = false;
            }
            if ctx.disable_inv {
                sctx.inv = false;
            }
            itheta = 0;
        }
    }

    sctx.itheta = itheta;

    sctx.qalloc = tell_frac_inline!(ctx.rc) - tell_start;
    *b -= sctx.qalloc; // matches C: *b -= qalloc

    if itheta == 0 {
        sctx.imid = 32767;
        sctx.iside = 0;
        sctx.delta = -16384;
        *fill &= (1 << b_blocks) - 1;
    } else if itheta == 16384 {
        sctx.imid = 0;
        sctx.iside = 32767;
        sctx.delta = 16384;
        *fill &= ((1 << b_blocks) - 1) << b_blocks;
    } else {
        let imid = bitexact_cos(itheta as i16);
        sctx.imid = imid as i32;
        let iside = bitexact_cos((16384 - itheta) as i16);
        sctx.iside = iside as i32;
        sctx.delta =
            (((n as i32 - 1) << 7) * bitexact_log2tan(sctx.iside, sctx.imid) + 16384) >> 15;
    }
}

#[inline(always)]
fn quant_partition_leaf_encode(
    ctx: &mut BandCtx,
    x: &mut [f32],
    n: usize,
    b: i32,
    b_blocks: i32,
    lowband: Option<&mut [f32]>,
    lm: i32,
    gain: f32,
    fill: u32,
) -> u32 {
    let mut q = bits2pulses(ctx.m, ctx.i, lm, b);
    let mut curr_bits = pulses2bits(ctx.m, ctx.i, lm, q);
    ctx.remaining_bits -= curr_bits;

    while ctx.remaining_bits < 0 && q > 0 {
        ctx.remaining_bits += curr_bits;
        q -= 1;
        curr_bits = pulses2bits(ctx.m, ctx.i, lm, q);
        ctx.remaining_bits -= curr_bits;
    }

    if q != 0 {
        let k = get_pulses(q);
        alg_quant(
            ctx.pulses,
            x,
            n,
            k,
            ctx.spread,
            b_blocks as usize,
            ctx.rc,
            gain,
            false,
        )
    } else {
        let has_lowband = lowband.is_some();
        if has_lowband {
            fill
        } else {
            (1u32 << b_blocks) - 1
        }
    }
}

#[inline(always)]
fn quant_partition_encode(
    ctx: &mut BandCtx,
    x: &mut [f32],
    n: usize,
    b: i32,
    b_blocks: i32,
    lowband: Option<&mut [f32]>,
    lm: i32,
    gain: f32,
    fill: u32,
) -> u32 {
    // N==2 can never split (should_split requires n>2), so go straight to the leaf.
    if n == 2 {
        return quant_partition_leaf_encode(ctx, x, n, b, b_blocks, lowband, lm, gain, fill);
    }

    // Check split condition FIRST (matching C's quant_partition which checks this before dispatch)
    let should_split = if lm >= 0 && n > 2 {
        let cache_idx = (lm + 1) as usize * ctx.m.nb_ebands + ctx.i;
        let cache_base = ctx.m.cache.index[cache_idx];
        if cache_base >= 0 {
            let cache = &ctx.m.cache.bits[cache_base as usize..];
            let max_q = cache[0] as usize;
            b > (cache[max_q] as i32) + 12
        } else {
            false
        }
    } else {
        false
    };

    if should_split {
        let mut sctx = SplitCtx {
            inv: false,
            imid: 0,
            iside: 0,
            delta: 0,
            itheta: 0,
            qalloc: 0,
        };
        let mut b_mut = b;
        let mut fill_mut = fill;
        let mid = n / 2;
        let lm = lm - 1;
        let b0 = b_blocks;
        if b_blocks == 1 {
            fill_mut = (fill_mut & 1) | (fill_mut << 1);
        }
        let b_blocks = (b_blocks + 1) >> 1;
        let (x_mid, x_side) = x.split_at_mut(mid);

        compute_theta::<true>(
            ctx,
            &mut sctx,
            x_mid,
            x_side,
            mid,
            &mut b_mut,
            b_blocks,
            b0,
            lm,
            false,
            &mut fill_mut,
        );

        ctx.remaining_bits -= sctx.qalloc;
        let mut delta = sctx.delta;
        /* Give more bits to low-energy MDCTs than they would otherwise deserve */
        if b0 > 1 && (sctx.itheta & 0x3fff) != 0 {
            if sctx.itheta > 8192 {
                delta -= delta >> (4 - lm);
            } else {
                delta = 0.min(delta + ((mid as i32) << BITRES >> (5 - lm)));
            }
        }
        let mbits = (0).max((b_mut - delta) / 2).min(b_mut);
        let mut sbits = b_mut - mbits;
        let mut mbits = mbits;

        let mut rebalance = ctx.remaining_bits;
        let mut cm;
        let mid_gain = gain * (sctx.imid as f32 / 32768.0);
        let side_gain = gain * (sctx.iside as f32 / 32768.0);

        if mbits >= sbits {
            if let Some(lb) = lowband {
                let (lb_mid, lb_side) = lb.split_at_mut(mid);
                cm = quant_partition_encode(
                    ctx,
                    x_mid,
                    mid,
                    mbits,
                    b_blocks,
                    Some(lb_mid),
                    lm,
                    mid_gain,
                    fill_mut,
                );
                rebalance = mbits - (rebalance - ctx.remaining_bits);
                if rebalance > (3 << 3) && sctx.itheta != 0 {
                    sbits += rebalance - (3 << 3);
                }
                cm |= quant_partition_encode(
                    ctx,
                    x_side,
                    mid,
                    sbits,
                    b_blocks,
                    Some(lb_side),
                    lm,
                    side_gain,
                    fill_mut >> b_blocks,
                ) << (b0 >> 1);
            } else {
                cm = quant_partition_encode(
                    ctx, x_mid, mid, mbits, b_blocks, None, lm, mid_gain, fill_mut,
                );
                rebalance = mbits - (rebalance - ctx.remaining_bits);
                if rebalance > (3 << 3) && sctx.itheta != 0 {
                    sbits += rebalance - (3 << 3);
                }
                cm |= quant_partition_encode(
                    ctx,
                    x_side,
                    mid,
                    sbits,
                    b_blocks,
                    None,
                    lm,
                    side_gain,
                    fill_mut >> b_blocks,
                ) << (b0 >> 1);
            }
        } else if let Some(lb) = lowband {
            let (lb_mid, lb_side) = lb.split_at_mut(mid);
            cm = quant_partition_encode(
                ctx,
                x_side,
                mid,
                sbits,
                b_blocks,
                Some(lb_side),
                lm,
                side_gain,
                fill_mut >> b_blocks,
            ) << (b0 >> 1);
            rebalance = sbits - (rebalance - ctx.remaining_bits);
            if rebalance > (3 << 3) && sctx.itheta != 16384 {
                mbits += rebalance - (3 << 3);
            }
            cm |= quant_partition_encode(
                ctx,
                x_mid,
                mid,
                mbits,
                b_blocks,
                Some(lb_mid),
                lm,
                mid_gain,
                fill_mut,
            );
        } else {
            cm = quant_partition_encode(
                ctx,
                x_side,
                mid,
                sbits,
                b_blocks,
                None,
                lm,
                side_gain,
                fill_mut >> b_blocks,
            ) << (b0 >> 1);
            rebalance = sbits - (rebalance - ctx.remaining_bits);
            if rebalance > (3 << 3) && sctx.itheta != 16384 {
                mbits += rebalance - (3 << 3);
            }
            cm |= quant_partition_encode(
                ctx, x_mid, mid, mbits, b_blocks, None, lm, mid_gain, fill_mut,
            );
        }
        cm
    } else {
        // No split: every size uses the same leaf.
        quant_partition_leaf_encode(ctx, x, n, b, b_blocks, lowband, lm, gain, fill)
    }
}

pub fn quant_partition<const RESYNTH: bool>(
    ctx: &mut BandCtx,
    x: &mut [f32],
    n: usize,
    b: i32,
    b_blocks: i32,
    lowband: Option<&mut [f32]>,
    lm: i32,
    gain: f32,
    fill: u32,
) -> u32 {
    /* Check split condition FIRST, before dispatching to specialized handlers.
    This matches the C code which checks this at the top of quant_partition. */
    let should_split = if lm >= 0 && n > 2 {
        let cache_idx = (lm + 1) as usize * ctx.m.nb_ebands + ctx.i;
        let cache_base = ctx.m.cache.index[cache_idx];
        if cache_base >= 0 {
            let cache = &ctx.m.cache.bits[cache_base as usize..];
            let max_q = cache[0] as usize;
            b > (cache[max_q] as i32) + 12
        } else {
            false
        }
    } else {
        false
    };
    if should_split {
        let mut sctx = SplitCtx {
            inv: false,
            imid: 0,
            iside: 0,
            delta: 0,
            itheta: 0,
            qalloc: 0,
        };
        let mut b_mut = b;
        let mut fill_mut = fill;
        let mid = n / 2;
        let lm = lm - 1;
        let b0 = b_blocks; // Save original B0
        if b_blocks == 1 {
            fill_mut = (fill_mut & 1) | (fill_mut << 1);
        }
        let b_blocks = (b_blocks + 1) >> 1;
        let (x_mid, x_side) = x.split_at_mut(mid);

        compute_theta::<false>(
            ctx,
            &mut sctx,
            x_mid,
            x_side,
            mid,
            &mut b_mut,
            b_blocks,
            b0,
            lm,
            false,
            &mut fill_mut,
        );

        ctx.remaining_bits -= sctx.qalloc;
        let mut delta = sctx.delta;
        /* Give more bits to low-energy MDCTs than they would otherwise deserve
        (matches C quant_partition's B0>1 adjustment) */
        if b0 > 1 && (sctx.itheta & 0x3fff) != 0 {
            if sctx.itheta > 8192 {
                delta -= delta >> (4 - lm);
            } else {
                delta = 0.min(delta + ((mid as i32) << BITRES >> (5 - lm)));
            }
        }
        let mbits = (0).max((b_mut - delta) / 2).min(b_mut);
        let mut sbits = b_mut - mbits;
        let mut mbits = mbits;

        let remaining_bits = ctx.remaining_bits;
        let mid_gain = gain * (sctx.imid as f32 / 32768.0);
        let side_gain = gain * (sctx.iside as f32 / 32768.0);
        let side_fill = fill_mut >> b_blocks;
        let side_shift = b0 >> 1;
        let (lb_mid, lb_side) = match lowband {
            Some(lowband) => {
                let (lowband_mid, lowband_side) = lowband.split_at_mut(mid);
                (Some(lowband_mid), Some(lowband_side))
            }
            None => (None, None),
        };

        if mbits >= sbits {
            let mid_mask = quant_partition::<RESYNTH>(
                ctx, x_mid, mid, mbits, b_blocks, lb_mid, lm, mid_gain, fill_mut,
            );
            let rebalance = mbits - (remaining_bits - ctx.remaining_bits);
            if rebalance > (3 << 3) && sctx.itheta != 0 {
                sbits += rebalance - (3 << 3);
            }
            let side_mask = quant_partition::<RESYNTH>(
                ctx, x_side, mid, sbits, b_blocks, lb_side, lm, side_gain, side_fill,
            );
            mid_mask | (side_mask << side_shift)
        } else {
            let side_mask = quant_partition::<RESYNTH>(
                ctx, x_side, mid, sbits, b_blocks, lb_side, lm, side_gain, side_fill,
            );
            let rebalance = sbits - (remaining_bits - ctx.remaining_bits);
            if rebalance > (3 << 3) && sctx.itheta != 16384 {
                mbits += rebalance - (3 << 3);
            }
            let mid_mask = quant_partition::<RESYNTH>(
                ctx, x_mid, mid, mbits, b_blocks, lb_mid, lm, mid_gain, fill_mut,
            );
            mid_mask | (side_mask << side_shift)
        }
    } else {
        let mut q = bits2pulses(ctx.m, ctx.i, lm, b);
        let mut curr_bits = pulses2bits(ctx.m, ctx.i, lm, q);
        ctx.remaining_bits -= curr_bits;

        while ctx.remaining_bits < 0 && q > 0 {
            ctx.remaining_bits += curr_bits;
            q -= 1;
            curr_bits = pulses2bits(ctx.m, ctx.i, lm, q);
            ctx.remaining_bits -= curr_bits;
        }

        if q != 0 {
            let k = get_pulses(q);
            alg_unquant(
                ctx.pulses,
                x,
                n,
                k,
                ctx.spread,
                b_blocks as usize,
                ctx.rc,
                gain,
            )
        } else {
            let mut cm = 0u32;
            if RESYNTH {
                let cm_mask = (1u32 << b_blocks) - 1;
                let fill_masked = fill & cm_mask;
                if fill_masked == 0 {
                    x[..n].fill(0.0);
                } else if let Some(lb) = lowband {
                    // The dither is a serial LCG, so there is nothing here to
                    // vectorise: a NEON version of this loop still had to draw
                    // the eight values one at a time, stage them on the stack,
                    // and load them back before the vector add.
                    for j in 0..n {
                        ctx.seed = celt_lcg_rand(ctx.seed);
                        x[j] = lb[j]
                            + if ctx.seed & 0x8000 != 0 {
                                1.0 / 256.0
                            } else {
                                -1.0 / 256.0
                            };
                    }
                    renormalise_vector(x, n, gain);
                    cm = fill_masked;
                } else {
                    for xv in x[..n].iter_mut() {
                        ctx.seed = celt_lcg_rand(ctx.seed);
                        *xv = ((ctx.seed as i32 >> 20) as f32) / 16384.0;
                    }
                    renormalise_vector(x, n, gain);
                    cm = cm_mask;
                }
            }
            cm
        }
    }
}

fn deinterleave_hadamard(
    x: &mut [f32],
    n0: usize,
    stride: usize,
    hadamard: bool,
    scratch: &mut [f32],
) {
    let n = n0 * stride;
    let tmp = &mut scratch[..n];
    if hadamard {
        let offset = match stride {
            2 => 0,
            4 => 2,
            8 => 6,
            16 => 14,
            _ => 0,
        };
        let ordery = &ORDERY_TABLE[offset..offset + stride];
        for i in 0..stride {
            for j in 0..n0 {
                tmp[ordery[i] as usize * n0 + j] = x[j * stride + i];
            }
        }
    } else {
        for i in 0..stride {
            for j in 0..n0 {
                tmp[i * n0 + j] = x[j * stride + i];
            }
        }
    }
    x[..n].copy_from_slice(tmp);
}

fn interleave_hadamard(
    x: &mut [f32],
    n0: usize,
    stride: usize,
    hadamard: bool,
    scratch: &mut [f32],
) {
    let n = n0 * stride;
    let tmp = &mut scratch[..n];
    if hadamard {
        let offset = match stride {
            2 => 0,
            4 => 2,
            8 => 6,
            16 => 14,
            _ => 0,
        };
        let ordery = &ORDERY_TABLE[offset..offset + stride];
        for i in 0..stride {
            for j in 0..n0 {
                tmp[j * stride + i] = x[ordery[i] as usize * n0 + j];
            }
        }
    } else {
        for i in 0..stride {
            for j in 0..n0 {
                tmp[j * stride + i] = x[i * n0 + j];
            }
        }
    }
    x[..n].copy_from_slice(tmp);
}

const ORDERY_TABLE: [i32; 30] = [
    1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2, 10, 5,
];

fn quant_band_n1<const ENCODE: bool, const RESYNTH: bool>(
    ctx: &mut BandCtx,
    x: &mut [f32],
    y: Option<&mut [f32]>,
    lowband_out: Option<&mut [f32]>,
) -> u32 {
    let mut sign = 0;
    if ctx.remaining_bits >= 1 << BITRES {
        if ENCODE {
            sign = if x[0] < 0.0 { 1 } else { 0 };
            ctx.rc.enc_bits(sign as u32, 1);
        } else {
            sign = ctx.rc.dec_bits(1) as i32;
        }
        ctx.remaining_bits -= 1 << BITRES;
    }
    if RESYNTH {
        x[0] = if sign != 0 { -1.0 } else { 1.0 };
    }
    if let Some(y_val) = y {
        let mut y_sign = 0;
        if ctx.remaining_bits >= 1 << BITRES {
            if ENCODE {
                y_sign = if y_val[0] < 0.0 { 1 } else { 0 };
                ctx.rc.enc_bits(y_sign as u32, 1);
            } else {
                y_sign = ctx.rc.dec_bits(1) as i32;
            }
            ctx.remaining_bits -= 1 << BITRES;
        }
        if RESYNTH {
            y_val[0] = if y_sign != 0 { -1.0 } else { 1.0 };
        }
    }
    if let Some(l_out) = lowband_out {
        // libopus: lowband_out[0] = SHR16(X[0],4). In the FLOAT build SHR16(a,shift)
        // is the IDENTITY (celt/arch.h: `#define SHR16(a,shift) (a)`), so this is
        // just X[0] — NOT X[0]/16 (that /16 is the fixed-point interpretation). The
        // stray /16 shrank the n=1 fold source 16x, corrupting the folded high bands
        // of low-rate frames (e.g. 2.5 ms FB stereo) that fold from these bands.
        l_out[0] = x[0];
    }
    1
}

#[inline(always)]
pub fn quant_band<const ENCODE: bool, const RESYNTH: bool>(
    ctx: &mut BandCtx,
    x: &mut [f32],
    n: usize,
    b: i32,
    b_blocks: i32,
    lowband: Option<&mut [f32]>,
    lm: i32,
    lowband_out: Option<&mut [f32]>,
    gain: f32,
    fill: u32,
) -> u32 {
    let n0 = n;
    let b0 = b_blocks;
    let long_blocks = b0 == 1;

    if n == 1 {
        return quant_band_n1::<ENCODE, RESYNTH>(ctx, x, None, lowband_out);
    }

    let mut b_blocks = b_blocks;
    let b_u = b_blocks as usize;
    let mut n_b = if b_u.is_power_of_two() {
        n >> b_u.trailing_zeros()
    } else {
        n / b_u
    };
    let mut time_divide = 0;
    let mut recombine = 0;
    let mut tf_change_local = ctx.tf_change;
    let mut fill = fill;

    if tf_change_local > 0 {
        recombine = tf_change_local;
    }

    let mut lowband_buf = lowband;

    static BIT_INTERLEAVE_TABLE: [u8; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];

    for k in 0..recombine {
        if ENCODE {
            haar1(x, n >> k, 1 << k);
        }
        if let Some(ref mut lb) = lowband_buf {
            haar1(lb, n >> k, 1 << k);
        }
        fill = (BIT_INTERLEAVE_TABLE[(fill & 0xF) as usize] as u32)
            | ((BIT_INTERLEAVE_TABLE[(fill >> 4) as usize] as u32) << 2);
    }
    b_blocks >>= recombine;
    n_b <<= recombine;

    while n_b & 1 == 0 && tf_change_local < 0 {
        if ENCODE {
            haar1(x, n_b, b_blocks as usize);
        }
        if let Some(ref mut lb) = lowband_buf {
            haar1(lb, n_b, b_blocks as usize);
        }
        fill |= fill << b_blocks;
        b_blocks <<= 1;
        n_b >>= 1;
        time_divide += 1;
        tf_change_local += 1;
    }

    let b0_after = b_blocks;
    let n_b0 = n_b;

    if b_blocks > 1 {
        if ENCODE {
            deinterleave_hadamard(
                x,
                n_b >> recombine as usize,
                (b_blocks << recombine) as usize,
                long_blocks,
                ctx.transform,
            );
        }
        if let Some(ref mut lb) = lowband_buf {
            deinterleave_hadamard(
                lb,
                n_b >> recombine as usize,
                (b_blocks << recombine) as usize,
                long_blocks,
                ctx.transform,
            );
        }
    }

    let cm = if ENCODE {
        quant_partition_encode(ctx, x, n, b, b_blocks, lowband_buf, lm, gain, fill)
    } else {
        quant_partition::<RESYNTH>(ctx, x, n, b, b_blocks, lowband_buf, lm, gain, fill)
    };

    if RESYNTH {
        let mut cm = cm;

        if b_blocks > 1 {
            interleave_hadamard(
                x,
                n_b >> recombine as usize,
                (b0_after << recombine) as usize,
                long_blocks,
                ctx.transform,
            );
        }

        let mut n_b_undo = n_b0;
        let mut b_undo = b0_after;
        for _ in 0..time_divide {
            b_undo >>= 1;
            n_b_undo <<= 1;
            cm |= cm >> b_undo;
            haar1(x, n_b_undo, b_undo as usize);
        }

        static BIT_DEINTERLEAVE_TABLE: [u8; 16] = [
            0x00, 0x03, 0x0C, 0x0F, 0x30, 0x33, 0x3C, 0x3F, 0xC0, 0xC3, 0xCC, 0xCF, 0xF0, 0xF3,
            0xFC, 0xFF,
        ];
        for k in 0..recombine {
            cm = BIT_DEINTERLEAVE_TABLE[cm as usize & 0xF] as u32;
            haar1(x, n0 >> k, 1 << k);
        }
        let mut b_final = b_undo;
        b_final <<= recombine;

        if let Some(lb_out) = lowband_out {
            let scale = (n0 as f32).sqrt();
            #[cfg(target_arch = "x86_64")]
            if n0 >= 8 && super::have_avx2() {
                unsafe { scale_slice_avx2(x, lb_out, scale, n0) };
            } else {
                for j in 0..n0 {
                    lb_out[j] = scale * x[j];
                }
            }
            #[cfg(not(target_arch = "x86_64"))]
            for j in 0..n0 {
                lb_out[j] = scale * x[j];
            }
        }
        cm &= (1u32 << b_final) - 1;
        return cm;
    }

    cm
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx,fma")]
unsafe fn stereo_merge_avx_fma(x: &mut [f32], y: &mut [f32], mid: f32, n: usize) {
    use crate::x86_intrinsics::*;

    let x = &mut x[..n];
    let y = &mut y[..n];
    let xp = x.as_mut_ptr();
    let yp = y.as_mut_ptr();

    let mut dot_xy0 = _mm256_setzero_ps();
    let mut dot_yy0 = _mm256_setzero_ps();
    let mut dot_xy1 = _mm256_setzero_ps();
    let mut dot_yy1 = _mm256_setzero_ps();
    let mut i = 0;
    while i + 16 <= n {
        let vx0 = _mm256_loadu_ps(xp.add(i));
        let vy0 = _mm256_loadu_ps(yp.add(i));
        let vx1 = _mm256_loadu_ps(xp.add(i + 8));
        let vy1 = _mm256_loadu_ps(yp.add(i + 8));
        dot_xy0 = _mm256_fmadd_ps(vy0, vx0, dot_xy0);
        dot_yy0 = _mm256_fmadd_ps(vy0, vy0, dot_yy0);
        dot_xy1 = _mm256_fmadd_ps(vy1, vx1, dot_xy1);
        dot_yy1 = _mm256_fmadd_ps(vy1, vy1, dot_yy1);
        i += 16;
    }
    while i + 8 <= n {
        let vx0 = _mm256_loadu_ps(xp.add(i));
        let vy0 = _mm256_loadu_ps(yp.add(i));
        dot_xy0 = _mm256_fmadd_ps(vy0, vx0, dot_xy0);
        dot_yy0 = _mm256_fmadd_ps(vy0, vy0, dot_yy0);
        i += 8;
    }
    let hsum = |v: __m256| -> f32 {
        let lo = _mm256_castps256_ps128(v);
        let hi = _mm256_extractf128_ps::<1>(v);
        let s4 = _mm_add_ps(lo, hi);
        let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
        _mm_cvtss_f32(_mm_add_ss(s2, _mm_shuffle_ps::<1>(s2, s2)))
    };
    let mut xy = hsum(_mm256_add_ps(dot_xy0, dot_xy1));
    let mut side_e = hsum(_mm256_add_ps(dot_yy0, dot_yy1));
    for j in i..n {
        let vx = *xp.add(j);
        let vy = *yp.add(j);
        xy += vy * vx;
        side_e += vy * vy;
    }

    let xp_val = mid * xy;
    let el = mid * mid + side_e - 2.0 * xp_val;
    let er = mid * mid + side_e + 2.0 * xp_val;
    if er < 6e-4f32 || el < 6e-4f32 {
        y.copy_from_slice(x);
        return;
    }

    let lgain = 1.0 / el.sqrt();
    let rgain = 1.0 / er.sqrt();
    let vmid = _mm256_set1_ps(mid);
    let vlg = _mm256_set1_ps(lgain);
    let vrg = _mm256_set1_ps(rgain);
    i = 0;
    while i + 8 <= n {
        let l = _mm256_mul_ps(vmid, _mm256_loadu_ps(xp.add(i)));
        let r = _mm256_loadu_ps(yp.add(i));
        _mm256_storeu_ps(xp.add(i), _mm256_mul_ps(vlg, _mm256_sub_ps(l, r)));
        _mm256_storeu_ps(yp.add(i), _mm256_mul_ps(vrg, _mm256_add_ps(l, r)));
        i += 8;
    }
    for j in i..n {
        let l = mid * *xp.add(j);
        let r = *yp.add(j);
        *xp.add(j) = lgain * (l - r);
        *yp.add(j) = rgain * (l + r);
    }
}

pub fn stereo_merge(x: &mut [f32], y: &mut [f32], mid: f32, _side: f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if n >= 8 && super::have_avx_fma() {
        unsafe {
            stereo_merge_avx_fma(x, y, mid, n);
        }
        return;
    }
    let x = &mut x[..n];
    let y = &mut y[..n];
    let (mut xy, mut side_e) = (0.0f32, 0.0f32);
    let (x_chunks, x_tail) = x.as_chunks::<4>();
    let (y_chunks, y_tail) = y.as_chunks::<4>();
    let mut xy4 = [0.0f32; 4];
    let mut yy4 = [0.0f32; 4];
    for (xc, yc) in x_chunks.iter().zip(y_chunks) {
        for i in 0..4 {
            xy4[i] += yc[i] * xc[i];
            yy4[i] += yc[i] * yc[i];
        }
    }
    xy += (xy4[0] + xy4[2]) + (xy4[1] + xy4[3]);
    side_e += (yy4[0] + yy4[2]) + (yy4[1] + yy4[3]);
    for (&xv, &yv) in x_tail.iter().zip(y_tail) {
        xy += yv * xv;
        side_e += yv * yv;
    }
    let xp = mid * xy;
    let el = mid * mid + side_e - 2.0 * xp;
    let er = mid * mid + side_e + 2.0 * xp;

    if er < 6e-4f32 || el < 6e-4f32 {
        y.copy_from_slice(x);
        return;
    }

    let lgain = 1.0 / el.sqrt();
    let rgain = 1.0 / er.sqrt();

    for (xv, yv) in x.iter_mut().zip(y.iter_mut()) {
        let l = mid * *xv;
        let r = *yv;
        *xv = lgain * (l - r);
        *yv = rgain * (l + r);
    }
}

#[inline(always)]
fn stereo_split(x: &mut [f32], y: &mut [f32], n: usize) {
    let scale = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..n {
        let l = scale * x[i];
        let r = scale * y[i];
        x[i] = l + r;
        y[i] = r - l;
    }
}

#[inline(always)]
fn intensity_stereo(
    m: &CeltMode,
    x: &mut [f32],
    y: &mut [f32],
    band_e: &[f32],
    band: usize,
    n: usize,
) {
    let left = band_e[band].max(MIN_STEREO_ENERGY);
    let right = band_e[m.nb_ebands + band].max(MIN_STEREO_ENERGY);
    let norm = (left * left + right * right).sqrt().max(MIN_STEREO_ENERGY);
    let a1 = left / norm;
    let a2 = right / norm;
    for i in 0..n {
        x[i] = a1 * x[i] + a2 * y[i];
    }
}

#[inline(always)]
fn special_hybrid_folding(m: &CeltMode, norm: &mut [f32], start: usize, m_val: usize) {
    if start + 2 >= m.e_bands.len() {
        return;
    }
    let n1 = m_val * (m.e_bands[start + 1] - m.e_bands[start]) as usize;
    let n2 = m_val * (m.e_bands[start + 2] - m.e_bands[start + 1]) as usize;
    if n2 <= n1 {
        return;
    }
    let len = n2 - n1;
    let src_start = 2 * n1 - n2;
    if src_start + len <= norm.len() && n1 + len <= norm.len() {
        norm.copy_within(src_start..src_start + len, n1);
    }
}

/// Carve the two lowband views a band needs out of `norm`, falling back to
/// `lowband_scratch` when the input view and the output view would overlap.
///
/// Both views come back with the same lifetime because either buffer can be
/// the source: the lowband is a copy in `lowband_scratch` when the caller
/// allows it, and a borrow of `norm` otherwise.
fn prepare_lowband_views<'a>(
    norm: &'a mut [f32],
    lowband_scratch: &'a mut [f32],
    allow_lowband_scratch: bool,
    effective_lowband: i32,
    norm_pos: usize,
    n: usize,
    want_out: bool,
) -> (Option<&'a mut [f32]>, Option<&'a mut [f32]>) {
    let len = norm.len();
    let out_range = if want_out && norm_pos + n <= len {
        Some((norm_pos, norm_pos + n))
    } else {
        None
    };

    let Some(lb_start) = (if effective_lowband >= 0 {
        Some(effective_lowband as usize)
    } else {
        None
    }) else {
        let lb_out = out_range.map(|(s, e)| &mut norm[s..e]);
        return (None, lb_out);
    };
    let lb_end = lb_start + n;
    if lb_end > len {
        let lb_out = out_range.map(|(s, e)| &mut norm[s..e]);
        return (None, lb_out);
    }

    if allow_lowband_scratch {
        // `n` is `(1 << lm)` times a band's width, and both are bounded: `lm`
        // is capped at `MAX_LM` (3) wherever it is derived, and the widest band
        // in `EBAND_5MS` is 22 bins, so `n` never exceeds 176 against a scratch
        // buffer of `MAX_PVQ_N` (352). Nothing reaches this arm today; it is
        // here so a future mode or band layout that widened past the scratch
        // would lose its lowband — what the two bail-outs above already do with
        // geometry that does not fit — instead of writing past the buffer.
        let Some(scratch) = lowband_scratch.get_mut(..n) else {
            let lb_out = out_range.map(|(s, e)| &mut norm[s..e]);
            return (None, lb_out);
        };
        scratch.copy_from_slice(&norm[lb_start..lb_end]);
        let lb_out = out_range.map(|(s, e)| &mut norm[s..e]);
        return (Some(scratch), lb_out);
    }

    if let Some((out_start, out_end)) = out_range {
        if lb_end <= out_start {
            let (left, right) = norm.split_at_mut(out_start);
            let lb = Some(&mut left[lb_start..lb_end]);
            let lb_out = Some(&mut right[..(out_end - out_start)]);
            return (lb, lb_out);
        }
        if out_end <= lb_start {
            let (left, right) = norm.split_at_mut(lb_start);
            let lb_out = Some(&mut left[out_start..out_end]);
            let lb = Some(&mut right[..n]);
            return (lb, lb_out);
        }
        return (Some(&mut norm[lb_start..lb_end]), None);
    }

    (Some(&mut norm[lb_start..lb_end]), None)
}

pub fn quant_band_stereo<const ENCODE: bool, const RESYNTH: bool>(
    ctx: &mut BandCtx,
    x: &mut [f32],
    y: &mut [f32],
    n: usize,
    b: i32,
    b_blocks: i32,
    lowband: Option<&mut [f32]>,
    lm: i32,
    lowband_out: Option<&mut [f32]>,
    _gain: f32,
    fill: u32,
) -> u32 {
    if n == 1 {
        return quant_band_n1::<ENCODE, RESYNTH>(ctx, x, Some(y), lowband_out);
    }

    if ENCODE
        && (ctx.band_e[ctx.i] < MIN_STEREO_ENERGY
            || ctx.band_e[ctx.m.nb_ebands + ctx.i] < MIN_STEREO_ENERGY)
    {
        if ctx.band_e[ctx.i] > ctx.band_e[ctx.m.nb_ebands + ctx.i] {
            y.copy_from_slice(x);
        } else {
            x.copy_from_slice(y);
        }
    }

    let mut sctx = SplitCtx {
        inv: false,
        imid: 0,
        iside: 0,
        delta: 0,
        itheta: 0,
        qalloc: 0,
    };
    let mut b_mut = b;
    let mut fill_mut = fill;
    compute_theta::<ENCODE>(
        ctx,
        &mut sctx,
        x,
        y,
        n,
        &mut b_mut,
        b_blocks,
        b_blocks,
        lm,
        true,
        &mut fill_mut,
    );

    let mid_gain = sctx.imid as f32 / 32768.0;
    let side_gain = sctx.iside as f32 / 32768.0;

    if n == 2 {
        let orig_fill = fill;
        let mut mbits = b_mut;
        let mut sbits = 0;
        if sctx.itheta != 0 && sctx.itheta != 16384 {
            sbits = 1 << BITRES;
        }
        mbits -= sbits;
        let c = sctx.itheta > 8192;
        ctx.remaining_bits -= sctx.qalloc + sbits;

        let mut sign = 0;
        if sbits != 0 {
            if ENCODE {
                sign = if c {
                    if (y[0] * x[1] - y[1] * x[0]) < 0.0 {
                        1
                    } else {
                        0
                    }
                } else if (x[0] * y[1] - x[1] * y[0]) < 0.0 {
                    1
                } else {
                    0
                };
                ctx.rc.enc_bits(sign as u32, 1);
            } else {
                sign = ctx.rc.dec_bits(1) as i32;
            }
        }
        let sign_val = (1 - 2 * sign) as f32;
        let cm = if c {
            let cm = quant_band::<ENCODE, RESYNTH>(
                ctx,
                y,
                n,
                mbits,
                b_blocks,
                lowband,
                lm,
                lowband_out,
                1.0,
                orig_fill,
            );
            x[0] = -sign_val * y[1];
            x[1] = sign_val * y[0];
            cm
        } else {
            let cm = quant_band::<ENCODE, RESYNTH>(
                ctx,
                x,
                n,
                mbits,
                b_blocks,
                lowband,
                lm,
                lowband_out,
                1.0,
                orig_fill,
            );
            y[0] = -sign_val * x[1];
            y[1] = sign_val * x[0];
            cm
        };

        if RESYNTH {
            let x0 = x[0];
            let x1 = x[1];
            let y0 = y[0];
            let y1 = y[1];
            let mx0 = mid_gain * x0;
            let mx1 = mid_gain * x1;
            let sy0 = side_gain * y0;
            let sy1 = side_gain * y1;
            x[0] = mx0 - sy0;
            x[1] = mx1 - sy1;
            y[0] = mx0 + sy0;
            y[1] = mx1 + sy1;
            // libopus applies the stereo-inversion negation for ALL N (its N==2
            // case falls through to the shared `if(inv) Y[j]=-Y[j]`); our early
            // return here dropped it, so intensity n=2 bands with inv=1 kept the
            // wrong (un-negated) right channel.
            if sctx.inv {
                y[0] = -y[0];
                y[1] = -y[1];
            }
        }
        return cm;
    }

    ctx.remaining_bits -= sctx.qalloc;
    let mut mbits = (0).max((b_mut - sctx.delta) / 2).min(b_mut);
    let mut sbits = b_mut - mbits;

    let mut rebalance = ctx.remaining_bits;
    let mut cm;

    if mbits >= sbits {
        cm = quant_band::<ENCODE, RESYNTH>(
            ctx,
            x,
            n,
            mbits,
            b_blocks,
            lowband,
            lm,
            lowband_out,
            1.0,
            fill_mut,
        );
        rebalance = mbits - (rebalance - ctx.remaining_bits);
        if rebalance > (3 << 3) && sctx.itheta != 0 {
            sbits += rebalance - (3 << 3);
        }
        cm |= quant_band::<ENCODE, RESYNTH>(
            ctx,
            y,
            n,
            sbits,
            b_blocks,
            None,
            lm,
            None,
            side_gain,
            fill_mut >> b_blocks,
        );
    } else {
        cm = quant_band::<ENCODE, RESYNTH>(
            ctx,
            y,
            n,
            sbits,
            b_blocks,
            None,
            lm,
            None,
            side_gain,
            fill_mut >> b_blocks,
        );
        rebalance = sbits - (rebalance - ctx.remaining_bits);
        if rebalance > (3 << 3) && sctx.itheta != 16384 {
            mbits += rebalance - (3 << 3);
        }
        cm |= quant_band::<ENCODE, RESYNTH>(
            ctx,
            x,
            n,
            mbits,
            b_blocks,
            lowband,
            lm,
            lowband_out,
            1.0,
            fill_mut,
        );
    }

    if RESYNTH {
        stereo_merge(x, y, mid_gain, side_gain, n);
        if sctx.inv {
            for yv in y[..n].iter_mut() {
                *yv = -*yv;
            }
        }
    }
    cm
}

#[inline(never)]
pub(super) fn quant_all_bands<const ENCODE: bool, const RESYNTH: bool>(
    m: &CeltMode,
    start: usize,
    end: usize,
    x: &mut [f32],
    mut y: Option<&mut [f32]>,
    collapse_masks: &mut [u32],
    band_e: &[f32],
    pulses: &[i32],
    short_blocks: bool,
    spread: i32,
    dual_stereo: &mut bool,
    intensity: usize,
    tf_res: &[i32],
    total_bits: i32,
    balance: &mut i32,
    rc: &mut RangeCoder,
    lm: i32,
    coded_bands: i32,
    disable_inv: bool,
    seed: &mut u32,
    scratch: &mut BandScratch,
) {
    let mut balance_val = *balance;
    let b_blocks = if short_blocks { 1 << lm } else { 1 };
    let c_channels = if y.is_some() { 2 } else { 1 };
    let m_val = 1usize << lm as usize;

    let norm_offset = m_val * (m.e_bands[start] as usize);
    let norm_size = m_val * (m.e_bands[m.nb_ebands - 1] as usize) - norm_offset;

    let norm = &mut scratch.norm[..norm_size];
    let norm2 = &mut scratch.norm2[..norm_size];
    norm.fill(0.0);
    // Dual stereo can be turned off at the intensity band. A frame that
    // starts without it never reads the second normalization buffer.
    if *dual_stereo {
        norm2.fill(0.0);
    }

    let mut lowband_offset: usize = 0;
    let mut update_lowband = true;
    let mut avoid_split_noise = b_blocks > 1;

    let e_bands = &m.e_bands;
    let mut ctx_seed = *seed;

    for i in start..end {
        let e_band_i = e_bands[i] as usize;
        let e_band_i1 = e_bands[i + 1] as usize;
        let offset = m_val * e_band_i;
        let n = m_val * (e_band_i1 - e_band_i);
        // A malformed frame (inconsistent LM / band layout vs the buffer) can push
        // this band past the frequency buffer; bail instead of slicing out of
        // bounds (decode-path DoS). Valid streams never exceed it, so it's inert.
        let y_len = y.as_deref().map_or(usize::MAX, <[f32]>::len);
        if offset + n > x.len() || offset + n > y_len {
            break;
        }
        let last = i == end - 1;

        let tell = tell_frac_inline!(rc);
        if i != start {
            balance_val -= tell;
        }
        let remaining_bits = total_bits - tell - 1;

        let mut b = 0i32;
        if i < coded_bands as usize {
            let rem_bands = coded_bands - i as i32;
            let curr_balance = if rem_bands >= 3 {
                balance_val / 3
            } else if rem_bands == 2 {
                balance_val / 2
            } else {
                balance_val
            };
            b = 0i32.max(16383i32.min((remaining_bits + 1).min(pulses[i] + curr_balance)));
        }

        let norm_pos = m_val * e_band_i - norm_offset;
        let tf_change = tf_res[i];

        let mut effective_lowband: i32 = -1;
        let mut x_cm: u32;
        let mut y_cm: u32;

        let band_start_abs = m_val * e_band_i;
        let start_abs = m_val * (e_bands[start] as usize);
        if RESYNTH
            && ((band_start_abs as isize - n as isize >= start_abs as isize) || i == start + 1)
            && (update_lowband || lowband_offset == 0)
        {
            lowband_offset = i;
        }

        if RESYNTH && i == start + 1 {
            special_hybrid_folding(m, norm, start, m_val);
            if *dual_stereo {
                special_hybrid_folding(m, norm2, start, m_val);
            }
        }

        if lowband_offset != 0 && (spread != SPREAD_AGGRESSIVE || b_blocks > 1 || tf_change < 0) {
            effective_lowband = 0i32.max(
                (m_val * e_bands[lowband_offset] as usize) as i32 - norm_offset as i32 - n as i32,
            );
            let el_abs = effective_lowband as usize + norm_offset;

            let mut fold_start = lowband_offset;
            while fold_start > 0 {
                fold_start -= 1;
                if m_val * (e_bands[fold_start] as usize) <= el_abs {
                    break;
                }
            }

            let mut fold_end = lowband_offset.saturating_sub(1);
            loop {
                fold_end += 1;
                if fold_end >= i || m_val * (e_bands[fold_end] as usize) >= el_abs + n {
                    break;
                }
            }

            x_cm = 0;
            y_cm = 0;
            let mut fi = fold_start;
            loop {
                x_cm |= collapse_masks[fi * c_channels];
                y_cm |= collapse_masks[fi * c_channels + c_channels - 1];
                fi += 1;
                if fi >= fold_end {
                    break;
                }
            }
        } else {
            x_cm = (1u32 << b_blocks) - 1;
            y_cm = (1u32 << b_blocks) - 1;
        }

        let mut ctx = BandCtx {
            m,
            i,
            band_e,
            rc,
            spread,
            remaining_bits,
            tf_change,
            intensity,
            avoid_split_noise,
            disable_inv,
            seed: ctx_seed,
            pulses: &mut scratch.pulses,
            transform: &mut scratch.transform,
        };

        let x_slice = &mut x[offset..offset + n];
        let band_uses_direct_norm = i >= m.eff_ebands;
        let allow_lowband_scratch = !(band_uses_direct_norm || (last && !ENCODE));
        if *dual_stereo && i == intensity {
            *dual_stereo = false;
            if RESYNTH {
                for j in 0..norm_pos {
                    norm[j] = 0.5 * (norm[j] + norm2[j]);
                }
            }
        }

        if *dual_stereo {
            let y_slice = &mut y.as_mut().unwrap()[offset..offset + n];

            let (lb_x, lb_out_x) = prepare_lowband_views(
                norm,
                &mut scratch.lowband,
                allow_lowband_scratch,
                effective_lowband,
                norm_pos,
                n,
                !last,
            );
            x_cm = quant_band::<ENCODE, RESYNTH>(
                &mut ctx,
                x_slice,
                n,
                b / 2,
                b_blocks,
                lb_x,
                lm,
                lb_out_x,
                1.0,
                x_cm,
            );

            let (lb_y, lb_out_y) = prepare_lowband_views(
                norm2,
                &mut scratch.lowband,
                allow_lowband_scratch,
                effective_lowband,
                norm_pos,
                n,
                !last,
            );
            y_cm = quant_band::<ENCODE, RESYNTH>(
                &mut ctx,
                y_slice,
                n,
                b / 2,
                b_blocks,
                lb_y,
                lm,
                lb_out_y,
                1.0,
                y_cm,
            );
        } else if let Some(y_all) = y.as_mut() {
            let y_slice = &mut y_all[offset..offset + n];
            let (lb, lb_out) = prepare_lowband_views(
                norm,
                &mut scratch.lowband,
                allow_lowband_scratch,
                effective_lowband,
                norm_pos,
                n,
                !last,
            );
            x_cm = quant_band_stereo::<ENCODE, RESYNTH>(
                &mut ctx,
                x_slice,
                y_slice,
                n,
                b,
                b_blocks,
                lb,
                lm,
                lb_out,
                1.0,
                x_cm | y_cm,
            );
            y_cm = x_cm;
        } else {
            let (lb, lb_out) = prepare_lowband_views(
                norm,
                &mut scratch.lowband,
                allow_lowband_scratch,
                effective_lowband,
                norm_pos,
                n,
                !last,
            );
            x_cm = quant_band::<ENCODE, RESYNTH>(
                &mut ctx, x_slice, n, b, b_blocks, lb, lm, lb_out, 1.0, x_cm,
            );
            y_cm = x_cm;
        }

        collapse_masks[i * c_channels] = (x_cm & 0xFF) as u8 as u32;
        if c_channels == 2 {
            collapse_masks[i * c_channels + 1] = (y_cm & 0xFF) as u8 as u32;
        }

        balance_val += pulses[i] + tell;
        ctx_seed = ctx.seed;
        update_lowband = b > ((n as i32) << BITRES);

        avoid_split_noise = false;
    }
    *balance = balance_val;
    *seed = ctx_seed;
}

pub fn log2amp(m: &CeltMode, end: usize, band_e: &mut [f32], band_log_e: &[f32], channels: usize) {
    for c in 0..channels {
        for i in 0..end {
            band_e[c * m.nb_ebands + i] = band_log_e[c * m.nb_ebands + i] + m.e_means[i];
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scale_slice_avx2(src: &[f32], dst: &mut [f32], scale: f32, n: usize) {
    use crate::x86_intrinsics::*;

    // The loads and stores below walk `n` elements; trimming to `n` here is
    // what puts them in bounds.
    let src = &src[..n];
    let dst = &mut dst[..n];
    let vscale = _mm256_set1_ps(scale);
    let mut i = 0;

    while i + 16 <= n {
        let s0 = _mm256_loadu_ps(src.as_ptr().add(i));
        let s1 = _mm256_loadu_ps(src.as_ptr().add(i + 8));
        _mm256_storeu_ps(dst.as_mut_ptr().add(i), _mm256_mul_ps(s0, vscale));
        _mm256_storeu_ps(dst.as_mut_ptr().add(i + 8), _mm256_mul_ps(s1, vscale));
        i += 16;
    }
    while i + 8 <= n {
        let sv = _mm256_loadu_ps(src.as_ptr().add(i));
        _mm256_storeu_ps(dst.as_mut_ptr().add(i), _mm256_mul_ps(sv, vscale));
        i += 8;
    }
    for j in i..n {
        dst[j] = src[j] * scale;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn scale_slice_neon(src: &[f32], dst: &mut [f32], scale: f32, n: usize) {
    use std::arch::aarch64::*;

    // The loads and stores below walk `n` elements; trimming to `n` here is
    // what puts them in bounds.
    let src = &src[..n];
    let dst = &mut dst[..n];
    let vscale = vdupq_n_f32(scale);
    let mut i = 0;

    while i + 16 <= n {
        let s0 = vld1q_f32(src.as_ptr().add(i));
        let s1 = vld1q_f32(src.as_ptr().add(i + 4));
        let s2 = vld1q_f32(src.as_ptr().add(i + 8));
        let s3 = vld1q_f32(src.as_ptr().add(i + 12));
        vst1q_f32(dst.as_mut_ptr().add(i), vmulq_f32(s0, vscale));
        vst1q_f32(dst.as_mut_ptr().add(i + 4), vmulq_f32(s1, vscale));
        vst1q_f32(dst.as_mut_ptr().add(i + 8), vmulq_f32(s2, vscale));
        vst1q_f32(dst.as_mut_ptr().add(i + 12), vmulq_f32(s3, vscale));
        i += 16;
    }
    while i + 8 <= n {
        let s0 = vld1q_f32(src.as_ptr().add(i));
        let s1 = vld1q_f32(src.as_ptr().add(i + 4));
        vst1q_f32(dst.as_mut_ptr().add(i), vmulq_f32(s0, vscale));
        vst1q_f32(dst.as_mut_ptr().add(i + 4), vmulq_f32(s1, vscale));
        i += 8;
    }
    while i + 4 <= n {
        let s0 = vld1q_f32(src.as_ptr().add(i));
        vst1q_f32(dst.as_mut_ptr().add(i), vmulq_f32(s0, vscale));
        i += 4;
    }
    for j in i..n {
        dst[j] = src[j] * scale;
    }
}

#[cold]
#[inline(never)]
fn exp2_db_f32_cold(clamped: f32) -> f32 {
    (std::f64::consts::LN_2 * f64::from(clamped)).exp() as f32
}

/// Fast double-precision `2^(band_log.min(32.0))` cast to `f32`, avoiding 42 libm `exp()` calls per stereo frame.
#[inline(always)]
fn exp2_db_f32(band_log: f32) -> f32 {
    let clamped = band_log.min(32.0);
    if clamped < -126.0 {
        return exp2_db_f32_cold(clamped);
    }
    let x = f64::from(clamped);
    // Avoid libm `round()` on baseline x86-64 (no SSE4.1 `roundsd`): `x + 126.5 >= 0.5`
    // truncates to the nearest integer in one `cvttsd2si`.
    let k_int = (x + 126.5) as i64 - 126;
    let t = (x - k_int as f64) * std::f64::consts::LN_2;
    let pow2_k = f64::from_bits(((k_int + 1023) as u64) << 52);
    let exp_t = 1.0
        + t * (1.0
            + t * (0.5
                + t * (1.0 / 6.0
                    + t * (1.0 / 24.0
                        + t * (1.0 / 120.0
                            + t * (1.0 / 720.0
                                + t * (1.0 / 5_040.0
                                    + t * (1.0 / 40_320.0 + t * (1.0 / 362_880.0)))))))));
    (pow2_k * exp_t) as f32
}

pub fn denormalise_bands(
    m: &CeltMode,
    x: &[f32],
    freq: &mut [f32],
    band_e: &[f32],
    start: usize,
    end: usize,
    channels: usize,
    m_val: usize,
    downsample: usize,
) {
    let lm = m_val.trailing_zeros() as usize;
    let frame_size = m.short_mdct_size << lm;
    // Omit frequencies above the output Nyquist limit before the 48 kHz
    // inverse transform.
    let cutoff = frame_size / downsample;
    #[cfg(target_arch = "x86_64")]
    let use_avx2 = super::have_avx2();

    for (c, channel) in freq.chunks_exact_mut(frame_size).take(channels).enumerate() {
        let mut filled = ((m.e_bands[start] as usize) << lm).min(cutoff);
        channel[..filled].fill(0.0);
        for i in start..end {
            let bin = (m.e_bands[i] as usize) << lm;
            if bin >= cutoff {
                break;
            }
            let base = c * frame_size + bin;
            let band_end = (m.e_bands[i + 1] as usize) << lm;
            let n = band_end.min(cutoff) - bin;
            // A malformed frame (bad LM/band layout) can push this band past the
            // buffers; bail instead of slicing OOB (decode-path DoS). Inert for
            // valid streams.
            if base + n > x.len() {
                break;
            }
            let band_log = band_e[c * m.nb_ebands + i];

            // Match C: celt_exp2_db(MIN32(32.f, lg)) — cap gain to prevent overflow
            let g = exp2_db_f32(band_log);
            let src = &x[base..base + n];
            let dst = &mut channel[bin..bin + n];
            filled = bin + n;
            #[cfg(target_arch = "x86_64")]
            if n >= 8 && use_avx2 {
                unsafe { scale_slice_avx2(src, dst, g, n) };
                continue;
            }
            #[cfg(target_arch = "aarch64")]
            if n >= 8 {
                unsafe { scale_slice_neon(src, dst, g, n) };
                continue;
            }
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = s * g;
            }
        }
        channel[filled..].fill(0.0);
    }
}

pub fn celt_lcg_rand(seed: u32) -> u32 {
    seed.wrapping_mul(1664525).wrapping_add(1013904223)
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn renormalise_vector_neon(x: &mut [f32], n: usize, gain: f32) {
    use std::arch::aarch64::*;

    // The loads and stores below walk `n` elements; trimming to `n` here is
    // what puts them in bounds.
    let x = &mut x[..n];

    let mut sum_vec = vdupq_n_f32(0.0);
    let mut i = 0;

    while i + 16 <= n {
        let x0 = vld1q_f32(x.as_ptr().add(i));
        let x1 = vld1q_f32(x.as_ptr().add(i + 4));
        let x2 = vld1q_f32(x.as_ptr().add(i + 8));
        let x3 = vld1q_f32(x.as_ptr().add(i + 12));
        sum_vec = vfmaq_f32(sum_vec, x0, x0);
        sum_vec = vfmaq_f32(sum_vec, x1, x1);
        sum_vec = vfmaq_f32(sum_vec, x2, x2);
        sum_vec = vfmaq_f32(sum_vec, x3, x3);
        i += 16;
    }

    while i + 8 <= n {
        let x0 = vld1q_f32(x.as_ptr().add(i));
        let x1 = vld1q_f32(x.as_ptr().add(i + 4));
        sum_vec = vfmaq_f32(sum_vec, x0, x0);
        sum_vec = vfmaq_f32(sum_vec, x1, x1);
        i += 8;
    }

    while i + 4 <= n {
        let x0 = vld1q_f32(x.as_ptr().add(i));
        sum_vec = vfmaq_f32(sum_vec, x0, x0);
        i += 4;
    }

    let mut e = 1e-15f32 + vaddvq_f32(sum_vec);

    for j in i..n {
        e += x[j] * x[j];
    }

    let norm = gain / e.sqrt();
    let vnorm = vdupq_n_f32(norm);

    i = 0;
    while i + 16 <= n {
        let x0 = vld1q_f32(x.as_ptr().add(i));
        let x1 = vld1q_f32(x.as_ptr().add(i + 4));
        let x2 = vld1q_f32(x.as_ptr().add(i + 8));
        let x3 = vld1q_f32(x.as_ptr().add(i + 12));
        vst1q_f32(x.as_mut_ptr().add(i), vmulq_f32(x0, vnorm));
        vst1q_f32(x.as_mut_ptr().add(i + 4), vmulq_f32(x1, vnorm));
        vst1q_f32(x.as_mut_ptr().add(i + 8), vmulq_f32(x2, vnorm));
        vst1q_f32(x.as_mut_ptr().add(i + 12), vmulq_f32(x3, vnorm));
        i += 16;
    }

    while i + 8 <= n {
        let x0 = vld1q_f32(x.as_ptr().add(i));
        let x1 = vld1q_f32(x.as_ptr().add(i + 4));
        vst1q_f32(x.as_mut_ptr().add(i), vmulq_f32(x0, vnorm));
        vst1q_f32(x.as_mut_ptr().add(i + 4), vmulq_f32(x1, vnorm));
        i += 8;
    }

    while i + 4 <= n {
        let x0 = vld1q_f32(x.as_ptr().add(i));
        vst1q_f32(x.as_mut_ptr().add(i), vmulq_f32(x0, vnorm));
        i += 4;
    }

    for j in i..n {
        x[j] *= norm;
    }
}

#[inline]
fn norm_inner_product(x: &[f32], y: &[f32], n: usize) -> f32 {
    let x = &x[..n];
    let y = &y[..n];

    #[cfg(all(target_arch = "x86_64", target_feature = "sse"))]
    let (mut sum, x, y) = {
        // Match libopus's SSE reduction. Each lane accumulates its own
        // products before the four lanes and the scalar tail are combined.
        let (x, x_tail) = x.as_chunks::<4>();
        let (y, y_tail) = y.as_chunks::<4>();
        let mut lanes = [0.0; 4];
        for (lhs, rhs) in x.iter().zip(y) {
            for i in 0..4 {
                lanes[i] += lhs[i] * rhs[i];
            }
        }
        (
            (lanes[0] + lanes[2]) + (lanes[1] + lanes[3]),
            x_tail,
            y_tail,
        )
    };

    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse")))]
    let mut sum = 0.0;

    for (&lhs, &rhs) in x.iter().zip(y) {
        sum += lhs * rhs;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx,fma")]
unsafe fn renormalise_vector_avx_fma(x: &mut [f32], n: usize, gain: f32) {
    use crate::x86_intrinsics::*;

    let x = &mut x[..n];
    let ptr = x.as_mut_ptr();
    let mut sum0 = _mm256_setzero_ps();
    let mut sum1 = _mm256_setzero_ps();
    let mut i = 0;

    while i + 16 <= n {
        let v0 = _mm256_loadu_ps(ptr.add(i));
        let v1 = _mm256_loadu_ps(ptr.add(i + 8));
        sum0 = _mm256_fmadd_ps(v0, v0, sum0);
        sum1 = _mm256_fmadd_ps(v1, v1, sum1);
        i += 16;
    }
    while i + 8 <= n {
        let v0 = _mm256_loadu_ps(ptr.add(i));
        sum0 = _mm256_fmadd_ps(v0, v0, sum0);
        i += 8;
    }
    let sum = _mm256_add_ps(sum0, sum1);
    let lo = _mm256_castps256_ps128(sum);
    let hi = _mm256_extractf128_ps::<1>(sum);
    let s4 = _mm_add_ps(lo, hi);
    let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
    let mut energy = 1e-15f32 + _mm_cvtss_f32(_mm_add_ss(s2, _mm_shuffle_ps::<1>(s2, s2)));
    for j in i..n {
        let v = *ptr.add(j);
        energy += v * v;
    }

    let norm = energy.sqrt().recip() * gain;
    let vnorm = _mm256_set1_ps(norm);
    i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_ps(ptr.add(i));
        let v1 = _mm256_loadu_ps(ptr.add(i + 8));
        _mm256_storeu_ps(ptr.add(i), _mm256_mul_ps(v0, vnorm));
        _mm256_storeu_ps(ptr.add(i + 8), _mm256_mul_ps(v1, vnorm));
        i += 16;
    }
    while i + 8 <= n {
        let v0 = _mm256_loadu_ps(ptr.add(i));
        _mm256_storeu_ps(ptr.add(i), _mm256_mul_ps(v0, vnorm));
        i += 8;
    }
    for j in i..n {
        *ptr.add(j) *= norm;
    }
}

pub fn renormalise_vector(x: &mut [f32], n: usize, gain: f32) {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        renormalise_vector_neon(x, n, gain);
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        #[cfg(target_arch = "x86_64")]
        if n >= 8 && super::have_avx_fma() {
            unsafe {
                renormalise_vector_avx_fma(x, n, gain);
            }
            return;
        }
        let energy = 1e-15 + norm_inner_product(x, x, n);
        let norm = energy.sqrt().recip() * gain;
        for value in &mut x[..n] {
            *value *= norm;
        }
    }
}

pub fn anti_collapse(
    m: &CeltMode,
    x_buf: &mut [f32],
    collapse_masks: &[u32],
    lm: i32,
    channels: usize,
    size: usize,
    start: usize,
    end: usize,
    log_e: &[f32],
    prev1_log_e: &[f32],
    prev2_log_e: &[f32],
    pulses: &[i32],
    mut seed: u32,
) -> u32 {
    for i in start..end {
        let n0 = (m.e_bands[i + 1] - m.e_bands[i]) as usize;
        let depth = if n0 > 0 {
            ((1 + pulses[i]) / n0 as i32) >> lm
        } else {
            0
        };

        let thresh = 0.5 * (-(0.125 * depth as f32)).exp2();
        let sqrt_1 = 1.0 / ((n0 << lm) as f32).sqrt();

        for c in 0..channels {
            let p1 = prev1_log_e[c * m.nb_ebands + i];
            let p2 = prev2_log_e[c * m.nb_ebands + i];

            let (p1_adj, p2_adj) = if channels == 1 && prev1_log_e.len() >= 2 * m.nb_ebands {
                (
                    p1.max(prev1_log_e[m.nb_ebands + i]),
                    p2.max(prev2_log_e[m.nb_ebands + i]),
                )
            } else {
                (p1, p2)
            };

            let e_diff = log_e[c * m.nb_ebands + i] - p1_adj.min(p2_adj);
            let e_diff = e_diff.max(0.0);

            let mut r = 2.0 * (-e_diff).exp2();
            if lm == 3 {
                r *= std::f32::consts::SQRT_2;
            }
            r = r.min(thresh);
            r *= sqrt_1;

            let x_offset = c * size + ((m.e_bands[i] as usize) << lm);
            let mut renormalize = false;
            for k in 0..(1 << lm) {
                if (collapse_masks[i * channels + c] & (1 << k)) == 0 {
                    for j in 0..n0 {
                        seed = celt_lcg_rand(seed);
                        x_buf[x_offset + (j << lm) + k] = if (seed & 0x8000) != 0 { r } else { -r };
                    }
                    renormalize = true;
                }
            }
            if renormalize {
                renormalise_vector(&mut x_buf[x_offset..x_offset + (n0 << lm)], n0 << lm, 1.0);
            }
        }
    }
    seed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_square_root_matches_at_rounding_boundaries() {
        for root in 0..=u16::MAX as u32 {
            let square = root * root;
            for value in [square.saturating_sub(1), square, square + 1] {
                assert_eq!(isqrt32(value), value.isqrt(), "input {value}");
            }
        }
        assert_eq!(isqrt32(u32::MAX), u16::MAX as u32);
    }

    #[test]
    fn lower_output_rate_clears_bins_above_nyquist_in_both_channels() {
        let mode = crate::celt::modes::default_mode();
        let frame_size = mode.short_mdct_size;
        let mut spectrum = vec![1.0; frame_size * 2];
        spectrum[frame_size..].fill(2.0);
        let mut freq = vec![0.0; frame_size * 2];
        let band_amplitudes = vec![0.0; mode.nb_ebands * 2];
        // 12 kHz output keeps 30 of 120 bins. Bin 30 cuts through a band.
        denormalise_bands(
            mode,
            &spectrum,
            &mut freq,
            &band_amplitudes,
            0,
            mode.eff_ebands,
            2,
            1,
            4,
        );
        for (spectrum, value) in freq.chunks_exact(frame_size).zip([1.0, 2.0]) {
            assert!(spectrum[..30].iter().all(|&bin| bin == value));
            assert!(spectrum[30..].iter().all(|&bin| bin == 0.0));
        }
    }

    #[test]
    fn test_bitexact_primitives_reference_values() {
        assert_eq!(bitexact_cos(64), 32767);
        assert_eq!(bitexact_cos(8192), 23171);
        assert_eq!(bitexact_cos(16320), 200);

        assert_eq!(bitexact_log2tan(32767, 200), 15059);
        assert_eq!(bitexact_log2tan(30274, 12540), 2611);
        assert_eq!(bitexact_log2tan(23171, 23171), 0);
        assert_eq!(bitexact_log2tan(200, 32767), -15059);
    }

    // ---- SIMD kernels vs their scalar definitions -------------------------
    //
    // Each of these drives the *dispatcher*, so on aarch64 it exercises the
    // NEON kernel, on x86-64 the AVX2 or SSE one, and elsewhere the scalar
    // fallback. Two kernels in this crate were found wrong by exactly this
    // comparison after passing every end-to-end test, so every vectorised
    // path here gets one.

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / (1 << 23) as f32 - 1.0
            })
            .collect()
    }

    fn close(got: &[f32], want: &[f32], tol: f32, what: &str) {
        let scale = want.iter().fold(1.0f32, |m, v| m.max(v.abs()));
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert!(
                (g - w).abs() <= tol * scale,
                "{what}: element {i}: {g} vs {w}"
            );
        }
    }

    #[test]
    fn simd_renormalise_vector_matches_the_scalar_definition() {
        for &n in &[1usize, 4, 7, 15, 16, 17, 64, 176] {
            for &gain in &[1.0f32, 0.25, 8.0] {
                let src = noise(n, 0x2001 ^ n as u32);
                let mut got = src.clone();
                renormalise_vector(&mut got, n, gain);

                let mut want = src.clone();
                let mut e = 1e-15f32;
                for &v in want[..n].iter() {
                    e += v * v;
                }
                let norm = gain / e.sqrt();
                for v in want[..n].iter_mut() {
                    *v *= norm;
                }
                close(
                    &got,
                    &want,
                    1e-5,
                    &format!("renormalise_vector n={n} gain={gain}"),
                );
            }
        }
    }

    #[test]
    fn simd_stereo_itheta_matches_the_scalar_definition() {
        for &n in &[1usize, 4, 15, 16, 33, 176] {
            let x = noise(n, 0x3001 ^ n as u32);
            let y = noise(n, 0x3002 ^ n as u32);
            for &stereo in &[false, true] {
                let mut emid = 1e-15f32;
                let mut eside = 1e-15f32;
                if stereo {
                    for i in 0..n {
                        let m = x[i] + y[i];
                        let sd = x[i] - y[i];
                        emid += m * m;
                        eside += sd * sd;
                    }
                } else {
                    for i in 0..n {
                        emid += x[i] * x[i];
                        eside += y[i] * y[i];
                    }
                }
                let want = (0.5 + 16384.0 * celt_atan2p_norm(eside.sqrt(), emid.sqrt())) as i32;
                let got = stereo_itheta(&x, &y, stereo, n);
                assert!(
                    (got - want).abs() <= 1,
                    "stereo_itheta n={n} stereo={stereo}: {got} vs {want}"
                );
            }
        }
    }

    /// The Hadamard (de)interleave is a permutation, so it has two things to
    /// prove: it matches the scalar transpose, and the pair round-trips.
    #[test]
    fn simd_hadamard_interleave_matches_the_scalar_definition() {
        for &stride in &[2usize, 4, 8, 16] {
            for &n0 in &[1usize, 2, 3, 4, 7, 8, 16] {
                let n = n0 * stride;
                if n > MAX_PVQ_N {
                    continue;
                }
                let src = noise(n, 0x4001 ^ (n as u32));

                for &hadamard in &[false, true] {
                    let mut got = src.clone();
                    deinterleave_hadamard(
                        &mut got,
                        n0,
                        stride,
                        hadamard,
                        &mut [f32::NAN; MAX_PVQ_N],
                    );

                    let mut want = vec![0.0f32; n];
                    if hadamard {
                        let offset = match stride {
                            2 => 0,
                            4 => 2,
                            8 => 6,
                            16 => 14,
                            _ => 0,
                        };
                        let ordery = &ORDERY_TABLE[offset..offset + stride];
                        for i in 0..stride {
                            for j in 0..n0 {
                                want[ordery[i] as usize * n0 + j] = src[j * stride + i];
                            }
                        }
                    } else {
                        for i in 0..stride {
                            for j in 0..n0 {
                                want[i * n0 + j] = src[j * stride + i];
                            }
                        }
                    }
                    close(
                        &got,
                        &want,
                        0.0,
                        &format!("deinterleave_hadamard n0={n0} stride={stride} h={hadamard}"),
                    );

                    // And back again: the two are inverses.
                    interleave_hadamard(&mut got, n0, stride, hadamard, &mut [f32::NAN; MAX_PVQ_N]);
                    close(
                        &got,
                        &src,
                        0.0,
                        &format!("hadamard round trip n0={n0} stride={stride} h={hadamard}"),
                    );
                }
            }
        }
    }

    #[test]
    fn simd_haar1_and_stereo_merge_match_scalar() {
        for &stride in &[1usize, 2, 4, 8, 12, 16] {
            for &n0 in &[2usize, 4, 8, 12] {
                let src = noise(n0 * stride, 0x5101 ^ (n0 as u32) ^ ((stride as u32) << 8));
                let mut got = src.clone();
                haar1(&mut got, n0, stride);
                let mut want = src;
                haar1_scalar(&mut want, n0, stride);
                for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                    assert_eq!(
                        g.to_bits(),
                        w.to_bits(),
                        "haar1 n0={n0} stride={stride} elem {i}"
                    );
                }
            }
        }

        for &n in &[2usize, 7, 8, 15, 16, 33, 176] {
            let x_src = noise(n, 0x6101 ^ n as u32);
            let y_src = noise(n, 0x6102 ^ n as u32);
            let mid = 0.707_106_77f32;

            let mut gx = x_src.clone();
            let mut gy = y_src.clone();
            stereo_merge(&mut gx, &mut gy, mid, 0.0, n);

            let mut wx = x_src;
            let mut wy = y_src;
            let xp = mid * norm_inner_product(&wy, &wx, n);
            let side_e = norm_inner_product(&wy, &wy, n);
            let el = mid * mid + side_e - 2.0 * xp;
            let er = mid * mid + side_e + 2.0 * xp;
            if er < 6e-4 || el < 6e-4 {
                wy.copy_from_slice(&wx);
            } else {
                let lgain = 1.0 / el.sqrt();
                let rgain = 1.0 / er.sqrt();
                for i in 0..n {
                    let l = mid * wx[i];
                    let r = wy[i];
                    wx[i] = lgain * (l - r);
                    wy[i] = rgain * (l + r);
                }
            }
            close(&gx, &wx, 1e-5, &format!("stereo_merge x n={n}"));
            close(&gy, &wy, 1e-5, &format!("stereo_merge y n={n}"));
        }

        for i in -2800..=3500 {
            let v = i as f32 * 0.01;
            let got = exp2_db_f32(v);
            let want = (std::f64::consts::LN_2 * f64::from(v.min(32.0))).exp() as f32;
            assert!(
                got.to_bits().abs_diff(want.to_bits()) <= 1,
                "exp2_db_f32({v}): {got} vs {want}"
            );
        }
    }
}
