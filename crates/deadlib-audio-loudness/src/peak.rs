//! PCM16 true peak measurement, adapted from ebur128 0.1.11's MIT-licensed
//! `interp.rs` and `true_peak.rs` (Jan Kokemüller, Sebastian Dröge).
//! See THIRD_PARTY_LICENSES.txt for the copyright and license notice.

use std::f64::consts::PI;
use std::mem::MaybeUninit;
use std::sync::OnceLock;

const BLOCK: usize = 256;
const HISTORY: usize = 23;
const SCALE: f32 = 1.0 / 32768.0;

struct FilterData<const N: usize, const F: usize> {
    coeffs: [[f32; F]; N],
    // Strict upper bound on max_p sum_t |coeffs[t][p]| including f32 rounding
    // slack so `max_abs * l1_bound <= peak` proves no output can exceed `peak`.
    l1_bound: f32,
}

#[derive(Clone, Copy)]
enum Filter {
    None,
    Two(&'static FilterData<24, 2>),
    Four(&'static FilterData<12, 4>),
}

static TWO: OnceLock<FilterData<24, 2>> = OnceLock::new();
static FOUR: OnceLock<FilterData<12, 4>> = OnceLock::new();

fn coefficients<const N: usize, const F: usize>() -> FilterData<N, F> {
    debug_assert_eq!(N * F, 48);
    let mut coeffs = [[0.0; F]; N];
    for (j, coeff) in coeffs.iter_mut().flatten().enumerate() {
        // Keep the original f64 expression and f32 rounding, including the
        // very small nonzero coefficients at the nominal sinc zeroes.
        let j = j as f64;
        let window = 48.0;
        let w = 0.5 * (1.0 - (2.0 * PI * j / window).cos());
        let m = j - window / 2.0;
        *coeff = if m.abs() > 0.000001 {
            w * (m * PI / F as f64).sin() / (m * PI / F as f64)
        } else {
            w
        } as f32;
    }
    let mut l1_max = 0.0_f64;
    for phase in 0..F {
        let mut sum = 0.0_f64;
        for tap in coeffs.iter() {
            sum += f64::from(tap[phase]).abs();
        }
        l1_max = l1_max.max(sum);
    }
    // 1.0001x safely covers worst-case 24-term f32 mul/add rounding ((1+2^-24)^24 < 1.000002).
    let l1_bound = (l1_max * 1.0001) as f32;
    FilterData { coeffs, l1_bound }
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

    #[inline]
    fn scan<const N: usize, const F: usize>(
        self,
        data: &[f32],
        filter: &[[f32; F]; N],
        peak: f32,
    ) -> f32 {
        match self {
            Self::Scalar => scan_scalar(data, filter, peak),
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            // SAFETY: the variant is selected only after runtime detection.
            Self::Sse2 => unsafe { scan_sse2(data, filter, peak) },
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            // SAFETY: the variant is selected only after runtime detection.
            Self::Avx => unsafe { scan_avx(data, filter, peak) },
        }
    }
}

pub(crate) struct TruePeak {
    channels: usize,
    filter: Filter,
    kernel: Kernel,
    // Chronological history: the first N-1 entries hold the previous samples
    // for an N-tap polyphase FIR. All channels advance independently.
    history: [[f32; HISTORY]; 8],
    history_max: [f32; 8],
    peaks: [f32; 8],
}

#[inline]
fn slice_max_abs(slice: &[f32]) -> f32 {
    let mut m = 0.0_f32;
    for &v in slice {
        m = m.max(v.abs());
    }
    m
}

#[inline]
fn max_abs_i16_scalar<const C: usize>(pcm: &[i16], channel: usize) -> u16 {
    let mut max = 0u16;
    for frame in pcm.as_chunks::<C>().0 {
        let a = frame[channel].unsigned_abs();
        if a > max {
            max = a;
        }
    }
    max
}

#[inline]
fn max_abs_i16_1ch(kernel: Kernel, pcm: &[i16]) -> u16 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match kernel {
        // SAFETY: SSE2/AVX detected at runtime.
        Kernel::Avx => return unsafe { max_abs_1ch_avx(pcm) },
        Kernel::Sse2 => return unsafe { max_abs_1ch_sse2(pcm) },
        Kernel::Scalar => {}
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = kernel;
    max_abs_i16_scalar::<1>(pcm, 0)
}

#[inline]
fn max_abs_i16_2ch(kernel: Kernel, pcm: &[i16]) -> [u16; 2] {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match kernel {
        // SAFETY: SSE2/AVX detected at runtime.
        Kernel::Avx => return unsafe { max_abs_2ch_avx(pcm) },
        Kernel::Sse2 => return unsafe { max_abs_2ch_sse2(pcm) },
        Kernel::Scalar => {}
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = kernel;
    [
        max_abs_i16_scalar::<2>(pcm, 0),
        max_abs_i16_scalar::<2>(pcm, 1),
    ]
}

#[inline]
fn max_abs_i16_4ch(kernel: Kernel, pcm: &[i16]) -> [u16; 4] {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match kernel {
        // SAFETY: SSE2/AVX detected at runtime.
        Kernel::Avx => return unsafe { max_abs_4ch_avx(pcm) },
        Kernel::Sse2 => return unsafe { max_abs_4ch_sse2(pcm) },
        Kernel::Scalar => {}
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = kernel;
    max_abs_i16_scalar_all::<4>(pcm)
}

#[inline]
fn max_abs_i16_8ch(kernel: Kernel, pcm: &[i16]) -> [u16; 8] {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match kernel {
        // SAFETY: SSE2/AVX detected at runtime.
        Kernel::Avx => return unsafe { max_abs_8ch_avx(pcm) },
        Kernel::Sse2 => return unsafe { max_abs_8ch_sse2(pcm) },
        Kernel::Scalar => {}
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = kernel;
    max_abs_i16_scalar_all::<8>(pcm)
}

#[inline]
fn max_abs_i16_scalar_all<const C: usize>(pcm: &[i16]) -> [u16; C] {
    let mut min_v = [0i16; C];
    let mut max_v = [0i16; C];
    for frame in pcm.as_chunks::<C>().0 {
        for ch in 0..C {
            let s = frame[ch];
            if s < min_v[ch] {
                min_v[ch] = s;
            }
            if s > max_v[ch] {
                max_v[ch] = s;
            }
        }
    }
    let mut out = [0u16; C];
    for ch in 0..C {
        out[ch] = min_v[ch].unsigned_abs().max(max_v[ch].unsigned_abs());
    }
    out
}

#[inline]
fn max_abs_i16_all<const C: usize>(kernel: Kernel, pcm: &[i16]) -> [u16; C] {
    let mut out = [0u16; C];
    match C {
        1 => out[0] = max_abs_i16_1ch(kernel, pcm),
        2 => {
            let pair = max_abs_i16_2ch(kernel, pcm);
            out[0] = pair[0];
            out[1] = pair[1];
        }
        4 => {
            let quad = max_abs_i16_4ch(kernel, pcm);
            out[..4].copy_from_slice(&quad);
        }
        8 => {
            let oct = max_abs_i16_8ch(kernel, pcm);
            out[..8].copy_from_slice(&oct);
        }
        _ => out = max_abs_i16_scalar_all::<C>(pcm),
    }
    out
}

#[inline]
fn update_history_only<const C: usize, const N: usize>(
    history: &mut [f32; HISTORY],
    history_max: &mut f32,
    block: &[i16],
    channel: usize,
) {
    let hlen = N - 1;
    let frames = block.len() / C;
    let chunks = block.as_chunks::<C>().0;
    if frames >= hlen {
        let start = frames - hlen;
        let mut m = 0.0_f32;
        for (dst, frame) in history[..hlen].iter_mut().zip(&chunks[start..]) {
            let v = frame[channel] as f32 * SCALE;
            *dst = v;
            m = m.max(v.abs());
        }
        *history_max = m;
    } else {
        history.copy_within(frames..hlen, 0);
        for (dst, frame) in history[hlen - frames..hlen].iter_mut().zip(chunks) {
            *dst = frame[channel] as f32 * SCALE;
        }
        *history_max = slice_max_abs(&history[..hlen]);
    }
}

impl TruePeak {
    pub(crate) fn new(channels: usize, rate: u32) -> Self {
        debug_assert!((1..=8).contains(&channels));
        let filter = if rate < 96_000 {
            Filter::Four(FOUR.get_or_init(coefficients))
        } else if rate < 192_000 {
            Filter::Two(TWO.get_or_init(coefficients))
        } else {
            Filter::None
        };
        Self {
            channels,
            filter,
            kernel: Kernel::detect(),
            history: [[0.0; HISTORY]; 8],
            history_max: [0.0; 8],
            peaks: [0.0; 8],
        }
    }

    pub(crate) fn add(&mut self, pcm: &[i16]) {
        debug_assert_eq!(pcm.len() % self.channels, 0);
        match self.channels {
            1 => self.add_channels::<1>(pcm),
            2 => self.add_channels::<2>(pcm),
            3 => self.add_channels::<3>(pcm),
            4 => self.add_channels::<4>(pcm),
            5 => self.add_channels::<5>(pcm),
            6 => self.add_channels::<6>(pcm),
            7 => self.add_channels::<7>(pcm),
            8 => self.add_channels::<8>(pcm),
            _ => unreachable!(),
        }
    }

    #[inline]
    pub(crate) fn peak(&self, channel: usize) -> f64 {
        // PCM16's normalized sample peak is exactly representable in f32, as
        // are the reference interpolator's output peaks before widening.
        self.peaks[channel] as f64
    }

    fn add_channels<const C: usize>(&mut self, pcm: &[i16]) {
        match self.filter {
            Filter::None => {
                // PCM16 magnitudes fit u16 even at -32768. Reduce in
                // integer space and normalize once, exactly.
                let maxes = max_abs_i16_all::<C>(self.kernel, pcm);
                for (channel, &magnitude) in maxes.iter().enumerate() {
                    self.peaks[channel] = self.peaks[channel].max(magnitude as f32 * SCALE);
                }
            }
            Filter::Two(filter) => self.add_filtered::<C, 24, 2>(pcm, filter),
            Filter::Four(filter) => self.add_filtered::<C, 12, 4>(pcm, filter),
        }
    }

    fn add_filtered<const C: usize, const N: usize, const F: usize>(
        &mut self,
        pcm: &[i16],
        filter: &FilterData<N, F>,
    ) {
        // Block-local channel deinterleaving enables adjacent output times to
        // occupy SIMD lanes without changing the order of each dot product.
        // No heap allocations, per-frame rolling writes or output buffer.
        let mut raw = [MaybeUninit::<f32>::uninit(); HISTORY + BLOCK];
        let l1_bound = filter.l1_bound;
        let coeffs = &filter.coeffs;
        let hlen = N - 1;

        if C == 2 {
            let mut raw_r = [MaybeUninit::<f32>::uninit(); HISTORY + BLOCK];
            for block in pcm.chunks(BLOCK * 2) {
                let frames = block.len() / 2;
                let len = hlen + frames;
                let maxes = max_abs_i16_2ch(self.kernel, block);
                let bound0 = (maxes[0] as f32 * SCALE).max(self.history_max[0]) * l1_bound;
                let bound1 = (maxes[1] as f32 * SCALE).max(self.history_max[1]) * l1_bound;
                let run0 = bound0 > self.peaks[0];
                let run1 = bound1 > self.peaks[1];

                if !run0 && !run1 {
                    update_history_only::<2, N>(
                        &mut self.history[0],
                        &mut self.history_max[0],
                        block,
                        0,
                    );
                    update_history_only::<2, N>(
                        &mut self.history[1],
                        &mut self.history_max[1],
                        block,
                        1,
                    );
                    continue;
                }

                if run0 && run1 {
                    // Single SIMD deinterleave + convert pass for both stereo channels.
                    // SAFETY: `raw` and `raw_r` are initialized across `0..len` before reading.
                    unsafe {
                        let ptr0 = raw.as_mut_ptr().cast::<f32>();
                        let ptr1 = raw_r.as_mut_ptr().cast::<f32>();
                        std::ptr::copy_nonoverlapping(self.history[0].as_ptr(), ptr0, hlen);
                        std::ptr::copy_nonoverlapping(self.history[1].as_ptr(), ptr1, hlen);
                        convert_2ch_i16_to_f32(self.kernel, block, ptr0.add(hlen), ptr1.add(hlen));
                        let s0 = std::slice::from_raw_parts(ptr0, len);
                        let s1 = std::slice::from_raw_parts(ptr1, len);
                        self.peaks[0] = self.kernel.scan(s0, coeffs, self.peaks[0]);
                        self.peaks[1] = self.kernel.scan(s1, coeffs, self.peaks[1]);
                        self.history[0][..hlen].copy_from_slice(&s0[frames..len]);
                        self.history[1][..hlen].copy_from_slice(&s1[frames..len]);
                        self.history_max[0] = slice_max_abs(&self.history[0][..hlen]);
                        self.history_max[1] = slice_max_abs(&self.history[1][..hlen]);
                    }
                    continue;
                }

                for (ch, run) in [(0usize, run0), (1usize, run1)] {
                    if !run {
                        update_history_only::<2, N>(
                            &mut self.history[ch],
                            &mut self.history_max[ch],
                            block,
                            ch,
                        );
                        continue;
                    }
                    // SAFETY: `raw[0..len]` is fully initialized before creating `slice`.
                    unsafe {
                        let ptr = raw.as_mut_ptr().cast::<f32>();
                        std::ptr::copy_nonoverlapping(self.history[ch].as_ptr(), ptr, hlen);
                        for (i, frame) in block.as_chunks::<2>().0.iter().enumerate() {
                            ptr.add(hlen + i).write(frame[ch] as f32 * SCALE);
                        }
                        let slice = std::slice::from_raw_parts(ptr, len);
                        self.peaks[ch] = self.kernel.scan(slice, coeffs, self.peaks[ch]);
                        self.history[ch][..hlen].copy_from_slice(&slice[frames..len]);
                        self.history_max[ch] = slice_max_abs(&self.history[ch][..hlen]);
                    }
                }
            }
            return;
        }

        for block in pcm.chunks(BLOCK * C) {
            let frames = block.len() / C;
            let len = hlen + frames;
            let maxes = max_abs_i16_all::<C>(self.kernel, block);
            for channel in 0..C {
                let bound =
                    (maxes[channel] as f32 * SCALE).max(self.history_max[channel]) * l1_bound;
                if bound <= self.peaks[channel] {
                    update_history_only::<C, N>(
                        &mut self.history[channel],
                        &mut self.history_max[channel],
                        block,
                        channel,
                    );
                    continue;
                }
                // SAFETY: `raw[0..len]` is fully initialized before creating `slice`.
                unsafe {
                    let ptr = raw.as_mut_ptr().cast::<f32>();
                    std::ptr::copy_nonoverlapping(self.history[channel].as_ptr(), ptr, hlen);
                    if C == 1 {
                        convert_1ch_i16_to_f32(self.kernel, block, ptr.add(hlen));
                    } else {
                        for (i, frame) in block.as_chunks::<C>().0.iter().enumerate() {
                            ptr.add(hlen + i).write(frame[channel] as f32 * SCALE);
                        }
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    self.peaks[channel] = self.kernel.scan(slice, coeffs, self.peaks[channel]);
                    self.history[channel][..hlen].copy_from_slice(&slice[frames..len]);
                    self.history_max[channel] = slice_max_abs(&self.history[channel][..hlen]);
                }
            }
        }
    }
}

#[inline]
unsafe fn convert_1ch_i16_to_f32(kernel: Kernel, src: &[i16], dst: *mut f32) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match kernel {
        // SAFETY: SSE2/AVX detected at runtime; dst has src.len() writable elements.
        Kernel::Avx => return unsafe { convert_1ch_avx(src, dst) },
        Kernel::Sse2 => return unsafe { convert_1ch_sse2(src, dst) },
        Kernel::Scalar => {}
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = kernel;
    for (i, &s) in src.iter().enumerate() {
        // SAFETY: i < src.len() and dst has src.len() writable elements.
        unsafe { dst.add(i).write(s as f32 * SCALE) };
    }
}

#[inline]
unsafe fn convert_2ch_i16_to_f32(kernel: Kernel, src: &[i16], dst_l: *mut f32, dst_r: *mut f32) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match kernel {
        // SAFETY: SSE2/AVX detected at runtime; dst buffers have src.len()/2 elements.
        Kernel::Avx => return unsafe { convert_2ch_avx(src, dst_l, dst_r) },
        Kernel::Sse2 => return unsafe { convert_2ch_sse2(src, dst_l, dst_r) },
        Kernel::Scalar => {}
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = kernel;
    for (i, frame) in src.as_chunks::<2>().0.iter().enumerate() {
        // SAFETY: i < frames and dst buffers have frames writable elements.
        unsafe {
            dst_l.add(i).write(frame[0] as f32 * SCALE);
            dst_r.add(i).write(frame[1] as f32 * SCALE);
        }
    }
}

#[inline(never)]
fn scan_scalar<const N: usize, const F: usize>(
    data: &[f32],
    filter: &[[f32; F]; N],
    mut peak: f32,
) -> f32 {
    for window in data.windows(N) {
        peak = peak.max(window[N - 1].abs());
        let mut sums = [0.0; F];
        // The reference scans the newest sample first, and accumulates with
        // separate f32 multiplication and addition (never fused/reassociated).
        for (&sample, coefficients) in window.iter().rev().zip(filter) {
            for (sum, &coeff) in sums.iter_mut().zip(coefficients) {
                *sum += sample * coeff;
            }
        }
        for sum in sums {
            peak = peak.max(sum.abs());
        }
    }
    peak
}

#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn max_abs_1ch_sse2(pcm: &[i16]) -> u16 {
    // SAFETY: SSE2 enabled.
    unsafe { max_abs_1ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn max_abs_1ch_avx(pcm: &[i16]) -> u16 {
    // SAFETY: AVX implies SSE2; VEX 128-bit avoids SSE/AVX transitions.
    unsafe { max_abs_1ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline(always)]
unsafe fn max_abs_1ch_sse2_inline(pcm: &[i16]) -> u16 {
    // SAFETY: caller enables SSE2 or AVX.
    unsafe {
        let mut min0 = _mm_setzero_si128();
        let mut max0 = _mm_setzero_si128();
        let mut min1 = _mm_setzero_si128();
        let mut max1 = _mm_setzero_si128();
        let ptr = pcm.as_ptr();
        let len = pcm.len();
        let mut i = 0;
        while i + 16 <= len {
            let v0 = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let v1 = _mm_loadu_si128(ptr.add(i + 8).cast::<__m128i>());
            min0 = _mm_min_epi16(min0, v0);
            max0 = _mm_max_epi16(max0, v0);
            min1 = _mm_min_epi16(min1, v1);
            max1 = _mm_max_epi16(max1, v1);
            i += 16;
        }
        let mut min_v = _mm_min_epi16(min0, min1);
        let mut max_v = _mm_max_epi16(max0, max1);
        while i + 8 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            min_v = _mm_min_epi16(min_v, v);
            max_v = _mm_max_epi16(max_v, v);
            i += 8;
        }
        // Horizontal reduce 8 -> 1 i16 lane via shifts.
        min_v = _mm_min_epi16(min_v, _mm_srli_si128(min_v, 8));
        min_v = _mm_min_epi16(min_v, _mm_srli_si128(min_v, 4));
        min_v = _mm_min_epi16(min_v, _mm_srli_si128(min_v, 2));
        max_v = _mm_max_epi16(max_v, _mm_srli_si128(max_v, 8));
        max_v = _mm_max_epi16(max_v, _mm_srli_si128(max_v, 4));
        max_v = _mm_max_epi16(max_v, _mm_srli_si128(max_v, 2));
        let mut out = (_mm_cvtsi128_si32(min_v) as i16)
            .unsigned_abs()
            .max((_mm_cvtsi128_si32(max_v) as i16).unsigned_abs());
        while i < len {
            out = out.max((*ptr.add(i)).unsigned_abs());
            i += 1;
        }
        out
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline(always)]
unsafe fn max_abs_2ch_sse2_inline(pcm: &[i16]) -> [u16; 2] {
    // SAFETY: caller enables SSE2 or AVX; pcm has even length.
    unsafe {
        // Even lanes hold L, odd lanes hold R — min/max preserve lane parity!
        let mut min0 = _mm_setzero_si128();
        let mut max0 = _mm_setzero_si128();
        let mut min1 = _mm_setzero_si128();
        let mut max1 = _mm_setzero_si128();
        let ptr = pcm.as_ptr();
        let len = pcm.len();
        let mut i = 0;
        while i + 16 <= len {
            let v0 = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let v1 = _mm_loadu_si128(ptr.add(i + 8).cast::<__m128i>());
            min0 = _mm_min_epi16(min0, v0);
            max0 = _mm_max_epi16(max0, v0);
            min1 = _mm_min_epi16(min1, v1);
            max1 = _mm_max_epi16(max1, v1);
            i += 16;
        }
        let mut min_v = _mm_min_epi16(min0, min1);
        let mut max_v = _mm_max_epi16(max0, max1);
        while i + 8 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            min_v = _mm_min_epi16(min_v, v);
            max_v = _mm_max_epi16(max_v, v);
            i += 8;
        }
        // Reduce 4 stereo pairs (8 lanes) -> 1 stereo pair (lanes 0=L, 1=R).
        min_v = _mm_min_epi16(min_v, _mm_srli_si128(min_v, 8));
        min_v = _mm_min_epi16(min_v, _mm_srli_si128(min_v, 4));
        max_v = _mm_max_epi16(max_v, _mm_srli_si128(max_v, 8));
        max_v = _mm_max_epi16(max_v, _mm_srli_si128(max_v, 4));
        let min_pair = _mm_cvtsi128_si32(min_v) as u32;
        let max_pair = _mm_cvtsi128_si32(max_v) as u32;
        let mut out_l = (min_pair as i16)
            .unsigned_abs()
            .max((max_pair as i16).unsigned_abs());
        let mut out_r = ((min_pair >> 16) as i16)
            .unsigned_abs()
            .max(((max_pair >> 16) as i16).unsigned_abs());
        while i < len {
            out_l = out_l.max((*ptr.add(i)).unsigned_abs());
            out_r = out_r.max((*ptr.add(i + 1)).unsigned_abs());
            i += 2;
        }
        [out_l, out_r]
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn max_abs_2ch_sse2(pcm: &[i16]) -> [u16; 2] {
    // SAFETY: SSE2 enabled.
    unsafe { max_abs_2ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn max_abs_2ch_avx(pcm: &[i16]) -> [u16; 2] {
    // SAFETY: AVX enabled.
    unsafe { max_abs_2ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline(always)]
unsafe fn max_abs_4ch_sse2_inline(pcm: &[i16]) -> [u16; 4] {
    // SAFETY: caller enables SSE2 or AVX; pcm.len() is a multiple of 4.
    unsafe {
        let mut min0 = _mm_setzero_si128();
        let mut max0 = _mm_setzero_si128();
        let mut min1 = _mm_setzero_si128();
        let mut max1 = _mm_setzero_si128();
        let ptr = pcm.as_ptr();
        let len = pcm.len();
        let mut i = 0;
        while i + 16 <= len {
            let v0 = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let v1 = _mm_loadu_si128(ptr.add(i + 8).cast::<__m128i>());
            min0 = _mm_min_epi16(min0, v0);
            max0 = _mm_max_epi16(max0, v0);
            min1 = _mm_min_epi16(min1, v1);
            max1 = _mm_max_epi16(max1, v1);
            i += 16;
        }
        let mut min_v = _mm_min_epi16(min0, min1);
        let mut max_v = _mm_max_epi16(max0, max1);
        while i + 8 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            min_v = _mm_min_epi16(min_v, v);
            max_v = _mm_max_epi16(max_v, v);
            i += 8;
        }
        min_v = _mm_min_epi16(min_v, _mm_srli_si128(min_v, 8));
        max_v = _mm_max_epi16(max_v, _mm_srli_si128(max_v, 8));
        let mut mins = [0i16; 8];
        let mut maxs = [0i16; 8];
        _mm_storeu_si128(mins.as_mut_ptr().cast::<__m128i>(), min_v);
        _mm_storeu_si128(maxs.as_mut_ptr().cast::<__m128i>(), max_v);
        let mut out = [0u16; 4];
        for ch in 0..4 {
            out[ch] = mins[ch].unsigned_abs().max(maxs[ch].unsigned_abs());
        }
        if i < len {
            for (ch, slot) in out.iter_mut().enumerate() {
                *slot = (*slot).max((*ptr.add(i + ch)).unsigned_abs());
            }
        }
        out
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn max_abs_4ch_sse2(pcm: &[i16]) -> [u16; 4] {
    // SAFETY: SSE2 enabled.
    unsafe { max_abs_4ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn max_abs_4ch_avx(pcm: &[i16]) -> [u16; 4] {
    // SAFETY: AVX enabled.
    unsafe { max_abs_4ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline(always)]
unsafe fn max_abs_8ch_sse2_inline(pcm: &[i16]) -> [u16; 8] {
    // SAFETY: caller enables SSE2 or AVX; pcm.len() is a multiple of 8.
    unsafe {
        let mut min0 = _mm_setzero_si128();
        let mut max0 = _mm_setzero_si128();
        let mut min1 = _mm_setzero_si128();
        let mut max1 = _mm_setzero_si128();
        let ptr = pcm.as_ptr();
        let len = pcm.len();
        let mut i = 0;
        while i + 16 <= len {
            let v0 = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let v1 = _mm_loadu_si128(ptr.add(i + 8).cast::<__m128i>());
            min0 = _mm_min_epi16(min0, v0);
            max0 = _mm_max_epi16(max0, v0);
            min1 = _mm_min_epi16(min1, v1);
            max1 = _mm_max_epi16(max1, v1);
            i += 16;
        }
        let mut min_v = _mm_min_epi16(min0, min1);
        let mut max_v = _mm_max_epi16(max0, max1);
        if i + 8 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            min_v = _mm_min_epi16(min_v, v);
            max_v = _mm_max_epi16(max_v, v);
        }
        let mut mins = [0i16; 8];
        let mut maxs = [0i16; 8];
        _mm_storeu_si128(mins.as_mut_ptr().cast::<__m128i>(), min_v);
        _mm_storeu_si128(maxs.as_mut_ptr().cast::<__m128i>(), max_v);
        let mut out = [0u16; 8];
        for ch in 0..8 {
            out[ch] = mins[ch].unsigned_abs().max(maxs[ch].unsigned_abs());
        }
        out
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn max_abs_8ch_sse2(pcm: &[i16]) -> [u16; 8] {
    // SAFETY: SSE2 enabled.
    unsafe { max_abs_8ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn max_abs_8ch_avx(pcm: &[i16]) -> [u16; 8] {
    // SAFETY: AVX enabled.
    unsafe { max_abs_8ch_sse2_inline(pcm) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn convert_1ch_sse2(src: &[i16], dst: *mut f32) {
    // SAFETY: SSE2 enabled; dst has src.len() writable elements.
    unsafe {
        let scale = _mm_set1_ps(SCALE);
        let ptr = src.as_ptr();
        let len = src.len();
        let mut i = 0;
        while i + 8 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let lo = _mm_srai_epi32(_mm_unpacklo_epi16(v, v), 16);
            let hi = _mm_srai_epi32(_mm_unpackhi_epi16(v, v), 16);
            _mm_storeu_ps(dst.add(i), _mm_mul_ps(_mm_cvtepi32_ps(lo), scale));
            _mm_storeu_ps(dst.add(i + 4), _mm_mul_ps(_mm_cvtepi32_ps(hi), scale));
            i += 8;
        }
        while i < len {
            dst.add(i).write(*ptr.add(i) as f32 * SCALE);
            i += 1;
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn convert_1ch_avx(src: &[i16], dst: *mut f32) {
    // SAFETY: AVX enabled; dst has src.len() writable elements.
    unsafe {
        let scale = _mm256_set1_ps(SCALE);
        let ptr = src.as_ptr();
        let len = src.len();
        let mut i = 0;
        while i + 8 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let lo = _mm_srai_epi32(_mm_unpacklo_epi16(v, v), 16);
            let hi = _mm_srai_epi32(_mm_unpackhi_epi16(v, v), 16);
            let wide = _mm256_insertf128_si256(_mm256_castsi128_si256(lo), hi, 1);
            _mm256_storeu_ps(dst.add(i), _mm256_mul_ps(_mm256_cvtepi32_ps(wide), scale));
            i += 8;
        }
        while i < len {
            dst.add(i).write(*ptr.add(i) as f32 * SCALE);
            i += 1;
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn convert_2ch_sse2(src: &[i16], dst_l: *mut f32, dst_r: *mut f32) {
    // SAFETY: SSE2 enabled; dst buffers have src.len()/2 writable elements.
    unsafe {
        let scale = _mm_set1_ps(SCALE);
        let ptr = src.as_ptr();
        let frames = src.len() / 2;
        let mut i = 0;
        while i + 4 <= frames {
            let v = _mm_loadu_si128(ptr.add(i * 2).cast::<__m128i>());
            let l = _mm_srai_epi32(_mm_slli_epi32(v, 16), 16);
            let r = _mm_srai_epi32(v, 16);
            _mm_storeu_ps(dst_l.add(i), _mm_mul_ps(_mm_cvtepi32_ps(l), scale));
            _mm_storeu_ps(dst_r.add(i), _mm_mul_ps(_mm_cvtepi32_ps(r), scale));
            i += 4;
        }
        while i < frames {
            dst_l.add(i).write(*ptr.add(i * 2) as f32 * SCALE);
            dst_r.add(i).write(*ptr.add(i * 2 + 1) as f32 * SCALE);
            i += 1;
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn convert_2ch_avx(src: &[i16], dst_l: *mut f32, dst_r: *mut f32) {
    // SAFETY: AVX enabled; dst buffers have src.len()/2 writable elements.
    unsafe {
        let scale = _mm256_set1_ps(SCALE);
        let ptr = src.as_ptr();
        let frames = src.len() / 2;
        let mut i = 0;
        while i + 8 <= frames {
            let v0 = _mm_loadu_si128(ptr.add(i * 2).cast::<__m128i>());
            let v1 = _mm_loadu_si128(ptr.add(i * 2 + 8).cast::<__m128i>());
            let l0 = _mm_srai_epi32(_mm_slli_epi32(v0, 16), 16);
            let l1 = _mm_srai_epi32(_mm_slli_epi32(v1, 16), 16);
            let r0 = _mm_srai_epi32(v0, 16);
            let r1 = _mm_srai_epi32(v1, 16);
            let lw = _mm256_insertf128_si256(_mm256_castsi128_si256(l0), l1, 1);
            let rw = _mm256_insertf128_si256(_mm256_castsi128_si256(r0), r1, 1);
            _mm256_storeu_ps(dst_l.add(i), _mm256_mul_ps(_mm256_cvtepi32_ps(lw), scale));
            _mm256_storeu_ps(dst_r.add(i), _mm256_mul_ps(_mm256_cvtepi32_ps(rw), scale));
            i += 8;
        }
        while i < frames {
            dst_l.add(i).write(*ptr.add(i * 2) as f32 * SCALE);
            dst_r.add(i).write(*ptr.add(i * 2 + 1) as f32 * SCALE);
            i += 1;
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline(always)]
unsafe fn hmax_ps_sse2(v: __m128) -> f32 {
    // SAFETY: caller enables SSE2 or AVX; all lanes are finite non-negative peaks.
    unsafe {
        let hi = _mm_movehl_ps(v, v);
        let m1 = _mm_max_ps(v, hi);
        let sh = _mm_shuffle_ps(m1, m1, 1);
        _mm_cvtss_f32(_mm_max_ss(m1, sh))
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline(always)]
unsafe fn hmax_ps_avx(v: __m256) -> f32 {
    // SAFETY: caller enables AVX; all lanes are finite non-negative peaks.
    unsafe {
        let lo = _mm256_castps256_ps128(v);
        let hi = _mm256_extractf128_ps(v, 1);
        hmax_ps_sse2(_mm_max_ps(lo, hi))
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
#[inline(never)]
unsafe fn scan_sse2<const N: usize, const F: usize>(
    data: &[f32],
    filter: &[[f32; F]; N],
    peak: f32,
) -> f32 {
    let frames = data.len() - (N - 1);
    let mut offset = 0;
    // SAFETY: SSE2 enabled; every offset + 4 <= frames keeps all N taps in bounds.
    unsafe {
        let sign = _mm_set1_ps(-0.0);
        let mut peaks = _mm_set1_ps(peak);
        while offset + 4 <= frames {
            let newest = data.as_ptr().add(offset + N - 1);
            peaks = _mm_max_ps(peaks, _mm_andnot_ps(sign, _mm_loadu_ps(newest)));
            let mut sums = [_mm_setzero_ps(); F];
            for (tap, coefficients) in filter.iter().enumerate() {
                let samples = _mm_loadu_ps(newest.sub(tap));
                for (sum, &coeff) in sums.iter_mut().zip(coefficients) {
                    *sum = _mm_add_ps(*sum, _mm_mul_ps(samples, _mm_set1_ps(coeff)));
                }
            }
            for sum in sums {
                peaks = _mm_max_ps(peaks, _mm_andnot_ps(sign, sum));
            }
            offset += 4;
        }
        let peak = hmax_ps_sse2(peaks);
        if offset < frames {
            scan_scalar(&data[offset..], filter, peak)
        } else {
            peak
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
#[inline(never)]
unsafe fn scan_avx<const N: usize, const F: usize>(
    data: &[f32],
    filter: &[[f32; F]; N],
    peak: f32,
) -> f32 {
    let frames = data.len() - (N - 1);
    let mut offset = 0;
    debug_assert_eq!(filter[0][0], 0.0);
    // SAFETY: AVX enabled (no FMA); every window offset + 16/8 <= frames stays in bounds.
    unsafe {
        let sign = _mm256_set1_ps(-0.0);
        let mut peaks0 = _mm256_set1_ps(peak);
        let mut peaks1 = peaks0;

        // Process 2x8 = 16 output frames per outer iteration so each coefficient
        // broadcast is shared across two independent 8-wide vectors.
        while offset + 16 <= frames {
            let newest0 = data.as_ptr().add(offset + N - 1);
            let newest1 = newest0.add(8);
            peaks0 = _mm256_max_ps(peaks0, _mm256_andnot_ps(sign, _mm256_loadu_ps(newest0)));
            peaks1 = _mm256_max_ps(peaks1, _mm256_andnot_ps(sign, _mm256_loadu_ps(newest1)));

            // Initialize directly from tap 0 (eliminates 0.0 + x adds; coeff[0][0] == 0.0).
            let s0 = _mm256_loadu_ps(newest0);
            let s1 = _mm256_loadu_ps(newest1);
            let mut sums0 = [_mm256_setzero_ps(); F];
            let mut sums1 = [_mm256_setzero_ps(); F];
            for p in 1..F {
                let c = _mm256_set1_ps(filter[0][p]);
                sums0[p] = _mm256_mul_ps(s0, c);
                sums1[p] = _mm256_mul_ps(s1, c);
            }
            // Tap 1 initializes phase 0 directly too (since filter[0][0] == 0.0).
            {
                let s0 = _mm256_loadu_ps(newest0.sub(1));
                let s1 = _mm256_loadu_ps(newest1.sub(1));
                let c0 = _mm256_set1_ps(filter[1][0]);
                sums0[0] = _mm256_mul_ps(s0, c0);
                sums1[0] = _mm256_mul_ps(s1, c0);
                for p in 1..F {
                    let c = _mm256_set1_ps(filter[1][p]);
                    sums0[p] = _mm256_add_ps(sums0[p], _mm256_mul_ps(s0, c));
                    sums1[p] = _mm256_add_ps(sums1[p], _mm256_mul_ps(s1, c));
                }
            }
            for (tap, coefficients) in filter.iter().enumerate().skip(2) {
                let s0 = _mm256_loadu_ps(newest0.sub(tap));
                let s1 = _mm256_loadu_ps(newest1.sub(tap));
                for p in 0..F {
                    let c = _mm256_set1_ps(coefficients[p]);
                    sums0[p] = _mm256_add_ps(sums0[p], _mm256_mul_ps(s0, c));
                    sums1[p] = _mm256_add_ps(sums1[p], _mm256_mul_ps(s1, c));
                }
            }
            for p in 0..F {
                peaks0 = _mm256_max_ps(peaks0, _mm256_andnot_ps(sign, sums0[p]));
                peaks1 = _mm256_max_ps(peaks1, _mm256_andnot_ps(sign, sums1[p]));
            }
            offset += 16;
        }

        let mut peaks = _mm256_max_ps(peaks0, peaks1);
        while offset + 8 <= frames {
            let newest = data.as_ptr().add(offset + N - 1);
            peaks = _mm256_max_ps(peaks, _mm256_andnot_ps(sign, _mm256_loadu_ps(newest)));
            let mut sums = [_mm256_setzero_ps(); F];
            for (tap, coefficients) in filter.iter().enumerate() {
                let samples = _mm256_loadu_ps(newest.sub(tap));
                for (sum, &coeff) in sums.iter_mut().zip(coefficients) {
                    *sum = _mm256_add_ps(*sum, _mm256_mul_ps(samples, _mm256_set1_ps(coeff)));
                }
            }
            for sum in sums {
                peaks = _mm256_max_ps(peaks, _mm256_andnot_ps(sign, sum));
            }
            offset += 8;
        }
        let peak = hmax_ps_avx(peaks);
        if offset < frames {
            scan_scalar(&data[offset..], filter, peak)
        } else {
            peak
        }
    }
}

#[cfg(feature = "reference-tests")]
#[cfg(test)]
mod tests {
    use super::*;
    use ebur128::{EbuR128, Mode};

    fn check_kernel(kernel: Kernel) {
        for channels in 1..=8 {
            for rate in [44_100, 95_999, 96_000, 191_999, 192_000] {
                let mut analyzer = TruePeak::new(channels, rate);
                analyzer.kernel = kernel;
                let mut reference = EbuR128::new(channels as u32, rate, Mode::TRUE_PEAK).unwrap();
                let mut state = 0xb5ab_a23e_901f_327du64;
                let mut pcm = Vec::new();
                for frames in [1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 255, 256, 257, 513] {
                    pcm.clear();
                    for i in 0..frames * channels {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        // Ramp up from small amplitudes so early peaks do
                        // not mask a later error. Include exact PCM endpoints.
                        let sample = if frames == 513 && i % 29 == 0 {
                            i16::MIN
                        } else if frames == 513 && i % 31 == 0 {
                            i16::MAX
                        } else {
                            (state as i16) / (514 / frames) as i16
                        };
                        pcm.push(sample);
                    }
                    analyzer.add(&pcm);
                    reference.add_frames_i16(&pcm).unwrap();
                    for ch in 0..channels {
                        assert_eq!(
                            analyzer.peak(ch).to_bits(),
                            reference.true_peak(ch as u32).unwrap().to_bits(),
                            "rate={rate} channels={channels} ch={ch} packet={frames}"
                        );
                    }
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
